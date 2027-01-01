# Stipple — Roadmap

A cross-platform UI library and toolkit in Rust. Stipple draws **beautiful, fully
themeable** interfaces on Linux, macOS, Windows, Android, iOS, and the web:
pixel-identical across platforms under its own themes, or native under
`Theme::native()`. It stays **as close to the OS as possible** and depends on
**as little third-party code as possible**.

Stipple does not reinvent 2D content rendering — it builds on the
[`oxideav`](../oxideav-workspace) workspace, a mature pure-Rust media stack that
already provides the entire "vector + text + images → pixel buffer" pipeline.
Stipple adds everything *around* that: native windowing and input per OS, getting
the buffer onto the screen, and the declarative UI toolkit itself.

---

## 0. Implementation status

> The toolkit was merged from 11 crates into the single `stipple` crate, so
> `stipple::core` was once `stipple-core`, and so on; the wasm target that was
> `stipple-web` is now `examples/webdemo`. Entries below describe the work as it
> landed.

> Living checklist — updated as work lands. ✅ done · 🚧 in progress · ⬜ not started.

- ✅ **Workspace + 10 crates** scaffolded (edition 2024, rust 1.88 — floor set
  by the oxideav stack via `oxideav-png` → `compcol`), CI (lint +
  MSRV), `stipple::geometry`.
- ✅ **Rendering seam** (`stipple::render`): `Scene` → oxideav `VectorFrame` →
  `oxideav-raster` → `Pixmap`; `Surface` GPU-ready boundary.
- ✅ **Software rasterization** path verified end to end (off-screen PNGs).
- ✅ **Layout** (`stipple::layout`): flex/box solver. **Paint**: `Element` IR +
  measure/layout/paint passes.
- ✅ **Reactivity MVP** (`stipple::core`): retained `LayoutNode` tree, `hit_test`,
  `Cx` handler registry, `on_tap` dispatch → state mutation (the `clickdemo`
  example drives clicks through the real path).
- ✅ **Theming** (`stipple::style`) and **animation primitives** (`stipple::anim`).
- ✅ **Text rendering** via `oxideav-scribe`: `Font` (load + measure), glyph
  shaping → scene nodes with per-run color; `Text` element threaded through
  layout (intrinsic sizing) and paint; `label`/`button_labeled` widgets.
- ✅ **Keyboard + focus**: `FocusId`, click-to-focus, Tab traversal, `on_key`
  handlers, `KeyInput` routing; editable `text_field` widget (the `textinput`
  example types into a focused field through the real dispatch path).
- ✅ **Pointer drag**: `DragId` + `on_drag` handlers, press/move/release routing
  with fractional position; `slider` widget driven by drag.
- ✅ **Widgets** (scaffold): panel, row/column, button, labeled button, label,
  divider, swatch, spacer, text field, checkbox, switch, slider.
- ✅ **Golden-pixel conformance** tests (font-free, deterministic) over the
  headless path — the cross-platform "pixel-identical" guarantee, enforced in
  CI; native backends must match the same samples.
- ✅ **Native X11 backend** written directly against the wire protocol (pure
  sockets, no deps): connect + auth, window create/map/resize/close, present,
  pointer + raw key events. **CI-verified**: a `Visual` workflow runs the
  `window` example under Xvfb and screenshots the result
  (`docs/screenshots/stipple-x11.png`). `App::run` selects X11 when `$DISPLAY` is
  set, else headless.
- ✅ **Native Wayland backend** written directly against the wire protocol (no
  `libwayland`/`wayland-client`): connects to `$WAYLAND_DISPLAY`, binds
  `wl_compositor`/`wl_shm`/`xdg_wm_base` via the registry roundtrip, creates an
  `xdg_toplevel`, runs the `xdg-shell` configure/ack handshake, and presents the
  software `Pixmap` through a `memfd`-backed `wl_shm` buffer (the fd passed with
  a raw `sendmsg` `SCM_RIGHTS` control message). Backend selection prefers
  Wayland, then X11, then headless. **CI-verified** under headless `sway` +
  `grim` (`docs/screenshots/stipple-wayland.png`).
- ✅ **Wayland input** (`wl_seat`): binds the seat and lazily creates the
  keyboard/pointer once a `capabilities` event advertises them, re-acquiring the
  keyboard if the capability toggles (calling `get_keyboard` unconditionally is
  a protocol error on a device-less headless seat). Keys decode through the
  compositor's **xkb keymap** — captured as an fd via `recvmsg`/`SCM_RIGHTS`,
  `mmap`-ed, and parsed (keycode → keysym in the group the compositor
  reports, at the level each key's type selects by its map in the keymap,
  from Shift, Caps Lock, Num Lock, AltGr, Level 5 or a layout's own
  modifiers, without libxkbcommon) — so text works for any layout and a
  second one switched to (`us,ru`), AltGr's characters included, shortcuts
  going by the Latin letter, with a layout-independent evdev table as
  fallback. `wl_pointer` motion/buttons
  decode `wl_fixed` coordinates and BTN_LEFT/RIGHT/MIDDLE. Mappings are
  unit-tested; **CI-verified end to end** under headless `sway` — `wtype` types
  "stipple wl" into a focused field (`docs/screenshots/stipple-wayland-input.png`).
- ✅ **X11 MIT-SHM fast present**: when the server advertises MIT-SHM, frames go
  through a System V shared-memory segment the server maps directly, and
  `ShmPutImage` blits only the `Surface` damage rectangles — so an incremental
  repaint transfers no pixels over the socket. Set up before mapping
  (QueryExtension → shmget/shmat → ShmAttach → sync), with `IPC_RMID` auto-
  cleanup and a `PutImage` fallback when the extension is absent. The shm
  syscalls are the X11 backend's only `unsafe`/FFI. **CI-verified** under Xvfb
  (logs confirm `shm=true`; screenshots render correctly).
- ✅ **Native Windows backend** over raw Win32 FFI (`user32`/`gdi32`/`kernel32`,
  no `windows` crate): window create/show, `StretchDIBits` present. **CI-verified**
  — the Visual workflow's Windows job runs the example on the runner's desktop
  and screenshots it (`docs/screenshots/stipple-windows.png`). Input + live resize
  are follow-ups.
- ✅ **Native macOS backend** over raw `objc_msgSend` Cocoa FFI (no
  `objc`/`cocoa` crate): `NSWindow` + a custom `NSView` whose `drawRect:` blits
  a `CGImage` (CTM-flipped for top-left origin). **CI-verified** —
  `docs/screenshots/stipple-macos.png`.
- ✅ **Desktop trio native + CI-screenshot-verified**: X11, Win32, and Cocoa
  backends each render the demo on their own OS runner. The build matrix also
  compiles the library and every example on all three.
- ✅ **Input on X11 + Win32** (pointer move/buttons/wheel, keys, text, resize);
  X11 resolves keysyms (`GetKeyboardMapping`) to text + editing keys and grabs
  focus so it works WM-less. The App re-renders + presents on every input.
  **Interaction CI-verified**: `xdotool` clicks a counter `0 → 2` and types
  `Stipple!` into a focused field, both screenshot-confirmed.
- ✅ **Cocoa input + live resize**: a manual `nextEventMatchingMask:` loop
  routes `NSEvent`s (mouse y-flipped, keys) and polls view bounds for resize.
  **Input CI-verified** — `cliclick` drives the counter `0 → 2`
  (`docs/screenshots/stipple-macos-clicks.png`). Desktop trio is now interactive
  (X11 + macOS pointer/keyboard screenshot-verified; Win32 build-verified).
- ✅ **Web target (Phase 5), interactive**: `stipple-web` (wasm32) holds a
  persistent `App` and a small C ABI; a hand-written JS shim (no wasm-bindgen)
  uploads a font, blits the `Pixmap` to a `<canvas>` via `putImageData`, and
  forwards canvas mouse/text events. **CI-verified** — headless Chrome loads
  the font, self-drives two clicks, and the screenshot shows "Clicks: 2"
  (`docs/screenshots/stipple-web.png`): text + input both work on web.
- ✅ **Focus ring + text caret**: the App overlays a primary-colored ring on
  the focused element and a caret at the end of a focused text field's text
  (CI-screenshot-verified via the X11 textinput job).
- ✅ **Hover highlight**: the App tracks the hovered tappable element and
  overlays a translucent highlight matching its shape, re-presenting on change
  (CI-verified — `xdotool` hovers one of two buttons, which lights up). A
  pointer at rest is over what scrolls or moves under it: after any scroll
  the hover (the highlight, `.hovered` looks, the cursor, `on_pointer`'s
  `Leave`) is taken again where the pointer is, and the highlight, focus
  ring, press tint and drop-target highlight are cut by the clips around
  their element (#123; `src/hover_scroll_tests.rs` checks the pixels
  off-screen). A focus ring such a clip (or the window's edge) would cut is
  drawn inside its element's box instead, following its corners, so it
  always shows (`src/focus_ring_clip_tests.rs`: flush with a scroll
  container, in a `swipe_row`, filled with the ring's color, and free).
- ✅ **GPU present path (Phase 6 seam)**: `stipple::gpu` routes the software
  `Pixmap` through raw EGL + OpenGL ES 2 (texture upload → fullscreen-quad
  shader → offscreen FBO → readback). **CI-verified** on Mesa software GL
  (`docs/screenshots/stipple-gpu.png`). v1 composites the CPU frame on the GPU;
  GPU-native scene tessellation and Vulkan/Metal/D3D/WebGPU are future work.
- ✅ **Theme engine + customization**: a semantic `Palette` (roles, interaction
  states, status, overlays), a `Typography` scale, and a `Theme` builder —
  `accent` (recolor + derive hover/active + pick a readable on-color),
  `radius`, `font_size`, `high_contrast`. Widgets gained `heading`
  and `button_variant` (Primary/Secondary/Ghost/Danger); the App's focus ring
  and hover overlay read theme tokens. **CI-verified**: the `themegallery`
  example renders one card under four themes, montaged into
  `docs/screenshots/stipple-themes.png`.
- ✅ **Frame reconciliation (damage diffing)**: `stipple::core::diff_trees`
  compares the previously-presented `LayoutNode` tree against the freshly built
  one and returns a `Damage` region (changed rectangles, coalesced). The `App`
  retains the on-screen frame as a baseline and limits each present to the
  damaged region via the `Surface` damage seam — a state change repaints only
  what moved (expose/resize still force a full present). Unit-tested in
  `stipple::core` (localized/full/none cases) and `stipple` (incremental App frames).
- ✅ **Area-based partial rasterization**: damage diffing chose *what* to
  present, but the renderer could still only paint the whole canvas and any
  hover/focus change forced `Damage::Full` — so a pointer move crossing a
  tappable re-ran a full tree rebuild, full-window CPU rasterize, and full
  upload (multi-second pointer lag). Two new seams close the gap.
  `stipple::render`: `SoftwareRenderer::render_region` rasterizes only a logical
  sub-rect (via the frame's view box) into a caller-sized buffer, and
  `Pixmap::blit` composites it into a retained full-window pixmap — a region
  render is pixel-identical to the full render within that rect. `stipple`:
  `Pane::take_damage` localizes hover/focus changes to the affected element
  rects (focus inflated to cover the ring) instead of `Damage::Full`, falling
  back to Full only for overlays, resize, first frame, or a missing node; the
  run loop computes damage *before* rasterizing — skipping the rasterize
  entirely when nothing changed — and, on localized damage, re-rasterizes just
  those rects into the retained pixmap and uploads only them. A hover move now
  repaints two small button rects and no-op events do zero raster/upload work.
  (The GPU `frame_renderer` path keeps the full-frame route.) Unit-tested
  (`render_region` vs full, blit offset, hover-change localized damage) and
  exercised by the `visual-calculator` CI job.
- ✅ **Subtree memoization** (`Cx::memo`): `cx.memo(key, build)` returns the
  previous frame's `Element` for an unchanged `key`, skipping the build closure
  so unchanged static branches aren't rebuilt. The closure gets no `Cx` (so a
  memoized subtree can't register handlers whose ids would desync); the `App`
  threads the cache across frames and evicts untouched keys. Unit-tested
  (build-once-per-key, rebuild-on-change, eviction). *Since replaced by
  `cx.memo(key, deps, |cx| …)`, whose subtrees can have handlers (Phase 8,
  finer-grained reactivity).*
- ✅ **Caret-aware text editing**: a single-line `EditBuffer` with a
  UTF-8-boundary-safe caret (insert / backspace / delete at the caret;
  left / right / home / end motion; `apply(KeyInput)`). The `Element`/
  `LayoutNode` IR carries an optional caret byte index; `paint_focus` draws the
  caret bar at that index (prefix-measured), and the reconciler treats a caret
  move as damage. `text_editor` renders it; **CI-verified** on X11 (type
  "Stipple", arrow-left ×2, insert "XY" → "StippXYle" with a mid-string caret).
- ✅ **Text selection**: `EditBuffer` gains a selection anchor — Shift+arrows /
  Home / End extend the selection, plain motions collapse it, typing/delete
  replace it, and Ctrl/Cmd+A selects all (UTF-8-boundary-safe). The X11 backend
  reports key modifiers (shift/ctrl) and Home/End/Delete; `map_key` maps
  Shift+motion to `Select*`. The IR carries a selection byte range, `paint_focus`
  draws a themed translucent highlight behind the selected glyphs, and the
  reconciler treats a selection change as damage. **CI-verified** on X11
  (`docs/screenshots/stipple-x11-selection.png`).
- ✅ **The host's editing keys**: on an Apple host (macOS, iOS, a browser on
  a Mac, iPhone or iPad) Cocoa's bindings: Cmd+A, Option by word and
  Option+Up/Down by paragraph (`KeyInput::ParagraphStart`/`ParagraphEnd`),
  Cmd+arrows to the line's and the text's ends, Control letters (Ctrl+A,
  E, F, B, N, P, D, H, K, and V a page down, `KeyInput::PageDown`, as many
  lines as the field shows), PageUp/PageDown scrolling and leaving the
  caret (`KeyInput::ScrollPageUp`/`ScrollPageDown`) and Option with them
  moving it, Home/End scrolling to the text's ends and leaving the caret
  (`KeyInput::ScrollToStart`/`ScrollToEnd`, Cocoa's
  `scrollToBeginningOfDocument:`) and Shift with them selecting to there;
  elsewhere Ctrl by word, Ctrl+A selects all, Ctrl+Home/End to the text's
  ends, Home/End to the line's, PageUp/PageDown move the caret a page. A
  text area scrolls its own lines (the wheel, a finger, its bar, the caret
  kept in view), which the scrolling keys move first, then the form around
  it, and which a page key moving the caret scrolls by as much, the caret
  keeping its place on screen. In an element that edits no text (a list, a
  table, a tree, a log, a button in a form) PageUp/PageDown scroll a page
  on every host; in an open select or combo box they page its list's
  highlight. The keypad with Num Lock off gives
  the navigation keys on X11, Wayland, Windows, Android and the web (its 5
  `KeyCode::Clear`). Unit-tested both ways through the App; in a Mac's
  browser on CI (`web-wheel-keys.py`, the paragraph and Ctrl+V page keys,
  and the physical PageUp/PageDown and Home/End in a text area and a table,
  on trial).
  See [`docs/text-editing.md`](docs/text-editing.md#keyboard-shortcuts).
- ✅ **Multi-line text rendering**: `Font::measure` and `Scene::fill_text` split
  on `\n` — measure returns the widest line's width and line-height × line count
  (a trailing newline adds an empty line), and `fill_text` places each line
  dropped by one line height. Editable fields stay single-line (caret/selection
  math unchanged). **CI-verified** — the `window` example's two-line caption
  (`docs/screenshots/stipple-x11.png`).
- ✅ **Pointer-drag text selection**: `stipple::core::caret_index_at` resolves a
  pointer x to the nearest caret byte index (prefix-measured); a `TextPosId` /
  `on_text_pos` handler routes presses (place caret) and drags (extend
  selection) through `text_pos_at`/`find_text_pos`. `EditBuffer` gains
  `place_caret`/`extend_to`; `text_editor` takes a `&mut EditBuffer` accessor and
  wires keyboard + pointer together. **CI-verified** on X11 — mouse drag selects
  the leading characters (`docs/screenshots/stipple-x11-dragselect.png`).
- ✅ **Word-wrapping**: `Font::wrap` greedily wraps text to a max width (breaking
  at spaces, honoring hard newlines, shaping each word once); a `wrap` flag on
  text elements wraps to the laid-out content width in both measure (growing
  height) and paint. New `paragraph` widget. **CI-verified** — the `window`
  example's paragraph wraps across three lines (`docs/screenshots/stipple-x11.png`).
- ✅ **Multi-line editing**: `EditBuffer` gains Enter→newline, Up/Down (keeping
  the byte column), and line-aware Home/End (plus the matching `Select*`).
  `paint_focus` positions the caret on its line and draws the selection as one
  rectangle per spanned line; `caret_index_at` takes a `Point` (line from y,
  column from x). New `text_area` widget. **CI-verified** on X11 — three typed
  lines with a cross-line selection (`docs/screenshots/stipple-x11-multiline.png`).
- ✅ **mobile portability**: the whole stack **cross-compiles for Android
  (`aarch64-linux-android`) and iOS (`aarch64-apple-ios`)** — oxideav is pure
  Rust, so no NDK is needed. **CI-verified** (the `mobile` job builds the
  umbrella crate for both). A native **iOS UIKit backend** (raw `objc_msgSend` +
  UIKit/CoreGraphics, no `objc`/`uikit` crate — the same approach as the macOS
  backend) now exists: `UIApplicationMain` boots a hand-built `StippleAppDelegate`
  that creates a `UIWindow` hosting a custom `UIView` whose `drawRect:` blits the
  software `Pixmap` as a `CGImage`. **Runtime-verified on the iOS simulator**:
  the CI `visual-ios` job bundles the `window` example into a `Stipple.app`, boots
  a simulator, launches it, and reads back the backend's runtime marker
  (`window shown, framebuffer 640x480`) from the app container — proving
  `UIApplicationMain` booted, the delegate built the `UIWindow`, and the Stipple
  handler rendered a frame on a real iOS surface. An **Android `ANativeWindow`**
  present path exists too — `present_to_native_window` blits the software
  `Pixmap` to the activity's surface via the NDK C ABI
  (`ANativeWindow_setBuffersGeometry`/`_lock`/`_unlockAndPost` from `libandroid`,
  no `ndk`/`ndk-glue` crate). It is reached through a hand-written
  `ANativeActivity_onCreate` (the `androiddemo` cdylib, `libstipple_android.so`)
  that registers an `onNativeWindowCreated` callback, builds a Stipple `App` at the
  surface size, and blits a rendered frame. **Runtime-verified on the Android
  emulator**: the CI `visual-android` job hand-packages a signed debug APK
  (`aapt` + `zipalign` + `apksigner`, no Gradle), installs it, and confirms via
  `logcat` that the `NativeActivity` presented a frame
  (`Stipple Android: window 320x640 presented=true`). Both mobile backends thus
  render on a real device surface — iOS on the simulator, Android on the
  emulator. (Touch input + the full lifecycle event loop are follow-up depth.)
- ✅ **a11y foundation**: `stipple::core::a11y::accessibility_tree` builds a pruned
  semantic `AccessNode` tree (Window/Group/Button/TextField/Text roles, names,
  focus) from the layout tree; `App::accessibility_tree()` exposes it.
  Unit-tested. On **Linux** the tree is wired to the OS accessibility API:
  `stipple_platform::a11y` is a **hand-written D-Bus client + server** (no
  `zbus`/`dbus`/`libdbus` — just a `UnixStream` and the wire protocol, like the
  X11/Wayland backends) that runs the SASL `EXTERNAL` handshake, calls `Hello`,
  reaches the **AT-SPI** bus via `org.a11y.Bus.GetAddress`, claims a name, and
  **serves the accessibility tree over `org.a11y.atspi.Accessible`** —
  hand-marshalling method returns, properties, and variants. **CI-verified**: a
  `dbus-send` client reads the Stipple UI's root as AT-SPI role 27 (Window→FRAME),
  `ChildCount` 2, and `Name` "Stipple" from our server. The **macOS** and
  **Windows** bridges are wired too, each hand-written with no helper crate: the
  Cocoa `StippleView` overrides the **NSAccessibility** protocol (an accessible
  `AXGroup` with the window's label), and `stipple_platform::uia` is a by-hand
  **UI Automation** `IRawElementProviderSimple` COM object (vtable + `IUnknown`
  refcounting; `GetPropertyValue` answers control-type and a `VT_BSTR` name).
  Both are **CI-verified** through their real OS dispatch (objc / COM vtable) on
  the macOS and Windows runners.
  **macOS full element tree:** the bridge now vends the *whole* hierarchy, not
  just the root. The App maps each frame's `AccessNode` tree into a
  platform-neutral `stipple_platform::A11yNode` and pushes it through
  `Window::set_accessibility_tree`; the `StippleView`'s `accessibilityChildren`
  builds native `NSAccessibilityElement`s (role/label/frame/parent) recursively
  from it — Stipple roles mapped to `AXButton`/`AXTextField`/`AXStaticText`/
  `AXGroup`. **CI-verified**: the `visual-macos` job recursively walks
  `-accessibilityChildren` through real objc dispatch and reads nested
  `AXStaticText` descendants (e.g. "Welcome to Stipple") under the window root.
  **Windows full element tree:** the UIA bridge likewise vends the whole
  hierarchy now. `stipple_platform::uia::UiaTree::build` turns an `A11yNode` tree
  into one hand-written COM provider per node — a combined
  `IRawElementProviderFragmentRoot` vtable (IUnknown → Simple → Fragment →
  FragmentRoot) answering `Navigate` (parent/sibling/child), `GetRuntimeId` (a
  `SAFEARRAY`), `BoundingRectangle`, `get_FragmentRoot`, and `GetFocus`; the
  Win32 `WM_GETOBJECT` handler returns the root via
  `UiaReturnRawElementProvider`. **CI-verified**: `uiademo` walks the tree
  through `Navigate` (FirstChild/NextSibling) over the real COM vtable and reads
  a nested Text (50020) and a Button (50000) under a Group, plus the focused
  field via `GetFocus`. Both desktops share the same plumbing: the App maps each
  frame's `AccessNode` tree into the neutral `stipple_platform::A11yNode` and
  pushes it through `Window::set_accessibility_tree`.
  **Linux full element tree:** the AT-SPI server matches — `serve_atspi_tree`
  exposes every node of an `AtspiTree` as its own D-Bus object (the root at
  `/org/stippleui/a11y`, the rest at `{root}/{i}`), answering `GetChildren` /
  `GetChildAtIndex` (`(so)` object references), `GetRole`, `GetIndexInParent`,
  and the `Name` / `Description` / `ChildCount` / `Parent` properties — the exact
  surface a screen reader walks. **CI-verified**: under `dbus-run-session`,
  `dbus-send` navigates the real Stipple UI's tree from the root through
  `GetChildren` to a nested "OK" label two levels down, and reads each node's
  role/name/parent. **All three desktops now expose the full hierarchy** (AT-SPI,
  NSAccessibility, UIA), each hand-written with no helper crate. Bounds are
  in screen coordinates on Windows and macOS. On Linux, X11 and Wayland
  windows now register their trees with AT-SPI and send change events.
  CI runs Orca under Xvfb. See 7f for the live bridges and reader checks.
- ✅ **GPU-native drawing**: a live stipple `Scene` renders entirely on the GPU.
  The `Scene` records structured `DrawCmd`s; `stipple::gpu::render_scene` turns box
  primitives (sharp/rounded fills + stroked borders) into geometry shaded by a
  rounded-rect signed-distance-field GLES2 shader, and composites each text run
  as an alpha-blended glyph-coverage mask (not by compositing a whole CPU
  pixmap). **CI-verified** on Mesa: the box/text primitives
  (`docs/screenshots/stipple-gpu-rects.png`) and the actual widget-tree `Scene`,
  whose text is drawn from a packed **per-glyph atlas** (each unique glyph
  rasterized once into one shared texture; repeats reuse the slot)
  (`docs/screenshots/stipple-gpu-scene.png`). A complete **raw Vulkan render
  pipeline** (no `ash`/`vulkano` — just `libvulkan` + hand-written C structs)
  now runs end to end: `VkInstance` + physical-device enumeration → logical
  device + graphics queue → a `DEVICE_LOCAL` color image + memory → image view +
  single-attachment render pass + framebuffer → a fenced command-buffer submit
  that clears the image, copies it to a `HOST_VISIBLE` buffer, and reads it back
  to the CPU → and finally a full `VkGraphicsPipeline` with two committed
  **SPIR-V** shader modules that `vkCmdDraw`s a triangle. **CI-verified** on Mesa
  lavapipe: the read-back clear is stipple blue (`docs/screenshots/stipple-gpu-vk.png`)
  and the shader-drawn triangle's center pixel is stipple green
  (`docs/screenshots/stipple-gpu-vk-tri.png`). The **Metal** (macOS) and
  **Direct3D 11** (Windows) backends now match it: each is hand-written raw FFI
  (no `metal`/`objc`/`windows` crate — `objc_msgSend` by hand for Metal, COM
  vtable slots by hand for D3D), creates a device, clears a render target to
  stipple blue, and draws a triangle through a real shader pipeline (a runtime-
  compiled `.metal` library for Metal; `D3DCompile`d HLSL for D3D), reading each
  frame back to the CPU. **CI-verified** on the macOS runner's Metal device and
  the Windows runner's **WARP** software rasterizer: both read back stipple blue for
  the clear and stipple green at the triangle's center pixel. A **WebGPU** backend
  completes the set: a hand-written WGSL triangle (no `wgpu`/bindgen — the
  sanctioned web exception) drawn through the browser's WebGPU API, **CI-verified**
  in headless Chrome on the bundled **SwiftShader** Vulkan ICD (the screenshot's
  center pixel is stipple green). All four GPU backends — Vulkan, Metal, D3D11, and
  WebGPU — thus render a real shader pipeline off-screen and read it back.
  Finally, GPU rendering is **wired into the live on-screen present path**:
  `App::render_with` swaps the software rasterizer for any
  `Scene → Pixmap` renderer, and the `gpuwindow` example drives a real X11 window
  whose every frame is produced by `stipple::gpu::render_scene` (GLES SDF + glyph
  atlas) and presented through the platform `Surface`. **CI-verified** under
  Xvfb + Mesa: the window paints a full GPU-rendered frame with no software
  fallback (`docs/screenshots/stipple-gpu-window.png`). (A zero-copy swapchain
  present — binding the GPU surface directly to the window instead of reading
  back to a `Pixmap` — remains a future optimization.)

### Toolkit surface buildout (Phase 3 maturity, in progress)

- ✅ **Scroll containers**: a `clip` primitive in the `Scene` (nested oxideav
  clipped groups, with `DrawCmd::PushClip`/`PopClip` for a future GPU scissor),
  a `ScrollId` handler kind, and a `scroll(cx, height, content)` widget. Content
  taller than the viewport lays out at natural size, is clipped to the viewport,
  and wheel events adjust a per-container offset (re-applied + clamped each frame
  by `apply_scroll`). **CI-verified** (X11/Xvfb): `xdotool` wheel-scrolls a tall
  list and the before/after screenshots differ while staying clipped.
- ✅ **Overlays**: a floating layer drawn above the main tree — the view declares
  overlays via `Cx::overlay` (an `OverlaySpec` with an `Anchor` + `modal` flag),
  and the app composes them with the main tree under one synthetic root (a
  full-window catcher behind each — a dark scrim for a modal, an invisible
  click-catcher for a non-modal — carries the dismiss action), so the existing
  hit-test/paint/scroll routing treats overlays as topmost for free. Widgets:
  `menu`/`menu_item`/`open_menu` (dropdown), `open_dialog` (modal + scrim),
  `tooltip`, `tabs` (segmented control), plus `radio`/`progress_bar`/`spinner`.
  **Right-click context menus** are wired through a core `on_context` handler
  (a new `ContextId`, carrying the click position) that the app routes on the
  secondary button to open a menu at the cursor. **CI-verified** (X11): opening
  the dropdown changes the frame and the modal's scrim darkens it; the tabs demo
  switches the body on a tab click and opens a context menu on right-click.
- ✅ **Clipboard**: copy/cut/paste in text fields via `Ctrl`/`Cmd`+`C`/`X`/`V`
  (`map_key` → `KeyInput::Copy`/`Cut`/`Paste`, handled by `EditBuffer`). An
  in-process mirror (`stipple::core::clipboard`) makes copy/paste work in-app and
  headless; the app syncs it with the OS clipboard around each op through the
  `Window::clipboard`/`set_clipboard` seam. The X11 backend implements that seam
  by owning the `CLIPBOARD` selection and answering `SelectionRequest`
  (`UTF8_STRING`/`STRING`/`TARGETS`); the X11 keyboard path now delivers
  `Ctrl`/`Meta`+printable as an `Event::Key` shortcut rather than text.
  **CI-verified** (X11): the field text doubles after copy+paste, and `xclip`
  reads the copied text back off the OS `CLIPBOARD` selection.
  Pasting other applications' selections, the primary selection and rich
  formats followed (see 7d).
- ✅ **Native file dialogs**: `stipple::platform::dialog` (`open_file`/`save_file`/
  `pick_folder`) backed by each OS's own picker. On Linux it drives
  `org.freedesktop.portal.FileChooser` over the hand-written D-Bus client (the
  `a11y` module gained `call_with_body`, `add_match`, signal emit, an `a{sv}`
  marshaller, and a full type-skipping `ua{sv}` Response parser) — works in
  sandboxes and across desktops without GTK/Qt. macOS/Windows/web wire their
  native panels per backend. **CI-verified** (Linux): a built-in mock portal
  (owns `org.freedesktop.portal.Desktop`, answers `OpenFile`, emits the
  `Response` signal) round-trips a canned `file://` URI back through
  `dialog::open_file` to a `PathBuf`, inside `dbus-run-session`.
- ✅ **True OS multi-window**: the parent `App<S>` owns the global state and a
  `Vec<Pane<S>>` — one pane per OS window, each with its own view onto the shared
  state plus its own tree/focus/hover/scroll/damage. `App::open_window(attrs,
  view)` registers additional windows; `App::run` opens each as a real native
  window and routes every event to the pane that owns the window it arrived on,
  ending when the last window closes. The X11 backend drives multiple top-level
  windows on one connection (a shared `WindowReg` adopts windows opened mid-loop
  via the new `Window::open_window`/`close_window` seam; events route by XID),
  and `WindowAttributes::position` lays them out. **CI-verified** (X11): the
  multiwindow example opens a red and a blue window side by side and the root
  screenshot confirms both painted, each its own color.
- ✅ **Runtime windows, titles and geometry** (#18–#20): Wayland (one
  `xdg_toplevel` each), Windows (`CreateWindowExW`) and macOS (another
  `NSWindow`) drive several windows like X11. `AppHandle::open_window(attrs,
  view) -> WindowId` / `close_window(id)` open and close them from any thread
  while the app runs; `Cx::window_id` lets one view serve many windows;
  `App::exit_on_last_window_closed(false)` keeps the app running with none;
  `WindowAttributes::focus`. Backends wake every window, and an event
  that changes the state in one window re-renders the others. Titles: real on
  every desktop backend (`_NET_WM_NAME` + `WM_NAME`, `xdg_toplevel.set_title`,
  `SetWindowTextW`), declarative with `Cx::set_window_title` or through
  `WindowRequest::Title`. Geometry: `WindowRequest::{Position, InnerSize,
  ResizeIncrements, Minimized}`, `WindowInfo` (position, inner/outer size,
  scale, maximized/minimized/fullscreen, work area) from `Cx::window_info`,
  `AppHandle::window_info` and `App::on_window_change`, with
  `Event::WindowChanged`. **CI-verified** on X11 (xprop/xdotool) and Wayland
  (swaymsg); the Windows and macOS jobs check values read back from the OS.
- ✅ **Windows for an app with many equal ones** (#78, #79, #80, #87): every
  window has the menu bar *(drawn in each, an `HMENU` per window on Windows;
  kept when the first closes)*, and `MenuItem::for_window` commands learn the
  window they were picked from; `WindowRequest::Activate(None)` raises and activates
  a window *(`_NET_ACTIVE_WINDOW` with the last input's time,
  `xdg_activation_v1` with its serial, `SetForegroundWindow`,
  `makeKeyAndOrderFront:` + `activate`)*; X11 windows carry `WM_CLASS`,
  `_NET_WM_PID` and `WM_CLIENT_MACHINE`, and the launcher's
  `DESKTOP_STARTUP_ID` / `XDG_ACTIVATION_TOKEN` are used for the first window
  and taken out of the environment; `WindowInfo::restored_position` /
  `restored_size` give a maximized or fullscreen window's normal bounds, which
  `WindowAttributes::position` / `logical_size` restore to. *Run on macOS and
  in unit tests; X11, Wayland and Windows checked in CI through
  `multiwindow --selftest`. Still to do: an app-wide "Bring All to Front".*
- ✅ **Embedded GPU content (browser viewport)**: toward using Stipple as a web
  browser's UI, the chosen model is **Stipple-as-compositor with shared GPU
  textures** (the Chromium model): a separate, sandboxed content process renders
  the page into a GPU texture, exports it as a `dma-buf` (Linux) / `IOSurface`
  (macOS) / shared D3D handle (Windows), and Stipple imports it as a texture and
  composites it into a viewport element — so chrome (menus, tabs, dropdowns)
  draws over/around the page and input is routed by Stipple and forwarded to the
  content process. **Phase A (done):** `stipple::gpu` can export a GL texture as a
  `dma-buf` and re-import it (`EGL_MESA_image_dma_buf_export` /
  `EGL_EXT_image_dma_buf_import`), proving the zero-copy handoff; the
  `dmabuftest` spike self-tests the round-trip (surfaceless, run on a GPU box;
  CI build-verifies and probes extension availability under software Mesa).
  **Confirmed PASS on real GPU hardware** — the key subtlety: exported buffers
  are tiled, so the importer must echo the export's **DRM format modifier**
  (`EGL_DMA_BUF_PLANE0_MODIFIER_LO/HI_EXT`) or the image is incomplete; and an
  imported dma-buf texture is **sample-only** (not color-renderable), which is
  exactly how the compositor uses it.
  **Phase B (transport — done):** the buffer-handoff plumbing for the chosen
  **DRI3 + Present over raw X11** path is built and hardware-verified.
  **B.1** `stipple_platform::scm` (Linux) — `send_with_fds`/`recv_with_fds` built
  directly on `sendmsg`/`recvmsg` with a hand-assembled `SCM_RIGHTS` control
  message (no `nix`/`libc`, matching the rest of the platform layer); the same
  primitive carries a frame's dma-buf fd to the X server and the page-buffer fd
  from the sandboxed content process. Socketpair round-trip unit-tested (a real
  open description is transferred, not a byte copy); runs locally, no GPU
  needed. **B.2** X11 `dri3_open` — negotiates the DRI3 extension over the raw
  socket and performs `DRI3Open`, whose reply carries the **server's DRM device
  fd** as ancillary data (received via `scm`, handling the fd-bearing reply
  arriving split from its data); binding our GPU/EGL context to that exact
  device is what lets the server import the dma-bufs we render. Request encoding
  unit-tested; hardware-gated (Xvfb has no DRM). **B.3** `stipple::gpu` EGL-via-GBM
  — `gbm_create_device(drm_fd)` → `eglGetPlatformDisplay(EGL_PLATFORM_GBM)` →
  shared context, so we render on the **same GPU the X server uses**;
  `dmabuf_self_test_on_device(drm_fd)` runs the export/import/sample round-trip
  on that exact device (also fixes `EGL_SURFACE_TYPE` config selection per
  platform). **Confirmed PASS on real GPU** against a render node
  (`/dev/dri/renderD129`). The `dri3probe` example chains it end to end:
  `dri3_open_drm_fd()` → GBM-bind EGL to that fd → dma-buf round-trip, proving
  on real GPU + X hardware that the server's GPU can export and re-import the
  buffers the compositor will hand it (`cargo run --example dri3probe
  --features gl`).
  **Phase C (UI integration — done):** the toolkit-side compositor surface is
  wired and CI-verified on the software path (no GPU needed, so it runs under
  Xvfb). A **viewport element** (`Element::viewport(ViewportId)` /
  `widgets::viewport`) reserves a rect carried through measure/layout/paint as
  `NodeContent::Viewport`, painting a placeholder and recording a
  `DrawCmd::Viewport`. The `App` holds a content registry
  (`viewport_content` / `set_viewport_content`) and **composites** each
  viewport's externally-rendered pixels over its placeholder after rasterize
  (`Pane::composite_viewports`; `collect_viewports` locates the rects) — the CPU
  analog of a GPU backend sampling the imported texture into the rect.
  **Input forwarding**: `App::on_viewport_input` routes pointer
  press/release/move, wheel, and (while a viewport holds input focus) keys that
  land in a viewport to a sink as `ViewportEvent`s in viewport-local coordinates
  — what a real build hands the content process; pressing the content grabs
  keyboard focus. CI-verified by the `viewportdemo` (a cyan/magenta checkerboard
  composited into a 320×240 viewport; a click is screenshot-confirmed to forward
  a local-coord press).
  **Phase D (zero-copy present — wire layer):** the X11 protocol for flipping a
  GPU frame to the window with no readback is in place and tested. DRI3
  `PixmapFromBuffers` (minor 7) wraps a rendered dma-buf — geometry + format +
  up to 4 planes' stride/offset + the DRM format modifier the import must echo,
  the plane fds passed as SCM_RIGHTS ancillary data — and Present `PresentPixmap`
  (minor 1) flips it; both request encoders are unit-tested for exact wire layout
  (`stipple_platform::backend::x11::{pixmap_from_buffers_request,
  present_pixmap_request}`, over a public `DmabufImage`). The **Present extension
  negotiation** (`present_probe`) needs no GPU, so it's **CI-verified under
  Xvfb** (the `dri3-present` job asserts `Present X.Y available`); the dma-buf
  Pixmap it flips still needs real GPU hardware. The **GPU side of the producer**
  is also in place: `stipple_gpu::export_dmabuf_on_device` renders a frame on the X
  server's device (bound via GBM from the `DRI3Open` fd) and exports it as a
  single-plane dma-buf, returning a `DmabufExport` descriptor (fd + stride/offset
  + modifier + fourcc) whose fields map 1:1 onto the `DmabufImage` the
  `PixmapFromBuffers` encoder consumes — so producer (export) and transport
  (encoders) now meet.
  **Phase E (content process — CPU shm dual, done):** the full compositor
  architecture — a *separate* content process whose pixels are shared with the
  UI process and composited into a viewport, with input forwarded back — is
  implemented end to end over the CPU shared-memory path, the dual of GPU
  dma-buf (the path used when GPU sharing is unavailable), so it runs with **no
  GPU and is CI-verified headlessly**. `stipple_platform::shm::SharedBuffer` is a
  `memfd` mapped `MAP_SHARED`, shareable across processes by passing its fd over
  a socket (`scm`) and re-mapping in the peer. The `contentproc` example spawns a
  real content process (the socket inherited on fd 3 via `pre_exec`/`dup2`); the
  content process renders into a `SharedBuffer` and hands the UI its fd
  (`SCM_RIGHTS`); the UI maps the same memory, composites it into a viewport
  (checked via `App::render_once`), forwards a pointer press over the socket, and
  the content process redraws a marker into the shared buffer — which the UI then
  sees. **CI-verified** (the `content-process` job asserts `RESULT: PASS`). So
  process separation, fd-over-socket transport, cross-process compositing, and
  input forwarding are all proven; the GPU `dma-buf` variant swaps the shared
  buffer for a GPU texture. The content process is also **sandboxed**:
  `stipple_platform::sandbox::restrict()` installs a seccomp-BPF filter
  (`NO_NEW_PRIVS` + a hand-written BPF program) that makes
  `socket`/`connect`/`execve`/`execveat`/`ptrace` fail with `EPERM` while leaving
  the existing IPC fd + shared memory usable — so a compromised content process
  can't open the network or exec; `contentproc` applies it and **CI asserts** a
  new `socket()` is blocked while the loop still completes.
  **GPU present, end to end (implemented):** the on-window zero-copy present is
  now wired —
  `stipple_platform::backend::x11::dri3_present_dmabuf_self_test` connects, creates
  + maps a window, then DRI3 `PixmapFromBuffers` (plane fds over the socket) →
  Present `PresentPixmap` to flip it (a `GetInputFocus` round-trip surfaces any
  protocol error), and `dri3probe` composes the whole chain on real hardware:
  `DRI3Open` → `stipple_gpu::export_dmabuf_on_device` (render + export on the
  server's GPU) → that present. **Build-verified in CI** (with and without the
  `gl` feature); the DRI3 import + flip need a real GPU + DRM-capable X server
  (Xvfb reports DRI3 unavailable), so runtime is hardware-gated — run `dri3probe`
  on a GPU box to validate the pixels on screen. **Frame sync** closes the last
  protocol gap: `present_pixmap_request` takes a `wait_fence` (an `XSyncFence` the
  server waits on before sampling the pixmap), and `dri3_fence_from_fd_request`
  (DRI3 minor 4) wraps the producer's render-completion sync-file fd as that
  fence — so the compositor never reads a half-rendered buffer, GPU-synced with
  no CPU stall (both encoders unit-tested; runtime hardware-gated). **The Linux
  compositor is now complete** — viewport, cross-process compositing, input
  forwarding, the sandboxed content process, and *both* the GPU `dma-buf` present
  (DRI3 + Present, end to end) and the CPU `shm` buffer paths all land, with
  frame sync.
  **Cross-platform GPU buffer-sharing (parity):** the macOS and Windows analogs
  of the `dma-buf` export now exist, each raw FFI (no helper crate) on its OS's
  shared-texture primitive. **Windows** —
  `stipple_gpu::d3d11_export_shared_handle` builds a `D3D11_RESOURCE_MISC_SHARED`
  texture and `QueryInterface(IDXGIResource)` → `GetSharedHandle` for a
  cross-process `HANDLE`; **runtime-verified on the Windows runner** (the
  `visual-windows` job's `d3ddemo` prints a real handle even on software WARP).
  **macOS** — `stipple_gpu::metal_export_iosurface` builds a BGRA8 `IOSurface` via
  the CoreFoundation C API and returns its global `IOSurfaceID`; the
  `visual-macos` job asserts the surface is created on the runner's real Metal
  stack. Both are the exact analogs of `dma-buf` (the UI process re-opens the
  handle / id and binds it as a GPU texture), so the compositor's content path is
  portable across all three desktops. **Browser-compositor item: complete** — the
  full architecture (viewport, compositing, input forwarding, sandboxed content
  process, GPU + CPU buffer transport, present, frame sync) is implemented and
  CI-verified to the limit of each environment, with the GPU on-window present
  runtime-validated by `dri3probe` on real GPU hardware.

### Platform fidelity (November 2026)

- ✅ **Single crate**: the 11 crates merged into `stipple`, at the repository
  root; the wasm target became `examples/webdemo`.
- ✅ **Native theme** (`Theme::native()`): follows the system's dark mode and
  accent color everywhere (the XDG portal on Linux) and uses each platform's
  metrics. On Windows (`uxtheme`), macOS (offscreen AppKit controls) and iOS
  (offscreen UIKit controls) the OS draws buttons, checkboxes, radio buttons,
  switches, sliders, progress bars and text-field frames into cached bitmaps.
  `examples/nativegallery` shows them, and CI screenshots it per platform.
- ✅ **Real OS controls** under `Theme::native()`, in a window on iOS, macOS
  and Windows: buttons, switches, sliders and progress bars (and checkboxes and
  radio buttons on macOS, and on Windows in the light look as `BS_CHECKBOX` /
  `BS_RADIOBUTTON` over their rows, showing their labels) are live `UIView`s / `NSView`s / child `HWND`s over
  their laid-out boxes, keyed per element, their state pushed each frame and
  their taps, clicks and moves routed to the elements' handlers; the OS's
  accessibility speaks for them. A `select` is the OS's pop-up button (a
  `UIButton` with a `UIMenu`, an `NSPopUpButton`, a `COMBOBOX`): the OS's own
  menu or list picks, the pick runs the element's handler, and one the app
  refuses goes back. Each scroll area holding live controls is a clipping
  container (a `UIView` / `NSView` clipping its subviews, nested with the
  areas; a window region per control on Windows), so a control half
  scrolled out stays live, cut by the OS. A control under something Stipple
  draws, under a transform or fade, or cut by another clip is the OS's
  picture for that time (`core::native_host`). A drag on a slider in a list
  scrolls the list up and down and moves the slider sideways (touch on every
  platform, iOS's live sliders whose touches are now the app's; macOS's
  wheel and trackpad, Windows' wheel); on iOS a drag on a select scrolls and
  a tap opens its `UIMenu` (`performPrimaryAction`). See
  `docs/native-theme.md`.
- ✅ **Real OS text fields** under `Theme::native()`, in a window on iOS,
  macOS and Windows: `text_field`, `number_input` and `password_field` are
  `UITextField`s / `NSTextField`s / `EDIT`s, `text_area` a `UITextView` /
  `NSTextView` / multi-line `EDIT`, editing the field's state: their edits
  come back as ranges replaced, selections and compositions applied to the
  field as keys (so limits, filters and `on_change` / `on_submit` apply), the
  app's state set back into them when it differs (numbered edits keep typing
  from being undone), focus both ways, keyboard hints, secure entry, hint,
  read-only; the OS control speaks for the field, named by its label. A
  field being edited stays live through its focus ring (and an invalid
  number). Verified in CI (required) by `nativegallery`'s self-test on iOS,
  macOS and Windows (typing, composition on iOS and macOS, state set by the
  app, Return, the field read once by VoiceOver / the AX dump / UIA; on
  Windows also real keys and MSAA's name). Tab and Shift-Tab from a live
  `UITextField` / `UITextView` on a hardware keyboard (key commands with
  priority; self-tested through UIKit's action dispatch, not real keys);
  composition into a live `EDIT` through the Microsoft Japanese IME in the
  `ime-windows` job (required).
  See `docs/native-theme.md`, *Text fields*.
- ✅ **High-DPI** on Windows (per-monitor v2), macOS (`backingScaleFactor`), iOS
  (`UIScreen.scale`), X11 (`Xft.dpi`) and Wayland (output scale). X11 and Wayland
  run at 2x in CI; Windows and macOS await a real high-DPI display.
  _Wayland's fractional scales (`wp_fractional_scale_v1` + `wp_viewporter`,
  1.5x under sway in CI) and X11's live `Xft.dpi` changes (#86)._
- ✅ **Translucent windows** (#77): _`App::transparent` / `blur`: macOS (run
  by hand, Metal too), X11's ARGB visual and KDE blur, Wayland's ARGB
  buffers and `ext-background-effect` / KWin blur (CI, non-blocking), Windows'
  DWM client alpha and acrylic, Android's translucent window over the wallpaper.
  The GPU renderers keep the alpha too: Direct3D 11 through a premultiplied
  composition swap chain and DirectComposition, Vulkan swapchains with a
  premultiplied `compositeAlpha`, EGL configs with alpha, `dma-buf`s with
  alpha on Wayland; a surface that can't falls back to the window's bitmap.
  Checked locally: X11 under Xvfb with a compositing manager (xfwm4), over a
  magenta window: OpenGL ES (Mesa's llvmpipe) presents straight and gives
  the CPU's pixels at 0%, 70% and 100%; NVIDIA's Vulkan there offers only an
  opaque `compositeAlpha` and falls back to the bitmap, the same pixels.
  CI matched the CPU's pixels at all three opacities with OpenGL ES and
  Vulkan under xcompmgr on X11, with alpha-bearing `dma-buf`s under sway,
  and at 70% over the wallpaper on Android API 34. On Windows, Direct3D 11
  (WARP) and the CPU matched at all three opacities over magenta. CI checks
  the backdrop independently after each capture and requires the blend._
- ✅ **iOS** runs full-screen in the safe area, with touch input (or edge to
  edge, with the safe area reported; it follows rotations).
- ✅ **Title bars** match the content's light or dark on Windows and macOS.
- ✅ **Text** centers capitals in the line, whatever the font's metrics claim.
- ✅ **Published screenshots**: CI commits fresh, deterministic screenshots to
  `docs/screenshots/` after a green push to `master`.
- ✅ **Docs**: `docs/` holds a guide per platform, plus the native theme,
  high-DPI and CI.
- ✅ **One run-time loader, and static builds**: every library loaded at run
  time (libasound, libvulkan, libxcb, AAudio, the camera and media NDK
  libraries, `AChoreographer`, libnativewindow, Apple's frameworks) goes
  through the `dlsym` crate, as `library!` structs whose symbols can't
  outlive their library. Static Linux binaries work: a static musl build
  falls back to the null output and the CPU renderer, and a libc-free
  [fullrust](https://github.com/KarpelesLab/fullrust) build
  (`x86_64-unknown-linux-fullrust`) runs the X11 and Wayland backends (the
  libc functions they declare are raw syscalls, `src/platform/fullrust.rs`)
  and plays through the system's libasound, loaded through its own `ld.so`.
  _Verified locally: `audiodemo --selftest --expect-backend alsa`, the
  window example's hints, icon, cursor and keyboard under Xvfb; CI builds
  and runs them, blocking the build. Not yet: the GPU renderers in fullrust
  builds (Vulkan's `vkGetInstanceProcAddr` pointers would need dldota's
  thread-pointer trampolines, which dlsym 0.1 doesn't expose for pointers
  it didn't look up; `gl` links EGL), VA-API there, PulseAudio's ALSA
  plugin (libpulse's priority-inheriting mutexes abort under dldota's one
  borrowed thread identity, so a PulseAudio system gets the null output),
  Wayland under fullrust run only in CI. See `docs/platforms/linux.md#static-builds`._

---

## 1. Guiding principles

1. **Minimal third-party dependencies.** No `winit`, `wgpu`, `taffy`, `lyon`,
   `tiny-skia`, `cosmic-text`, GTK/Qt, etc. We talk to each OS directly through
   its lowest stable, idiomatic interface, and we own our layout, reactivity,
   and rendering glue. oxideav crates are first-party (same author/ecosystem)
   and are the one sanctioned heavy dependency.
2. **Close to the OS.** The OS provides only what only it can: a window, an
   input stream, a presentable surface, clipboard, IME, and an accessibility
   bridge. Everything visual is ours.
3. **Self-drawn, pixel-identical, themeable.** Every control is drawn by Stipple
   via `oxideav-raster`. One theme engine, one look, identical across every
   platform — and completely customizable.
4. **Declarative & reactive.** The public API is state-driven (SwiftUI / Jetpack
   Compose style): UI is a function of state; the runtime diffs and updates.
5. **Software-first rendering, GPU later.** v1 rasterizes on the CPU with
   `oxideav-raster` and blits to a native surface. A GPU backend lands later
   behind a stable `Surface` abstraction — without wgpu, using raw
   Metal / Vulkan / D3D12 / WebGPU.
6. **Portability is a layering discipline.** All OS-specific code lives behind
   `stipple::platform`. The rest of the stack is `#![forbid]`-clean of platform
   `cfg`s and is tested headlessly with golden images.

### Non-negotiable dependency policy

| Concern | Stipple's answer |
|---|---|
| 2D vector rasterization | `oxideav-raster` |
| Scene graph / primitives | `oxideav-core` (`VectorFrame`, `Node`, `Group`, `Transform2D`) |
| Font parsing + shaping | `oxideav-ttf`, `oxideav-otf`, `oxideav-scribe` |
| Image decode | `oxideav-image` over `oxideav-png`, `-mjpeg`, `-gif`, `-webp`, `-bmp` |
| SVG (icons) | `oxideav-svg` |
| Pixel conversion / blit prep | `oxideav-pixfmt` |
| Loading system libraries at run time | `dlsym` (first-party; dldota underneath on fullrust) |
| Unicode and CLDR data and algorithms (line breaking, grapheme clusters, word boundaries, plural rules) | `intl` (first-party, pure Rust; the copy `oxideav-scribe` uses) |
| Windowing, input, IME, clipboard | **Stipple, hand-written per OS** |
| Layout, reactivity, widgets, theming, animation | **Stipple** |

---

## 2. Architecture

Layered, bottom-up. Each layer is a module of the single `stipple` crate, at the
repository root. Stipple targets **edition 2024, rust 1.95** (the floor imposed
by the oxideav dependency chain), `version = 0.0.x`,
pure-Rust. (oxideav itself is edition 2021 / rust 1.80; Stipple consumes it as a
dependency but builds on the newer toolchain.)

```
                 ┌─────────────────────────────────────────┐
   app facade    │  stipple  (crate root: App, prelude)
                 └─────────────────────────────────────────┘
   widgets       │  stipple::widgets  Text Button TextField Stack Row Column …
   styling       │  stipple::style    design tokens, themes, typography scales
   animation     │  stipple::anim     clock, easing, springs, transitions
                 ├─────────────────────────────────────────┤
   runtime       │  stipple::core     View trait · element tree · reconcile ·
                 │                  state/signals · events · focus · hit-test
   layout        │  stipple::layout   fl/box layout solver, intrinsic sizing
                 ├─────────────────────────────────────────┤
   rendering     │  stipple::render   Scene builder → oxideav VectorFrame ·
                 │                  Surface trait · software backend · text run
                 │                  shaping bridge · damage/dirty regions ·
                 │                  layer + glyph caches
   platform      │  stipple::platform windows · event loop · input · IME ·
                 │                  clipboard · DPI · vsync · a11y bridge
   geometry      │  stipple::geometry Point Size Rect Insets Affine (logical px)
                 └─────────────────────────────────────────┘
                       ↑ depends on oxideav-{core,raster,scribe,svg,png,…}
```

### Layer responsibilities

- **`stipple::geometry`** — Logical-pixel math: `Point`, `Size`, `Rect`, `Insets`,
  `Affine`. Thin ergonomic layer; converts to/from `oxideav-core`'s
  `Transform2D` and physical pixels at the render boundary. Handles the
  logical↔physical DPI scale factor.

- **`stipple::render`** — The seam between the toolkit and oxideav. Builds a
  `Scene` (an `oxideav_core::VectorFrame`) from draw commands; shapes text runs
  through `oxideav-scribe` (`shape` → `PositionedGlyph` →
  `shape_to_paths` → `Node`s); rasterizes via
  `oxideav_raster::Renderer::render` into an Rgba `VideoFrame`; and presents
  through a `Surface` trait. Owns **damage tracking** (only repaint dirty
  rects), **layer caching** (cache subtree raster output), and a **glyph cache**.
  The `Surface` trait is the GPU-readiness seam:
  ```rust
  pub trait Surface {
      fn resize(&mut self, size: PhysicalSize);
      fn present(&mut self, frame: &VideoFrame, damage: &[Rect]);
  }
  ```

- **`stipple::platform`** — The only module with per-OS code, selected by `cfg`.
  Exposes `EventLoop`, `Window`, an input event stream, IME, clipboard, DPI,
  vsync/frame callbacks, lifecycle, and a `Surface` factory. Backends added in
  roadmap order: `linux` (Wayland `wl_shm` first, X11 MIT-SHM fallback),
  `macos` (AppKit), `windows` (Win32), then `android` (NDK), `ios` (UIKit),
  `web` (canvas).

- **`stipple::layout`** — Self-contained flex/box layout solver over the element
  tree: main/cross axis, flex grow/shrink/basis, alignment, gap, padding,
  min/max, and **intrinsic sizing** driven by `stipple::render` text measurement.
  No `taffy`.

- **`stipple::core`** — The reactive runtime ("the Compose/SwiftUI engine"):
  the `View` trait, building an element tree, diff/reconcile against the prior
  tree, fine-grained state (signals/state cells), effect scheduling, event
  dispatch + bubbling, focus management, and hit-testing. Drives layout and
  render each frame.

- **`stipple::anim`** — Frame clock (fed by platform vsync), easing curves,
  spring physics, and value transitions wired into the reactive runtime.

- **`stipple::style`** — Design tokens, theme definitions (light/dark + custom),
  color systems, typography scales, spacing, elevation/shadow, animation
  defaults. The single source of "the look."

- **`stipple::widgets`** — The standard library drawn on top of everything:
  layout (`Row`, `Column`, `Stack`, `Grid`, `Scroll`), content (`Text`,
  `Image`, `Icon` via `oxideav-svg`), input (`Button`, `TextField`, `Checkbox`,
  `Radio`, `Switch`, `Slider`, `Dropdown`), structure (`List`/virtualized,
  `Table`, `Tabs`), overlay (`Menu`, `Popover`, `Tooltip`, `Dialog`).

- **`stipple`** (crate root) — `App` builder, prelude, examples
  entry point.

- **`stipple-a11y`** (lands in Phase 3) — Backend-agnostic accessibility tree
  plus per-OS bridges: AT-SPI (Linux), UI Automation (Windows),
  NSAccessibility (macOS), and the mobile/web equivalents later.

### Reactive API shape (target)

```rust
fn view(state: &Counter) -> impl View {
    Column((
        Text(format!("{}", state.n)).font_size(48.0),
        Row((
            Button("−").on_tap(|s: &mut Counter| s.n -= 1),
            Button("+").on_tap(|s: &mut Counter| s.n += 1),
        )).gap(8.0),
    ))
    .padding(24.0)
    .align(Align::Center)
}

fn main() {
    stipple::App::new(Counter { n: 0 }, view)
        .title("Counter")
        .theme(Theme::system())
        .run();
}
```

---

## 3. Phased roadmap

Phases are sequenced for **earliest end-to-end proof, then breadth, then
depth**. Each phase ends with a runnable, demoable deliverable. The GPU track
(Phase 6) is cross-cutting and can start in parallel once the `Surface`
abstraction is frozen at the end of Phase 2.

### Phase 0 — Foundations & de-risking spikes
*Goal: prove the riskiest seam (CPU buffer → screen) before building a toolkit.*

- Cargo workspace scaffold, CI (fmt/clippy/test on Linux), license, oxideav
  dependency wiring (path deps now, versioned later).
- `stipple::geometry` core types + `Transform2D` interop.
- **Spike 1 — present path (Linux):** open a Wayland window, allocate a
  `wl_shm` buffer, render a solid `VectorFrame` rect via `oxideav-raster`, blit,
  present, handle resize + close. The "hello rectangle."
- **Spike 2 — text:** shape a string with `oxideav-scribe`, rasterize the glyph
  paths, present. Confirms the scribe→raster→surface chain.
- **Exit criteria:** a window on Linux showing anti-aliased shapes + text from
  oxideav, resizing cleanly.

### Phase 1 — Single-platform vertical slice (Linux)
*Goal: a real, themeable, animated app on one platform — the full stack thin.*

- `stipple::platform` Linux backend: Wayland (primary) + X11 (fallback) — window,
  resize, mouse, keyboard, scroll, DPI/scale, frame callbacks (vsync), basic
  clipboard, basic IME.
- `stipple::render`: `Scene` builder, software `Surface`, text-run shaping bridge,
  double buffering, damage tracking.
- `stipple::core` MVP: `View` trait, element tree, reconcile, signals/state, event
  dispatch, hit-testing, focus.
- `stipple::layout`: flex subset (row/column/grow/align/gap/padding) + text
  intrinsic sizing.
- `stipple::widgets` MVP: `Row`/`Column`/`Stack`, `Text`, `Button`, basic
  `TextField`, `Image`, `Scroll`.
- `stipple::style` MVP theme + `stipple::anim` clock/tween/spring.
- **Exit criteria:** demo apps (counter, todo, settings panel) run on Linux,
  themeable (light/dark), with at least one animated transition.

### Phase 2 — Desktop breadth (macOS, Windows)
*Goal: identical apps on all three desktops; freeze the platform/Surface API.*

- `stipple::platform` macOS: `NSWindow`/`NSView`, `CVDisplayLink` vsync, blit via
  `CGImage`/`IOSurface`, IME via `NSTextInputClient`, clipboard, per-display
  scale.
- `stipple::platform` Windows: `HWND`, `WM_PAINT` + GDI/DXGI blit, raw input, IME
  via TSF/IMM, clipboard, per-monitor-v2 DPI.
- Cross-platform **golden-image conformance suite** (headless render + pixel
  diff) so "pixel-identical" is enforced in CI.
- Multi-window; native menus, file dialogs, and message boxes (thin OS shims);
  HiDPI correctness on all three.
- **Exit criteria:** the Phase 1 demos run unmodified on Linux/macOS/Windows
  with matching golden images. `stipple::platform` and `Surface` APIs frozen.

### Phase 3 — Toolkit maturity
*Goal: a toolkit you'd actually ship a product with.*

- Full widget set: virtualized `List`/`Table`, `Tabs`, `Menu`/`Popover`/
  `Tooltip`, `Dialog`, `Slider`, `Checkbox`/`Radio`/`Switch`, `Dropdown`/
  combobox, `Progress`.
- Rich text editing: selection, caret, multi-line, undo/redo, clipboard, **bidi
  + complex-script** input leveraging scribe; font fallback via `FaceChain`.
- **Accessibility** (`stipple-a11y`): semantics tree + AT-SPI / UIA /
  NSAccessibility bridges; keyboard navigation + focus traversal.
- Styling depth: full theming/token system, transitions, gesture recognizers.
- ✅ i18n: RTL layout, locale-aware formatting, font fallback chains.
  _Formatting and the user's languages: `stipple::locale` and
  `platform::locale` (see 7d)._
- ✅ **Fonts and decorations**: system fonts by family name (font directories
  read by hand; fontconfig's configuration and aliases on Linux), `Font` as a
  cheap handle over a family with real or synthesized bold and italic,
  per-element fonts, public fallback chains, terminal-grade `FontMetrics`, and
  text decorations (five underline styles, strikethrough, overline, their own
  color). See [`docs/fonts.md`](docs/fonts.md).
- ✅ **CFF outlines and CJK fallback**: *`.otf` and CFF collections (Noto Sans
  CJK, Hiragino, Source Han) through `oxideav-ttf`'s CFF/CFF2 reader; system
  CJK, emoji and symbol fallbacks loaded on first need, by default (#48).*
- ✅ **A fallback font for every script** (#110): *text in Arabic, Hebrew,
  Thai, Devanagari or any other Unicode script falls back to the system's
  family for it, loaded on first need: the one Android's `fonts.xml` lists
  (read by hand), the one Core Text picks on macOS and iOS, else the
  installed family that declares the script and has the character. The
  `cjk` family is the one for the user's language on every system. Seen on
  Linux and on the API 30, 33, 34 and 36 Android emulators; compiled, not
  run, on macOS, iOS and Windows. Not done: `AFontMatcher` on Android
  (Android 16's `fonts.xml` calls itself deprecated), DirectWrite's fallback
  on Windows, a second family for a script. See
  [`docs/fonts.md`](docs/fonts.md#a-scripts-family).*
- ✅ **Rich text** (#61): `RichText`, runs with their own color, weight,
  slant, size and decoration, and inline images (`InlineIcon`, centered on
  the capitals, alt text for copying and screen readers), wrapped and
  bidi-ordered as one text, in `label`/`heading`/`paragraph` and
  `Scene::fill_rich_text`. *Outline (`TextOutline`) and drop shadow
  (`TextShadow`, blur as three stroked layers) on any text and in
  `TextPaint`; cached as glyph rasters on the GPU path. The game
  `DialogueBox` typewriter still reveals plain text.*
- ✅ **Color emoji, default ligatures, ellipsis** (#76, #93, #95): *`sbix`
  (Apple Color Emoji) and `COLR`/`CPAL` v0 and v1 glyphs drawn in color
  (v1's 28 composite modes, and its sweep gradients as the spec draws
  them, an image in the glyph's pixels; an outline or a shadow of a glyph
  with composites or sweeps is its layers' silhouette, grown); only
  default-on ligature features (no `dlig`/`hlig`); `max_lines` and
  `ellipsis` (end, middle) on text, read in full by screen readers. Emoji
  sequences (skin tones, flags, keycaps, ZWJ, tags) drawn as one glyph:
  each sequence shaped in the color font that has it, joined by its `GSUB`
  or, for Apple Color Emoji, its `morx` (read by hand); checked on CI with
  Noto Color Emoji, Segoe UI Emoji and Apple Color Emoji
  (`fontdemo --emoji`). A sequence is one character to edit too: the
  caret, clicks, selection, Delete and the ellipsis go by grapheme cluster
  (UAX #29, from the `intl` crate's Unicode 17 tables: emoji sequences,
  combining and spacing marks, Hangul jamo, the conjuncts of the Indic and
  Southeast Asian scripts), in text fields, the rich editor and
  `TextLayout`; so do
  `TextView`'s selection and find matches, a password field's bullets,
  word motion, `max_length`'s cut, inline completion, and the character
  AT-SPI (`TEXT_BOUNDARY_CHAR`, `GetStringAtOffset`) and UIA
  (`TextUnit_Character`) serve; an input method's delete-surrounding is
  honoured as counted (whole code points and surrogate pairs, not widened
  to clusters, as the platforms' own fields do). Noto Color Emoji joins
  every Emoji 17.0 sequence into one glyph with one caret stop. CI checks
  visible ink and caret stops on Linux, macOS and Windows. The Windows
  runner's Segoe UI Emoji splits the family and lacks flags. A fallback
  can now supply the whole sequence, and a second Windows run with pinned
  Noto checks the family and the flags of Japan and England. AT-SPI and
  UIA tests walk a joined firefighter and a combining accent. Orca also
  read each as a single character under Xvfb.
  Per-text OpenType features are still to come.*
- ✅ **Text flowing around shapes**: an engine laying plain and rich text
  (runs, inline images, bidi) into a region around exclusions, line band by
  line band, a band split into pieces around a shape in the middle and
  re-measured at its tallest run's height. Shapes: rectangles, rounded
  rectangles, ellipses, polygons and an image's alpha above a threshold
  (per-row intervals cached per image, size, threshold and margin), each
  grown by a round margin; floats left and right at their anchor's line, or
  placed anywhere; wrap on both sides, the largest, left, right or neither,
  and "through" into holes. `Element::flow_text` + `flow_child` flows text
  around any elements; `RichText::float(FloatImage)` carries a float in the
  text; `Font`/`RichText::layout_flow` for custom drawing. Hit testing,
  selection and screen readers work across the pieces; filled bands are
  memoized, so a moved shape refills only the lines it touches. Floats can
  also be centered (`FloatImage::center`), objects positioned in fractions
  of the width from their paragraph's top (`positioned`), and images' widths
  be relative to the text's (`RelativeWidth`). See
  [`docs/text-flow.md`](docs/text-flow.md). *Pieces start-aligned (no
  justification), floats don't avoid placed objects.*
- ✅ **Glyph positioning by script** (#108, #110): kerning and mark
  placement through `oxideav-ttf`'s lookup engine, a run of one script at a
  time, with the default-on features of that script and no others. A CJK
  font's full-width punctuation keeps its em (its half-width, proportional
  and vertical alternates were all applied at once, and `。` measured 0);
  marks sit on their base in left-to-right text (Thai and Lao vowels and
  tone marks, Latin combining accents, Khmer, Myanmar), not an advance
  after it; a Thai font's `ccmp` picks its tone mark forms, and SARA AM is
  split so the tone mark stacks on its ring. *Checked on Linux against
  HarfBuzz's positions, equal to the font unit wherever both pick the same
  glyphs (94 of 116 strings over 22 fonts; the rest differ in glyphs: no
  composing of a letter and its accent, Arabic through presentation forms,
  some Indic clusters), and in pictures of Noto Sans CJK JP, Noto Sans Thai
  and the TLWG fonts. Not run on macOS, Windows or Android beyond the unit
  tests. `palt`, `halt` and other features can't be asked for yet.*
- ✅ **Line breaking for every script** (#109): lines break where the
  Unicode Line Breaking Algorithm (UAX #14) allows, from the first-party
  `intl` crate (the copy `oxideav-scribe` already brings in, with its
  segmentation tables): after spaces and hyphens, between the characters of
  Japanese and Chinese but not before closing punctuation, small kana or
  `ー`, nor after an opening bracket, between Korean syllables, at U+200B
  (how an app marks where Thai, Lao or Khmer may break), never at U+00A0 or
  U+2060. A word wider than its line is cut between clusters where it stops
  fitting. In `Font::wrap`, wrapped text elements, rich text and text
  flowing around shapes (`src/render/linebreak.rs`). U+200B, U+2060 and
  U+FEFF take no room, whatever the font has for them. Where a line breaks
  with no space, the caret at that position is drawn at the start of the
  next line. A soft hyphen (U+00AD) draws nothing and takes no room in a
  line, wrapped or not; where a line breaks at one, the line ends with a
  hyphen (U+2010 from the font's own face, else U+002D) in the look of the
  text there, counted in what fits, and no character of the text: carets,
  selection, copy and accessibility ranges keep to the text's indices (see
  [`docs/fonts.md`](docs/fonts.md#soft-hyphens)). *No dictionary for Thai,
  Lao and Khmer, and no hyphenation without soft hyphens.*
- ✅ **Rich text editor**: `rich_editor` editing a `RichEditor` (a
  `RichDocument`: paragraphs, H1–H3, bulleted and numbered list items,
  quotes and code lines holding text with bold, italic, underline,
  strikethrough, inline code and links, and inline images keeping their
  source and decoded picture). Typing inherits the caret's marks, toggles
  apply to the selection or the next typed text, block kinds to the
  selected blocks; Enter splits (ending a list on an empty item), Backspace
  at a block's start outdents or joins; snapshot undo/redo of every edit;
  Ctrl/Cmd+B/I/U; the text area's caret, selection, IME and bidi through
  its `EditBuffer`. Copy writes text + HTML, paste reads HTML, images or
  text (the app reads every format for such an element). `to_markdown` /
  `from_markdown` (CommonMark-style, escaped, read back line by line with
  HTML-tag fallback) and `to_html` / `from_html`, round-trip tested.
  Images are placed in the line, floated left or right, centered with text
  on both sides, or free (`ImagePlacement::Free`: the center's position in
  percent of the text area's width, from the anchor paragraph's top), text
  wrapping on both sides, the larger one or neither (`ImageWrap`) around
  their opaque pixels through the text flow engine (`FlowPlacement::
  FloatCenter` and `Positioned`, a two-pass layout so the text above a free
  image flows around it too); sized naturally, in pixels or in percent of
  the text area (`ImageSize`, `RelativeWidth` resolved at layout, so
  resizing the window reflows), capped at the natural size unless allowed
  to upscale, with optional least and most widths. A click selects an image
  (a frame with corner handles), its handles resize it (percent stays
  percent), a free one drags to move it (`Element::on_text_hit` hands the
  editor the image boxes), each drag one undo step. Exported as CSS floats,
  `display: block; margin: 0 auto`, `data-stipple-x`/`-y` with a CSS
  approximation, `width`/`min-width`/`max-width`, and read back (also from
  `align` and `width` attributes); Markdown writes the `<img>` tag.
  `Element::keeps_focus` for toolbar buttons. `examples/richeditor`,
  **CI-verified** on X11 (typing, Ctrl+B/I, toolbar clicks, a centered image
  at a relative width resized by dragging its handle, the exported HTML and
  Markdown) and off screen. See
  [`docs/rich-text-editing.md`](docs/rich-text-editing.md). *Up/Down move
  by block, not wrapped line; no nested lists, tables or text attributes
  for screen readers yet.*
- ✅ **Selectable text** (#46): `.selectable()` on labels and paragraphs:
  drag, double/triple-click, Shift+arrows, Ctrl/Cmd+A/C, a Copy / Select All
  context menu, and a long press on touch. *One selection per window, inside
  one element; no drag handles on touch yet; the selection reaches screen
  readers through AT-SPI only.*
- ✅ **Custom painting with partial invalidation**: `Element::canvas(id, paint)`,
  a leaf whose callback draws into a `Canvas` (a `Scene` in local
  coordinates) when it is rasterized, asked for just the area being
  rasterized. `AppHandle::invalidate_canvas` / `invalidate_canvas_rect`
  repaint it, or a rectangle of it, from any thread without rebuilding the
  view; `AppHandle::set_viewport_content` does the same for viewports.
  Paths (Béziers, dashes, caps, joins), bitmaps drawn without copying, and
  `GlyphRun`s placed cluster by cluster with a font, color and decoration per
  run. Area renders drop what can't touch the area, and heavy full frames are
  rasterized in bands; `RasterStats` counts the pixels. `canvasdemo
  --selftest` checks in CI that only invalidated rows are rasterized. See
  [`docs/canvas.md`](docs/canvas.md).
- ✅ **A terminal's grid at display rate** (#74, #75): glyph runs drawn from
  cached glyph coverage masks on the CPU and the glyph atlas on the GPU, and
  `AppHandle::scroll_canvas_rect` moving a canvas's pixels instead of
  repainting them. *A full 200×60 grid in mixed colors: 51 → 3.2 ms on the
  software renderer, 389 → 6.6 ms on Metal, 494 → 5.7 ms on Vulkan
  (MoltenVK), on an M5 Max; scrolling it a line 0.23 ms (`canvas_full_*`,
  `canvas_scroll`). The software path moves the window's pixels, the GPU
  ones the canvas's texture; D3D11 and GLES compile-checked.*
- ✅ **Rounded corners on pictures** (#122): an element's `radius` rounds
  the picture an `image` shows and its plain background image, and an
  element with a radius that `clip`s clips its children to its rounded box
  (pictures, a video, a canvas, what overflows a card): `Scene::push_round_clip`
  and `Scene::draw_image_source_rounded`. *Antialiased on the software
  renderer (a path clip, from its coverage) and on every GPU executor (a
  scissor around it plus the clip's signed distance in every shader that
  draws into a target, two in force at once, a third drawn on the CPU); in
  the GPU corpus (`round-clip`, `rounded-images`, `discs`,
  `nested-round-clips`). See [`docs/images.md`](docs/images.md#rounded-corners).
  Not done: a radius per corner, a rounded clip stretched one way on the GPU
  (a stencil polygon, unantialiased).*
- ✅ **Pictures that arrive later** (#120): `remote_image(&loader, key)`
  shows what an `ImageLoader` has for the app's key (a thumbnail's URL): a
  placeholder (the theme's, or a color, picture or element of the app's),
  the picture fading in when it arrives (200 ms; at once under reduced
  motion or when it was already loaded), an error look a tap can retry.
  The bytes are the app's to get: a blocking closure run on the loader's
  few threads, or a load the app answers later through an `ImageRequest`
  (an async client; the browser's `fetch` on the web, where everything runs
  on the page's event loop). Decoded off the UI thread at the size shown (a
  JPEG through `oxideav-mjpeg`'s DCT scaling, then averaged down), again
  when shown larger. Four loads at a time, the most recently shown first;
  when a build ends, the queued loads it didn't show are dropped, so a
  fling down a `virtual_list` fetches only what it stops at (a load under
  way runs on, and is kept). Decoded pictures cached up to 64 MB, least
  recently shown first and never one on screen; encoded bytes optionally
  in a budget of their own. See [`docs/images.md`](docs/images.md#pictures-that-arrive-later).
  *Tests (`src/widgets/remote_image/tests.rs`): the transitions, eviction,
  cancellation and order, the request form, decoding at size, and
  software-rendered frames (placeholder, picture, fade, a tap retrying);
  `examples/imagefeed --selftest` off-screen, with a pretend server.
  The app can prefetch beyond the list's overscan, refresh an image or
  trim the cache. Closing a window releases its visible keys. A blocking
  fetch already in progress still runs to completion.*
- ✅ **Animated bitmaps**: `AnimatedImage` and `animated_image` play GIF,
  APNG and WebP with per-frame delays and the file's repeat count.
  The view wakes at frame changes. Still previews stop after one frame.
  See [animated images](docs/images.md#animated-images).
- ✅ **YUV pictures an app decodes itself** (#120): an app's own video
  decoder hands its frames over as YUV, drawn without a CPU conversion on
  the GPU. *`YuvImage` (I420, NV12, I010, P010; strides; BT.601, BT.709 or
  BT.2020, full or limited range) written in place frame after frame
  (`write`, `write_plane`, `update`, `write_video_frame`), each write
  moving its version and the planes it touched; `Scene::draw_yuv_image`,
  `draw_yuv_image_region` and `image(&frame)` (`ImageSource::Yuv` holds the
  version, so a new frame repaints). Every GPU executor (GLES, Vulkan,
  Metal, Direct3D 11, WebGPU, WebGL2) keeps a texture per plane and uploads
  only the planes whose version moved, into the textures it has, converted
  in the YUV shaders the external images' NV12 goes through (a third
  texture for I420's Cr); the software renderer converts once per version.
  In the GPU corpus (`yuv-i420`, `yuv-nv12`, `yuv-i010`, `yuv-p010`) and
  its upload test, which CI's GPU jobs run. See
  [`docs/images.md`](docs/images.md#frames-an-app-decodes-itself) and
  [`docs/gpu.md`](docs/gpu.md#yuv-pictures-in-memory). `stipple::video`
  hands its frames decoded into memory over as `YuvImage`s too (an
  `ExternalImage` of one, `ExternalImage::yuv_image`, which
  `draw_external` draws as the picture): the software decoders' 8- and
  10-bit 4:2:0 in BT.601, BT.709 or BT.2020, their planes moved, not
  copied, and the NV12 and P010 VA-API reads back, Media Foundation's
  without Direct3D 11 and `MediaCodec`'s planes (copied once: I420 where
  planar, NV12 where interleaved); written
  and compile-checked, its tests (the committed clips against the RGBA
  conversion they replaced) not run yet. 10-bit planes go up as half-float
  textures of their codes, converted at full precision (narrowed to 8 bits
  on GLES 2 only), and the software renderer converts them at 10 bits. HDR:
  a `YuvImage` (and an NV12 or P010 `ExternalImage`) says its
  `YuvTransfer` (PQ, HLG), `YuvPrimaries` (BT.2020) and `peak_luminance`,
  carried from the decoders' and containers' color signals and the
  streams' light levels (MaxCLL, else the mastering display's peak: HEVC's
  and H.264's SEI, AV1's metadata OBUs, MP4's `clli`/`mdcv`, Matroska's
  `MaxCLL`/`MasteringMetadata`, read by `video::light`), and every renderer
  tone maps it the same way (linear light, BT.2390's EETF on the brightest
  channel from that peak, else a nominal 1000 cd/m², to SDR white at 203
  cd/m², BT.2020 to BT.709, clipped, sRGB;
  `src/platform/external/yuv/hdr.rs`, [`docs/video.md`](docs/video.md#hdr)),
  in the GPU corpus (`yuv-p010-pq`, `yuv-i010-hlg`, `yuv-nv12-pq`,
  `yuv-i010-wide`, `yuv-p010-pq-400`, `yuv-i010-pq-4000`), not run yet.
  VideoToolbox gives a 10-bit stream as 10-bit `x420` surfaces, which Metal
  draws from 16-bit planes; a software decoder's 4:2:2, 4:4:4 and 12-bit
  HDR frames are tone mapped as the 4:2:0 ones. Media Foundation and
  `MediaCodec` give a 10-bit stream as P010 where their decoders do (shared
  `DXGI_FORMAT_P010` textures Direct3D 11 samples through 16-bit plane
  views, else P010 `YuvImage`s; `MediaCodec`'s copied from its buffers,
  an SDR stream's `YCBCR_P010` hardware buffers while GLES or Vulkan
  import them), compile-checked only (no 10-bit decoder on CI). HDR output
  (`App::hdr`): a window that asks draws into half-float targets holding
  the encoded values, a PQ or HLG picture tone mapped to the display's
  headroom and the rest as in SDR: with Metal into an `RGBA16Float`,
  extended sRGB layer wanting EDR (`NSScreen`'s, iOS 16's `UIScreen`'s
  headroom); with Direct3D 11 into a half-float scRGB swap chain (the
  frame decoded into it at the SDR white level; the DXGI output's peak
  over its SDR white level); on Android with Vulkan into a half-float
  extended sRGB swapchain or with GLES into a half-float scRGB surface,
  the window's color mode HDR (the display's HDR/SDR ratio on Android 14,
  its desired peak before); in a browser with WebGPU into an
  `rgba16float` canvas with extended tone mapping (where
  `dynamic-range: high`) ([`docs/video.md`](docs/video.md#hdr-output));
  not seen on an HDR display yet. Not done: Dolby Vision's and HDR10+'s
  dynamic metadata, HDR output elsewhere (Wayland's color management,
  WebGL2).*
- Performance: render thread, layer caching, glyph atlas.
- **Exit criteria:** a non-trivial reference application (e.g., a file/media
  browser using oxideav decoders) ships on all three desktops, accessible and
  localized.
  _In progress: `examples/mediabrowser` ([docs/reference-app.md](docs/reference-app.md))
  is that app: folder tree, breadcrumb, sortable table and thumbnail grid
  (decoded on worker threads, cached, stale jobs cancelled), previews of
  pictures, sounds (play, pause, seek) and text/Markdown, context menus,
  drag out and drop in, menus and shortcuts, remembered window state and
  theme; keyboard-complete, with roles and names checked by App-level tests;
  English, French, Japanese and Arabic (mirrored) with locale formats; also
  on the web over an in-memory sample. Its selftest passes locally on
  X11/Xvfb (off screen and in the window), with an AT-SPI walk of its tree;
  CI runs it on X11, Windows and macOS, with AT-SPI, UI Automation and AX
  walks, all required except the AT-SPI walk. Toolkit additions
  it needed: `Voice::position`/`seek`/`is_paused`, `TableSpec::on_key`, and a
  focusable `slider` with `Role::Slider` (its value now a platform range
  value: see the range values item under Phase 7). The window's position
  comes back too (`App::remember_window`). Not done: packaged installers
  for the three desktops._

### Phase 4 — Mobile (Android, iOS)
*Goal: the same toolkit on touch.*

- Touch & gesture model, on-screen keyboard, safe areas, density scaling,
  app lifecycle (suspend/resume), back-navigation.
- `stipple::platform` Android: NDK `NativeActivity`/`GameActivity`,
  `ANativeWindow` buffer blit, input/IME via minimal JNI, density.
- `stipple::platform` iOS: UIKit, `CADisplayLink`, `CALayer`/`CGImage` present,
  `UITextInput` IME, touch, lifecycle.
- **Exit criteria:** a demo app runs on Android + iOS hardware/simulators with
  the same `view` code.

### Phase 5 — Web (WASM)
*Goal: the "maybe" target, made real via the software path.*

- `wasm32-unknown-unknown` target; thin hand-written JS interop (no heavy
  bindgen-driven dep tree where avoidable) for canvas + events.
- Software present via `putImageData`; event/IME/clipboard bridging; DPR
  scaling.
- **Exit criteria:** a demo runs in the browser from the same `view` code.

### Phase 6 — Hardware rendering
*Goal: every platform renders on its own GPU API and presents straight to the
screen, matching the software renderer pixel for pixel within a small
tolerance, with the software path kept as the fallback. No `wgpu`, `ash`,
`metal`, `windows` or `naga`: each API through hand-written FFI, as the
platform layer is.*

Where it stands (see the implementation status above and
[`docs/gpu.md`](docs/gpu.md)): `src/gpu/ops.rs` lowers a `Scene` to a
backend-independent list of draw operations (analytic boxes,
stencil-and-cover paths, images and image regions, cached glyphs, layers,
scissor and stencil clips, canvases). Metal executes it and presents straight
to a `CAMetalLayer` (macOS, iOS); Vulkan and GLES2 execute it and present
straight to the window on X11 and Android (a swapchain, an EGL window
surface) and on Wayland (`dma-buf`s through `zwp_linux_dmabuf_v1`);
Direct3D 11 executes it into a
flip-model swap chain (Windows); all are pixel-compared against the CPU in
CI. WebGPU and WebGL2 execute it in the browser (`web/gpu.js`), straight into
the canvas, compared with the CPU in headless Chrome. `App::renderer` /
`STIPPLE_RENDERER` (the page's `renderer` option on the web) choose; the
default draws on a hardware GPU on macOS, Linux and the web (6h) and on the
CPU elsewhere, and the CPU is always the fallback.

#### 6a — The architecture
- ✅ A GPU presentation seam in the platform layer: a window can hand out a
  GPU surface (a `CAMetalLayer`, a DXGI swapchain, a Vulkan or EGL window
  surface, a WebGPU canvas context) instead of taking a `Pixmap`, with resize,
  scale changes, occlusion and device loss reported back.
  *`Window::gpu_layer` / `drop_gpu_layer`: a `CAMetalLayer` over the view on
  macOS and iOS, kept at the view's size and scale; the window itself on
  Windows, which the renderer gives a DXGI swap chain; the canvas itself on
  the web; the X11 window (by id) and Android's `ANativeWindow` (with its
  content rectangle), released through the renderer before the window goes;
  on Wayland the `wl_surface` and a sink the backend hands `dma-buf`s to
  (`platform::dmabuf`, `zwp_linux_dmabuf_v1`; see 6c), likewise released;
  device loss comes back from the renderer. Occlusion comes back as
  `Event::Occluded`: `windowDidChangeOcclusionState:` (macOS), the app's
  background (iOS), `IsIconic` / `DWMWA_CLOAKED` and a swap chain's
  `DXGI_STATUS_OCCLUDED` (Windows), unmapping, `_NET_WM_STATE_HIDDEN` and
  `VisibilityNotify` (X11), `xdg_toplevel`'s `suspended` state (Wayland,
  `xdg_wm_base` v6), the window destroyed (Android), the canvas out of view
  (the web). A hidden window draws no frames, CPU or GPU, and once all are
  hidden the frame clock stops (docs/gpu.md#occlusion). Run on X11
  (locally under xfwm4 with the CPU, Vulkan and GLES; CI under openbox) and
  in CI on Windows and macOS, required (`framepacing --hidden`), Android's
  compile-checked. On Wayland without `suspended` (sway 1.11 on a
  workspace switch), a window's frame callback unanswered for 500 ms
  (timed from its commit) hides it and the answer shows it again: run
  under sway locally (CPU, Vulkan, GLES) and in CI, required.*
- ✅ A renderer trait over the lowered operations, so each backend is an
  executor of `ops.rs`'s list (GLES2 becomes the first implementation), with
  per-backend texture, glyph and offscreen-target caches behind it.
  *`gpu::renderer::Executor` (read back, or present to a layer) and
  `GpuRenderer` (an executor plus the glyph cache); GLES2, Metal and
  Direct3D 11.*
- ✅ Choosing: `App::renderer(Renderer::{Auto, Software, Gpu})` plus an
  environment override (`STIPPLE_RENDERER=software|gpu|metal|vulkan|…`).
  `Auto` picks the platform's GPU backend when a device is available and
  falls back to software when it isn't, when creating it fails, and when the
  device is lost mid-run (rebuilding caches on a new device if one comes back).
  *`STIPPLE_RENDERER=software|gpu|metal|vulkan|gl|d3d11|auto`. `Auto`
  draws on a hardware GPU where 6h made it the default, else the CPU; a
  lost device is set up again once, then the app stays on the CPU. Loss
  simulated in tests on every backend CI runs (Metal, Vulkan, GLES,
  Direct3D 11, WebGPU/WebGL2) and on a stand-in device, a GPU that fails to
  start on the stand-in and by running without a driver.*
- ✅ Shaders: one small set (boxes, image/region/glyph quads, stencil fill,
  layer composite), written per API in its own language (MSL, HLSL, GLSL ES,
  WGSL) and SPIR-V for Vulkan, checked in compiled where the API needs
  bytecode, with the sources next to them and a CI step that recompiles the
  bytecode and fails if it differs. No shader compiler as a dependency.
  *MSL and GLSL ES are compiled from source by the driver at run time
  (`newLibraryWithSource:`); HLSL by `D3DCompile` from `d3dcompiler_47.dll`,
  which ships with Windows 8.1 and later (DXBC can't be built off Windows
  without a compiler dependency); the Vulkan shaders are GLSL 4.50 with
  their SPIR-V checked in (`src/gpu/shaders/`, `tools/shaders.sh` with
  glslang pinned; CI's `shaders` job fails on drift, and unit tests check
  their push-constant layout against the recorder's).*
- ✅ Frame pacing from the swapchain (Metal's display sync, DXGI's waitable
  object, Vulkan FIFO, `wl_surface.frame`, `requestAnimationFrame`) feeding
  the existing frame clock; an idle app does no GPU work.
  *A GPU window on Windows paces the clock by its swap chain's frame-latency
  waitable object (`windows/vsync.rs`, handing the consumed signal to the
  renderer), `DwmFlush` otherwise; X11 by Present's `PresentNotifyMSC` vblank
  notifies on a connection of its own (`x11/present_clock.rs`), CPU and GPU
  alike, the RandR timer without Present; Metal layers display-synced under
  `CVDisplayLink` / `CADisplayLink`; Vulkan FIFO with the refresh from
  `VK_GOOGLE_display_timing`; Wayland's `wl_surface.frame` (GPU frames are
  committed through the same path) and `wl_output.mode`'s refresh. The
  reported and measured refresh are logged with `STIPPLE_DEBUG_FRAMES`;
  `FrameStats` counts wakeups and the measured interval. The `framepacing`
  example checks ~display-rate presents while animating and no presents and
  no wakeups idle: run locally on Xvfb (CPU, GLES, Vulkan) and in CI on Xvfb
  and headless sway, and on Windows (CPU, D3D11) and macOS (CPU, Metal) not
  blocking yet. macOS keeps `CVDisplayLink` (not the macOS 14 view
  `CADisplayLink`).*

#### 6b — Metal (macOS, iOS) end to end
- ✅ The scene executor on Metal and presentation through a `CAMetalLayer`
  backing the window's view (macOS) and the UIKit view (iOS), at the
  display's scale, in sRGB.
  *`src/gpu/metal_scene.rs`, feature `mtl`. Only the damage is redrawn
  (6f). Run on macOS (2560×1600 widget frame: 38 ms on the CPU,
  1.1 ms on Metal). The iOS simulator passed 23 off-screen comparisons
  on Metal in CI. Presentation on a physical iPhone remains unverified.*
- ✅ Pixel comparison with the software renderer in CI on the macOS runner's
  Metal device (the `src/gpu/compare.rs` corpus), and the macOS visual jobs
  run once with each renderer.
  *The `visual-macos` job runs the corpus with `STIPPLE_REQUIRE_GPU`, prints
  the frame times, and screenshots `widgetsdemo` with
  `STIPPLE_RENDERER=metal`; its other steps stay on the CPU.*
- First because the development machines and the macOS runner have real GPUs,
  and because macOS presentation is the one most clearly bound by the CPU
  path today.

#### 6c — Vulkan (Linux, Android), with GLES as the fallback
- ✅ The scene executor on Vulkan, presenting through `VK_KHR_wayland_surface`,
  `VK_KHR_xcb_surface` and `VK_KHR_android_surface`.
  *`src/gpu/vk/`, feature `vk`, `libvulkan` loaded at run time: the whole
  operation list, recorded host-side (`record.rs`, unit-tested everywhere)
  then encoded into one command buffer; presents through `VK_KHR_xcb_surface`
  on a libxcb connection of its own (loaded at run time: the backend speaks the
  protocol itself) and `VK_KHR_android_surface`, copying the frame into the
  swapchain image. Run on macOS through MoltenVK (corpus, present, validation
  layers with sync checks clean); X11 and Android compile-checked and in CI.
  On Wayland (whose surfaces need libwayland's proxies of the backend's own
  objects) frames are copied into images with `dma-buf` memory
  (`VK_EXT_external_memory_dma_buf`, Vulkan 1.1, modifiers from
  `VK_EXT_image_drm_format_modifier` or a linear image) and attached through
  `zwp_linux_dmabuf_v1`, written by hand in the backend: format feedback
  (v4, or v3's modifier events), a ring of up to three buffers drawn into once
  released, `damage_buffer`, frame callbacks; read back where the compositor
  or the driver can't (docs/gpu.md#wayland). Explicit sync where the
  compositor has `wp_linux_drm_syncobj_v1` (by hand, with the DRM syncobj
  ioctls): a timeline per buffer, the copy's semaphore exported as a
  `sync_file` (`VK_KHR_external_semaphore_fd`) moved onto the acquire point,
  buffers free once their release point signals; else the GPU's fence waited
  before the commit. The physical device is the compositor's main device
  where `VK_EXT_physical_device_drm` says so; formats from the first tranche
  both sides take, scan-out tranches first, another device's `LINEAR` only.
  Under a title bar Stipple draws (no `xdg-decoration`: Mutter, Weston) the
  frames go in a synchronized `wl_subsurface` with an empty input region,
  the decorations in the window surface's `wl_shm` buffer around it. Run
  locally on NVIDIA against a scripted compositor; in CI on lavapipe under
  sway on `vkms` and (client-side decorations) headless Weston, required. Explicit sync run against a real compositor locally: sway 1.11
  (headless, GLES renderer) on NVIDIA, Vulkan and GLES, with and without a
  title bar Stipple draws, release points signalled and buffers reused; not
  in CI, where no DRM driver does timeline syncobjs (`vkms`, `vgem`), so no
  compositor there can offer it (and headless Weston 14 doesn't at all).*
- ✅ GLES2/3 presenting straight to an EGL window surface (Wayland, X11,
  Android) for drivers without Vulkan, instead of reading back.
  *X11 (EGL's XCB platform) and Android; the context moves to the window's
  display on the first frame. On Wayland, not an EGL window surface (that
  needs libwayland too) but the same `dma-buf` path as Vulkan: the frame
  copied into a texture exported with `EGL_MESA_image_dma_buf_export`, where
  the compositor takes the modifier the driver chose (drawn with red and blue
  swapped for a compositor that takes only `XRGB8888`/`ARGB8888`); a native
  fence (`EGL_ANDROID_native_fence_sync`) as the explicit-sync acquire point;
  the context on the compositor's main device (`EGL_EXT_device_drm`,
  `EGL_EXT_platform_device`) where the surfaceless display is on another
  GPU. Where EGL takes no context without a surface (the Android
  emulator's), a 1×1 pbuffer stands in for drawing to no window. X11 run in
  CI only, Android on the emulator (locally and in CI); Wayland run
  locally (llvmpipe, NVIDIA) and in CI on llvmpipe under sway on `vkms` and
  headless Weston.*
- ✅ CI: lavapipe (Vulkan) and llvmpipe (GL) pixel comparisons, the Linux
  visual jobs with each renderer, and the Android emulator's GPU.
  *The Vulkan corpus under lavapipe in `visual-gpu`; `visual-gpu-present`
  screenshots `widgetsdemo` on Xvfb with each renderer, and under sway on a
  `vkms` display (GLES renderer on llvmpipe) checks it presents through
  `linux-dmabuf` with each and paces at 60 Hz, and under headless Weston
  that GPU frames go in a subsurface under Stipple's title bar; the API 34
  emulator run
  starts androiddemo built with `vk` and with `gl` (`test-renderer.sh`; GLES
  there on a pbuffer, the emulator's EGL taking no context without a
  surface). The last two aren't blocking yet.*

#### 6d — Direct3D 11 (Windows)
- ✅ The scene executor on Direct3D 11 (already the API the Windows spike
  uses; Direct3D 12 only if a measurement shows D3D11 limiting) and a
  flip-model DXGI swapchain on the window, with per-monitor DPI.
  *`src/gpu/d3d/scene.rs`, feature `d3d`, raw COM vtables (`d3d/abi.rs`,
  layouts unit-tested on every host). HLSL compiled with `D3DCompile` from
  `d3dcompiler_47.dll` at run time; a hardware device, else WARP;
  `CreateSwapChainForHwnd` flip-discard (flip-sequential before Windows 10),
  `ResizeBuffers` on resize and DPI changes, a frame-latency waitable object
  limiting the queue to one frame. Device removal falls back as on Metal.
  `STIPPLE_RENDERER=d3d11`. Written on a Mac: compile-checked there, run
  only in CI.*
- 🚧 CI on WARP: pixel comparison and the Windows visual jobs with each
  renderer.
  *`visual-windows` runs the `compare.rs` corpus on D3D11 with
  `STIPPLE_REQUIRE_GPU` and screenshots `widgetsdemo` with
  `STIPPLE_RENDERER=d3d11` (both required now that they pass there);
  the job's other steps stay on the CPU.*

#### 6e — The web
- ✅ The scene executor on WebGPU through the canvas's GPU context, from
  `web/stipple.js` (the sanctioned exception: browser APIs through JS glue),
  and WebGL2 where WebGPU is missing.
  *`src/gpu/web.rs` hands `web/gpu.js` an op buffer a frame (vertices in
  device pixels, textures by image identity); WGSL on WebGPU, GLSL ES 3.0 on
  WebGL2, straight into the canvas. The page's `renderer` option /
  `?renderer=`; `auto` stays the app's choice (SwiftShader is slower than
  the CPU). Device loss: set up again once, then the CPU on a fresh canvas.
  Chrome on an M5 Max, 2560×1600 widget frame: 37 ms on the CPU, 2.8 ms
  WebGPU, 3.2 ms WebGL2.*
- ✅ The default on the web where it's fast: `Renderer::Auto` draws on the
  GPU when the browser has a hardware one, on the CPU under SwiftShader.
  *`stipple.js` asks WebGL2 with `failIfMajorPerformanceCaveat` and reads
  the renderer's name; `stipple_gpu_hardware`. With the site's build (SIMD,
  LTO, wasm-opt, current oxideav), frames out of view stopped and overlays
  no longer forcing whole frames, the examples answer input within a frame
  at a pixel ratio of 2 (docs/performance.md#on-the-web).*
- ✅ CI: headless Chrome (SwiftShader) pixel comparison.
  *`examples/webdemo/gpucompare.html` diffs the corpus on both APIs and
  takes an app through two lost devices (`visual-web-gpu`, non-blocking:
  WebGPU on SwiftShader is flaky headless); the site check runs six examples
  again with `?renderer=gpu`.*

#### 6f — Fast
- ✅ A glyph atlas per backend (one texture, packed, evicted by use) instead
  of a texture per glyph.
  *`src/gpu/atlas.rs`: shelf-packed 512–2048 px pages (two at most), grown
  before evicting the least recently used; each executor uploads only the
  area that changed.*
- ✅ Batching: instanced boxes and quads, one draw call per run of compatible
  operations, image regions and sprites (Phase 9) batched per texture.
  *`src/gpu/batch.rs`: one quad shader with per-vertex attributes for boxes
  and textured quads, so a run of them sharing a texture is one draw on all
  six APIs (the widget gallery: 865 boxes and glyphs in 1 draw; 2000
  sprites in 1).*
- ✅ Damage: redraw only the damaged region (scissored, with the rest of the
  previous frame kept), and present only it where the platform can
  (`VK_KHR_incremental_present`, DXGI `Present1` dirty rects,
  `eglSwapBuffersWithDamage`).
  *`Plan::limit` clips a frame to its damage rectangle over the kept frame:
  a persistent target on Metal, Vulkan, GLES and WebGPU, the preserved
  buffer on WebGL2, flip-sequential buffers by age on D3D11; whole frames
  when unsure. Run on Metal, MoltenVK (offscreen), WebGPU and WebGL2
  (widget window 1.27 → 0.45 ms for a button's change on Metal); D3D11, X11
  and Android presents compile-checked, CI-run.*
- ✅ Canvases (`Element::canvas`) upload only their invalidated areas, or draw
  straight to the GPU when their content is only scene primitives.
  *`src/gpu/canvas.rs`: a window's canvases are textures re-rasterized only
  under the frame's damage and sub-uploaded on every executor; canvases that
  change mostly whole each frame, or can't be textures, draw straight.
  Run on Metal, Vulkan (MoltenVK), WebGPU and WebGL2 (Chrome); D3D11 and
  GLES2 compile-checked, run by CI's comparisons.*
- ✅ Benchmarks in CI with targets: a full 4K redraw of the widget gallery and
  of 10 000 sprites under 4 ms on the desktop runners' GPUs, and 120 Hz with
  page and sheet transitions on the phones; memory budgets for the caches.
  *`gallery_4k`, `sprites_10k`, `canvas_row`, `transition`; the 4 ms and
  8.3 ms targets apply to runs on a hardware GPU (the report's
  `gpu_hardware`; CI's runners have none: they get loose ceilings), the
  phones' by running the benchmark on a device (docs/performance.md).
  On an M5 Max: 0.76 ms and 2.6 ms on Metal, transition frames 3.5 ms.*

#### 6g — Zero-copy content
- 🚧 Embedded viewports (`Element::viewport`), video frames and the camera
  preview (`camera_preview`, converted per frame today) imported as
  textures without a copy: `dma-buf` (Linux), `IOSurface` (macOS, iOS), DXGI
  shared handles (Windows), `AHardwareBuffer` (Android), building on the
  export and import spikes in [`docs/gpu.md`](docs/gpu.md).
  *`ExternalImage` (handle, format, planes, modifier, release callback,
  acquire fence) drawn with `Scene::draw_external`, shown in a viewport with
  `set_viewport_external`; imported by GLES (`dma-buf`, `AHardwareBuffer`),
  Vulkan (`dma-buf`, `AHardwareBuffer`), Metal (`IOSurface`, NV12 converted in the shader) and
  Direct3D 11 (shared handles), read on the CPU elsewhere and by the
  software renderer. The macOS/iOS camera preview hands Metal its
  `CVPixelBuffer`. NV12 is imported everywhere it can be: Vulkan as an
  `R8` and an `R8G8` plane image of the `dma-buf`, Direct3D 11 as a
  `DXGI_FORMAT_NV12` texture through two plane views, both converted in the
  shader like GLES and Metal; YUV images carry their color space (BT.601 or
  BT.709, full or limited range), one matrix for every converter. The
  Android camera hands the preview each `AImage`'s `AHardwareBuffer`
  (`Yuv420`), sampled by GLES as a `GL_TEXTURE_EXTERNAL_OES` texture and
  by Vulkan through `VK_ANDROID_external_memory_android_hardware_buffer`
  and a sampler YCbCr conversion (the driver's external format and
  suggested model, range and siting; an immutable sampler in a set layout
  and pipeline of its own; each buffer imported once); on the
  web a `<video>`, `VideoFrame`, `ImageBitmap` or canvas the page holds is
  an external image (`ExternalImage::web_source`), imported by WebGPU
  (`importExternalTexture`) or handed to WebGL2's `texImage2D` each frame,
  and the camera preview draws its `<video>` that way. Run: the `dma-buf`
  import on GLES and Vulkan (llvmpipe and lavapipe, NV12 included; an
  NVIDIA GPU, its own tiled buffers and `udmabuf`s, after fixing the
  exporter's unsubmitted copy, imports of planes at an offset, pitches its
  driver doesn't sample, its "external only" linear layout on GLES and
  Vulkan's alpha swizzle: docs/gpu.md), the shared NV12 texture on WARP
  (Direct3D 11), the Android camera's buffers on the API 34 emulator with
  GLES (the picture right) and Vulkan (imported and drawn, but the
  emulator's gfxstream samples the three-plane buffers as NV12, scrambling
  the chroma: off there unless `debug.stipple.vk_ahb` is `1`). Left:
  Metal, the Android camera and the web's sources to run on devices and in a browser
  with a video. Video frames (`stipple::video`, #54): VideoToolbox's NV12
  `CVPixelBuffer`s (H.264, HEVC; AV1 and VP9 compile-checked) are `IOSurface` external images, drawn by
  Metal with nothing uploaded (run on an M5 Max, against the software
  renderer); VA-API's H.264, HEVC, AV1 and VP9 surfaces are read back once
  (exporting them as `dma-buf`s needs surfaces `oxideav-vaapi` doesn't
  reuse; H.264 run on an NVIDIA GPU through `nvidia-vaapi-driver`, HEVC,
  AV1 and VP9 compile-checked); Media Foundation's H.264 and
  HEVC (AV1 and VP9 compile-checked; Windows: a hand-driven `IMFTransform`, DXVA through an
  `IMFDXGIDeviceManager` where there's a GPU, else software) are shared
  NV12 (a 10-bit stream's P010) textures while Direct3D 11 draws, else NV12 (P010) `YuvImage`s (run on CI's
  WARP-only runner: software decoding, D3D11 drawing the textures);
  `MediaCodec`'s (Android; AV1 and VP9 compile-checked) are an `AImageReader`'s `AHardwareBuffer`s
  while the GPU renderer imports them (a picture smaller than its buffer as
  the buffer's crop, `ExternalImage::crop`, which every renderer
  samples within), else `YuvImage`s copied once (I420 or NV12; a 10-bit stream's P010, from its own buffers), with a `ByteBuffer`
  fallback (run on the API 34 emulator, GLES drawing the buffers); MPEG-2
  decodes in software (oxideav) into `YuvImage`s, and with the `h264`, `hevc`,
  `av1` and `vp9` features so do H.264, HEVC, AV1 and VP9 (`oxideav-h264`, `-h265`,
  `-av1`, `-vp9`, a thread budget of up to 8) where the platform's decoder is
  missing or refuses the stream, at the start or partway (the packets since the last sync sample fed again to the software decoder; tested with a stand-in that refuses), or with `hardware(false)` (#117: on
  trial on CI, against committed clips and ffmpeg's 720p and 1080p ones);
  the web's `<video>` is a web source. The audio track plays through
  `stipple::audio` (PCM in Matroska and MP4; with the `audio` feature AAC
  (#118: AAC-LC, HE-AAC, HE-AAC v2, at the decoder's rate and channels,
  its priming cut; also `play_music`'s M4A and ADTS), Opus, MP3 and FLAC
  in both, Vorbis in Matroska and AC-3 and E-AC-3 (`oxideav-ac3`, their
  dependent substreams' channels too) in both and MPEG-TS; more than two
  channels on a surround device's own, folded down to stereo on a stereo
  one, a stream's sound as a file's), the picture
  following what the output has played of it, a seek going on in the same
  voice (its thread handed the track opened there, what it decoded ahead
  dropped) and a loop too, without a gap (the track decoded pass after
  pass, each the video's duration long),
  less the latency the output says (run on Linux: against an offline
  mixer in the tests, and muted through ALSA, whose latency is
  `snd_pcm_delay`'s; the web's in headless Chrome; on the API 34 Android
  emulator, `examples/videoplayer` as an app (`videoplayer_android`, CPU
  and GLES): `MediaCodec` with the emulator's decoder, the Opus track an active
  AAudio track with no underrun and no host audio behind it, the
  picture a second on for each second the output asked for, pause,
  mute, volume and seeks by `adb`'s taps; Core Audio and WASAPI and
  their latency compile-checked, never run). VA-API keeps its display
  across seeks and loops (a CUDA context each before, on NVIDIA's
  driver), and the H.264 tests skip where the decoder won't open, at the
  start or at a seek (300 loaded runs passed before and after; with the
  driver limited to two decoders, 100 of 100 failed before and none
  after). CI requires the software decoders and AAC checks.
  Device checks remain for HEVC, AV1 and VP9 on VA-API, AV1 and VP9
  through VideoToolbox, Media Foundation and `MediaCodec`, DXVA, HEVC on
  devices and a phone's hardware decoder. Also verify audio and latency
  on devices, and the handover to software when a real platform decoder
  refuses a stream.*
- 🚧 Video streams the app feeds (#116, for #120's HLS client).
  *`Video::open_stream(StreamOptions, VideoOptions)` → the `Video` and a
  `VideoFeed`: each track's init and media segments (fragmented MP4,
  CMAF), or its MPEG-TS segments and packed audio without an init segment
  (`TrackFeed::ts_segment`: H.264, HEVC or MPEG-2, and AAC, MP3, AC-3 or
  E-AC-3, as older HLS has them; packed audio timed by its ID3 tag's
  `PRIV` timestamp), the sound in the video's segments or as a rendition
  of its own (`StreamOptions::separate_audio`), `on_need(track, from)`
  asking for what's missing, `end`, `discontinuity`;
  `VideoStatus::Buffering`, `Video::buffered` and `buffered_ranges`, a
  seek to where nothing is fed asking for it; another init segment
  switching rendition (a decoder per rendition, the sound's without a
  gap). Natively each rendition's
  segments are read by oxideav-mp4 0.1's `FragmentDemuxer` as they're fed
  (behind `src/video/fragment.rs`: the init once, each segment pushed, a
  discontinuity passed on), the sound decoded into an `Audio::play_stream`
  voice the picture follows; on the web Media Source Extensions
  (`isTypeSupported` on the codecs named from the init segment,
  `changeType`, `timestampOffset`). MPEG-TS segments are demuxed by
  oxideav-mpegts and remuxed into fragmented MP4 in Rust, natively and on
  the web (with the `video` feature there): an `avcC`/`hvcC` record from
  their parameter sets (MPEG-2's sequence header in an `esds`) and the
  sound's sample entry from its frames' headers (an AudioSpecificConfig,
  with a program config element where one gives the channels; MP3's
  object type; `dac3`; `dec3`) in an init segment fed once while they
  stay the same (another one a rendition switch; a sound the browser
  refuses left out of the picture's), the units length-prefixed, ADTS
  frames split into their raw data blocks, E-AC-3's frames into access
  units of six blocks; packed audio's frames cut by the same splitter.
  Unit tests on the committed clips cut into segments (and into MPEG-TS
  segments by ffmpeg's HLS muxer, and packed audio: init segments and
  samples against ffmpeg's MP4, H.264 with its AAC or MP3, HEVC and
  MPEG-2 played in software, MPEG-2 in MP4 played),
  `examples/videostream`'s self-test (with an MPEG-TS pass) and a
  headless-Chrome check. CI requires the native stream tests and the
  offscreen self-test. AC-3 and
  E-AC-3 decode natively with the `audio` feature (`oxideav-ac3`). Left:
  ADTS frames of several blocks without a CRC, demuxed packets fed
  directly. See
  [docs/video.md](docs/video.md#streams-the-app-feeds).*
- 🚧 Subtitles over a video (#120).
  *`Subtitles::parse` (the `subtitles` feature, which `video` turns on:
  `oxideav-subtitle`'s SRT and WebVTT parsers, wrapped) → `Cue`s: their
  times, their text without markup, their tags as `SpanStyle` spans (bold,
  italic, underline, strikethrough, SRT's font color, WebVTT's color
  classes), WebVTT's `line`, `position`, `size` and `align` and SRT's
  `{\an8}` as a `CuePlacement`; `Subtitles::from_cues` for the app's own;
  `active_at(t)`. `Video::set_subtitles` shows them over every
  `video_view`, which draws the cues active at the frame it shows with
  Stipple's text stack (wrapped within 80 % of the picture, centred at its
  bottom on a translucent box, or where the cue says), in a
  `SubtitleLook` set with `VideoView::subtitle_look`; the cues showing are
  an `Alert` node (a live region) in the accessibility tree, the paint
  asking for one rebuild when they change. A file's own text tracks
  (MP4 `tx3g` and `wvtt`, Matroska `S_TEXT/UTF8`, `WEBVTT`, `ASS`, `SSA`)
  are listed by `Video::subtitle_tracks` (oxideav-mp4 0.1 and
  oxideav-mkv 0.0.12 surface them) and read on a thread by `set_subtitle_track`. On
  the web the same overlay (the `<video>` is hidden; a `<track>` would show
  nowhere). Tests of the parsing, the active cues, the tracks' samples and
  a software-rendered `video_view` (its pixels and its alert): written,
  compile-checked, not run yet. Left: a real file with a subtitle track to
  play (none committed), WebVTT's `STYLE` and `REGION` blocks and cue
  collision avoidance, ASS styling, bitmap subtitles (PGS, VobSub), an MP4
  edit list on the subtitle track, a Matroska track read without reading
  the whole file, the in-file tracks on the web. See
  [docs/video.md](docs/video.md#subtitles).*
- 🚧 A video's playback rate and a choice of audio track (#120, #116).
  *`Video::set_playback_rate` and `VideoOptions::playback_rate`, 0.25 to
  4: natively the sound (a file's track or a stream's) plays at the rate
  through the mixer's time-stretch (`PlayParams::tempo`, WSOLA), its pitch
  kept, and the picture follows its clock, what the output's latency holds
  counted at the rate it was handed over at; without sound the player's
  own clock moves on at the rate; a picture more than a second late is
  sought ahead to where the clock is. On the web the `<video>`'s
  `playbackRate` with `preservesPitch`. `Video::audio_tracks` (language,
  name, codec, channels, sample rate, default, playable: Matroska's track
  entries, MP4's `mdhd`, `elng`, `hdlr` and `udta`), `audio_track`,
  `set_audio_track` (a file's: reopened at the position being played and
  crossfaded in over 30 ms) and `VideoOptions::audio_language` (ISO 639-1
  and -2 and BCP 47 tags matched); a stream's is the rendition fed,
  described from its init segment, switched by feeding another; on the
  web the browser's `audioTracks` where it has them (Safari). Unit tests
  of the stretch, the clocks, the language matching, and on the offline
  mixer the picture at a rate and a track switch, against a committed
  clip with two tracks; compile-checked only, nothing run yet. Left: the
  tests to pass on CI, the stretch to be listened to, and `audioTracks`
  outside Safari. See [docs/video.md](docs/video.md#playback-rate).*
- 🚧 Natively drawn controls (`Theme::native()`) kept as cached textures, so
  the native theme works under the GPU renderers.
  *The bitmaps the OS draws, cached by control, value, state, appearance,
  physical size and scale, reach every GPU executor as images whose
  textures are keyed by the bitmap's `Arc`: uploaded once, drawn from the
  texture after, freed when the bitmaps are dropped (the system's look or a
  window's scale changed, low memory). `compare.rs` checks a native-themed
  screen GPU against CPU (with uxtheme's controls on Windows WARP, and
  their uploads), and `nativegallery --gpu-check` does on the main thread
  for AppKit on Metal and on Direct3D 11 (both required). On
  WARP both have passed (mean difference under 0.14 of 255, no pixel off by
  more than 64); on Metal, run on an M5 Max, AppKit's controls matched at
  scales 1, 1.5 and 2 (mean 0.18, 0.11 and 0.06). Linux has no OS-drawn
  controls, so there only the self-drawn fallback is compared.*

#### 6h — The default
- 🚧 Once 6b–6f pass their exit criteria on a platform, `Renderer::Auto`
  chooses the GPU there by default; software stays the fallback and the
  choice for headless rendering and tests.
  *Audited per platform in docs/gpu.md#the-default. `Auto` now draws on
  the GPU on macOS (Metal) and Linux (Vulkan, X11 and Wayland), as on the
  web, and only on a
  hardware GPU (`gpu::is_hardware_device`: llvmpipe, lavapipe, WARP,
  SwiftShader and paravirtual devices are slower than the CPU renderer, so
  `Auto` stays there, as on all of CI's runners); never for a frame it
  would read back (`render_once`, tests, windows without a GPU layer).
  `STIPPLE_RENDERER` and `App::renderer` still win; a GPU that doesn't
  start or is lost twice leaves the app on the CPU
  (`src/app_gpu/auto_tests.rs`). Measured on an RTX 5080: the corpus
  matches on Vulkan and GLES. Both meet the offscreen targets as of
  January 2027 (Vulkan 0.19 ms, 0.96 ms, transition p95 3.84 ms and GLES
  0.21 ms, 1.06 ms, p95 3.50 ms). GLES stays an explicit choice given
  the X11 presentation issue below. iOS and Android now run the corpus, the
  device-loss test and the benchmark as plain executables
  (`tools/gpu-mobile.sh`; `gpu-ios-sim` and `gpu-android` in CI, not
  blocking): all matched in the iOS simulator (Metal) and on the emulator
  (GLES and Vulkan, on SwiftShader and on the host's GPU), and the
  simulator met the targets on an M5 Max (0.96 ms, 3.1 ms, p95 5.6 ms).
  Wayland's decorated windows no longer read back (their dma-bufs go in a
  subsurface under Stipple's title bar), so `Auto` presents there too; its
  hardware runs so far: sway on NVIDIA only, locally. CI presents under
  headless Mutter and KWin too, Vulkan and GLES, on Mesa's software GPUs
  (required; `Auto` stays on the CPU there). X11 has now run on a real X
  server (Xorg 21.1.24 under Xfwm4, NVIDIA's 595.99.02 driver on the RTX
  5080, December 2026): the corpus matched on Vulkan and GLES (47
  comparisons each, mean at most 0.56 of 255; 123 and 124 tests with the
  device loss), Vulkan met the targets again (0.31 ms, 1.02 ms, p95 3.1 ms) and
  GLES still included the extra read-back (5.0 ms, 6.1 ms, fixed in
  January 2027). `Auto` picked Vulkan on the hardware
  device and presented `widgetsdemo` (resized too), `spritedemo
  --selftest`, `glass`, `multiwindow --selftest` and `framepacing`
  straight to their windows: 60.0 presents a second paced by Present's
  vblank, none while idle or minimized. The session's screen
  saver covered the screen, so the windows were redirected through
  Composite (as a compositing manager does) and read back from there: not
  yet watched unredirected on a lit screen, nor under a compositing
  manager's ARGB blending. Two things it showed: with the display asleep
  under DPMS the driver answers Present at once with MSC 0, which ran
  frames as fast as the server answered (fixed: the timer paces them, 58
  a second) and holds a Vulkan swapchain to one present a second (the
  driver's; those presents blocked event handling, so presents that block
  now stop the window's frames, a try every few seconds, which is tested
  on the decision and not yet watched with the display asleep); and `STIPPLE_RENDERER=gl` on an X11 window is Mesa's llvmpipe
  there, as NVIDIA's EGL gives no display for the XCB platform on its own
  X server (offscreen, GLES is the NVIDIA device). Left: iOS (Metal never
  run on an iPhone, nor presented to a window), Windows (Direct3D 11 never
  run on a hardware GPU), Android (the benchmark not on a phone); Linux on
  AMD and Intel; X11 unredirected on a lit screen, and GLES on a hardware
  GPU's X11 window.*
- Later, not planned yet: an app-facing GPU element (custom shaders, 3D
  content in a viewport), wide color and HDR.

- **Exit criteria:** on macOS, iOS, Windows, Linux (Wayland and X11), Android
  and the web, the GPU renderer presents directly to the window; it matches
  the software renderer within the comparison tolerance on the whole test
  corpus in CI; the benchmarks meet their targets; device loss and a missing
  GPU fall back to software in tests; and it is the default on every
  platform where those hold.

### Phase 7 — App-ready parity
*Goal: everything a real app needs, on every platform. Rendering, the native look
and platform plumbing are in place; this is the breadth an app depends on.*

The order matters: 7a is an architecture decision the rest builds on, and 7b is
the quickest visible win. [`docs/README.md`](docs/README.md#what-works-where)
tracks what works on each platform today.

#### 7a — An event loop that can wake itself
`ControlFlow` used to wait only for OS events, so `Tween` and `Spring` had
nothing to drive them and background work couldn't update the UI.

- ✅ Settle threading and async (§6): one UI thread, an `AppHandle`, optional tokio.
- ✅ Timers: `AppHandle::after`, `every`, `cancel`.
- ✅ `AppHandle::update` from any thread, waking the loop on X11, Wayland,
  Windows, macOS and iOS; `AppHandle::spawn` for futures with the `tokio`
  feature. `examples/asyncdemo --selftest` checks it in CI on the four desktops.
- ✅ Wakeups and timers on the web: one `setTimeout` at the earliest deadline
  calls back into the module, and `AppHandle::update` arms it at zero delay.
  Timers there run on `stipple::platform::time::Instant`, read from
  `performance.now()` (std's `Instant` panics on `wasm32-unknown-unknown`).
- ✅ Wakeups on Android: the `NativeActivity` backend's `ALooper` wakes with
  `ALooper_wake` and times out at the next timer. CI's emulator run checks
  `androiddemo`'s once-a-second timer ticks.
- ✅ A frame clock driven by the display (`CVDisplayLink`, `CADisplayLink`,
  `wl_surface.frame`, `DwmFlush`, Present's vblank notifies on X11, a GPU
  window's swap chain; see Phase 6a's frame pacing), so animations
  tick at the refresh rate and stop when idle. `Cx::request_frame` and
  `Cx::frame_time`; see [`docs/animation.md`](docs/animation.md).
- ✅ Animated widgets: a turning spinner, and hover and press highlights that
  fade.
- ✅ Frames on the web: `requestAnimationFrame` is the frame clock's display
  source, requested only while something animates.
- ✅ Frames on Android, from `AChoreographer` (resolved at run time, as it's
  newer than API 21). CI's emulator run shows `androiddemo`'s spinner building
  frames between timer ticks; the rate isn't checked.
- ✅ Theme changes that cross-fade, over 200 ms (see Phase 8).
- ✅ macOS CI animates at only ~15 fps (10–12 frames during asyncdemo's 600 ms
  load, against ~36 on X11 and ~18 on Wayland): find out whether
  `CVDisplayLink` is ticking or the 30 Hz fallback timer is, and what each
  frame costs.
  **Measured on CI after the fix (run 43384432115): 36 frames over 7 ticks
  while loading, 31 from the display link and 1 from the timer, 6.3 ms mean
  per present, 0.16 ms per display** — on a par with X11.
  *Instrumented and fixed from reading the code, then confirmed on CI. The
  frame itself is cheap: on X11 at 2x the same run presents a 22×22 damage
  region per frame in under 1 ms on average, and the macOS runner is 1x. What
  was slow on macOS is how frames reached the screen and how they were paced:
  every present marked the whole view for redisplay, and `drawRect:` drew
  the whole window from a straight-alpha RGBA image in the device color
  space (a per-pixel premultiply, swizzle and color match in Core Graphics);
  a display link that doesn't tick left every frame to the fallback timer,
  two refreshes after the request (the ~30 Hz); and the link stopped after 3
  idle callbacks, so a slow frame stopped and restarted it between frames.
  Now presents mark only the damage (`setNeedsDisplayInRect:`), the buffer
  is kept as sRGB BGRX (Core Graphics' native layout) in an sRGB window
  backing store, so `drawRect:` is a copy; the frame clock stops waiting for
  a source after three misses in a row (`frame::MISS_LIMIT`) and paces at
  the refresh interval until it ticks again; and the link idles for ~200 ms
  before stopping. `frame::stats()` counts frames from the display and from
  the timer and times presents and `drawRect:`; `asyncdemo --selftest`
  prints them, and the macOS job fails below 10 frames and warns below 24.
  The next macOS run will tell which cause it was and whether this is
  enough.*
- **Exit criteria:** an example that loads data on a background thread shows a
  live spinner, then the result, on every platform. `asyncdemo --selftest`
  checks it in CI on the four desktops; iOS is unverified, Android's emulator
  run covers the timer and the spinner (not the background thread). The web has
  no threads, so `webdemo` loads on a timer instead: its selftest checks in
  headless Chrome that the spinner animates, then stops.

#### 7b — Input parity
Most input only works on X11 today.

- ✅ Scroll wheel and trackpad scrolling on Wayland, Windows and macOS.
- ✅ Modifier keys on every desktop backend, so Ctrl/Cmd shortcuts and
  Shift-selection work beyond X11.
- ✅ A full key list: PageUp/PageDown, Insert, F1–F12, and keys for shortcuts.
- ✅ The web: pointer events (captured during a press), `keydown` keys and
  modifiers, wheel scrolling in pixels, lines or pages, and cursor shapes as the
  canvas's `style.cursor`. `webdemo`'s selftest clicks, types and uses Ctrl
  shortcuts through DOM events in CI.
- ✅ Android touch and keyboard (`AInputQueue`): the first finger as the
  pointer, the mouse's buttons, hover and wheel, named keys and modifiers, and
  typed characters through the keyboard's `KeyCharacterMap` (JNI). The soft
  keyboard shows while a text input has focus (`Window::set_text_input_active`).
  CI taps and types (Tab, `adb shell input text`) on the emulator; the mouse and
  shortcuts are only build-checked.
- ✅ Touch scrolling and multi-touch events on Android and iOS: every finger is
  an `Event::Touch` (id, phase, position), and the first is still the pointer.
  In the toolkit a finger drag in a scroll container scrolls it past an 8 px
  slop (taps still click; the press is cancelled once it scrolls), flings with
  an exponential slow-down, stops at the content's ends, and a touch stops a
  fling. Mice and wheels are unchanged. The gesture's state machine and the app
  wiring are unit-tested with synthetic touches; CI swipes `androiddemo`'s list
  with `adb shell input swipe` on the emulator (it scrolls, no row is tapped)
  and checks on X11 that a mouse drag still doesn't scroll. On iOS the
  `touchdemo` self-test drives a synthetic finger through the backend's touch
  path. See 7f for pinch, horizontal scrolling and edge gestures.
- ✅ iOS keyboard (`UIKeyInput`): the view becomes first responder while a text
  input has focus (`Window::set_text_input_active`), `insertText:` types and
  `deleteBackward` deletes; hardware keys the text system doesn't type (arrows,
  Escape, Tab, F-keys, Ctrl/Cmd shortcuts) arrive through `pressesBegan:`.
  `touchdemo`'s self-test sends `insertText:`/`deleteBackward` by objc dispatch
  on the simulator in CI and checks the field and the first-responder state;
  hardware keys are build-checked only. Composition goes through
  `UITextInput` (7c).
- **Exit criteria:** the same scripted input test passes on every desktop backend.

#### 7c — Text input
- ✅ Input methods (IME) for Chinese, Japanese and Korean: a platform-neutral
  preedit / commit model (`Event::Ime`), the composition drawn inline and
  underlined in text fields, and `Window::set_ime` reporting the caret
  rectangle; `text-input-v3` on Wayland, IMM32 (now TSF, below) on Windows and
  `NSTextInputClient` on macOS. Unit-tested, and the macOS protocol is driven
  through objc dispatch in CI. Wayland runs against a real input method in
  CI (fcitx5 under sway, below), and so do the Windows and macOS paths
  (the Microsoft Japanese IME and Kotoeri, required). See
  [docs/ime.md](docs/ime.md).
- ✅ IME on X11: an XIM client over the wire (no libX11), in
  `x11/xim.rs`. It finds the server from `XIM_SERVERS` and `XMODIFIERS`
  (`@im=`), connects over `_XIM_XCONNECT` (client messages, properties for
  large messages), opens the IM, creates an on-the-spot input context
  (`XIMPreeditCallbacks`) per window when a text field takes focus, forwards
  keys (`XIM_FORWARD_EVENT`), and turns `XIM_COMMIT` and the preedit
  callbacks into the same `Event::Ime` preedit / commit; `Window::set_ime`
  drives focus and `spotLocation` (the candidate window). COMPOUND_TEXT is
  decoded in-crate (Latin, UTF-8 segments, JIS X 0208 / KS C 5601 / GB 2312).
  It never blocks: every wait has a deadline, and on a timeout, a setup error
  or the server quitting it switches off and keys take the direct path
  (keysyms, Stipple's compose). Unit-tested against byte fixtures and a
  scripted fake server; **CI-verified with a real XIM server**: IBus
  (`ibus-daemon --xim`) under Xvfb commits a dead-key `é` with its preedit,
  and IBus quitting mid-session falls back to compose. Japanese through Mozc
  (`nihon` → preedit `にほん` → `日本` committed) is required in CI (it ran
  as an informational check first and passed on every run). Not tried: Fcitx, uim, kinput2. Not done: a
  server started after the app, status callbacks, timing out asynchronous
  keys a stopped server never answers. See [docs/ime.md](docs/ime.md).
- ✅ TSF on Windows, next to IMM32: modern IMEs (the Microsoft Japanese and
  Chinese IMEs' newer modes, handwriting, voice typing, the touch keyboard's
  suggestions) talk TSF, and IMM32 only reaches them through its compatibility
  layer. Stipple is now a TSF client with hand-written COM vtables, in
  `windows/tsf/`: `ITfThreadMgr` activation (IMM32 when that fails, or with
  `STIPPLE_TSF=0`), a document manager and context per window tied to it with
  `AssociateFocus` while a text field or `ime_input` element has focus (an
  empty one otherwise), and an `ITextStoreACP` over the field's text,
  selection and caret rectangle, with `ITfContextOwnerCompositionSink` for
  compositions and an `ITfTextEditSink` reading display attributes (the target
  clause is the preedit's highlight). Locks are granted at once, queued while
  another is held or refused when synchronous, never waited for. The store's
  logic (ACP offsets, selection, inserts and replacements, the composition
  state machine, mapping the document onto preedit / commit /
  delete-surrounding, the App's reports) is platform-neutral in
  `platform/text_store.rs` and unit-tested on Linux. CI activates TSF on the
  Windows runner and drives a composition through the real TSF manager, the
  app playing the input method (edit sessions, `StartComposition`, `SetText`,
  `EndComposition`): the field must show the preedit `にほん`, then `日本`,
  then the commit. (CI found an app can only start a composition through
  the owner's `ITfContextOwnerCompositionServices`, not
  `ITfContextComposition`, and that an empty field reported its layout
  placeholder `" "` as its text until a composition started, which read as
  the App changing the text under it and ended the composition; both are
  fixed, and the App's echo of a composition shown as text counts as in
  step.) A failure in the TSF path
  (a panic in a store call, `AssociateFocus` failing) switches TSF off for
  the run and hands input to IMM32. No real IME runs there; the
  `ime-windows` job below drives the Microsoft Japanese IME against the
  store (preedit, conversion, commit, cancel). The other Microsoft IMEs,
  the display attributes and the IMM32 fallback (build-checked) are
  unverified. Not done: `GetACPFromPoint` (handwriting
  aims by point), text attributes and input scopes (`RequestSupportedAttrs`
  offers none), the keystroke manager (keys reach text services through TSF's
  own hooks). See [docs/ime.md](docs/ime.md).
- ✅ iOS composition: `UITextInput` on the view, so the Japanese, Chinese and
  Korean keyboards compose instead of committing raw kana or jamo, and
  autocorrect, dictation and QuickType have a document to read. The document
  is the field's text around the caret from `Window::set_ime`, in UTF-16
  offsets carried by `UITextPosition` / `UITextRange` subclasses built at run
  time (an instance variable per offset); `setMarkedText:selectedRange:` is
  `Ime::Preedit`, `insertText:` / `unmarkText` commit, `replaceRange:withText:`
  becomes `Ime::DeleteSurrounding` plus a commit. Outside marked text,
  `setSelectedTextRange:` sends `Ime::SetSelection` with both endpoints
  on grapheme boundaries. Within a mark the selection moves in the preedit.
  The field's layout supplies selection and caret rectangles, character
  ranges and the nearest position to a point. The input delegate hears
  about app edits.
  The document model has host tests. On the simulator, `touchdemo` calls
  UIKit methods through Objective-C dispatch. CI read back the document,
  selection and caret rectangle, saw the `にほん` preedit and got `"HiJP"`
  after committing and replacing. The test now also selects a joined emoji.
  The simulator test also queries selection rectangles and hit-tests
  the first character. A real CJK keyboard remains unverified.
  See [docs/ime.md](docs/ime.md).
- ✅ Android composition: an `InputConnection`, from a host `View` the backend
  adds to the `NativeActivity`. With no Java toolchain, its classes are
  assembled at run time by a hand-written dex writer (`platform::dex`: every
  method `native` and bound with `RegisterNatives`, the constructors two
  instructions) and loaded with `InMemoryDexClassLoader` (`DexClassLoader`
  from a file in the app's code cache on Android 7, API 24 and 25, the
  oldest it's run on: checked on emulators of both).
  `setComposingText` / `commitText` /
  `finishComposingText` / `deleteSurroundingText[InCodePoints]` /
  `setSelection` feed `Event::Ime`. `setComposingRegion` marks an existing
  word without deleting it until an edit replaces it. Ranges cutting a
  grapheme are declined. `Ime::SetSelection` preserves selection direction.
  `getTextBefore/AfterCursor` / `getSelectedText` / `getCursorCapsMode` answer
  in UTF-16 from the field's `ImeState`, the editor action maps to Enter (Done,
  Go, Send…), Tab (Next) and Shift+Tab (Previous), the context menu actions to
  Ctrl+A/X/C/V; `updateSelection` and `restartInput` keep the keyboard in
  step; password fields get a password `inputType`. The editable model is
  unit-tested on the host. **Verified on an API 34 emulator** with Gboard
  (`inputType 0xc001`, action Done). After `adb shell input text Stipple`,
  the demo drives its Java `InputConnection` through composition, commit,
  deletion, selection of a joined emoji and replacement, ending with
  `Stipple日本!`. Tapping Gboard's own Backspace twice deletes a joined
  emoji and then an accented letter, exercising recomposition of an
  existing word. Japanese, Chinese and Korean input on a physical phone
  remains untested. `getExtractedText` and monitored updates give the
  keyboard a bounded window. The selection can move within a preedit
  and beyond it, preserving the composing region. Keyboards can request
  or monitor the cursor anchor for candidate placement. See
  [docs/platforms/android.md](docs/platforms/android.md).
- ✅ Keyboard hints and keyboard avoidance (#39): `input_kind`,
  `autocapitalize`, `autocorrect`, `enter_action` and `autofill` on fields
  map to `EditorInfo`, `UITextInputTraits` and the web's `inputmode` /
  `enterkeyhint` / `autocapitalize` / `autocorrect` (tables unit-tested on
  the host); `Next` moves focus everywhere. `Cx::keyboard_inset()` from iOS's
  keyboard frame, Android's `ime()` insets and `visualViewport`; the view is
  laid out above the keyboard and the focused field scrolled into view. *CI:
  `androiddemo`'s barcode field restarts the connection as `inputType 0x2` /
  `IME_ACTION_DONE` and its action submits; `touchdemo`'s iOS self-test
  reads the number pad / Done traits after Next. The iOS simulator
  reported keyboard insets of 301, 274 and 0. The Android sheet test
  below compares the layout with the system keyboard frame.*
- 🚧 Dead keys and compose on mobile hardware keyboards (iOS and Android).
  **Android**: the backend composes as Android's text fields do: a
  `KeyCharacterMap` value with `COMBINING_ACCENT` shows its accent as the
  preedit, the next key commits `KeyCharacterMap.getDeadChar`'s letter
  (Space or the same accent types the accent, a letter that doesn't combine
  keeps both, Backspace/Escape cancel, named keys and shortcuts commit then
  act, modifiers leave it pending; keys a sequence takes don't go out as raw
  keys). The state machine and a stand-in Latin table are unit-tested on the
  host (`android/dead_keys.rs`). `examples/androiddemo/test-input.sh` types
  Alt+E, E, Alt+U, U on a `uinput` keyboard (Generic.kcm's dead acute and
  diaeresis) into the field. The field ended in `éü` on API 33 and 34 in
  CI. This check is advisory and skips API 30, which lacks `uinput`. **iOS**:
  UIKit's text system composes and hands the accent over as marked text and
  the letter through `insertText:` (or marked, then `unmarkText`); the
  existing `UITextInput` path takes them as preedit and commit, and
  `touchdemo`'s simulator self-test drives both sequences (required in CI).
  No real hardware keyboard has typed on either; Compose-key sequences
  (beyond the layout's dead keys) aren't supported on mobile. See
  [docs/ime.md](docs/ime.md#dead-keys-on-mobile-hardware-keyboards).
- 🚧 IME verification with a real input method. **X11**: IBus (`--xim`)
  with its keyboard engine and Mozc, required in CI (Mozc was informational
  until it had passed on every run, over forty). **Wayland: verified with a
  real input method in CI**: fcitx5 under headless sway, binding sway's
  `input-method-v2` and relayed to Stipple's `text-input-v3`, with `wtype`'s
  keys going through fcitx5's keyboard grab
  (`.github/scripts/wayland-ime.sh`): Mozc (`nihon` → preedit `にほん` →
  Space → `日本` → Return commits it; `ka` then Escape cancels without
  committing), pinyin (`nihao` → preedit `ni hao` → Space commits `你好`, and
  the field's surrounding text reaches the input method), Hangul (`gksrmf`
  composes `한` and `글` syllable by syllable, Space commits). Passed locally
  against Ubuntu 26.04's fcitx5 5.1.19 and sway 1.11 (the runner's image) in
  a rootless container. **Windows: passing and required** (three
  runs in a row after the fixes below): the `ime-windows` job installs
  the ja-JP typing feature if needed (`Add-WindowsCapability` /
  `Install-Language`), adds the Microsoft Japanese IME to the user's
  languages, switches the app's thread with `WM_INPUTLANGCHANGEREQUEST` and
  types with `SendInput`. It passed about one run in six while it tapped
  Alt to get past the foreground lock: a lone Alt release that reached the
  window put it in system-menu mode, which ate the Tab or the IME toggle.
  It now gets the foreground without a bare Alt release, checks for menu
  mode before each burst of keys, waits for the app's TSF trace at each
  stage and names the stage that failed (see docs/ime.md). The commit after
  Return then reached the app only with the next key, a real bug: TSF's
  sent messages run inside `PeekMessageW`, and the loop delivered what they
  queued only after a posted message; it now delivers before waiting. **macOS:
  required**: a step in `interaction-macos` selects Kotoeri with a Swift
  helper (`TISSelectInputSource`) and posts CGEvents (posting keys needs
  the Accessibility permission). Both are also protocol wiring in CI (Windows:
  the app playing the input method through the real TSF manager; macOS:
  `setMarkedText:` / `insertText:` through objc dispatch). A manual
  per-platform checklist (Japanese, pinyin, Korean, the candidate window
  following the caret, cancel, reconvert, mixed input, password fields) is
  in [docs/ime.md](docs/ime.md#manual-checklist). Not covered by CI:
  candidate window placement (needs the input method's own popup),
  reconversion, a real input method on iOS, Android and the web.
- ✅ Raw keys for app-handled input (`Element::on_raw_key`): every press,
  repeat and release with the logical key, the physical key (a USB HID usage
  with its W3C `code` name, from evdev codes, Windows scan codes, macOS key
  codes, `KeyboardEvent.code`), keypad location, left/right modifiers, the
  typed text and the text with only Shift (`charactersIgnoringModifiers`), and
  a repeat flag, on every backend (`Event::RawKey` underneath). The focused
  element's handler runs after open menus and menu shortcuts and before Tab
  traversal, the menu bar's keys and the `KeyInput` mapping; `captures_tab`
  keeps Tab, and `option_as_meta` makes left/right Option a Meta key on
  macOS. X11 asks XKB for detectable auto-repeat; Wayland repeats keys on the
  client from `wl_keyboard.repeat_info`, on the loop's deadline. Precedence is
  unit-tested at App level; **CI-verified** on X11 (`xdotool`: F-keys,
  Ctrl+letters, Tab, a held key) and Wayland (`wtype` under sway, a held key
  repeating). Windows, macOS, web, iOS and Android are build-checked. See
  [docs/keyboard.md](docs/keyboard.md).
- ✅ Input methods for elements that aren't text fields (`Element::ime_input`,
  `ime_cursor_area`): a terminal gets preedit and commits through `on_key` and
  places the candidate window at its cursor, on every platform with an IME.
- ✅ Dead keys and compose sequences: X11 and Wayland parse the locale's libX11
  Compose file (`XCOMPOSEFILE`, `~/.XCompose`, includes) by hand and show the
  pending sequence as preedit; Windows gets them from `TranslateMessage` and
  macOS from `NSTextInputClient`. CI types dead keys and a compose sequence on
  X11 (`xdotool`) and Wayland (`wtype` under sway).
- ✅ Undo and redo, word-wise movement and deletion, double-click to select a word
  (triple-click selects the line). A word in Latin letters or digits inside
  Japanese, Chinese or Thai text is a word of its own (UAX #29's boundary,
  from `intl`); the text around it, which only a dictionary divides, is one
  run. See [docs/text-editing.md](docs/text-editing.md).
- ✅ Right-to-left and bidirectional text, from `oxideav-scribe`'s bidi support:
  UAX #9 per paragraph (auto-detected or `Element::direction`), runs shaped in
  logical order and placed in visual order, Arabic joining, right-aligned and
  wrapped right-to-left paragraphs, visual caret movement, multi-rectangle
  selections and hit-testing in mixed text. CI screenshots `bididemo` on X11.
  See [docs/bidi.md](docs/bidi.md).
- ✅ Mirrored layouts for right-to-left UIs: `Theme::layout_direction`
  (left to right by default; `LayoutDirection::from_env` / `for_language` pick
  it from a locale) and `Element::layout_direction` for a subtree. Rows run
  right to left, horizontal start/end alignment and grid columns flip, the
  left padding inset is the start side, `Auto` text lines up on the right,
  sliders and progress bars fill from the right (drags are mirrored), tree
  triangles and submenu arrows point left, Left/Right swap in trees, split
  panes and menus, and popups open leftwards. Unit-tested (layout, text,
  drags, menus, tree); CI checks `bididemo --mirror` on X11 (screenshot regions
  and a slider click), and its off-screen `--mirror-check` plus a window
  screenshot on Windows and macOS. Only unit-tested on iOS, Android and the
  web. See [docs/bidi.md](docs/bidi.md#mirrored-layouts).

#### 7d — OS integration
- ✅ System clipboard on Windows (`CF_UNICODETEXT`), macOS (`NSPasteboard`) and
  iOS (`UIPasteboard`), in `stipple::platform::clipboard` and behind
  `Window::clipboard`; CI round-trips text on Windows and macOS and reads it back
  with `Get-Clipboard` / `pbpaste`.
- ✅ System clipboard on Wayland (`wl_data_device`: a `wl_data_source` serves
  copies, pastes read a `wl_data_offer` through a pipe without blocking the
  loop); CI round-trips text with `wl-copy` / `wl-paste` under sway.
- ✅ System clipboard on the web, through the `paste`, `copy` and `cut` events
  and `navigator.clipboard.writeText`; Ctrl/Cmd+V arrives with the pasted text.
  CI round-trips text with synthetic clipboard events.
- ✅ Rich clipboard: `ClipboardContent` (text, HTML, an image as a `Pixmap`)
  through `Window::read_clipboard` / `write_clipboard` and
  `platform::clipboard::{read, write}`: MIME types on X11 and Wayland,
  `CF_HTML` / `CF_DIBV5` / `PNG` on Windows, `public.html` / `public.png` on
  macOS, HTML on the web. Handlers use `core::write_clipboard` /
  `request_clipboard` and `App::on_clipboard`. CI checks X11 (`xclip`), Wayland
  (`wl-clipboard` under sway), Windows (.NET `Clipboard`, `Set-Clipboard
  -AsHtml`) and macOS (`osascript`).
- ✅ X11 paste from other applications: asynchronous `ConvertSelection`
  (`TARGETS`, then each format; `UTF8_STRING`/`STRING` fallback), `INCR` both
  ways, a two-second timeout, delivered as `Event::Clipboard`. CI pastes from
  `xclip`, including a large `INCR` transfer.
- ✅ Primary selection on X11 (`PRIMARY`) and Wayland
  (`zwp_primary_selection_device_manager_v1`): a field's selection becomes it,
  a middle click on editable text pastes it (`App::paste_primary_at`);
  in-process elsewhere. CI-verified with `xclip` (including the middle click)
  and `wl-paste --primary`.
- ✅ System clipboard on Android: `ClipboardManager` over hand-written JNI
  through the activity's `JavaVM`. On API 34 in CI, a second app read the
  word copied through the floating edit menu.
- ✅ File dialogs on Windows (`IFileOpenDialog` / `IFileSaveDialog` over COM,
  `FOS_PICKFOLDERS` for folders) and macOS (`NSOpenPanel` / `NSSavePanel`).
  CI drives the open, save and folder dialogs from another process (on
  Windows the dialog's controls found through UI Automation by control id,
  the box set with `WM_SETTEXT`, the button clicked with `BM_CLICK`; on
  macOS the AX API and the Go To sheet): the app must get the path, write
  the file for Save, list the folder it got through `pick_folder_then`, and
  get none for Cancel. Both steps pass on the runner and are required;
  macOS's folder picker is on trial until it has passed there.
- ✅ File dialogs on the web, through new contents-based calls that work
  everywhere: `dialog::open_file_contents` (an `<input type=file>`; the callback
  runs later, from the event loop, and updates the state through the
  `AppHandle`) and `dialog::save_file_contents` (a download). The path-based
  calls return `None` there. CI checks both with the picker and the download
  stood in for.
- ✅ Menus: a declarative `MenuBar` / `Menu` / `MenuItem` model (`App::menu`,
  rebuilt from the state) with shortcuts (`Shortcut::cmd`, Cmd on macOS and
  Ctrl elsewhere), enabled and checked states, separators and submenus; a
  native `NSMenu` menu bar on macOS (standard application menu, key
  equivalents, `validateMenuItem:`) and `HMENU` on Windows (`WM_COMMAND`), and a
  menu bar Stipple draws elsewhere, with keyboard navigation (Alt, F10, arrows,
  Enter, Escape, mnemonics); context menus (`Element::context_menu`) on
  right-click, the Menu key or Shift+F10, drawn as overlays everywhere; the
  `MenuBar`, `Menu` and `MenuItem` roles. CI drives the drawn bar, a shortcut and
  a context menu on X11. See [docs/menus.md](docs/menus.md).
- ✅ Native context-menu popups on macOS (`NSMenu`
  `popUpMenuPositioningItem:atLocation:inView:`) and Windows
  (`TrackPopupMenuEx`), from the same model (`Window::popup_menu`); drawn on
  Linux, and everywhere with `menu_bar_in_window(true)`. Mnemonics underlined in
  the drawn menus while the keyboard drives them (Alt held, F10, Alt+letter, a
  key in an open menu), as on Windows (`Element::underline`), passed through to
  Win32 menus as `&`. Shortcuts run once on macOS: AppKit's key-equivalent
  match is dropped when Stipple's own matching took the key, so ⌘C in a text
  field doesn't also run the menu item. Runtime-tested in CI: on Windows,
  PowerShell reads the `HMENU` back, picks with `WM_COMMAND` and Alt+E plus a
  mnemonic, presses Ctrl+D, and opens and picks from the native context menu
  (`#32768`); on macOS, an in-process self-test (`STIPPLE_COCOA_MENU_SELFTEST`)
  prints the `NSMenu` bar, picks with `performActionForItemAtIndex:`, posts ⌘D
  and ⌘C (with and without a focused field) and opens and picks from the native
  context menu, each checked to run once (`osascript` System Events is tried
  but not required, for want of an accessibility grant); on X11, CI checks Alt
  underlines the mnemonics. Not verified: how the native popups behave with a
  real mouse and keyboard (CI posts events or messages).
- ✅ Window control: minimum and maximum size, maximize, fullscreen and the
  window icon, as `App` / `WindowAttributes` options and at run time through
  `AppHandle::window`, on X11, Wayland, Windows and macOS (the Dock icon there).
  CI reads the X11 hints and icon back with `xprop`. See
  [docs/windows-and-cursors.md](docs/windows-and-cursors.md).
- ✅ Windows that come back where they were left: `App::remember_window(key)`
  (`WindowAttributes::remember` for other windows) saves the window's
  restored position and size and whether it is maximized
  (`WindowPlacement`, from the restored bounds `WindowInfo` reports) to the
  app's config directory as it changes, and opens it there next time, no
  smaller than its own or its content's minimum, and moved onto a monitor
  that is still there (RandR's CRTCs on X11, `EnumDisplayMonitors` on
  Windows, `NSScreen` on macOS); Wayland keeps the size and state only.
  App-tested; CI moves, resizes and maximizes the lifecycle example and
  opens it again on X11 and Windows (required); macOS is build-checked.
  See [docs/window-lifecycle.md](docs/window-lifecycle.md#remembering-where-the-window-was).
- ✅ Window lifecycle: `App::on_close_requested` and `on_quit_requested`
  answer `CloseResponse::Close` or `Cancel` (then `AppHandle::close_window`
  or `exit` once the user confirms), from `WM_DELETE_WINDOW`,
  `xdg_toplevel.close`, `WM_CLOSE` / `WM_QUERYENDSESSION` and
  `windowShouldClose:` / `applicationShouldTerminate:` / ⌘Q. Window focus as
  `Cx::window_focused()` and `App::on_window_focus` (X11 `FocusIn`/`FocusOut`,
  Wayland `activated`, `WM_SETFOCUS`/`WM_KILLFOCUS`, key-window changes on
  macOS). Attention requests, the system beep and the Dock badge
  (`AppHandle::request_attention`, `beep`, `set_badge`). On Wayland,
  server-side decorations through xdg-decoration, or a title bar Stipple
  draws (move, resize, maximize, minimize, close, window menu);
  `WindowAttributes::decorations(false)` turns them off. CI cancels and
  confirms closes on X11, Wayland (sway), Windows and macOS, follows focus on
  X11 and Wayland, reads the X11 urgency hint and the macOS badge, and checks
  Weston gets a decorated buffer. The badge and a progress bar
  (`AppHandle::set_progress`) also show on the Windows taskbar button
  (`ITaskbarList3`'s overlay icon, drawn by Stipple, and its progress) and the
  Linux launcher (the `com.canonical.Unity.LauncherEntry` signal: count,
  progress, urgent), and the progress over the macOS Dock tile; CI reads the
  Linux signals with `dbus-monitor` and checks the Windows calls succeed. See
  [docs/window-lifecycle.md](docs/window-lifecycle.md).
- ✅ Mouse cursor shapes (`CursorIcon`): text inputs show the I-beam, tap and
  drag targets the pointing hand, and `.cursor(...)` picks any other (resize
  arrows, not-allowed, grab, crosshair, move, or `Hidden`, to hide it while
  the user types) on X11, Wayland (`cursor-shape-v1`), Windows and macOS. CI
  checks the cursor changes on X11.
- ✅ Raw pointer events for custom elements (#14): `Element::on_pointer` gets
  every button's `Down`/`Up` (middle and side buttons too), moves and a
  `Leave`, with the buttons held, the position in the element's coordinates
  (through transforms), the modifiers and the click count (the platform's
  double-click time and distance where readable: Windows, macOS, XSETTINGS);
  a press captures the pointer until the last button is up, on every backend.
  `Element::on_wheel` gets horizontal and vertical deltas in lines or pixels,
  with the trackpad gesture's phase (macOS, Wayland). Every desktop backend
  reports the pointer leaving the window (`LeaveNotify`, `wl_pointer.leave`,
  `WM_MOUSELEAVE`, a tracking area), which ends hover highlights and
  `.hovered` looks. CI drives `pointerdemo` with `xdotool` on X11 (middle and
  double clicks, buttons 6/7, the hidden cursor, leaving); the other backends
  are build-checked. See [docs/pointer-events.md](docs/pointer-events.md).
- ✅ Following dark mode and accent changes while the app runs:
  `Event::ThemeChanged` from `WM_SETTINGCHANGE` on Windows, the appearance
  notifications on macOS and the portal's `SettingChanged` on Linux; the App
  rebuilds `Theme::native()`, drops cached OS-drawn bitmaps, switches the title
  bar and repaints. Not exercised in CI on the desktops; on iOS see 7f.
- ✅ Drag and drop: drops of files and text from other applications over XDND
  (X11, by hand on the wire), `wl_data_device` (Wayland), an OLE
  `IDropTarget` with a hand-written vtable plus `WM_DROPFILES` (Windows) and
  `NSDraggingDestination` (macOS), as `Event::DragEnter` / `DragOver` /
  `DragLeave` / `Drop`; `Element::on_drop` / `on_drop_of` targets hit-tested
  like pointer events, a `DropState` views read through `Cx::drop_state`
  (over, accepted, position, an eased level) to animate the drop zone, and
  `Element::drag_source` for drags inside the app. CI drops on `dropdemo` with
  an XDND source on X11 and with a real OLE `DoDragDrop` from another
  process on Windows, drives the view's dragging methods with a stand-in
  drag on macOS, and drags a chip in-app on X11. Wayland is unit-tested only. See
  [docs/drag-and-drop.md](docs/drag-and-drop.md).
- ✅ Dragging out of the app: an `Element::drag_source` whose payload is
  `DropData::Files` or `DropData::Text` becomes a drag for other applications
  when the pointer leaves the window (`Window::start_drag`, called by the App;
  `Internal` payloads stay in the app). An XDND v5 source by hand on the wire
  on X11 (`XdndSelection` owner, pointer and keyboard grab, `XdndAware` window
  search, `XdndEnter` / `Position` / `Leave` / `Drop`, `SelectionRequest`s
  served, `XdndStatus` / `XdndFinished`, Escape cancels); a `wl_data_source`
  with `start_drag` on Wayland; OLE `DoDragDrop` with hand-written
  `IDataObject` (`CF_HDROP`, `CF_UNICODETEXT`) and `IDropSource` on Windows
  (and the left button now captures the mouse, so moves outside the window
  arrive); `beginDraggingSessionWithItems:event:source:` with `NSURL` /
  `NSString` items on macOS. CI drags dropdemo's file and text chips out onto
  an XDND target script on X11 and checks the URI list and the text arrive,
  that Escape cancels, and that a drag out and back drops on the app's own
  zone. Wayland is unit-tested against a scripted compositor; Windows and
  macOS are build-checked only. The app isn't told how a drag out ended. See
  [docs/drag-and-drop.md](docs/drag-and-drop.md).
- ✅ Opening URLs and files in their default apps (`platform::open_url`,
  `open_path`): the XDG portal's `OpenURI` over D-Bus with `xdg-open` as the
  fallback on Linux, `ShellExecuteW`, `NSWorkspace`, `UIApplication`, an
  `ACTION_VIEW` intent over JNI on Android, and `window.open` on the web. CI
  checks Linux (portal and `xdg-open`, against a mock), Windows (an HKCU URL
  protocol) and macOS (a `.txt` opens TextEdit); iOS, Android and the web are
  build-checked only.
- ✅ URLs that open the app (`App::on_open_url`, #72): custom schemes,
  universal links and verified App Links, at launch (after the restored
  state) and while running. cargo-stipple's `url-schemes` and
  `associated-domains` write `CFBundleURLTypes`, the
  `com.apple.developer.associated-domains` entitlement and Android intent
  filters (`autoVerify` for https). iOS: the scene delegate's
  `scene:openURLContexts:` / `scene:continueUserActivity:` and connection
  options, the app delegate's `application:openURL:options:` /
  `continueUserActivity` and launch options without scenes. Android:
  `org.stipple.android.Link`, a windowless trampoline activity in Stipple's
  APK dex (like the notification taps' `Tapped`), since `NativeActivity`
  doesn't pass `onNewIntent` on. macOS: `application:openURLs:`. Windows and
  Linux: the URL on the command line (and, while running, a single instance's
  second launch's). Passes
  locally on API 34 and 30 emulators cold, warm and from the background, and
  an App Link with a path prefix on API 34 (`test-open-url.sh`, non-blocking
  in CI); on the iOS simulator an XCUITest opens the URLs through the
  system, cold and warm (passed in a CI scratch run, non-blocking);
  macOS and the desktops' registration are build-checked, the
  command line checked on X11. Still to do: `ASWebAuthenticationSession` /
  Custom Tabs for OAuth.
- ✅ One instance per app (`App::single_instance`, `platform::forward_launch`,
  `Launch`, `WindowRequest::Activate`, #88): *a second launch hands its
  arguments, directory, environment and activation token to the running one
  over a Unix socket beside an `flock` (Linux, macOS) or a named pipe behind a
  named mutex (Windows), and exits; its URLs reach `on_open_url`. Two launches
  pass on macOS, Linux (Xvfb) and Windows in CI (required).*
- ✅ D-Bus activation (`App::dbus_activatable`, `Launch::action` /
  `action_target` / `started_app`, `cargo stipple linux`, #88): *the single
  instance owns its id on the session bus and serves
  `org.freedesktop.Application` (`Activate`, `Open`, `ActivateAction`,
  `platform_data`'s `activation-token`, `desktop-startup-id` and `cwd`), as
  GApplication does, over the hand-written D-Bus client; a second launch
  calls it (its exact arguments in `stipple-args`), the socket still beside
  it. `cargo stipple linux` stages bin, `.desktop` (`DBusActivatable=true`,
  actions, scheme handlers), the session bus `.service` file and hicolor
  icons, and a tarball. The wire format is unit-tested, a second launch
  reaches the owner over a private `dbus-daemon` in `cargo test`, and CI
  (required) packages and installs instancedemo, lets a private bus start
  it for `gdbus call … Open`, then sends `ActivateAction` and a command-line
  launch over the bus (passing locally under Xvfb). The environment doesn't
  travel over the bus, and `org.gtk.Application`'s `CommandLine` isn't
  served.*
- ✅ macOS's Dock and system menus (`App::on_reopen`, `on_open_files`,
  `dock_menu`, `Menu::role(MenuRole::Window | Services | Help)`, #89):
  *`applicationShouldHandleReopen:hasVisibleWindows:`, `applicationDockMenu:`,
  file URLs of `application:openURLs:`, `NSApp.windowsMenu` / `servicesMenu` /
  `helpMenu`, and the application menu named after the app; a self-test
  through the real delegate passes locally and in CI.*
- ✅ Notifications (`platform::notify`, `AppHandle::notify`):
  `org.freedesktop.Notifications` on Linux, a `Shell_NotifyIconW` balloon (a
  toast on Windows 10 and 11), `osascript` on macOS (the notification
  frameworks need an app bundle) and the web's `Notification` API. CI checks
  the Linux call reaches a mock server, and that Windows and macOS accept it; no
  popup is looked at. iOS and Android: see 7f. Clicks and actions on
  notifications are still to do.
- ✅ Scheduled notifications (`platform::schedule_notification`,
  `cancel_notification`, `pending_notifications`,
  `platform::permission`, `App::on_notification_tapped`):
  _`UNUserNotificationCenter` triggers and its delegate's
  `didReceiveNotificationResponse:` on iOS; `AlarmManager` with a run-time
  receiver, or the APK's `Alarm` receiver (a build-time dex whose `<clinit>`
  loads the app's library) to show with the process gone and re-arm at boot,
  on Android; timers on the desktops and the web. CI runs the Android cold
  path end to end (alarm, post, tap) and Linux's timer against the mock; iOS
  checks the request is made. A tap while the Android activity is alive goes
  through the APK's windowless `Tapped` activity (same dex; its native
  `onCreate` calls `Activity.onCreate` with `CallNonvirtualVoidMethod`), which
  reports it and brings the app forward: tested on an API 35 emulator._
- ✅ Share sheet (`AppHandle::share`, `platform::share`): _`UIActivityViewController`,
  the `ACTION_SEND` chooser (files via `MediaStore`, outcome from its
  `IntentSender`), `NSSharingServicePicker`, `navigator.share`; CI opens and
  cancels the Android chooser. Windows (`DataTransferManager`) and Linux
  answer `Unavailable`._
- ✅ Haptics (`platform::haptic`): _UIKit feedback generators,
  `View.performHapticFeedback`, `NSHapticFeedbackManager`, `navigator.vibrate`;
  the built-in widgets don't play them yet._
- ✅ Runtime permissions (#35, `platform::permission`: `status`, `request`,
  `open_settings`, `AppHandle::request_permission`): _camera, microphone,
  notifications, photos, location; `AVCaptureDevice`, `UNUserNotificationCenter`,
  `PHPhotoLibrary`, `CLLocationManager` on iOS; `requestPermissions` through
  the results fragment on Android; the Permissions API on the web. macOS
  answers the camera's prompt for real (run locally); the iOS prompts are
  build-checked. On Android 13 and later notifications are `NotDetermined`
  until asked (#103; the system reports them off until `POST_NOTIFICATIONS`
  is granted, which read as `Denied`, so `request` never asked):
  `androiddemo`'s *Notify* asks through `permission::request`, and
  `test-on-device.sh` requires `NotDetermined`, the prompt, and the callback's
  `Denied` after "Don't allow" (passed on a local API 34 emulator, "Allow"
  too)._
- ✅ Camera capture (#34, `stipple::camera`): _live preview element, every
  frame (YUV planes, borrowed) on a capture thread, torch, zoom, tap to
  focus, lens switching, paused in the background. AVFoundation on iOS and
  macOS (run on a Mac; CI checks the simulator says there's no camera),
  Camera2 NDK on Android (CI reads frames from the emulator's virtual camera,
  required), `getUserMedia` on the web (build-checked), V4L2 on Linux
  (via libv4l2, synthetic frames tested). The preview is converted and
  drawn through the renderer. Zero-copy is 6g. Windows (Media Foundation)
  and PipeWire on Linux are still to do._
- ✅ In-app purchases (`platform::store`, `App::on_transaction`, #56): _StoreKit's
  original API through the Objective-C runtime (StoreKit 2 is Swift-only;
  build-checked), the Play Billing Library over JNI with listener proxies over
  a native `InvocationHandler` (no Java; the library must be in the APK:
  Gradle, or `tools/android/billing.py`); a mock store (`Store::mock`,
  `STIPPLE_STORE=mock`) everywhere, `Unavailable` on desktops and the web.
  CI runs the Android driver against a stand-in for the library; no real
  purchase has been made (that needs store listings and signed-in testers)._
- ✅ The store's review prompt and game sign-in (`platform::request_review`,
  `platform::game_services`, #63): _see 9g._
- ✅ JNI access for apps on Android (`platform::android`, #68): _the
  `JavaVM`, the current activity (a global reference the caller owns), the
  application context (also without an activity), `run_on_ui_thread` on the
  Java main thread, and `start_activity_for_result` over the results
  fragment, whose callback is kept by request code and still hears the
  answer when the activity was recreated meanwhile.
  `examples/intentresult` starts `VpnService.prepare`'s consent dialog:
  cancelled, then agreed to after the activity was recreated under it,
  passed on local API 34 and 30 emulators; CI runs it, not blocking yet.
  `set_java_vm` (#104) takes the `JavaVM` from the app's `JNI_OnLoad`, for a
  process started for a service or a receiver alone, where Stipple can't
  find it before Android 12: `examples/androidservice` hands it over and its
  service uses the secure store and `run_on_ui_thread` with no activity
  (passed on a local API 30 emulator, where the VM was unknown before the
  call; CI runs it on API 34, not blocking)._
- ✅ Network status (`platform::network`, `App::on_network`, `Event::Network`,
  #71): _online, the transport, metered, constrained (Low Data Mode, Data
  Saver) and a generation that changes with the default network (Wi-Fi to
  cellular while online). `nw_path_monitor` on macOS and iOS (loaded at run
  time, a hand-built block), a run-time `NetworkCallback` subclass on Android
  (`network = true` in `cargo-stipple` adds `ACCESS_NETWORK_STATE`), IP
  Helper's route and connectivity-hint notifications on Windows, netlink plus
  NetworkManager over D-Bus on Linux, `navigator.onLine` and
  `navigator.connection` on the web. Run in a network namespace on Linux and
  on API 34 and 30 emulators locally; Windows, macOS, iOS and the web
  build-checked. See [docs/network.md](docs/network.md)._
- 🚧 System media controls and media keys (`platform::MediaSession`,
  `App::on_media_command`, `Event::MediaCommand`, #119): _what plays (title,
  artist, album, artwork, duration, a moving position) and the commands
  offered, and play, pause, toggle, stop, next, previous and seeking back
  from the controls, the media keys and headsets, focused or not. An MPRIS
  player over Stipple's D-Bus client on Linux (the artwork a PNG under
  `$XDG_RUNTIME_DIR`), `SystemMediaTransportControls` for the main window by
  COM vtable on Windows, `MPNowPlayingInfoCenter` and
  `MPRemoteCommandCenter` on macOS and iOS, a `MediaSession` with a
  dex-built `Callback` on Android, with a `MediaStyle` notification (the
  shade and the lock screen, its own silent channel, exempt from
  `POST_NOTIFICATIONS`, its buttons broadcasts before Android 13) and, where
  the manifest declares it (`cargo-stipple`'s `media-playback`), a
  `mediaPlayback` foreground service while it plays, `navigator.mediaSession`
  through `stipple.js` on the web. The media keys have names
  (`KeyCode::MediaPlayPause` and the others, W3C `code`s on the Consumer
  page) on every backend, macOS's from `NSSystemDefined` events, and go to
  the system while there's a session. `examples/mediasession` is a pretend
  player, on Android too. Build-checked on every target; CI checks it on the
  web (headless Chrome) and Windows (WinRT's session manager), and, on
  trial, on Linux (`gdbus`, `playerctl`), macOS (MediaRemote, and the media
  keys posted into the app's own queue) and the Android emulator (API 34 and
  30: `dumpsys media_session` and `notification`, `cmd media_session
  dispatch` in the foreground and the background, the service in the
  foreground while it plays). Left: the on-trial checks seen passing, a run
  on iOS, and a real keyboard's media keys on macOS. See
  [docs/media-session.md](docs/media-session.md)._
- ✅ Secure storage (`platform::secure_store`, #70): _small secrets by key
  under the app's id. Keychain generic passwords through Security.framework
  with hand-built CFDictionaries (`AfterFirstUnlockThisDeviceOnly`, an
  optional access group for app extensions; macOS: the data protection
  keychain, the login keychain for unsigned builds); an `AndroidKeyStore`
  AES-GCM key (StrongBox when there is one) sealing files in
  `getNoBackupFilesDir()`, over JNI; Windows Credential Manager; the Secret
  Service over Stipple's D-Bus client with prompt-driven unlocking, and an
  error rather than a file without one; unsupported on the web. CI runs it
  against GNOME Keyring in a private session and on the Android emulators
  (both passing locally), and on Windows (required), macOS and the iOS
  simulator. On macOS the selftest passes through the login keychain, but
  the cross-process read failed until a fix (passed in a CI scratch run;
  non-blocking, as is the Android one). The iOS simulator's round trip
  passes and is required: the app's entitlements (an application
  identifier, a keychain access group) are linked into the executable's
  `__TEXT,__entitlements` section as Xcode links a simulator build, by
  `cargo stipple ios --simulator` too. User authentication (Face ID, fingerprint) per item is
  still to do. See [docs/secure-storage.md](docs/secure-storage.md)._
- ✅ Message boxes (`AppHandle::message`, `platform::dialog::message`): a
  question with a kind (icon), buttons, a default and a cancel button and an
  optional (secure) text field, answered asynchronously as a state update.
  `TaskDialogIndirect` (common controls 6 activated through shell32's
  manifest) or `MessageBoxW` on a thread of its own on Windows, an `NSAlert`
  sheet with a hand-built completion block on macOS, `UIAlertController` on
  iOS, `alert`/`confirm` on the web, and a modal panel drawn in the theme on
  Linux and Android. CI answers the native alert in-process on Windows and
  macOS and drives the drawn one on X11. `dialog::pick_color` opens
  `ChooseColorW` on Windows. See [docs/os-integration.md](docs/os-integration.md#message-boxes).
- ✅ Owned and modal windows (#81): `WindowAttributes::parent`, `.modal`,
  `.sheet` and `MessageBox::window`. _`WM_TRANSIENT_FOR`, the dialog type and
  `_NET_WM_STATE_MODAL` on X11, `xdg_toplevel.set_parent` and an
  `xdg-dialog-v1` dialog (`set_modal` when modal) on Wayland, an owner
  `HWND` disabled while modal on Windows, child windows and
  `beginSheet:` on macOS; the app drops a blocked parent's input and closes a
  parent's windows with it. A drawn message box goes in its window. Run on
  macOS (the sheet) and through a pretend backend in unit tests. X11 and
  Windows are compile-checked only. The xdg-dialog-v1 encoding is
  unit-tested. CI opens a modal window under headless Mutter and KWin
  and reads the compositor's protocol log (`WAYLAND_DEBUG=server`) for
  `set_parent`, `get_xdg_dialog` and `set_modal` with no protocol error, and
  a KWin script reads back the window as `modal` and `transient`
  (required; passing on Mutter 50 and KWin 6). There's
  no way to change a window's modality once open._
- ✅ Programmatic focus (#82): `Element::autofocus`, `Cx::focus`/`blur` and
  `AppHandle::focus`/`blur` by element key. _Applied after the next build's
  layout, inside the modal layers; an autofocus element that leaves with
  focus gives it back._
- ✅ Dialog keys and width (#83): Escape and Back dismiss a `dialog`
  (`cancel_on_escape`), Enter runs its `default_action` / `default_button`
  unless a button, a multi-line field or a submitting field has focus;
  `width`, `min_width`, `max_width`, clamped to the window.
- ✅ Tray icons: a declarative `Tray` (`App::tray`, rebuilt from the state)
  with a tooltip, an icon, a menu from the menu model and a click action;
  `Shell_NotifyIconW` with a popup `HMENU` on Windows, an `NSStatusItem` with an
  `NSMenu` on macOS, and a hand-written `StatusNotifierItem` plus
  `com.canonical.dbusmenu` service on Linux. Picks arrive as
  `Event::MenuCommand`, clicks as `Event::TrayActivated`. CI drives the Linux
  item end to end through a mock tray host (properties, menu layout, a menu
  click and an activation reach the app); on Windows and macOS it checks the
  icon is created, but the menus and clicks are build-checked only. No XEmbed
  tray on Linux. See [docs/os-integration.md](docs/os-integration.md).
- ✅ App directories and bundle information (`platform::dirs`,
  `platform::app_info`, `App::app_info`): data, config, cache and temp
  directories, created on request (`NSFileManager` on macOS and iOS, named
  after the bundle id on macOS; `getFilesDir`/`getCacheDir` on Android; known
  folders on Windows; XDG on Linux), and the id, name, version and build
  number from the bundle's `Info.plist`, `PackageManager.getPackageInfo` or
  the Windows version resource, else what the app gave (also the Wayland app
  id). CI checks iOS (simulator bundle), Android (emulator package) and Linux
  (XDG); macOS was run by hand bundled and unbundled; Windows is build-checked
  only. No web storage (OPFS) and no key-value settings store yet. See
  [docs/os-integration.md](docs/os-integration.md#app-directories-and-bundle-information).
- ✅ Packaged assets (`platform::assets()`, `AppHandle::load_asset`, #59):
  _files read by relative path from the APK's `assets/` (`AAssetManager`, no
  JNI), the bundle's `resourcePath/assets`, `assets/` next to the
  executable, or the web server (`fetch`; blocking reads only for what the
  page preloaded), with `set_assets_dir` for `cargo run`; image, SVG, font,
  sound and text loaders, a streaming reader, and loading/decoding on worker
  threads. `build-apk.sh` packs `assets/`, CI's iOS bundle carries one, the
  site serves and preloads each example's. CI reads them on the Android
  emulator, the iOS simulator, Linux and headless Chrome; Windows is
  build-checked. `Assets::open_fd` hands out an asset as a file range (the
  APK and the offset and length of an uncompressed asset,
  `AAsset_openFileDescriptor64`; the asset's own file elsewhere), read back
  through the descriptor on the Android emulator. Not yet: Play Asset
  Delivery, iOS on-demand resources (Play's fast-follow and on-demand packs
  need Google's Java library, on-demand resources the App Store's
  hosting)._ See
  [docs/os-integration.md](docs/os-integration.md#packaged-assets).
- ✅ Store packaging (`cargo-stipple`, #50): _a manifest in `Cargo.toml`
  (`[package.metadata.stipple]`) to a signed `.aab` (proto resources from
  `aapt2`, three ABIs at 16 KB pages, native targeting, no language splits)
  and universal APK, and a signed `.app`/`.ipa` (Info.plist, `actool` icon
  catalog, `InfoPlist.strings`, privacy manifest, dSYM) or a simulator
  `.app`; icons drawn from one image by Stipple's own image code; keys from
  the environment. Python standard library plus a Rust helper; no Gradle,
  no Xcode project. Run by hand on an API 35 emulator (the universal APK)
  and the iOS 27 simulator; signed with a development identity; CI
  packages both demos, launches the simulator `.app` and has bundletool
  validate and split the bundle (required). Not yet: an upload to
  either store, asset packs, on-demand resources, Stipple UI inside app
  extensions._ See [docs/packaging.md](docs/packaging.md).
- ✅ `cargo install stipple` and Xcode-managed signing (#100): _the crate's
  `cargo-stipple` binary carries the scripts and runs the copy the app's
  own Stipple ships (published with the crate), and is the icon and dex
  helper itself for its own release; with `STIPPLE_IOS_TEAM_ID` and no
  identity, the ad hoc bundle goes into a hand-made `.xcarchive` that
  `xcodebuild -exportArchive -allowProvisioningUpdates` re-signs with the
  team's cloud-managed certificate (an App Store Connect API key or Xcode's
  account), or uploads; bundletool fetched (SHA-256 pinned) when missing.
  Run locally: the installed binary on a simulator build from an app
  outside the repo, and the export up to the account check (no account to
  sign with here). Not yet: a real cloud-signed build or upload, Xcode
  registering app ids itself._ See
  [docs/packaging.md](docs/packaging.md#signing-through-xcode-cloud-managed-certificates).
- ✅ iOS app extensions and app groups (#69): _`[[ios.extension]]` entries
  (a Cargo bin or example, a bundle-id suffix checked to nest under the
  app's, `NSExtensionPointIdentifier`, `NSExtensionPrincipalClass`,
  attributes and extra keys, an entitlements file, its own
  `STIPPLE_IOS_PROVISIONING_PROFILE_<NAME>`) built into
  `PlugIns/<Name>.appex` (`XPC!`, the app's version) and signed before the
  app; `ios.app-groups` as `com.apple.security.application-groups` on the
  app and the extensions that opt in; `platform::shared_dir(group)`
  (`containerURLForSecurityApplicationGroupIdentifier:`, iOS and macOS) and
  `platform::extension_main()` (`NSExtensionMain`, after a Rust `main`
  registers its principal class), or `entry = "NSExtensionMain"` to link it
  as the entry point. `examples/extensiondemo` is a notification service
  extension in Rust. Unit tests for the manifest, plist and entitlements; CI
  packages it and runs the extension's executable in its bundle on the
  simulator against the app's shared container (required in CI). Not
  yet: the system launching an extension in CI, a device, Network
  Extensions (device only), Stipple UI in an extension._ See
  [docs/packaging.md](docs/packaging.md#app-extensions).
- ✅ Android: the app's own Java classes and manifest components (#67):
  _`android.java` (sources compiled with the developer's `javac` and the
  build-tools' `d8` against `android.jar`), `android.dex` (prebuilt dex
  files), each added as the next `classes<N>.dex`, and
  `android.manifest-fragment`, merged into the generated manifest
  (`<application>` children and attributes, top-level permissions, queries
  and features), with clashes against Stipple's own entries (and the
  billing library's) reported as errors. Stipple defines no `JNI_OnLoad`;
  the app's classes reach Rust by `native` methods found by name or bound
  with `RegisterNatives` from the app's own `JNI_OnLoad`, and work in a
  process started for a component with no activity.
  `examples/androidservice` (a `Service` and a `BroadcastReceiver`) passed on
  a local API 34 emulator and in CI trial runs on API 34; CI packages it
  (required) and runs it there, not blocking yet. `android.res` (the components' own
  resources, compiled with `aapt2` and overlaid on Stipple's, with an `R`
  class for the Java) and `android.libraries` (`.aar` and `.jar` files on
  `javac`'s class path and dexed with the app's; an AAR's manifest merged
  after the app's, the app's entries winning and a shared component getting
  the library's `<meta-data>`; its `res/` compiled with an `R` class of its
  package through `aapt2 link --extra-packages`; its assets and
  `jni/<abi>` libraries packed): the example's app widget reads its layout
  and label, and `package-libraries.sh` (androidx.startup's and
  androidx.tracing's AARs, androidx.annotation's jar, fetched from Google's
  Maven repository as a test counterpart) has the library's provider run
  the app's initializer, which reads the library's own string resource;
  both passed on a local API 34 emulator, and CI packages and runs them
  without blocking. Not yet: Maven resolution (the files are the
  developer's), `tools:` merge instructions, shrinking._ See
  [docs/packaging.md](docs/packaging.md#the-apps-own-java-classes-and-components).
- ✅ The user's languages and formats (#47): `platform::preferred_languages`
  (BCP 47 tags in order: `NSLocale.preferredLanguages`,
  `LocaleList.getDefault()` over JNI, `GetUserPreferredUILanguages`,
  `LANGUAGE`/`LC_ALL`/`LC_MESSAGES`/`LANG`, `navigator.languages`),
  `platform::locale` (the region's conventions with the user's 12/24-hour
  clock and first weekday, and the OS's separators and date/time patterns on
  Apple and Windows), `Event::LocaleChanged` / `App::on_locale_change`
  (`NSCurrentLocaleDidChangeNotification`, `WM_SETTINGCHANGE` "intl",
  Android configuration changes, GNOME's `clock-format`, `languagechange`),
  and `platform::set_preferred_languages` for an in-app language setting.
  `stipple::locale` formats numbers, percentages, currencies, dates and times
  from a built-in CLDR subset (18 languages, the common regional variants),
  picks CLDR plural categories (every language CLDR has rules for, from the
  `intl` crate), negotiates languages, and
  loads a small message `Catalog` with plural forms and fallbacks. The layout
  direction follows the language shown (`App::languages`) unless the theme
  sets one; message boxes' default "OK" and iOS's accessibility values follow
  the user's language. _Formatting, plurals and the env/web parsing are
  unit-tested; the OS queries were run on macOS by hand and are
  compile-checked on Windows, iOS, Android and the web. No relative times
  ("3 min ago") or calendars other than the Gregorian._ See
  [docs/localization.md](docs/localization.md).

#### 7e — Widgets and layout
- ✅ Image and SVG widgets: `image(...)` / `svg(...)` with fill / contain /
  cover fit; `Pixmap::decode` through the `oxideav-image` registry (PNG, JPEG,
  GIF, WebP, BMP); `Svg` parsed by `oxideav-svg` and rasterized at the physical
  size shown; `VideoFrame` ⇄ `Pixmap` interop; `imagedemo` + `visual-image` CI.
- ✅ Select / dropdown, number input, split pane, toolbar and toasts, with
  keyboard control and accessibility roles; see [docs/widgets.md](docs/widgets.md)
  and `examples/widgetsdemo`.
- ✅ Bottom navigation bar (`navigation_bar`, #41): icon + label + badge per
  destination, Material 3's pill look or `UITabBar`'s proportions on native
  iOS, `TabList`/`Tab` roles, its background under the home indicator in an
  edge-to-edge app (the window's safe area, #38), `navigation_rail` for wide
  windows, and `page_stack` keeping every
  page alive off stage (`Element::offstage`).
- ✅ Page stack driven by the back gesture (#40): `NavStack` + `nav_stack`
  keep the covered pages alive off stage and push and pop the platform's way
  (iOS's slide with the page below shifting and dimming, Material's shared
  axis, a short fade on desktops), the top page following iOS's edge swipe
  and Android's predictive back before it settles or springs back; Back is
  taken while it can pop (`Cx::on_back`); `app_bar` with a back button,
  title and actions in Material's or `UINavigationBar`'s proportions.
  *Unit-tested at fixed frame times; the gestures themselves only on CI's
  simulators/emulators through `on_back_progress`.*
- ✅ Modal bottom sheet (#42): `BottomSheet` + `bottom_sheet` on detents (its
  content's height, half, full), a grab handle, dragged with the pointer and
  settled or flung away by its release velocity, its scrolled-to-top content
  handing a touch pull to the sheet; the scrim, Back and Escape close it;
  `Dialog` role with focus kept inside; a centered dialog on wide windows.
  *The on-screen keyboard lifts it (it sits on the keyboard, keeping its
  height while that fits, its detents those of the whole window; a focused
  field in it is scrolled into view), its content is padded by the window's
  bottom safe area and it stops below the top one. On the API 34 emulator,
  `examples/androiddemo/test-sheet.py` measured the sheet's lower edge
  moving up 283 px at 320×640 and 822 px at 1080×2160. It met Gboard's
  top edge, kept the field visible and returned when the keyboard hid.
  A physical phone remains untested.*
- ✅ Toasts on phones (#43): a snackbar placement (`ToastPlacement::Bottom`,
  automatic below 600 px; the newest alone, centered, up to 560 wide), a
  bottom offset to clear a navigation bar, an action button
  (`Toasts::action`, e.g. "Undo"), swipe to dismiss with a spring back, and
  new toasts announced on macOS, iOS and Android.
- ✅ List gestures (#44): `swipe_row` + `SwipeActions` (leading and trailing
  actions with a label, icon and color; the row follows the finger, opens on
  its buttons or springs back on the theme's `swipe` motion, a full swipe runs
  the primary action, a destructive one's row slides out as the rows below
  glide up; a sideways mouse drag or trackpad scroll too; every action in the
  row's context menu, and the focused `virtual_list`'s for its cursor row) and
  `pull_to_refresh` + `RefreshState` (the touch pull handed over at the top of
  a `scroll` or `virtual_list`, UIKit's spokes under the content or Material's
  dropping disc, spinning until `finish`; "Refresh" in the context menus);
  `listgestures`. *Unit-tested at fixed frame times with simulated touches;
  no platform accessibility custom actions yet (the context menu stands in).*
- ✅ Document tab bar (`tab_bar`): closable tabs, drag to reorder (in-app
  drags, with the shifted tabs springing into place), per-tab color and
  indicator (dot, bell, count), a context menu per tab, a new-tab button,
  scroll arrows and a list of every tab past what fits, keyboard navigation
  and `TabList`/`Tab` roles, animated with state overrides and transitions.
  Middle-click to close and double-click to rename (`on_rename`) through
  `Element::on_pointer`. ✅ Tabs between windows (`TabBar::on_detach`,
  `on_receive`): _in-app drags go on over the app's other windows and tell
  their source when let go outside them all (`Element::on_drop_outside`, with
  the desktop point), a picture of the tab following the pointer outside on
  X11 and Windows; `sessionsdemo` detaches sessions into windows. macOS's
  native window tabs aren't used (a window per tab; see widgets.md)._ Password field (`password_field`: masked, no copy or cut,
  no undo history, IME off, `EnableSecureEventInput` on macOS (on too for as long as
  the app asks with `platform::set_secure_input`, whatever has the focus, and counted per window, so a field focused in another window keeps it on), a reveal
  button, the `PasswordField` role) and color picker (`color_picker` /
  `color_button`: HSV area, hue and alpha strips, hex field, swatches).
  `examples/sessionsdemo` + `visual-sessions` CI.
- ✅ Chips (`chip`, `choice_chips`, `filter_chips`): a check mark that pops in
  on the toggle motion, an optional leading icon, groups that wrap (or stay on
  one line in `scroll_horizontal`), arrow keys through a group
  (`Element::focus_group`, right-to-left aware; a choice group is one Tab stop
  and the arrows pick), and `RadioButton` / `CheckBox` roles. `Role::RadioButton`
  is mapped on every backend and given to `radio` too.
- ✅ Table, tree and data grid: `table(...)` with sortable headers (▲/▼),
  drag-to-resize columns, single/multi row selection (Shift/Ctrl+click,
  Shift+arrows) and striped rows; `tree(...)` with disclosure triangles,
  indentation and Left/Right collapse/expand; list, table, row, cell, tree and
  tree-item accessibility roles; see
  [docs/lists-and-tables.md](docs/lists-and-tables.md), `tabledemo` +
  `visual-table` CI.
- ✅ Grid layout (fixed, `fr` and auto tracks, gaps, spans), wrapping stacks,
  and minimum / maximum size constraints (with opt-in `shrink`); see
  [docs/layout.md](docs/layout.md) and `examples/layoutdemo`.
- ✅ Virtualized lists, so 10,000 rows don't build 10,000 elements:
  `virtual_list(...)` builds only the rows in and around the viewport (fixed or
  per-row heights) while the scroll extent covers them all; keyboard navigation
  scrolls the cursor into view (`Cx::scroll_offset` / `Cx::scroll_requests`).
  *`ListState::scroll_to_row` from any handler, `stick_to_end`, filling the
  parent (built for the height the last frame gave it, rebuilt when the
  layout gives another), `plain` rows, `on_end_reached` paging and keyed
  scroll ids (#84, #98); the controls in a row (or a table cell) are its
  item's children to assistive technologies (#121), and the `a11y_label` of
  the element a row or cell builder returns names its item (on iOS, read
  with the first control in it). `text_view` shows a
  `TextView` of lines on the same engine: selection across lines, copy,
  append with a cap, find with `SpanStyle::background` highlights (#90),
  regex find
  (`FindOptions::regex`: a hand-written Pike VM, linear in the text, with
  `\b` / `\B` word edges, invalid patterns a `RegexError`; `logview` has a
  Regex toggle), and long lines scrolling sideways (a vertical
  scroll container that also scrolls sideways, `Element::scrollable_x`
  inside the crate: two offsets, two bars with a corner, wheel, Shift+wheel,
  trackpad, touch and keys; find and the selection reveal sideways).*
- ✅ Scroll bars on every scroll container (`scroll`, `scroll_horizontal`,
  `virtual_list`, `table`'s body, `tree`), shown while the content overflows.
  *`core::scroll_bar` lays each bar out from the laid-out tree (viewport,
  content extent from the children, so a virtualized list's spacers give the
  whole extent; the offset), stamps it on the container's node (painted over
  the children, diffed for damage) and finds the bar under a press;
  `app_scroll_bar` drags the thumb proportionally, pages on a track press,
  hovers, and shows overlay bars while scrolling, fading them on
  `MotionTokens::scroll_bar` (redrawn in animation frames without a build).
  `style::ScrollBarLook` on `Theme::scroll_bar`: `CLASSIC` (Linux, Windows,
  web: always shown, a 12 px gutter the layout keeps beside overflowing
  content), `OVERLAY` (macOS, or classic when *Show scroll bars* is *Always*
  under `Theme::native`), `TOUCH` (iOS, Android: an indicator, not
  draggable); colors from the palette, solid under `high_contrast`.
  Mirrored right to left. Unit and App tests (geometry, gutter, drag, paging,
  hover, overlay, table and tree extents); `visual-table` drags the
  `tabledemo` thumb on X11. Press-and-hold paging on the track (after the
  look's `repeat_delay`, every `repeat_interval`: Win32's, AppKit's or the
  browsers' timing, until the thumb reaches the pointer) and arrow buttons
  (`ScrollBarLook::arrows`, on in `ScrollBarLook::WINDOWS`, the Windows
  default: a 40 px step, repeating while held), driven by an App timer and
  tested on the test clock; `scroll_both` (two bars, the corner square, both
  gutters, mirrored right to left, which also fixed a right-to-left
  container's sideways scrolling) and a scrolling grid's gutter; each bar a
  `Role::ScrollBar` node (`AccessNode::scroll_bar`: orientation, value,
  range) on AT-SPI (`ROLE_SCROLL_BAR`, orientation state, settable `Value`),
  UIA (`ScrollBar`, `Orientation`, `RangeValue`), AX, Android (`RangeInfo`)
  and the web (ARIA `scrollbar`); `Skin::scroll_bar` (`ScrollBarSkin`:
  track, thumb, arrows, corner) and, under `Theme::native`, Windows' visual
  styles and macOS's legacy `NSScroller` drawing the parts (build-checked).
  `visual-scroll` holds a press on `scrolldemo`'s track (required). A
  `table` whose columns are wider than it scrolls sideways (both bars, the
  corner and gutters of a two-way body), its header following
  (`Element::scroll_follow`, applied after the containers' offsets, no bar
  of its own), only the columns in view built (`Cx::fit_scroll_width`
  rebuilds when the guessed width was wrong), `TableSpec::frozen_columns`
  staying put (mirrored right to left), a cell cursor (Left/Right,
  Ctrl+Left/Right) revealed both ways, cells declaring their column
  (`Element::a11y_column`, `AccessTable::frozen`), and reveal-before-activate
  scrolling sideways clear of frozen columns; `text_view`'s two bars are
  now children of its text node. App-tested; `visual-table` scrolls
  `tabledemo`'s table sideways (non-blocking).*
- ✅ Combo box and searchable select (#85, #97): `combo_box` + `ComboBox`
  (free text with the matching suggestions below, Up/Down, PageUp/PageDown
  by a page, Enter/Tab/Escape, a
  ▾ listing them all), `ComboBox::inline_completion` (the first
  suggestion's rest typed ahead, selected: typing replaces it, Backspace
  removes it, Tab/End/Right take it; none while an IME composes; read as the
  field's selection), `Select::searchable` (a search field atop the list),
  `select(..).on_change`, and a select as wide as its column. *Both lists
  build only the rows in view and follow the highlight; a searchable select
  isn't the OS's pop-up button under `Theme::native()`.*
- ✅ Aspect ratio (#96): `Element::aspect_ratio`, the height following a
  decided width (a column's, a grid cell's, a row's share) or the width a
  fixed height, as CSS's `aspect-ratio`.
- ✅ Window size from the layout: a window is no smaller than its content
  fits in without overflowing and no larger than it has a use for (where
  that's finite), kept up to date as the view changes and combined with
  `min_size`/`max_size` (a floor and a ceiling); `App::layout_limits(false)`
  opts out, `App::natural_size(true)` opens at the content's natural size.
  Per window, on X11, Wayland, Windows and macOS. *The smallest width adds
  children up rather than solving the layout (a row of paragraphs that
  don't shrink can still overflow), and only X11 is checked on CI.*
- ✅ Focus-visible (#94): _the ring shows after the keyboard, not after a
  tap or a click (but on a text field), and is drawn with its layer, under a
  sheet, scrim or popup over it._
- ✅ Small gaps (#99): `NavStackView::on_change`, `BottomSheetView::a11y_label`,
  `Button::view` a `Role::Button` whatever is added, `SwipeAction::icon_only`
  and `SwipeRow::radius`, `Tabs::equal`, `RefreshState::set_label`, a button
  over an `on_pointer` element keeping its press, `App::state_mut` and Escape
  through `App::press_key`.

#### 7f — Platform completeness
- ✅ Edge to edge, orientation and keeping awake (#38, #58, #62):
  *`App::edge_to_edge` (iOS: the view over the whole screen; Android:
  `setDecorFitsSystemWindows(false)` or the layout flags, the cutout mode,
  transparent bars with their icons from the frame's corners), `Cx::safe_area`
  from `safeAreaInsets` and `WindowInsets` (systemBars and displayCutout, the
  keyboard's taken off the content), the web's `env(safe-area-inset-*)`;
  `navigation_bar` and `toasts` follow it. The iOS view controller relays the
  view out on every layout change (`viewDidLayoutSubviews`,
  `viewSafeAreaInsetsDidChange`), which a rotation never reached before;
  `App::orientations` / `AppHandle::set_orientations` through
  `supportedInterfaceOrientations` (with `requestGeometryUpdate` on iOS 16)
  and `setRequestedOrientation`; `set_keep_awake` through the idle timer,
  `FLAG_KEEP_SCREEN_ON`, the Screen Wake Lock, an IOKit assertion,
  `SetThreadExecutionState` and the portal's or the screen saver's
  `Inhibit`. Unit-tested (the insets' geometry, rebuilds on a safe-area
  change, the bar and toasts); CI's iOS simulator turns `screendemo` sideways
  and back and the Android emulator reads the safe area, the requested
  orientation and the keep-screen-on flag. Android reported 24/0/24/0,
  portrait and `KEEP_SCREEN_ON`. Desktop keep-awake is compile-checked
  only. The keyboard inset is separate from the safe area.*
- ✅ Android: high-DPI (the density divided by 160 dpi, tested locally at
  2.75x and in CI at 1x), and the native theme's system colors: night mode, followed live on
  configuration changes, and the Android 12 wallpaper accent, read from
  `Resources` over JNI. The system bars take the app's background. Dark mode
  and the accent were tried by hand on an emulator, not in CI.
- ✅ Accessibility on iOS (UIAccessibility): the view is a
  `UIAccessibilityContainer` exposing one `UIAccessibilityElement` per node of
  the tree (a run-time subclass whose `accessibilityActivate` taps the node),
  with its label, value, traits and frame (`accessibilityFrame`, the node's
  bounds converted through the window to the screen's coordinate space, and
  updated when the view moves; `accessibilityFrameInContainerSpace` read back
  as a zero frame on the simulator, as UIKit only converts it while its
  accessibility runtime is loaded). Elements are kept and
  updated in place; `UIAccessibilityLayoutChangedNotification` follows an
  update VoiceOver should hear, `ScreenChangedNotification` the first tree and
  a dialog opening or closing. The tree's mapping and the notification choice
  are unit-tested on every host; `touchdemo`'s simulator self-test reads the
  elements through objc dispatch (the field's value and screen frame, the
  label's static-text trait, a row's button trait), activates a row through
  its element and checks it was tapped and the label's element followed.
  On its first CI run the labels, values and traits read back right (34
  elements) but every frame was zero, so the frame and activation checks
  failed; the frames are now set directly in screen coordinates, and the
  next run passed every check (frames, activation, the label following).
  An XCUITest runner now also drives it from outside the app (see the
  out-of-process checks below). The simulator also exercises adjustable
  and scroll actions. VoiceOver itself remains untested on iOS.
- ✅ Accessibility on Android: the host view's `AccessibilityNodeProvider`
  (same run-time dex) gives a virtual view per node (ids in tree order), with
  the closest widget class name per role (`Button`, `EditText`, `TextView`,
  `CheckBox`, `Switch`, `ListView`…), text or content description, checked /
  selected / focused / password / editable state and screen bounds; actions:
  accessibility focus (with its events), click, focus and select (a tap at the
  node), scroll forward / backward (a wheel step over it) and set text (select
  all, then the new text). Tree changes send `TYPE_WINDOW_CONTENT_CHANGED`,
  focus moves `TYPE_VIEW_FOCUSED`; a finger's hover (TalkBack's explore by
  touch) goes to the host view, which announces the node under it. **Verified
  on an API 34 emulator** with `uiautomator dump` (the button, the field and
  the list's rows with their classes and bounds; CI checks it in the
  `visual-android` steps, which pass), and by an accessibility service
  standing in for TalkBack (see the out-of-process checks below). TalkBack
  itself passed on the API 34 emulator in CI and locally. A physical
  phone remains untested.
- ✅ App lifecycle for apps, cross-platform API and iOS: `Event::Lifecycle`
  with `Lifecycle::{Background, Foreground, LowMemory}`, heard by
  `App::on_lifecycle(|state, change|)`. While in the background the App asks
  for no frames (the frame clock is suspended and the display link stopped)
  and neither builds nor repaints, even when timers change the state; coming
  back rebuilds and repaints every window; a memory warning also drops the
  cached OS-drawn controls. On iOS from `UIApplicationDidEnterBackground` /
  `WillEnterForeground` / `DidReceiveMemoryWarning` notifications (posted with
  or without scenes). The App side is unit-tested (the hook, the frame clock
  suspended, no repaint until coming back); CI sends `touchdemo` to the
  background on the simulator by launching another app and back by launching
  it again, and checks both events and that no view was built in between; the
  memory warning is posted in-process. These steps passed in CI once the accessibility fix landed.
- ✅ Mobile app lifecycle on Android: `onPause` as `Lifecycle::Background`
  (the callback waits until the app has handled it), `onResume` after it as
  `Foreground`, and `onLowMemory` and `onTrimMemory` (running low, critical,
  moderate, complete; heard through a run-time `ComponentCallbacks2`) as
  `LowMemory`, through the shared API (frames stop in the background).
  **Verified on an API 34 emulator** (Home and `am start`, `am
  send-trim-memory RUNNING_LOW`; checked in CI).
- ✅ Saving and restoring state across process death on Android:
  `App::save_state(|state| -> Vec<u8>)` when Android asks
  (`onSaveInstanceState`; `Event::SaveState` answered with
  `platform::save_state` for a raw handler), kept by `NativeActivity` in the
  saved `Bundle` as a byte array, and `App::restore_state(|state, bytes|)` from
  `ANativeActivity_onCreate`'s saved state before the first frame. No serde: the
  format is the app's. Unit-tested in the App. On API 34 in CI,
  `androiddemo` recovered its tap count after Home, `am kill` and a
  relaunch. See the next item for iOS and the web.
- ✅ Saved state on iOS and the web, through the same `App::save_state` /
  `restore_state`. iOS: each `didEnterBackground` (and `willTerminate`) asks
  the app and writes the bytes to a file in its `Library/Caches`; the next
  launch reads and deletes it before the first frame, and coming back to the
  foreground deletes it (stale). Chosen over UIKit's state restoration, which
  is tied to view controllers with restoration identifiers and saves when
  UIKit likes (a swipe-away: see the next item). Web: `stipple.js` asks on `pagehide` and on
  `visibilitychange` to hidden (`stipple_save_state`, answered through a
  `save_state` import) and keeps the bytes, base64, in the tab's
  `sessionStorage` under a per-module, per-canvas key (`stateKey` option);
  the next load in the tab hands them over (`stipple_restore_state`) before
  `stipple_start`. The file handling is unit-tested on every host; headless
  Chrome restored three clicks on reload of `webdemo` (`index.html#restore`)
  in CI. The iOS simulator also restored `touchdemo`'s field after
  `simctl terminate` and a relaunch.
- ✅ iOS saved state follows the platform's rule: a system kill restores it,
  the user swiping the app away in the app switcher doesn't. The app adopts
  the scene lifecycle when its `Info.plist` has a `UIApplicationSceneManifest`
  (the app delegate answers `configurationForConnectingSceneSession:` with a
  hand-registered `StippleSceneDelegate`, whose `scene:willConnectToSession:`
  builds the window on the `UIWindowScene`); the file names the
  `UISceneSession.persistentIdentifier` it was saved in, a launch restores it
  only into that session, and `application:didDiscardSceneSessions:` deletes
  it. Without the manifest the app runs as before, restoring after a
  swipe-away too. The web already follows the rule (closing the tab drops its
  `sessionStorage`). Unit-tested (the file's sessions, on every host); CI's
  simulator checks the kill still restores, in the same session, and has
  `touchdemo` (`TOUCHDEMO_CLOSE_SCENE`) destroy its session through
  `requestSceneSessionDestruction:` (UIKit's discard path): the next launch
  restores nothing. The iPhone simulator refuses that
  destruction ("The current device does not support multiple scenes"), so
  CI runs it on an iPad simulator booted in the same job, from a copy of the
  bundle that adds the iPad to `UIDeviceFamily` and sets
  `UIApplicationSupportsMultipleScenes` (`touchdemo`'s `TOUCHDEMO_TYPE`
  checks the kill restores there too, in the same session). UIKit accepted
  the destruction request but reported no discard and reused the session
  identifier. The backend drops the state on request and blocks new saves
  until UIKit refuses or the app returns to the foreground. A discard
  naming the connected session also retracts restored state. CI confirmed
  that the save was declined, the file disappeared and the next launch
  restored nothing. A swipe in the app switcher remains untested. UIKit
  also posts `WillEnterForeground` at launch, which is no longer delivered
  as `Lifecycle::Foreground`.
- ✅ Back navigation on Android: the Back key (and the back gesture, which
  sends it while the app doesn't opt into predictive back) arrives as
  `Event::BackRequested`; the App closes an open menu, then asks
  `App::on_back(|state| -> Handled)`; a raw handler answers with
  `platform::handle_back()`. Unhandled, the system's default runs
  (`Activity.onBackPressed`: the activity finishes, or on Android 12+ a root
  task moves to the back). A Back that first closes the soft keyboard stays
  with the keyboard. Unit-tested in the App. CI verified both a handled
  Back and one left to the system on the Android emulators.
- ✅ Predictive back on Android 13+: `App::back_enabled(|state| bool)`
  says beforehand whether the app would go back (an open menu counts; without
  it, an `on_back` hook means yes), re-evaluated after each event; the backend
  registers an `OnBackInvokedCallback` (a hand-written dex class, loaded on its
  own) on the activity's `OnBackInvokedDispatcher` only while it's true, so the
  system previews and performs its own back otherwise. On Android 14+ it's an
  `OnBackAnimationCallback`: `App::on_back_progress` hears
  `BackGesture::Started { edge }`, `Progressed { progress }` and `Cancelled`.
  Opt-in with `android:enableOnBackInvokedCallback` (the demo sets it); the
  Back key path stays for older releases and apps without the flag. Unit-tested
  in the App. **CI verified API 34, 33 and 30 on emulators.** On 34
  the checks covered key Back through the callback, an edge swipe with
  progress, a cancelled swipe, a declined Back going to the system; on 33
  the same through the callback without progress; on 30 the Back key path,
  the edge swipe as a Back key and `onBackPressed`. The edge swipe never
  reached the app on CI before: the action's default AVD profile has
  hardware keys (`hw.mainKeys=yes`), so no navigation bar and no SystemUI
  edge handler; the job now sets `hw.mainKeys=no`, and the script fails
  (`STIPPLE_ANDROID_STRICT`) rather than skipping.
- ✅ iOS's interactive edge swipe for going back: while `back_enabled` says
  yes, a finger from the leading edge (the left, the right under a
  right-to-left theme, which the App passes on) that moves inward is the back
  gesture, recognized by the backend in its touch path (a small state machine
  kept free of UIKit) rather than by a `UIScreenEdgePanGestureRecognizer`, so
  synthetic touches go through it too: `BackGesture::Started` / `Progressed`
  (inward distance over the width) / `Cancelled`, and `Event::BackRequested`
  (`on_back`) for a swipe past half way or a flick. The finger reaches the
  app until recognized (its moves wait while undecided) and is cancelled
  there once it is; a vertical drag, a second finger, or back being off
  leave the edge's touches to the app. A raw handler's edge stays its own
  until it calls `set_back_enabled(true)`. Unit-tested (the recognizer, and
  driving an `App` with a strip at the edge); `touchdemo`'s simulator
  self-test swipes over an edge-to-edge strip with back off (the strip
  scrolls), on (back, the strip stays) and taken back (cancelled). All
  three passed in CI. The completed swipe reported ten progress steps.
  The edge is measured from the view's safe area, so a landscape notch
  inset isn't covered.
- ✅ Mobile gestures, recognized in the shared core (`core::touch`) from the
  platform's touches, so iOS, Android and the web behave alike: pinch,
  two-finger pan and rotation through `Element::on_pinch` (a `PinchEvent`
  with phase, scale, rotation, translation and centroid, each measured from
  the start; the first finger's press is cancelled); a long press (half a
  second within the 8-pixel slop) opening the element's `context_menu` or
  `on_context` handler where the finger is, cancelling the tap; horizontal
  scroll containers (`widgets::scroll_horizontal`, or a horizontal stack made
  `scrollable`; right-to-left ones start at the right) that a sideways drag
  scrolls and flings, a vertical drag inside one still scrolling the list
  around it, and a horizontal wheel scrolls too; and touch events in mobile
  browsers (`touchstart` / `move` / `end` / `cancel` to `stipple_touch`, the
  same path). Unit-tested with synthetic touch sequences, recognizer and App;
  `touchdemo`'s iOS simulator self-test long-presses a row and picks its menu
  item, drags a strip sideways and pinches with two synthetic fingers through
  the backend's touch path; the Android emulator long-presses (`input swipe x
  y x y 800`), swipes sideways, and pinches with two fingers on a virtual
  touch screen made with the shell's `uinput` command (through the kernel
  and the input pipeline; spread to 3x and closed to 0.33x, no tap; API 34
  and 33, Android 11 has no `uinput`); headless
  Chrome taps and long-presses with synthetic `TouchEvent`s. The Android
  emulator and iOS simulator passed in CI. The iOS log records the menu
  pick, strip movement and a 2.5× pinch. The web self-test passed locally
  in headless Chrome. A physical phone remains untested. See
  [docs/pointer-events.md](docs/pointer-events.md#touch-gestures).
- ✅ Mobile text editing UI, in the shared core (`app_text_touch`) for text
  fields, text areas and the rich editor alike, from the platform's touches:
  a tap places the caret on release (so a scrolling drag doesn't focus the
  field) and shows a caret handle; a tap on the caret toggles the edit menu;
  a double tap or a long press (instead of the context menu, in a field)
  selects the word, and the long-pressing finger then extends it a word's end
  at a time; the selection's ends have handles drawn by Stipple (knob on a
  stem, 48-pixel touch target below the text, the finger's offset kept, no
  magnifier). The edit menu (Cut / Copy / Paste / Select All, as they apply;
  no Cut or Copy in a password field) is the system's where there is one
  (`Window::has_edit_menu` / `show_edit_menu`, picks back as
  `Event::EditAction`): `UIEditMenuInteraction` on iOS 16+ (the view backs
  the standard `cut:` / `copy:` / `paste:` / `selectAll:` through
  `canPerformAction:withSender:`), a floating `ActionMode` on Android 8+ (a
  run-time `ActionMode.Callback2`, system strings); else (the web, older
  systems) a row of menu items Stipple draws above the selection. Keeping the
  focused field above the keyboard was already done (#38: the view laid out
  above `keyboard_inset`, the field scrolled into view), and the handles
  follow it. App-tested with synthetic touches (caret, double tap, long press
  and extend, handle drags, the drawn menu's items, a password field, a
  scrolling drag, the rich editor, scroll-into-view under a keyboard inset,
  and the system menu through a window's `show_edit_menu` and
  `Event::EditAction`). On the iOS simulator in CI, `touchdemo` long-pressed
  the field and copied, cut and pasted `HiJP` (advisory). The Android
  emulator script long-presses the name field, clicks the floating
  toolbar's Copy through an accessibility service reading every window (the
  toolbar's window is one `uiautomator dump` doesn't read), and another app
  reads the word from the clipboard (API 34, required); the other native
  menus are build-checked only.
  Not done: the caret handle doesn't fade on its own, a dragged handle doesn't
  scroll a single-line field's text, Paste shows even with an empty
  clipboard, and the system menu isn't told when the App's field moves under
  it (it closes on the next touch). See
  [docs/text-editing.md](docs/text-editing.md#editing-with-a-finger).
- ✅ Menus on mobile: `Element::context_menu` opens on a long press as the
  menu Stipple draws, on iOS, Android and the web alike (chosen over `UIMenu`
  / `UIContextMenuInteraction` and `PopupMenu`: it follows the theme, keeps
  one behavior and needs no more native code); lifting the finger picks
  nothing, a tap picks an item. The app's menu bar is the drawn in-window bar,
  its menus opening on a tap; phone apps leave `App::menu` out (documented in
  [docs/menus.md](docs/menus.md#context-menus)). Checked as for gestures,
  above; the menu bar isn't run in CI on mobile.
- ✅ File pickers on mobile: `dialog::open_file_contents` /
  `save_file_contents` (and the new `save_file_contents_then`, which says
  whether the bytes were written) answer asynchronously from the event loop,
  as on the web. iOS presents a `UIDocumentPickerViewController`
  (`initForOpeningContentTypes:asCopy:` with `UTType`s made from
  `FileDialog::accept`, or `initForExportingURLs:asCopy:` for a tmp file
  holding the bytes) with a delegate class built at run time. Android starts
  `ACTION_OPEN_DOCUMENT` / `ACTION_CREATE_DOCUMENT` (MIME types from `accept`,
  the name from `file_name`) from a headless `Fragment` defined in the
  run-time dex, whose `onActivityResult` gets the document; it's read or
  written through `ContentResolver.openFileDescriptor` on a worker thread. An
  `ActivityLifecycleCallbacks` (also in the dex) drops the fragment from the
  saved state, so the activity survives process death under the picker. The
  `accept` mapping is unit-tested. CI's Android emulator drives DocumentsUI
  with uiautomator: picks a file and reads it, cancels, saves and reads the
  file back, and kills the process under the picker; the iOS simulator
  self-test checks both pickers come up and that cancelling reaches the
  callback, and, since choosing a file there can't be scripted, opens each
  again and hands its delegate a file URL itself
  (`documentPicker:didPickDocumentsAtURLs:`, `simulate::pick_document`): the
  open callback gets the written file's name and bytes (and the copy is
  deleted). CI confirmed `touchdemo-picked.txt` and a successful export.
  For folders, `dialog::pick_folder_then` hands the callback a `Folder` (list, read,
  write, open and make subfolders by name) on every platform but the web:
  `pick_folder`'s directory on the desktops, `UIDocumentPickerViewController`
  for `public.folder` with the URL's security-scoped access held while the
  `Folder` lives on iOS, and `ACTION_OPEN_DOCUMENT_TREE`'s document tree
  through `DocumentsContract` on Android. androiddemo's emulator run picks a
  folder in DocumentsUI and lists, reads, writes and makes a subfolder in it
  in CI. The iOS simulator self-test listed `a.txt` and `b.txt` in a
  directory passed to the delegate and verified a read and a write.
  The desktop path is unit-tested. Not yet: keeping the access for the next
  launch (persistable URI grants, security-scoped bookmarks).
- ✅ Notifications on iOS: `platform::notify` through
  `UNUserNotificationCenter`; the first call asks permission
  (`requestAuthorizationWithOptions:`, with a hand-built completion block) and
  the notification waits for the answer, later ones go straight through or
  fail once refused; a run-time delegate shows them as banners while the app
  is on screen. `touchdemo`'s simulator self-test checks `notify` hands the
  notification over and the center reports the permission
  (`getNotificationSettingsWithCompletionHandler:`); nobody answers the prompt
  in CI, so delivery after a grant is build-checked only. These steps passed in CI once the accessibility fix landed.
- ✅ Notifications on Android: `platform::notify` through
  `NotificationManager` on a channel of the app's (API 26+), with the app's
  icon and a launch `PendingIntent`. On API 33+ the first call without
  `POST_NOTIFICATIONS` asks (`requestPermissions` from the results fragment,
  answered in its `onRequestPermissionsResult`) and the notification waits;
  once refused `notify` fails. CI's API 34 emulator refuses the system prompt
  through uiautomator, checks the next `notify` fails, `pm grant`s the
  permission and finds the notification in `dumpsys notification`.
- 🚧 Drag and drop from other apps on mobile: `UIDropInteraction` on iOS
  (iPad split view and Slide Over, iPhone since iOS 15) and `onDragEvent` on
  Android's host view (split screen, freeform), feeding the existing
  `DragEnter` / `DragOver` / `DragLeave` / `Drop` events. Text (and iOS web
  links, as their URL) is `DropData::Text`; images and other files are
  copied while the drop lasts into `<tmp>/stipple-drops/<n>/` and arrive as
  `DropData::Files` (iOS: `NSItemProvider` file representations, under their
  `suggestedName`; Android: `file:` URIs as paths, `content:` URIs through
  the `ContentResolver` after `requestDragAndDropPermissions`, under their
  display name, on a thread of their own). The verdict answers iOS's
  `UIDropProposal` for that very move and Android's drop result. The type
  tables, file names and item merging are unit-tested on the host
  (`backend/mobile_drop.rs`). **Android, passed on local API 34 and 30
  emulators** (`examples/androiddemo/test-input.sh`; not blocking in CI
  yet): the app starts a real system drag from its host view
  (`View.startDragAndDrop`, `DRAG_FLAG_GLOBAL`) under the script's finger
  and drops it on its own window: a text, then a `MediaStore` `content:`
  URI, which arrives copied with its bytes. **iOS**: `touchdemo`'s self-test
  drives the delegate with a stand-in session over real `NSItemProvider`s
  (a text, a file; required in CI). **Dragging out:** a long press on a
  `drag_source` of files or text lifts it out of the app
  (`Window::lift_drag`, called by the App on its own long press and when
  the platform's lift gesture asks, `Event::DragLift`): iOS's
  `UIDragInteraction` (enabled on iPhone too) asks the app for the items
  under its long press: an `NSString` provider, or per file a provider with
  a file representation of its type (`registerFileRepresentation...`, the
  type from `UTType`), named after it, with the App's picture of the element
  as the lift's preview; Android starts `View.startDragAndDrop`
  (`DRAG_FLAG_GLOBAL | DRAG_FLAG_GLOBAL_URI_READ`, the element's picture as
  the shadow), files as `content:` URIs of the app's own read-only
  `FileProvider` (`org.stipple.android.Files`, in the APK's `classes.dex`
  with natives exported by the library; `cargo-stipple`'s `drag-files =
  true` and `build-apk.sh` declare it). **Android, passed on local API 34
  and 30 emulators:** `test-input.sh` lifts a text and a file onto the app itself
  (the file read back through the provider), and `test-drag-apps.sh` puts
  androiddemo and a probe app (`.github/clip/android`, a Java drop target)
  in freeform windows (split screen on API 33, where `am task resize`
  doesn't move a freeform window's surface) and lifts both into the probe,
  which reads the file's name, type and bytes through its `ContentResolver`
  (not blocking in CI; both passed in CI on API 34, 33 and 30, the second
  three times in a row on each in a trial run, and locally on API 34, 33
  and 30). **iOS**,
  required in CI: `touchdemo`'s
  self-test asks the drag delegate for the items under its two drag sources
  and drops those items on its own drop target; an XCUITest lifts and drops
  with a real long press inside the app. A drag between two apps can't be
  scripted on the simulator (no split view from `simctl` or XCUITest).
  See [docs/drag-and-drop.md](docs/drag-and-drop.md#ios-and-android).
- ✅ iOS: following appearance changes live: `traitCollectionDidChange:` on
  the view, when the screen's `userInterfaceStyle` changes (the screen's
  traits, as UIKit flips a backgrounded app's own to snapshot it), and on
  coming back to the foreground, → `Event::ThemeChanged`; the native theme is
  rebuilt and the area around the safe area takes the new background. CI
  switches the simulator with `xcrun simctl ui ... appearance dark` while
  `touchdemo` runs and checks its theme turned dark. These steps passed in CI once the accessibility fix landed.
- 🚧 iOS: trackpad / mouse scrolling on iPad (`UIPanGestureRecognizer` with
  indirect scroll input): a pan recognizer taking only indirect scrolling
  (`allowedScrollTypesMask` continuous and discrete, iPadOS 13.4+; no touch
  types, so fingers stay the app's) → `Event::Scroll` in points with
  Started / Moved / Ended phases (natural direction), after a `PointerMoved`
  to the pointer; and pointer hover (`UIHoverGestureRecognizer`) →
  `PointerMoved` / `PointerLeft` while nothing is pressed. The step
  conversion is unit-tested on the host (`ios/pan_scroll.rs`); `touchdemo`'s
  simulator self-test reads the recognizers' settings back and scrolls the
  list through their action's code (required in CI). **Momentum:** fingers
  that lift while moving (`velocityInView:`) leave the scroll coasting as
  `ScrollPhase::Momentum` steps every ~16 ms, at `UIScrollView`'s
  normal deceleration (unit-tested in `ios/pan_scroll.rs`), stopped by a new
  scroll or a finger on the screen. **Secondary click:** an indirect
  pointer's touch with `buttonMask` secondary is `PointerButton::Right`
  (the context menu), not a touch (`UIApplicationSupportsIndirectInputEvents`,
  which `cargo-stipple` writes). **Pointer shape:** a `UIPointerInteraction`
  gives the app's cursor as the style (the I-beam over text, hidden). The
  self-test flicks the list (it must coast), secondary-clicks a row (its
  menu opens) and reads the style over the text field, through the same code
  (required in CI). Not tried with a real trackpad or
  mouse. See [docs/platforms/ios.md](docs/platforms/ios.md#trackpad-and-mouse).
- 🚧 Mobile CI depth: run the iOS features that are only implemented (timers,
  clipboard, opening URLs) on the simulator, with real `UITouch`es rather than
  the synthetic touch path, and try both platforms on physical devices before
  calling them supported. **Simulator and emulator part done:** an XCUITest
  (required) (`StippleRealTouchTests`, in the `visual-ios` job)
  drives `touchdemo` with real touches (HID events the simulator turns into
  `UITouch`es: taps, a swipe, an `XCUICoordinate` drag, a long press),
  launched with `TOUCHDEMO_SERVICES` (timer, clipboard and URL buttons, and
  labels it reads back through accessibility): an `AppHandle::every` timer
  counting up, an `after` timer and a thread's `AppHandle::update` after a
  tap, the list scrolled by a swipe (no row tapped) and back by a drag, a
  row tapped at its coordinate, a long press's context menu and its item,
  the system edit menu's Paste putting what `xcrun simctl pbcopy` copied into
  the field, *Set clip* writing the pasteboard (read back with `simctl
  pbpaste`), and *Open URL* bringing Safari to the foreground and the app
  back. All of it passed in one CI run, except the `pbpaste` read-back,
  which timed out there (now retried, and only a warning when simctl can't
  read). On Android, `examples/androiddemo/test-services.sh` (with a small
  clipboard probe app, `.github/clip/android`) checks with `adb shell input`
  touches that the timer changes visible text, the clipboard both ways with
  another app, and a URL opening in Chrome (the activity manager logs the
  `ACTION_VIEW` intent started from the app's uid and resolved to Chrome,
  whose first run is switched off); it passed on local API 34, 33 and 30
  emulators and in a CI trial run on each (three times in a row).
  **Missing:** physical devices (neither platform
  has been tried on one), and a few passing runs before the Android steps
  block.
  See [docs/platforms/ios.md](docs/platforms/ios.md#real-touches-from-xcuitest)
  and [docs/platforms/android.md](docs/platforms/android.md#running-on-an-emulator).
- ✅ Accessibility on the web (ARIA): `web/stipple.js` mirrors the
  accessibility tree in an invisible overlay of ARIA elements over the canvas
  (roles, names, `aria-selected` / `aria-expanded` / `aria-checked`), updated
  only where the tree changed; a click on an element (a screen reader's
  "activate") taps its node, and focus follows the app's and, for text fields,
  the screen reader's. The tree gained checkbox and switch roles and a
  `checked` state (`Element::checked`). CI's web selftest checks the roles and
  names, activation and `aria-checked` in headless Chrome; not yet tried with a
  real screen reader.
- ✅ Accessibility checked from outside the app, as close to a screen reader
  as CI gets (see [docs/accessibility.md](docs/accessibility.md), which says
  what each check proves):
  - **iOS**: an XCUITest bundle (an Xcode project XcodeGen generates on the
    runner, `.github/a11y/ios`) drives `touchdemo` from the test runner's
    process over the AX channel VoiceOver uses: reads the tree (button, static
    text and text field counts, the whole snapshot), checks "Row 0" has a
    frame on screen and is hittable, taps it and sees "Rows tapped" follow,
    taps the field, types "Hi" on the software keyboard's keys and reads the
    field's value. For it, a text field's element now adds the traits a
    `UITextField` reports (UIKit has no public text-entry trait), so XCUITest
    sees a `textField`. In CI the row was hittable, the tap reached the
    app and the field read back "Hi".
  - **Android**: a small accessibility service stands in for TalkBack (which
    turned out to ship on the API 33+ Google APIs images; it is now driven
    too, below)
    (`.github/a11y/android`, built with javac/d8/aapt, no Gradle), enabled with
    `settings put secure enabled_accessibility_services` as TalkBack is. From
    its own process it walks the window's nodes, moves accessibility focus
    through every node TalkBack would stop on (checking `findFocus` and the
    events after each), clicks "Tap me", sets the field's text, and tries a
    scroll action. On API 34 all 24 stops took focus and the click,
    text and scroll checks passed in CI and locally.
  - **Windows**: `.github/scripts/uia-walk.ps1` walks a running `touchdemo`
    from PowerShell's process with the .NET UI Automation client (the path
    Narrator and NVDA use): the control-view tree from the desktop root, the
    button / field / label with bounds inside the window on screen, a hit
    test, the button invoked through its Invoke pattern (the app and the tree
    follow), and the focused element after a Tab. For it the provider tree
    gained what an out-of-process client needs: the root is hosted by the
    window's provider (`UiaHostProviderFromHwnd`), bounds are screen pixels
    (they were logical client coordinates), hit testing finds the deepest
    node, buttons have the Invoke pattern (a click at the node), keyboard
    focusability and focus are reported, the tree is rebuilt only when it
    changes, and a replaced tree is kept while a client holds its elements
    (it was freed every frame under them). The walk and pattern tests
    passed in CI, including character ranges for a joined emoji and an
    accented letter.
  - **macOS**: `axprobe` (`.github/a11y/macos/axprobe.swift`) reads a running
    `touchdemo` through the AX API (`AXUIElementCreateApplication`) from its
    own process, as VoiceOver does: roles, labels, frames, the focused
    element, and an `AXPress` attempt. Reading another app needs TCC's
    accessibility permission; the step reports `AXIsProcessTrusted`, tries
    adding the probe to the system TCC database when refused (SIP is off on
    GitHub's runners), and warns rather than fails if it still can't read.
    Element frames are now in screen coordinates (they were the node's
    logical bounds). In CI the probe was trusted and `AXPress` on "Row 0"
    returned success and reached the app.
- ✅ Real screen readers driven in CI (see
  [docs/accessibility.md](docs/accessibility.md)). NVDA, VoiceOver, Orca and
  TalkBack pass in CI (NVDA after fixing its own driving: say all left the object
  navigator on "Row 10", and NVDA names the window only with the first focus
  inside it, which is now reported, not required; TalkBack after driving it
  through `uinput` devices, as it ignores `adb shell input`, and fixing a
  real bug it found: the host view reported itself focusable, so TalkBack
  read the window as one item and skipped every label). All four are
  required checks, after passing in every run since they landed:
  - **NVDA** (`screen-reader-windows`, `.github/scripts/nvda-windows.ps1`): a
    pinned release from nvaccess.org (SHA-256 checked), as a portable copy,
    with a configuration that shows no dialogs and a synth that makes no
    sound (`.github/a11y/windows/stippleSpy.py`, from the scratchpad, which
    reports its speech done so say all reads on). NVDA's log of what it says
    must name the window as it comes to the front, say "edit" when Tab
    focuses the field, read "Row 0" "button" with NVDA+B, reach "Row 0" with
    the object navigator and press it with NVDA+Enter (the app counts the
    tap). For it, a focus move now raises UIA's focus-changed event (screen
    readers follow focus through it), and the window's root, with no name of
    its own, reads as the window's title.
  - **VoiceOver** (`visual-macos`, `.github/scripts/voiceover-macos.sh`):
    AppleScript control enabled by hand (VoiceOver's defaults, the
    `.VoiceOverAppleScriptEnabled` file, TCC rows for Apple Events),
    VoiceOver started, its cursor moved through `touchdemo` until it speaks
    "Row 0" as a button, and `perform action` (VO-Space) must press it. For
    it, the elements of buttons and the other controls a click activates
    answer `AXPress` (`accessibilityPerformPress`, a click at the element);
    `axprobe` now checks the action (required).
  - **TalkBack** (`visual-android`, API 34,
    `.github/a11y/android/test-talkback.sh`): the Google APIs images ship
    TalkBack from API 33 on. It is turned on beside the probe service (which
    then only watches the app's events); its focus, moved with its keyboard
    commands or swipes, must reach "Tap me", and its click the app.
  - Orca: see the Linux item below. Not tried: Narrator, JAWS, VoiceOver
    on iOS.
- ✅ Accessibility on Linux for real: X11 and Wayland windows hand their
  tree to `stipple::platform::atspi`, whose helper thread finds the
  accessibility bus (`$AT_SPI_BUS_ADDRESS` or `org.a11y.Bus.GetAddress`;
  without one it quietly does nothing), registers with the registry
  (`Socket.Embed`) and answers from the latest tree: the app's root with
  `Application` and the frames as children, and per node `Accessible`,
  `Component` (extents in screen/window/parent coordinates, hit testing,
  `GrabFocus`), `Action` (a "click" at the node's middle, delivered on the UI
  thread through the wake), `Text`, `EditableText` and `Value`. Tree swaps
  raise name, text, state, children and focus events (`state-changed:focused`
  and `focus:`), and window activation `window:activate`. CI's `a11y-dbus`
  job runs `touchdemo` under Xvfb in a private session bus and checks it from
  a pyatspi client (`.github/scripts/atspi-walk.py`): the app among the
  registry's applications, its tree, extents and hit test, the button's
  action reaching the app, the focus events after Tab and an edit through
  `EditableText` (passes locally; required). The same walk under sway and
  Orca speaking the focused entry (`orca-linux.sh`, from Orca's debug log)
  run there too, pass in CI and are required.
- ✅ AT-SPI bridge depth: a text field's tree node carries its caret and
  selection (`AccessNode::caret` / `text_selection`, from the field's
  editable text), read through `Text.CaretOffset`, `GetNSelections` and
  `GetSelection`, and moved by `SetCaretOffset`, `SetSelection`,
  `AddSelection` and `RemoveSelection` (delivered as the new
  `Ime::SetSelection` → `KeyInput::SetSelection`, which `EditBuffer`
  applies); swaps raise `object:text-caret-moved` and
  `object:text-selection-changed`. `GetRelationSet` gives labelled-by /
  label-for between a control and its caption, declared with the new
  `Element::labelled_by(id)` and `Element::a11y_id(id)`. The bridge watches
  `NameOwnerChanged` for `org.a11y.atspi.Registry` and embeds the app again
  when the registry restarts (not twice with the same one), and reconnects
  and re-registers when the accessibility bus itself goes away and comes
  back. The `a11y-dbus` walks (X11 and sway, required) check the caret, a
  selection set from outside, the relations, and that the app is found again
  after `at-spi2-registryd` is restarted; a separate step (required) restarts
  `at-spi-bus-launcher`. All pass locally under Xvfb (sway not tried
  locally) and in CI. (The X root window's `AT_SPI_BUS`,
  the other relations and the other desktops' bridges: see the next items.)
- ✅ Accessibility depth found by the out-of-process checks and the screen
  readers. **Scrolling:** a scroll container's node says where it is
  scrolled (`AccessNode::scroll`, an `AccessScroll`: offset, range, viewport,
  axis; a list, tree or table takes its body's), and every bridge scrolls it
  the same way, a wheel at its middle (`platform::access`'s shared
  actions): UIA's Scroll pattern on a Pane (and ScrollItem on what it
  holds), an `AXScrollArea` with a settable `AXScrollBar` (macOS; no
  `AXScrollToVisible`), `accessibilityScroll:` with "Page N of M"
  (iOS), `ACTION_SCROLL_FORWARD`/`BACKWARD` on any overflowing container,
  offered only where it can go, and `TYPE_VIEW_SCROLLED` (Android), a scroll
  pane with scroll actions, a settable `Value` and `Component.ScrollTo`
  (AT-SPI), and focus moving to a control scrolled out of view bringing it
  back (web). **UIA:** Value, Toggle, Selection / SelectionItem,
  ExpandCollapse, Scroll / ScrollItem and Text (`ITextRangeProvider`
  ranges by character, word, line and document: GetText, Select, Move,
  MoveEndpointByUnit / ByRange, Compare, FindText, GetBoundingRectangles)
  patterns, each with a hand-written vtable, and property-changed (name,
  value, toggle, expand, selection, scroll), structure-changed and
  ElementSelected events on tree swaps; COM-free logic in
  `platform::uia_logic`. **macOS:** fields' `AXValue` (settable),
  `AXSelectedTextRange` (settable), `AXNumberOfCharacters`,
  `AXInsertionPointLineNumber`; checkboxes as `AXCheckBox` with a 0/1 value;
  value, selection, expansion and layout notifications on tree swaps.
  **Toasts:** announced by UIA (`UiaRaiseNotificationEvent`) and AT-SPI
  (`object:announcement` from a polite live-region notification). Unit
  tests for the shared actions and tree changes, the UIA and AX logic, the
  AT-SPI interfaces and events, and App tests scrolling through the bridges'
  events; `touchdemo` gets a "Remember" checkbox and a toast on desktops.
  The AT-SPI depth checks passed under Xvfb in CI (scroll panes, ScrollTo,
  the check box and the announcement). They are advisory and don't run
  under sway. On macOS, `axprobe --depth` passed and is required when
  macOS grants AX access. On Windows, `uia-patterns.ps1` and
  `uiademo --patterns` passed and are required. NVDA and Orca report
  whether they speak the toast. See the range values item below for UIA
  text attributes, text events, RangeValue, Grid / Table and `LabeledBy`.
- ✅ Relations, the accessibility bus from the X root window, and acting on
  what's scrolled out of view. **Model:** `Element::controls(id)` (the new
  `AccessNode::controls`: a `select` and a `combo_box` control their open
  list, a `TabBar` with a `panel(id)` its panel) and `Element::a11y_level`
  (`AccessNode::level`, which `tree` sets on its rows);
  `platform::access::relations` works out, for every bridge, labelled-by /
  label-for, controller-for / controlled-by, member-of (radio buttons side
  by side: `radio`s, `choice_chips`) and node-child-of / node-parent-of (a
  flat tree's parent item, by level; a nested one's by place). **AT-SPI:**
  all of them in `GetRelationSet`, a tree item's `level` attribute; the bus
  is looked for as `libatspi` does: `$AT_SPI_BUS_ADDRESS`, the X root
  window's `AT_SPI_BUS` (read by the X11 backend at connection and on
  change), then the session bus, each tried until one connects. **UIA:**
  `ControllerFor`, a tree item's `Level` (caret and selection were there
  already: the Text pattern's `GetSelection` and range `Select`). **macOS:**
  `AXTitleUIElement` / `AXServesAsTitleForUIElements`, `AXLinkedUIElements`,
  outline rows' `AXDisclosureLevel` / `AXDisclosedByRow` /
  `AXDisclosedRows`, and static text's `AXValue`, `AXNumberOfCharacters`
  and selected range. **Web:** `aria-controls`, `aria-level`.
  **Out of view:** `platform::access::reveal` scrolls every container on
  the way to a node (outermost first, the wheel kept off inner containers
  scrolling the same way) and gives where its middle lands; every
  activation and focus goes through it (AT-SPI's click and `GrabFocus`,
  UIA's Invoke / Toggle / SelectionItem / ExpandCollapse, `AXPress` on
  Stipple's elements, Android's click, focus and select plus the new
  `ACTION_SHOW_ON_SCREEN`, the web overlay's click), so a click on an item
  scrolled out of its list lands on it. App tests
  (`src/a11y_relations_tests.rs`) and unit tests; the AT-SPI walks
  (`atspi-relations.sh` on `widgetsdemo` and `mediabrowser`,
  `atspi-x11-bus.sh`, and the depth walk's "Row 2" now clicked while out of
  view) pass locally under Xvfb and in CI; the relations and root window
  steps are required, the depth walk doesn't fail the job yet.
  `uiademo --relations` passes in CI and is required. `axprobe --links`
  (non-blocking) passed on macOS in CI. It read the "Note" caption and
  the counter text, then pressed Row 20 outside the viewport and saw it
  move into view. Left: `AXScrollToVisible` still can't be added (see
  above). (iOS's activation out of view: done, see the iOS item below.)
- ✅ Keyboard focus for buttons and the other controls a tap activates
  (`core::tab_focus`): an `on_tap` element whose role is a button, checkbox,
  switch, tab, select, list or tree item, row, cell or column header (not a
  menu item, nor a control inside another focusable) joins the Tab order in
  tree order; Shift+Tab goes back (X11 now maps ISO_Left_Tab to Tab); a
  modal overlay keeps Tab inside it; Enter or Space presses the focused one
  as a tap at its middle; the focus ring stands off its edge; a click doesn't
  focus it, so pointer users see no stray ring. Its focus id comes from its
  tap handler's, so fields' ids don't shift. The focus reaches UIA, AT-SPI
  and Android as a field's does; macOS now marks the focused element
  `AXFocused`, answers `accessibilityFocusedUIElement` and posts
  `AXFocusedUIElementChanged`. App tests; CI on X11 (`visual-x11`: Tab, Space,
  Return, Shift+Tab into `touchdemo` and AT-SPI focus events). CI also
  confirmed "Row 0" activation with Space under Orca, macOS VoiceOver
  and NVDA, and with Enter under NVDA.
- ✅ Range values, tables, captions and text attributes for screen readers:
  `AccessNode::range` (an `AccessRange`: value, min, max, step; declared by
  `slider`, `progress_bar`, now `Role::ProgressBar`, and `number_input`,
  or `Element::a11y_range`), `AccessNode::table` and `AccessNode::cell` (a
  table's size with all its rows, and each row's and cell's place; a
  virtualized `widgets::table` declares them with `Element::a11y_table` and
  `a11y_row`), `AccessNode::font` (family, size, weight, italic), and a
  caption on a widget's wrapper handed to the control inside. Every bridge
  sets a slider by pressing it at the value's place and a spin button by
  typing the number (`platform::access`). **Linux:** AT-SPI `Value` on
  sliders, progress bars and spin buttons (settable, with value-change
  events), `Table` and `TableCell`. **Windows:** RangeValue, Grid,
  GridItem, Table and TableItem patterns (`platform/uia/grid.rs`),
  `LabeledBy`, text attributes (font name, size, weight, italic, read-only;
  `FindAttribute`), `TextChanged` and `TextSelectionChanged` events.
  **macOS:** `AXValue` / `AXMinValue` / `AXMaxValue` /
  `AXValueDescription`, a slider's `AXIncrement` / `AXDecrement` and
  settable value, `AXRowCount`, `AXColumnCount`, `AXRows`,
  `AXColumnHeaderUIElements`, a row's `AXIndex`, a cell's index ranges.
  **iOS:** a slider is adjustable, values as words. **Android:**
  `RangeInfo`, `ACTION_SET_PROGRESS` and scroll forward / backward on a
  slider, `TYPE_VIEW_SELECTED`, `CollectionInfo` / `CollectionItemInfo`,
  `setLabeledBy`. **Web:** `aria-value*`, `aria-rowcount` / `rowindex` /
  `colindex`, `aria-labelledby`. App tests (`src/a11y_range_tests.rs`), unit
  tests for each bridge's logic, `uiademo --patterns` (required step).
  CI, required: the AT-SPI walk with `ATSPI_WALK_RANGES=1`,
  `uia-ranges.ps1`, `axprobe --ranges` (macOS; iOS build-checked) and the
  Android probe's slider checks (all passing on the runners), on `touchdemo` with `TOUCHDEMO_RANGES` and
  `androiddemo`'s new slider. Left: setting a value from the web's ARIA overlay.
  (Text attribute runs: see the text attribute runs item below.)
  (Tables and captions on iOS: done, see the iOS item below.)
  (Positions in a set: see the next item.)
- ✅ iOS data tables, captions, and acting on what's scrolled out of view.
  A table's element is a `UIAccessibilityContainerDataTable`
  (`accessibilityContainerType` data table): it vends its cells' elements
  (the view vends the rest), says its row and column counts (all its rows),
  gives the cell at a row and column and a column's header; its cells
  (`UIAccessibilityContainerDataTableCell`) give their row and column
  ranges. A control labelled by a caption has the caption in its label (a
  field's or an unnamed control's is the caption). `accessibilityActivate`
  goes through `platform::access::reveal` (the containers scrolled by a
  wheel, then the tap where the node then is), and
  `accessibilityElementDidBecomeFocused` scrolls the element into view.
  The UIKit-free logic is unit-tested (`ios/a11y_tree.rs`); CI
  (non-blocking): an XCUITest (`StippleTableTests`) finds the table, its
  cells and the "Level" field from outside the app, `touchdemo` logs the
  data table as read through objc dispatch, and its self-test activates a
  row out of the list's view. `accessibilityScroll:` still scrolls a page.
- ✅ Items' positions in their set, the "3 of 12" a screen reader reads:
  `Element::a11y_position(index, count)` (`AccessNode::position`, an
  `AccessPosition`), which `virtual_list` declares on its rows (their
  place among all of them, not just the built ones) and `tree` on its rows
  (among their parent's children); `platform::access::position` works out
  every item's place once for all the bridges (`A11yNode::set_position`):
  the declared one, else a radio button's in its group, a flat tree item's
  among its level's items under its parent, any other list item's, tab's,
  menu item's or tree item's among its container's. **Linux:** the
  `posinset` / `setsize` attributes (with a tree item's `level`).
  **Windows:** `PositionInSet` / `SizeOfSet`. **Android:** a list's
  `CollectionInfo` and its items' `CollectionItemInfo`. **Web:**
  `aria-posinset` / `aria-setsize`. macOS and iOS have no such attribute
  (a tree item's level is macOS's `AXDisclosureLevel`). Unit and App tests;
  CI (non-blocking): the AT-SPI relations walk's `places` checks on
  `widgetsdemo` and `mediabrowser` (passing locally under Xvfb),
  `uiademo --positions`, the web selftest's note of a menu item's
  `aria-posinset`, the Android probe's note of `androiddemo`'s list.
- ✅ Text attribute runs for screen readers: rich text varies within one
  node. `AccessNode::text_runs()` returns its `AccessTextRun`s: a byte range
  of the name with its font, underline, strikethrough, colors, link and
  language. They come from `Element::rich_text`'s spans (an inline image
  reads as its alt text), the rich editor's marks and links, and a text
  view's highlighted matches on screen (`Element::a11y_text_lines`). Spans
  gained `SpanStyle::link` and `SpanStyle::language`. The runs are built
  only when a bridge asks: the tree shares the laid-out spans, and trees
  still compare equal frame to frame.
  - **Windows:** `GetAttributeValue` returns each run's value or
    `UIA_MixedAttributeValue`, for underline, strikethrough, the colors
    and `Culture` as well as the font. `FindAttribute` works by run, and
    so does the `Format` unit.
  - **Linux:** AT-SPI `GetAttributeRun`, `GetAttributes`,
    `GetAttributeValue` and `GetDefaultAttributes` / `GetDefaultAttributeSet`,
    with the GTK names.
  - **macOS:** `AXAttributedStringForRange` (`AXFont`, colors,
    `AXUnderline`, `AXStrikethrough`, `AXLink`, `AXLanguage`).
  - **iOS:** the attributed label and value carry the speech language.
  - **Android:** the node's text as a `SpannableString` with `StyleSpan`,
    `URLSpan`, `LocaleSpan` and color, size and decoration spans.
  - **Web:** markup in the ARIA overlay.

  App tests (`src/a11y_runs_tests.rs`) and unit tests per bridge. The CI
  checks are non-blocking for now: the AT-SPI walk (passing locally),
  `uiademo --patterns` and `uia-ranges.ps1`, `axprobe --ranges`, the
  Android probe and the web selftest, on `touchdemo`'s "Rich bold link
  bonjour", `androiddemo`'s and `webdemo`'s rich captions. iOS is
  build-checked. Left: AT-SPI `Hypertext` / `Hyperlink` and UIA's `Link`
  attribute, spelling errors (once there is a spell checker), and plain
  text's own decoration and color in its run.
- ⬜ Try the real screen readers: VoiceOver (macOS and iOS), TalkBack,
  Narrator / NVDA, Orca, by a person, on each platform.
- ✅ Images on the GPU path, so OS-drawn controls render under `App::render_with`;
  and with them the rest of the scene, so the GL scene renderer no longer falls
  back to the CPU for transforms, opacity, paths or canvases.
  `stipple::gpu::render_scene_scaled(scene, background, scale)` walks the
  scene's node tree in paint order into device-space operations
  (`src/gpu/ops.rs`, backend-neutral) that GLES2 executes on a persistent
  context: upright boxes through an analytic-coverage shader; every other fill
  and stroke flattened and stroked as `oxideav-raster` does, then filled by
  stencil-and-cover with 4×4 supersampled coverage; bitmaps as textured quads
  whose textures are cached by the image's `Arc` (uploaded once, freed when
  the image is dropped or unused for 120 frames; images stay `Pixmap`s, so the
  oxideav conversions are unchanged); text from the scene's own glyph outlines,
  each glyph rasterized once per size, color, transform and sub-pixel position
  and kept across frames; layers with group opacity in pooled offscreen
  targets; clips as scissors or stencil polygons; canvases painted for the
  part on screen. Only gradients, soft masks and concave clips are rasterized
  on the CPU, for their own bounds. The scale is now honored (it rendered at
  1x before), and text follows the scene's fonts and bidi. Unit tests render
  boxes, paths, images, clips, layers, text, a canvas and an app (through
  `App::render_with`) both ways at scales 1–2 and compare them: under 0.25 of
  255 mean difference per channel on Mesa's llvmpipe and on an NVIDIA GPU;
  CI's GPU job runs them on llvmpipe (`STIPPLE_REQUIRE_GPU`). Linux has no
  OS-drawn controls, so those are covered as ordinary images. Not done: the
  other GPU backends (Vulkan, D3D11, Metal, WebGPU) executing the same
  operations, presenting without the read-back, and a glyph atlas. See
  [docs/gpu.md](docs/gpu.md).
- ✅ The web's exports in the library: `stipple::web_app!(app)` generates them,
  and `web/stipple.js` is the whole page side, so a web app provides only its
  `App`. `App::run` on the web keeps the handler and returns; the page drives
  it from DOM events.
- ✅ High-DPI on the web: `devicePixelRatio` is the scale factor, the canvas's
  backing store is its CSS size times it, and size and ratio changes re-render.
  CI runs the web selftest at a ratio of 2.
- ✅ The web: IME and dead keys, following `prefers-color-scheme`, and more
  than one app per page. Keyboard focus is a hidden `<textarea>` placed at the
  caret: composition events become `Ime::Preedit` / `Ime::Commit`, and `input`
  events carry dead-key characters, while `keydown` keeps named keys and
  shortcuts. `Theme::native()` follows `prefers-color-scheme` and its `change`
  event (`Event::ThemeChanged`), with the CSS `AccentColor` where the browser
  has one. Each `start` instantiates the module afresh, so canvases run apps
  side by side (`examples/webdemo/multi.html`). CI's selftest checks
  composition and a dead key with synthetic events, runs once with a dark and
  once with a light scheme (a live switch is simulated through the same export
  the `change` listener calls), and starts a second app on the page; no real
  IME was run.
- ✅ Localization on every platform (#47): the languages, the clock and the
  first weekday from each OS, followed while the app runs (Android declares
  `locale|layoutDirection` in `configChanges`; iOS restarts the app for a new
  language and posts `NSCurrentLocaleDidChangeNotification` for the region
  and the clock). _The web reads `navigator.languages` and `Intl` through
  `stipple.js`; Android reads `LocaleList`, `DateFormat.is24HourFormat` and
  `Calendar` over JNI. Compile-checked on iOS, Android, Windows and the web._

### Phase 8 — A rich, animated, reactive UI
*Goal: interfaces that respond to everything the user does, with motion, and
without hand-written frame bookkeeping in every view. Example: a drop area that
grows and glows while a file is dragged over it, tints red when the payload
isn't accepted, and springs back when the drag leaves or the file lands.*

Today a view can animate, but only by sampling `Tween` / `Spring` at
`Cx::frame_time()` itself and calling `Cx::request_frame()`; only hover and
press highlights animate on their own. Phase 8 makes motion and state-driven
styling part of the toolkit.

- ✅ Interaction states as values a view can read and style from: hovered,
  pressed, focused, focus-visible, disabled, selected, dragged, and drag-over
  (with whether the payload is accepted), per element, through `Cx` and as
  per-state style overrides (`.hovered(|e| …)`, `.drag_over(|e| …)`).
  *`Interaction` (a set of states); `Cx::interaction(key)` for keyed elements;
  `.hovered` / `.pressed` / `.focused` / `.focus_visible` / `.dragged` /
  `.drag_over` / `.drag_refused` and `.when(states, f)` overrides (fill,
  radius, border, padding, fixed size, text color, cursor, opacity,
  transform), resolved when the
  tree is lowered for layout; `Element::key` for identity (else the tree
  path); `.disabled(bool)` (look only: handlers still run) and `.selected`.
  States come from the frame on screen and are recomputed on pointer, button,
  focus and drag events; the app rebuilds only when a state some element (or
  the view, through `Cx`) uses changed. Focus and drag states count elements
  inside; `focused` is focus-within. The pointer leaving the window (reported
  by every backend) ends the hover. See `docs/animation.md`.*
- ✅ Implicit transitions: an element's animatable properties (colors, opacity,
  corner radius, border, shadow, padding, size, transform) declare a
  `Transition` (duration and easing, or a spring), and changing them between
  builds animates instead of jumping. The App keeps the in-flight values by
  element identity and asks for frames only while something moves.
  *`.transition(Transition::ease / tween / spring)` and
  `.transition_for(AnimProp, …)`; `AnimProp` covers fill, border (color and
  width), radius, padding, fixed width/height (between fixed sizes only), text
  color, opacity and transform; fills and borders fade in and out. Retargeting
  continues from the current value and velocity (each property is an
  `anim::Animated`, a `Transition` wraps a `Motion`, so reduced motion applies). Unit-tested at
  fixed frame times; `dropdemo`'s zones use `.drag_over` + transitions. No
  shadows yet (the scene has none); a property is added by an `AnimProp`
  variant in `src/core/transition.rs`.*
- ✅ Transforms and opacity in the scene: scale, rotate and translate about an
  origin, and group opacity, for any element and its subtree, with hit-testing
  that follows the transform. `Element::transform(Transform)` and
  `Element::opacity(f32)` lower to `Scene::push_layer` (an oxideav group with
  a transform and an offscreen-composited opacity on the CPU path); every
  pointer query maps through the inverse transforms, handlers get positions in
  the element's own space, the hover/focus/drop overlays and damage follow the
  transform, and text renders from outlines under scale and rotation.
  `transformdemo` shows it. Not covered: transformed embedded-viewport
  content (moved only), the IME preedit underline and caret rect, skew/3D, and
  transformed bounds in the accessibility tree. See
  [docs/transforms.md](docs/transforms.md).
- ✅ Enter and exit transitions for keyed elements (fade, slide, scale), so
  appearing and disappearing items animate; exiting elements stay drawn until
  their transition ends.
  *`.enter(Effect)` / `.exit(Effect)` / `.appear(Effect)`; `Effect::fade`,
  `slide`, `scale`, `custom(opacity, transform)`, combined with `.and` and
  timed with `.transition(Transition)`. Enter plays when an element appears
  after the window's first frame. An element that leaves is kept as a ghost
  (the last drawn copy, without handlers, keys or semantics: no hover, clicks,
  focus or accessibility node, and no room in the layout) under its old
  parent at its old index and place until its exit ends; built again
  meanwhile, it turns round from where it is. Applied on the laid-out tree as
  a transform and opacity around the element's own (`src/core/presence.rs`),
  on `Animated` values, so reduced motion snaps (no ghost at all).
  Unit-tested at fixed frame times (mid-way, ghost drawn then dropped, coming
  back, reduced motion) and through `App` (clicks pass the ghost);
  `examples/listmotion --selftest` in CI, and on X11 CI screenshots
  `listmotion --demo` mid-flight and checks it then rests with no CPU use.
  See [docs/animation.md](docs/animation.md#enter-exit-and-layout-animations).*
- ✅ Layout animations: when an element's position or size changes because the
  layout did (a list reordering, a panel opening), it moves there smoothly.
  *`.animate_layout(Transition)` (position and size, the size by scaling) and
  `.animate_position(Transition)` (position only), FLIP-style: each frame
  compares the element's laid-out box with the last one's and draws it
  translated (and scaled) back to where it was, animating to none.
  Measured from the nearest layout-animated ancestor, else the scroll
  container's content, else the window, so nested elements don't move twice,
  scrolling doesn't animate and a window resize snaps. Retargets mid-flight
  from the current place and velocity. Unit-tested (reorder mid-flight,
  retarget, size, scroll and resize, reduced motion); `listmotion` shows it.
  Not covered: a moving element is drawn in its new tree order (it can pass
  under its siblings), and a size change scales content rather than
  re-laying it out.*
- ✅ Interruptible, velocity-preserving animations: a new target mid-flight
  continues from the current value and speed; gestures (drags, flings, touch
  scrolling) can drive an animation directly and hand off to a spring on
  release. `anim::Animated<T>` retargets (`animate_to` / `spring_to` /
  `tween_to`) from the current value and velocity — springs take it as is,
  tweens blend it in with a correction that fades out — and takes gestures
  (`drag_to`, then `release` / `release_with_velocity` into a spring or
  tween, or `fling` into a friction `Decay`). Generic over the
  `Animatable` trait (`f64`, `Color` in premultiplied sRGB, `Point`,
  `Vec2`, `Size`, `Rect`, `Insets`, `[f64; N]`, tuples; open to other
  types); `Tween` and `Spring` are generic too, `Spring` in closed form with
  `SpringParams` presets. `Cx::animate` reads one at the frame time and asks
  for frames only while it moves. A touch scroll's fling is that `Decay`
  too (`core::touch` samples one from the release, so the distance doesn't
  depend on the frame rate; unit-tested at 30, 60 and 120 Hz and with a late
  frame), and the built-in widgets use it (below).
- ✅ Keyframes and sequences/staggers for richer effects (a shake on invalid
  input, a pulsing drop target, staggered list entrance). Every animation is a
  pure `Animation` (`sample(t)`, `velocity(t)`, `is_finished(t)`):
  `Keyframes` with per-segment easing, `.delay`, `.repeat(n)` /
  `.repeat_forever()` / `.alternate()`, `.then` sequences, tuples as
  parallel groups, `stagger` / `stagger_within`, CSS `cubic-bezier` easing
  with named curves, and the `shake`, `pulse` and `entrance` effects.
  `Cx::play` drives one from a start time. `examples/motiondemo` shows them,
  checked at fixed times by `--selftest`; see
  [docs/animation.md](docs/animation.md).
- ✅ Finer-grained reactivity: derived/memoized values and subtrees that rebuild
  only when their inputs change, so large animated UIs stay cheap; damage
  limited to what actually moved.
  *`Cx::memo(key, deps, |cx| …)` keeps a subtree while its deps hash the
  same, with the handlers it registered carried over under the same ids
  (reused only where its ids come out the same, so captured ids never go
  stale), what it read through `Cx` (interaction and drop states, scroll
  offsets, window info), the theme and window size tracked as inputs, and
  its last layout reused while it lowers to the same elements;
  `Cx::derive(key, deps, || value)` caches values. Frames where only
  transitions of looks (colors, radius, opacity, transforms) or highlight
  fades move skip the view and the layout: the in-flight values are written
  on the tree on screen and only the moved elements' old and new extents are
  damaged (`src/app_frame.rs`). Scenes leave out what is outside the window
  or a clip. A frame of a 500-row list with one tile moving by a transition
  went from ~4.4 ms to ~0.16 ms, one whose view turns a spinner itself from
  ~5 ms to ~0.8–0.9 ms (`bench_a_large_list_with_one_moving_element`).
  Unit- and App-tested. Not covered: built frames still walk (clone, lower,
  diff, copy) the whole tree, a memoized subtree whose ids moved is built
  again rather than renumbered, and enter/exit/layout animations, flings
  and size or padding transitions still build every frame. See
  [docs/performance.md](docs/performance.md).*
- ✅ Theme changes that cross-fade (also listed under 7a): when the theme views
  see changes (the system's look under `Theme::native()`, or the new
  `App::theme_with` deriving it from the state), the App blends the new frame
  over the one that was on screen for 200 ms (`core::THEME_FADE`), asking for
  frames only meanwhile and re-blending without rasterizing when the view is
  unchanged. It works on finished pixels, so a GPU renderer set with
  `App::render_with` fades too. Unit-tested at fixed frame times (the blend,
  restarts, resizes) and through `App::render_frame`; `webdemo`'s selftest
  checks in headless Chrome that a scheme change animates. Seen nowhere else
  in CI, which can't switch the system's look.
- ✅ Respect the OS reduced-motion setting: Windows (`SPI_GETCLIENTAREAANIMATION`,
  followed through `WM_SETTINGCHANGE`), macOS (`NSWorkspace`'s
  `accessibilityDisplayShouldReduceMotion` and its change notification), iOS
  (`UIAccessibilityIsReduceMotionEnabled` and its notification), Android
  (`animator_duration_scale` over JNI, read again on resume), Linux (GNOME's
  `enable-animations` or KDE's `AnimationDurationFactor` through the desktop
  portal, followed through `SettingChanged`; GTK's `settings.ini` without a
  portal) and the web (`prefers-reduced-motion` and its `change` event).
  `anim::motion_scale()` / `anim::motion_duration()` scale durations (0 when
  reduced, Android's own scale otherwise), `anim::reduced_motion()` and
  `Cx::reduced_motion()` ask, and `anim::set_reduced_motion` overrides it for
  apps and tests. `Animated`/`Motion` honor it centrally (tweens scale,
  springs, flings and played effects snap). Under it, highlight and drop fades
  and theme changes snap,
  touch scrolling doesn't fling, and the spinner turns at half speed. CI checks
  the web in headless Chrome with `--force-prefers-reduced-motion` (the app sees
  it and a theme change snaps); the shared behavior is unit-tested; the
  desktop and mobile readers are only build-checked, as CI can't switch the
  setting.
- ✅ Built-in widgets use all of this: drop areas, buttons, switches,
  checkboxes, tabs, menus, toasts, dialogs and disclosure triangles animate by
  default under every theme (and natively-matched curves under
  `Theme::native()`).
  *Per-theme motion tokens (`Theme::motion`, a `MotionTokens`: `state`,
  `press`/`press_scale`, `toggle`, `indicator`, `popup`, `dialog`, `toast_*`,
  `disclosure`), with presets `standard()` (the light/dark themes),
  `material()` (Material 3 themes, Android), `fluent()` (Windows), `macos()`,
  `ios()` and `adwaita()` (Linux) that `Theme::native()` picks per platform,
  their sources documented. Buttons fade their hover/press looks and shrink
  slightly (standard only); switches slide their thumb and fade the track;
  check marks and radio dots pop in; segmented `tabs` slide their accent
  fill to the new tab (a keyed, layout-animated indicator in a layer between
  the fills and the labels, through the new `Element::layers`) and fade the
  rest; the tab bar's accent strip slides between tabs; select lists, drawn
  menus, `open_menu` and the tab bar's list grow in and fade/shrink back out
  (`popup_exit`); tooltips fade in and out; toasts slide in, fade back out
  (kept drawn while leaving) and glide into place; the drawn message box and
  `open_dialog` scale in and back out with their scrim (`dialog_exit`); tree
  disclosure triangles turn; the app's drop-target highlight fades with the
  drag-over level. All through state overrides + transitions, `Animated`,
  transforms and opacity, and the core's enter, exit and layout animations:
  an overlay's content with an exit effect is kept as a ghost over the
  window after the view stops declaring it (under a node holding the
  window's layers; overlays are identified per kind of anchor, so one
  closing doesn't rename the others), taking no clicks, focus, hover or
  screen-reader attention while it leaves, and a modal's scrim fades with
  it; reduced motion snaps all of it. Nothing changes at rest (layouts and
  pixels are identical; checked under Xvfb against the previous build for
  `widgetsdemo`, `sessionsdemo`, `tabsdemo`, `bididemo`, `material3demo` and
  `themegallery`) and what's open in a widget's first build doesn't animate
  in. Unit-tested at fixed frame times (`widgets::motion_tests`,
  `core::presence`), with App-level tests that a closing select list and a
  closing dialog's scrim let clicks through and that the sliding tab
  indicator, presented through damage regions only, leaves no stale pixels
  (which caught borders' anti-aliased edges missing from the damage). A
  modal's scrim also fades in, on its dialog's enter motion (the drawn
  message box now comes in through the core's enter animation too, keyed by
  box, so the next one comes in as the last leaves); at rest the frames are
  identical (checked under Xvfb against the previous build with
  `sessionsdemo`'s message box and `overlaydemo`'s dialog open). Controls the
  OS draws under `Theme::native()` cross-fade from the old state's picture to
  the new one (`core::native_fade`: hover, press and focus on `state`, a
  check, radio or switch flipping on `toggle`; slider values and dark-mode
  switches snap), unit-tested only, as CI can't hover native controls on
  Windows or macOS. See [docs/widgets.md](docs/widgets.md#motion).*
- **Exit criteria:** a showcase example (drop area, animated list, interactive
  controls) whose animations are unit-tested at fixed frame times, with CI
  screenshots of mid-transition frames on the desktops and the web, and no CPU
  use once everything is at rest.

### Phase 9 — 2D games
*Goal: a 2D game (an arcade game, a puzzle, a pixel-art platformer, a card
game) can be written on Stipple alone: the game world drawn into a canvas at the
display's rate, read from the keyboard, mouse, touch and gamepads, with sound,
and its menus, settings, HUD and pause screen built from Stipple's widgets under
the game's own theme.*

What's there already: `Element::canvas` with damage-tracked repaints and
`draw_image`, the display-driven frame clock (`request_frame`, `frame_time`),
raw key events with physical codes, full pointer and touch events, fullscreen
and a hidden cursor, layers and overlays, `page_stack`, themes, lifecycle and
saved state, and oxideav's decoders for WAV, Vorbis, MP3, FLAC and Opus. What a
game needs on top:

#### 9a — The game loop
- ✅ A per-frame update that runs at the display's rate while the game plays,
  with the time since the last frame, and doesn't rebuild the view (only the
  canvas repaints, and the HUD when the state it shows changed).
  *`App::on_frame` / `App::game_loop(GameLoop)` (`src/game/`): the update
  gets a `Frame` (time, capped `dt`, input, stats) and says what changed,
  `frame.repaint(canvas)` or `frame.rebuild()`. It runs when the frame clock
  delivers a frame it asked for, before the window presents; canvas-only
  frames don't build or lay out the view (App-tested through the event
  handler; `gameloop --selftest` presents 118 of 121 frames without a
  build). See [docs/games.md](docs/games.md).*
- ✅ A fixed-timestep helper (an accumulator: N updates of a fixed `dt`, then an
  interpolation factor for drawing), so physics doesn't depend on the refresh
  rate.
  *`game::FixedStep`: `advance(dt)` → steps, `alpha()`, a catch-up cap
  (`max_steps`) that drops the excess. Unit-tested.*
- ✅ Pausing: the loop stops when the window is hidden, minimized or the app is
  backgrounded, and on demand; it resumes without a giant `dt`.
  *`GameLoop::paused_when(|s| …)`, every window minimized, the app in the
  background, and optionally `pause_when_unfocused`; paused, it asks for no
  frames. The first frame back gets one refresh interval, and presses made
  while paused are dropped. App-tested. A window hidden behind others pauses
  it too where the platform reports that (`Event::Occluded`: macOS, X11
  without a compositing manager, a Direct3D 11 swap chain; Phase 6a).*
- ✅ Frame stats a game can show (fps, update and render times).
  *`Frame::stats()` → `LoopStats` (fps, frame, update and present times over
  half a second); the render time is the process's present time, all
  windows together.*

#### 9b — Input for games
- ✅ Polled input state: which keys (by physical code) and mouse buttons are
  held, presses and releases since the last update, pointer position and
  motion, wheel; reset when the window loses focus so no key sticks.
  *`game::InputState`, fed from every window event before it is routed, and
  read as `Frame::input()`: held keys by physical and logical key, latched
  edges (a tap between two frames is seen), pointer, motion, wheel; focus
  loss releases everything. `PhysicalKey` constants for common keys.
  Unit- and App-tested.*
- ✅ Actions: named actions bound to keys, mouse buttons, gamepad buttons and
  axes (with dead zones), queried per update (`pressed`, `held`, `released`,
  `value`); bindings that can be listed, changed and saved.
  *`game::Actions<A>` over a `#[non_exhaustive]` `Binding` (`Key`,
  `MouseButton`, `KeyAxis`, `GamepadButton`, `GamepadAxis` with a dead zone
  and a whole or half axis), `axis2`, `stick` (radial dead zone), rebinding
  (`rebind`, `unbind`, `bound_to`, `Binding::capture` for "press a key…",
  pad buttons and axes too), and a line-per-action text form (`to_text` /
  `load_text`: `Pad:South`, `PadAxis:LeftX+@0.5`). `InputState` follows
  every pad (any-pad queries) and adds up locked-pointer motion.
  Unit- and App-tested.*
- ✅ Pointer lock: relative mouse motion with the cursor hidden and held in
  place (macOS `CGAssociateMouseAndMouseCursorPosition`, Windows raw input +
  `ClipCursor`, X11 a pointer grab and warp, Wayland
  `zwp_pointer_constraints_v1` + `zwp_relative_pointer_manager_v1`, the web's
  `requestPointerLock`), released on Escape and focus loss.
  *`AppHandle::set_pointer_lock`, `PointerEventKind::Motion` with `movement`
  (`Event::PointerDelta`), `App::on_pointer_lock` / `Cx::pointer_locked`;
  released on focus loss (Escape only on the web, the browser's rule);
  refused on iOS and Android. `docs/pointer-events.md`.*
- ✅ Gamepads: connect and disconnect, buttons and axes on a standard layout,
  rumble where offered. Windows XInput, macOS and iOS `GameController`,
  Linux evdev (`/dev/input/event*`), Android `InputDevice` sources, the web's
  Gamepad API.
  *`stipple::gamepad` (`gamepads`, `state`, `set_rumble`), `Event::Gamepad`
  and `App::on_gamepad`; rumble on Windows, Linux (`FF_RUMBLE`) and the web.
  See `docs/gamepads.md` and `examples/gamepaddemo`.*
- ✅ Touch controls for phones: a virtual stick and buttons drawn over the
  game, feeding the same actions.
  *`game::TouchControls` (`TouchStick`, `TouchButton`, placed from a
  `Corner`), a finger per control, read as one more pad by the gamepad
  bindings; shown while touch is the last device used; drawn in the theme's
  colors by a `TouchOverlay` canvas. In `examples/gameloop`; unit- and
  App-tested, not yet tried on a phone.*

#### 9c — Drawing a game
- ✅ Sprites: draw part of an image (a source rect into a sprite sheet or
  atlas), flipped, rotated, scaled, tinted and faded; sprite-sheet and
  animation helpers (frames, durations, looping).
  *`Scene::draw_image_region` with `ImageOptions`; `game::SpriteSheet`,
  `game::SpriteAnimation` (loop, once, ping-pong); the GL path textures the
  region from the bitmap's own texture. See [games.md](docs/games.md).*
- ✅ Pixel art: nearest-neighbor sampling, and a fixed virtual resolution (say
  320×180) scaled by whole numbers and letterboxed into the window.
  *`Filter::Nearest`; `game::PixelViewport` (whole-number scale in device
  pixels, bars, pointer → virtual pixels); `spritedemo`.*
- ✅ Tilemaps: draw the visible tiles of a grid from a tileset.
  *`game::Tilemap`: only the cells crossing the camera's view are drawn.*
- ✅ A camera: a world-to-screen transform (position, zoom, shake) for the
  canvas.
  *`game::Camera2D`: rotation, follow, clamping, trauma shake, pixel snapping;
  drawn through a scene layer.*
- ✅ Fast paths in the software rasterizer for what games draw most: opaque
  and alpha-blended blits that are unscaled or scaled by whole numbers, so a
  full 1080p screen of sprites fits a 60 Hz frame on a desktop CPU.
  *Regions are blitted by Stipple (index tables, opaque runs copied,
  separable bilinear, pixel-aligned rect fills), the rest rasterized in runs:
  1080p + 2000 32×32 sprites in 4.4 ms (unscaled) and 4.1 ms (2× nearest),
  from 84 ms through the rasterizer, on an M5 Max (`spritedemo --bench`).*
- ✅ Present on the GPU (Phase 6) without a read-back.
  *With a GPU renderer a game's canvas is drawn straight by the executor
  and presented to the window (on Wayland as `dma-buf`s, 6c); sprite
  sheets are textures uploaded once, sprites from one batched into a draw.
  `PixelViewport` now draws through `Scene::draw_offscreen`, which the GPU
  renderers execute as a resampled layer (the frame drawn in an offscreen
  target of the virtual size, composited nearest) instead of rasterizing
  the 320×180 frame on the CPU and uploading it every frame; the software
  renderer keeps its blits. `spritedemo --selftest` fails if a GPU frame
  uploads anything; `spritedemo --bench` runs on a GPU too (offscreen, no
  read-back): on an RTX 5080 0.4 ms for every sprite case, against 2.4 to
  85 ms on the CPU; on llvmpipe 4–5 ms, slower than the CPU blits.
  Run on Vulkan (NVIDIA) and GLES (llvmpipe, NVIDIA) under Xvfb, and in
  CI on lavapipe, llvmpipe and WARP (Direct3D 11); Metal compile-checked,
  run by the macOS job (required). On the web, WebGPU and WebGL2 draw
  the resampled layer too (an op of its own in the op buffer), and the site
  check fails `spritedemo@gpu` if a frame after the warm-up uploads a
  texture. See [games.md](docs/games.md#on-the-gpu).*
- ✅ Blend modes other than source-over: additive (glows), multiply
  (shadows) and screen.
  *`Scene::push_blend(BlendMode)` … `pop_blend()`, a scope on the canvas:
  each primitive in it blends on its own, a translucent layer in it as a
  whole. Fixed arithmetic on premultiplied colors
  ([canvas.md](docs/canvas.md#blend-modes)); the software blits are
  monomorphized per mode and source-over keeps its paths. On the GPU a
  state op of the plan (`Op::Blend`) executed with fixed-function blend
  states, a pipeline or blend state per mode and no shader change; a
  change of mode ends a batch. A corpus case per mode (at 1×, 2× and
  1.5×) and one of nested scopes and layers are compared with the software
  renderer. Run
  locally on GLES2 (llvmpipe), Vulkan (NVIDIA, headless) and, in headless
  Chrome on SwiftShader, WebGPU and WebGL2; Metal and Direct3D 11 are
  compile-checked only, to be run by CI's macOS, iOS-simulator and WARP
  jobs, like the Vulkan run on lavapipe.*

- ✅ Particles: an emitter (a rate and bursts, lifetimes, a direction, spread
  and speed, gravity and drag, sizes and colors over life, rotation and spin,
  born at a point, in a rect or a disc) and a system that steps and draws
  them, as solid squares, discs or frames of a sprite sheet.
  *`game::ParticleEmitter` (presets `burst`, `fountain`, `smoke`, `snow`) and
  `game::ParticleSystem`: a pool of a fixed capacity (nothing allocated after
  `new`), its own seeded generator and no clock, so the same seed and steps
  give the same particles; fractional rates add up across steps; `is_alive`
  says when no frame is needed. Unit-tested (determinism, lifetimes, the
  capacity, the rate, aliveness) and drawn through the software renderer in
  golden-pixel tests. In `spritedemo` (dust, coin sparkles): its `--selftest`
  run under Xvfb on Vulkan (an RTX 5080), GLES (llvmpipe) and the software
  renderer, uploading nothing after the warm-up; `--bench` draws 2000 sheet
  particles in the one draw call sprites take (Vulkan and GLES, offscreen).
  An emitter has a blend mode (`.blend(mode)`, `.additive()`; the `burst`
  preset and `spritedemo`'s sparkles are additive): `draw` puts the system
  in one blend scope, one change of mode before its draw call and one
  after. Squares turn with their rotation and spin (a region of a shared
  white texel, so they batch; upright ones stay solid rects).
  `draw_interpolated(scene, alpha)` draws between the last two steps with
  `FixedStep::alpha`, changing nothing. Pixel tests on the software
  renderer (additive and multiplied particles, a turned square), and tests
  counting draw calls on the GPU lowering: each look is one, squares, discs
  and one sheet's sprites together are one, turned squares next to a
  sheet's sprites two. `--selftest` and `--bench` run again as above
  (Xvfb; Vulkan and GLES offscreen on the RTX 5080); the bench's mixed
  cases of 6000 and 10000 particles take longer on the GPU than their
  parts add up to at the same draw calls, not looked into. Not run on
  Metal, Direct3D 11 or the web. See
  [games.md](docs/games.md#particles).*

#### 9d — Audio
- ✅ Audio output on every platform, each through the OS's own API with
  hand-written FFI: CoreAudio (`AudioUnit`) on macOS and iOS, WASAPI on
  Windows, ALSA (`libasound`, loaded at run time) on Linux, AAudio on Android,
  Web Audio on the web.
  *`stipple::audio::Audio`: `f32` at the device's rate through a render
  callback, of the device's channels where it says it has more than two
  (macOS's preferred channel layout, the iOS session's route, asked for
  them, and its channels' labels, WASAPI's mix format mask, ALSA's
  channel maps, AAudio's count and mask, Web Audio's `maxChannelCount`;
  `AudioOptions::stereo` keeps two), stereo otherwise; default output
  unit / RemoteIO, WASAPI shared event-driven (COM
  vtables by hand, reopens on device loss), ALSA `default` via
  `libasound.so.2` and AAudio `libaaudio.so` loaded through `dlsym` (reopens on
  disconnect), a `ScriptProcessorNode` in `stipple.js` pulling an exported
  `stipple_audio_render` (resumed on the first gesture); a null output that
  keeps time where none opens (`STIPPLE_AUDIO=null`). Run on macOS
  (`audiodemo --selftest`), the web glue against a stand-in context; CI runs
  ALSA through PipeWire's ALSA plugin; Windows, iOS, Android build-checked.*
- ✅ A mixer: one-shot sound effects (decoded up front with oxideav), streamed
  music (decoded as it plays), per-sound volume, pan and pitch, and volume
  groups (master, music, effects) for a settings screen.
  *`Sound` (shared PCM; `Sound::decode`, `Audio::load` resampled by windowed
  sinc; a `Tone` synthesizer), `Audio::play` → `Voice` (stop, fades, volume,
  constant-power pan, speed by cubic interpolation, pause), `play_music`
  (a worker thread decodes into a lock-free ring, loop points), `Group`s with
  volumes and pauses, `pause_all`. Commands reach the audio thread through a
  `try_lock`ed queue; gains ramp per 256 frames. WAV built in; Ogg Vorbis,
  MP3, FLAC, Opus, AAC, AC-3 and E-AC-3 behind the `audio` feature. More
  than two channels stand where the decoder, the stream's headers (AC-3),
  a WAVE file's channel mask or the codec's order says, and play on the device's own (folded into the nearest where it
  lacks one), folded down to stereo on a stereo device as ITU-R BS.775
  has it, not scaled down; a limiter turns down what would go past full
  scale. `Audio::offline` renders
  without a device; unit-tested exactly. A tempo (`PlayParams::tempo`,
  `Voice::set_tempo`, 0.25 to 4) plays any voice faster or slower at its
  pitch: a WSOLA time-stretch in the voice, a stream's clock counting the
  sound's own time (unit-tested on sines; not listened to yet). See
  `docs/audio.md`.*
- ✅ Sound the app decodes itself (a stream from the network, a call, an
  emulator), played through the mixer, with a clock a picture follows.
  *`Audio::play_stream(rate, channels, PlayParams)` → a `Voice` and a
  `StreamWriter`: `write` takes interleaved `f32` as there's room (about a
  second; `free_frames` is the back-pressure) and never waits, `end` lets
  it play out, `flush(position)` drops what's unplayed with a 5 ms fade out
  and in (running dry fades the same) and sets where the stream stands; the
  writer's `StreamClock` says what the output has played, less
  `Audio::output_latency()` what is heard (on the web from the script
  processor's `playbackTime`). `PlayParams::paused` starts any voice held.
  The ring's reader takes frames by compare-and-swap, so a flush frees the
  room at once, even while held. Unit-tested on the offline mixer;
  `examples/audiostream` (also on the web) and its `--selftest`, in CI on
  the null output and through ALSA, on trial until it has passed there.
  `PcmStream` stays private: the writer covers a pull model and the web.
  See [docs/audio.md](docs/audio.md#sound-the-app-decodes).*
- ✅ Pausing and resuming with the app's lifecycle, and following the audio
  session on iOS and Android (interruptions, the silent switch).
  *`Lifecycle::Background` stops every output (the unit and an inactive
  session on iOS, `requestPause` on Android) and `Foreground` restarts it.
  `audio::session` holds the session: a `SessionKind` (game, ambient, media,
  transient: the iOS category, the Android stream usage and focus gain), an
  `InterruptionPolicy` (pause, resume, duck gain, pause when unplugged; a
  game's sound stops and starts again by default, `manual()` opts out) and
  `on_interruption` (`Began`, `Ended { should_resume }`, `Ducked`,
  `Unducked`, `OutputRemoved`), over a state machine unit-tested on the host.
  `on_interruption` returns a handler ID for `remove_handler`. The iOS
  simulator test passed in CI, posting interruption, route-change and
  media-services-reset notifications through Foundation to the installed
  observers. A real incoming call and audible recovery still need an
  iPhone. Android: audio focus
  (`AudioFocusRequest`, the stream form below API 26) through a proxy
  listener, and `ACTION_AUDIO_BECOMING_NOISY`; run on an API 34 emulator
  (`examples/audiodemo/test-on-device.sh`: an incoming call pauses and
  resumes; a loss for good, a duck and the noisy broadcast by hand), the
  form below API 26 not run. See
  [docs/audio.md](docs/audio.md#the-audio-session).*

#### 9e — Game UI
- ✅ A game theme: the game's own fonts (loaded from its files), colors,
  corner radii and focus look, in place of the system-like themes.
  *`game::ui::GameStyle` (font from bytes, colors, radius, size, focus) →
  `Theme::game` / `App::game_style`; presets `neon` and `ember`.
  `Theme::focus` is a `FocusLook` (width, offset, glow) for every theme;
  `FocusLook::BOLD` glows. See [docs/games.md](docs/games.md#game-ui).*
- ✅ Menus driven by the keyboard and the gamepad: focus moves in the direction
  pressed (spatial navigation), A/Enter activates, B/Escape goes back.
  *`Element::spatial_nav()` (`FocusGroup::Spatial`): geometry-based moves,
  wrapping in line, the first control focused when nothing is;
  `App::gamepad_navigation[_when]`: d-pad and stick (thresholds, held
  repeat) as arrows, South as Enter, East and Escape to `on_back`.
  Unit- and App-tested.*
- ✅ Screens: a title menu, a pause menu over the frozen game, a
  game-over screen, through `page_stack` and modal overlays.
  *`menu_button`, `menu_list`, `title_screen`, `pause_menu` (modal),
  `game_over_screen`, `controls_hint`; `examples/gameui`.*
- ✅ A settings screen's parts: volume sliders, a control-rebinding row ("press
  a key…"), display settings (fullscreen, vsync, pixel scale), language.
  *`volume_row`/`game_slider`, `binding_row` + `RebindCapture` (via
  `Binding::capture`; Escape or a timeout cancel; conflicts flagged),
  `fullscreen_row`, `choice_row` (pixel scale, language), `toggle_row`.
  No vsync switch: frames always follow the display.*
- ✅ A HUD over the canvas: layers that let input through to the game except
  where a widget sits; health and progress bars, counters, a minimap slot;
  floating text and dialogue boxes with typewriter text.
  *`hud` + `Element::hit_through()` (also for overlays), `stat_bar` /
  `health_bar` with a damage ghost, `counter` (pops), `minimap_slot`,
  `FloatingTexts`, `dialogue_box` + `Typewriter`. Tested at fixed frame
  times. Not covered: clicks on HUD buttons still reach `InputState`.*
- ✅ Painted widgets: nine-slice images, and skins dressing the widgets in
  them (#60).
  *`render::NineSlice` (insets, atlas region, edges/center stretch, tile,
  round or hidden, scale for pixel art and hi-DPI, nearest, tint) drawn by
  `Scene::draw_nine_slice` as pixel-snapped image regions (software blit
  fast paths, GPU quads; GPU-compared); `Element::background_image` (a
  nine-slice or an `ImageFit`ted picture; padding from the insets; swapped
  per state by overrides); `style::Skin` on `Theme::skin` /
  `GameStyle::skin` for buttons and `menu_button` per state (`StateSkin`),
  panels, dialogs, the pause menu, `DialogueBox`, bars (`BarSkin`, fill
  revealed or stretched, tinted), checkboxes and switches (`ToggleSkin`);
  `gameui`'s "Painted" look. Not skinned yet: tabs, sliders, text fields,
  scroll bars (they take the palette's colors).*

#### 9f — Saving
- ✅ Settings and save slots in the app's data directory (#49), written
  atomically.
  *`game::save`: `SaveStore` (`app_data()` over `platform::dirs()`, any
  directory, memory, or `localStorage` on the web through `stipple.js`)
  writes a temp file, fsyncs it, keeps the last good file as `.bak` and
  renames; a CRC-32 footer catches damage and `load` falls back to the
  `.bak`. `KeyValues` (`key = value` text), `SaveSlots` (listed with the
  time saved, `latest`). Unit-tested with a crash simulated at each step.
  See [docs/games.md](docs/games.md#saving).*

#### 9g — Online services
- ✅ The store's review prompt (`platform::request_review`, #63).
  *`ReviewRequest` says what was asked, never whether a card showed (the
  store decides): `SKStoreReviewController` on iOS (`requestReviewInScene:`
  with the window's scene, iOS 14) and macOS; Google Play's In-App Review
  over JNI when the APK has `com.google.android.play:review` (its `Task`s
  heard through an `OnCompleteListener` proxy over the native invocation
  handler), else the app's Play Store page; the Microsoft Store's review
  page for a packaged Windows app; `Unavailable` on Linux and the web.
  Build-checked; CI asks for one in the iOS simulator, on trial. See
  [docs/game-services.md](docs/game-services.md).*
- ✅ Game sign-in, achievements, leaderboards (`platform::game_services`,
  `App::on_game_player`, `Event::GamePlayer`, #63).
  *Game Center through `GKLocalPlayer`'s authenticate handler (GameKit
  loaded on first use, its sign-in sheet presented over the app's window,
  `GKDialogController` on macOS), the player's `gamePlayerID`,
  `teamPlayerID` and display name; Play Games Services v2 over JNI when the
  APK has the library (`PlayGamesSdk.initialize`, `isAuthenticated`,
  `signIn`, `getCurrentPlayer`); `unlock_achievement` and `submit_score`
  fire and forget. cargo-stipple: `ios.game-center` (the entitlement),
  `android.play-games` with `play-games-app-id` and `android.play-review`
  (fetched from Maven with their dependencies, packaged as libraries with
  their resources). Error codes, change detection, the hook and the
  packaging options are unit-tested; CI waits for Game Center's first
  answer in the iOS simulator, on trial. Not yet: a real sign-in on either
  service, the system's achievement and leaderboard screens, saved games,
  a mock service for the desktop build of a phone game. See
  [docs/game-services.md](docs/game-services.md).*
- Not Stipple's: rewarded and other ads (the networks ship SDKs of their
  own, which an app drives through `platform::android` or the Objective-C
  runtime), and skeletal (Spine-style) or Live2D-style animation, whose
  runtime belongs in a crate of its own over the canvas's `Scene`.

- **Exit criteria:** `examples/gamedemo`, a small original game, runs on the
  desktops, the web and the phones: a title menu, a settings screen (volume,
  controls, fullscreen) that persists, a HUD, a pause menu, sound, and keyboard,
  mouse, gamepad and touch input. Its `--selftest` plays scripted input and
  checks the score in CI.
  *Partly met: `examples/gamedemo` ("Lampwick": catch drifting embers to
  keep a lantern lit, burst the moths it draws with a flare). Verified: a
  title menu; settings (a volume per mixer group, rebinding for keys and
  pads, fullscreen, pixel scale) persisting through `game::save`; the HUD;
  the pause menu; the game over keeping the best score; synthesized effects
  and music; pixel art at 320×180 with camera shake. `--selftest` (CI)
  drives the menus through the app and plays a seeded game with scripted
  keys, checking its exact score and the saves read back; the X11 visual
  job renders its screens. Run in a window on macOS, and in headless Chrome
  as `game.html` (on the Pages site; it renders and saves to
  `localStorage`). Run on Android on an emulator (API 34, x86_64,
  December 2026): `gamedemo_android` packages it as a NativeActivity in
  landscape (`examples/gamedemo/AndroidManifest.xml`, built like the other
  Android examples), `--selftest` passes there as an executable over
  `adb` (the same score, 3805), and the game was played with `adb`'s
  touches: Play tapped, the stick held right and up (Wick walks), the
  pause button, a volume set in the settings, a game over, and Flare (a
  tap spends 18 of the light and the ring of sparks shows; with less
  light than that it only fizzles, a sound); the
  settings and the best score were in the app's files and read back after
  a restart; drawn on the CPU, and with Vulkan and GLES (SwiftShader)
  straight to the window. It found the frame clock left suspended when
  Android recreates the activity in its process (the game froze after
  Play; fixed, with a unit test, and checked again there: a font scale
  change recreates the activity and the game plays on, on the CPU and
  with Vulkan), and that a GPU build left the system bars and the window
  around the content in the theme's background, and edge to edge the
  bars' icons light whatever was under them (fixed: the three builds now
  show the same pixels there, see
  [docs/platforms/android.md](docs/platforms/android.md)). Its sound
  plays through AAudio there (the emulator's audio device with no host
  backend, so nothing was heard: a minute of play with the track active
  and no underrun in `dumpsys media.audio_flinger`). Compiled for
  Windows, Linux and iOS but not run there; not yet run on a real phone
  (its touch input was `adb`'s, its sound unheard, its GPU SwiftShader)
  or with a real gamepad (the same paths `gameloop` and `gamepaddemo`
  use). `examples/videoplayer` runs on the same emulator as
  `videoplayer_android`, with its sound: see 6g's video frames.*

---

## 4. Cross-cutting tracks (continuous)

- **Testing:** golden-image rendering tests, layout solver unit tests, input/
  event simulation, per-platform smoke tests in CI.
  - ✅ *A test clock: in the crate's tests, timers, the frame clock (so
    animations and transitions), touch velocity and flings, long presses
    and double clicks read a per-thread clock that moves only when a test
    advances it (`platform::time::test_clock`), so none sleeps or depends
    on how fast the runner is. See [docs/ci.md](docs/ci.md#time-in-tests).*
- **Docs & examples:** an examples gallery that doubles as the conformance
  corpus; rustdoc; platform and topic guides in [`docs/`](docs/README.md).
- **Tooling (stretch):** a UI inspector/devtools overlay; hot-reload of `view`.
- **Packaging:** app bundling per platform (`.app`, MSIX, APK, IPA, wasm).
- **Performance:** benchmarks of what users feel, on every push.
  - ✅ *`examples/bench`: first frames at 1x and 2x, hover (with the pixels
    rasterized), scrolling a 10,000-row list, typing, a theme switch, 2000
    sprites, layout of a large tree, text layout (cached, cold, CJK) and
    startup, as medians and p95s, on the software renderer and the
    platform's GPU one; in headless Chrome too (`tools/bench/`), with
    events timed to the presented frame on software, WebGL2 and WebGPU. The
    Perf workflow compares each run with `perf/baseline/` (scaled by a CPU
    calibration loop, re-run before failing) and checks latency budgets;
    blocking for Linux's software renderer. See
    [docs/performance.md](docs/performance.md#benchmarks).*
  - The first baselines from the CI runners (run the workflow with
    `update_baseline`); then make macOS, Windows and the web blocking.
  - A trend page on the site (needs somewhere to keep past runs).

---

## 5. Key risks & mitigations

| Risk | Mitigation |
|---|---|
| CPU rasterization too slow for large/animated/4K UIs | Damage tracking + layer/glyph caching in Phase 1; GPU `Surface` (Phase 6) behind the same trait. |
| Per-OS windowing/IME is a deep, hand-written surface | Confine to `stipple::platform`; freeze the trait after Phase 2; ship one OS fully before porting. |
| Reactive runtime + Rust ownership friction | Prototype the `View`/state model in Phase 1 against real demos before widening the widget set. |
| Accessibility is hard when self-drawing everything | A semantics tree built from the element tree, with hand-written bridges to AT-SPI, UI Automation, NSAccessibility, UIAccessibility (iOS) and ARIA (the web), and an `AccessibilityNodeProvider` on Android. |
| The native theme leans on OS internals | Windows' dark control themes (`DarkMode_*`) are undocumented, and AppKit and UIKit restyle controls between releases. Controls are drawn by the OS at run time, so they follow its current look; the self-drawn decoration stays as the fallback; CI screenshots each platform. |
| oxideav API churn | Pin via path deps now; track upstream; the `stipple::render` seam isolates oxideav from the rest. |
| Web with "minimal deps" constraint | Accept a thin, hand-audited JS-interop shim as the one web exception. |

---

## 6. Decisions locked / still open

**Locked:** software-first rendering with a GPU-ready `Surface` seam;
reactive/declarative public API; self-drawn widgets, with `Theme::native()` as
the opt-in exception where the OS draws a control's chrome; a single crate, with
optional parts behind features; platform order desktop-trio → mobile → web.

**Locked: threading and async (November 2026).** The UI runs on one thread, the
main thread, which stays the OS's event loop: macOS and iOS require it. Changes
from elsewhere go through an `AppHandle`: closures over the state, queued from
any thread and run on the UI thread between events, so the state needs no locks.
Each backend's wait also wakes for the handle and for timers. Futures run on
tokio, behind an optional `tokio` feature, on tokio's own threads, with their
output applied through the handle; tokio never owns the main thread. Other
runtimes post through the handle the same way. See [`docs/async.md`](docs/async.md).

**Locked: hardware rendering (November 2026).** One lowering
(`src/gpu/ops.rs`), executed per API through hand-written FFI: Metal on macOS
and iOS, Direct3D 11 on Windows, Vulkan on Linux and Android with GLES as their
fallback, WebGPU on the web with WebGL2 as its fallback. Shaders are written
per API and checked in (compiled where the API wants bytecode), with no shader
compiler or graphics crate as a dependency. The software renderer stays: as the
fallback, for headless rendering and tests, and as the reference the GPU
renderers are compared with. See Phase 6.

**Still open:**
- State/reactivity primitives: signals vs. message/`update`-reducer vs. hybrid.
  (Updates stay closures over the state for now.)
- Styling authoring: pure-Rust builder API only, or an optional declarative
  style/theme description format.
```
