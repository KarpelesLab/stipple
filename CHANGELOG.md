# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.18](https://github.com/KarpelesLab/stipple/compare/v0.0.17...v0.0.18) - 2027-01-02

### Added

- *(dialog)* choose multiple filtered paths without blocking the UI
- *(focus)* notify controls on focus, blur and window activation
- *(images)* sample sprite sheet regions and support explicit pixmap crops

### Fixed

- *(gl)* release EGL contexts on thread exit and catch Android shutdown failures
- *(gl)* resolve path coverage at exact pixel centers
- *(d3d11)* avoid joining driver threads under the Windows loader lock
- *(gl)* request GLSL ES 1.00 so HDR uses high precision on NVIDIA
- *(overlays)* place dropdowns above their dialog and expose button anchors
- *(video)* report a stream seek as soon as it is requested
- *(a11y)* preserve empty field labels and give segmented tabs keyboard navigation

### Other

- *(ios)* hold the drag over the drop target before releasing
- *(android)* drive Back with a timed virtual touchscreen swipe
- *(d3d11)* wait for offscreen frames with a reusable event query
- *(gl)* finish offscreen draws without copying frames back to the CPU

## [0.0.17](https://github.com/KarpelesLab/stipple/compare/v0.0.16...v0.0.17) - 2027-01-01

### Added

- *(camera)* list Linux webcam names and let the demo select one without probing on every redraw
- *(images)* honor EXIF orientation for files and reduced JPEG thumbnails
- *(images)* play GIF, APNG and WebP on demand and decode still previews once
- *(runtime)* schedule timed view redraws without continuous animation
- *(image)* transfer owned RGBA frames without copies and validate padded rows
- *(font)* check joined emoji support and report the Android API level
- *(android)* report cursor anchors for keyboard candidate placement
- *(ios)* map UIKit selections and touches through the focused text layout
- *(text)* hit test graphemes and expose directional selection fragments
- *(android)* supply bounded extracted text and monitor keyboard updates
- *(android)* track keyboard selections during composition and honor cursor offsets
- *(camera)* capture Linux webcams through libv4l2 and respect frame colorimetry
- *(images)* prefetch thumbnails, refresh in place and trim unused caches
- *(ios)* report focus across interruptions and key window changes
- *(packaging)* stage relocatable Linux assets and discover them from the executable
- *(images)* track memoized views and release cache entries on window close
- *(timers)* support conditional repeats and cancellation inside callbacks

### Fixed

- *(android)* apply companion touch movement before pinch boundaries and reuse input buffers
- *(memo)* resume nested animated views when reduced motion turns off
- *(android)* initialize clipboard on the main thread and support native edit menus from API 23
- *(instance)* release the Unix launch lock even when a descriptor is duplicated
- *(video)* start or resume stream audio before reporting playback
- *(ime)* align candidate windows and preedit underlines with shaped text
- *(camera)* preserve restart failures and allow detaching frame callbacks
- *(packaging)* find built-in Cargo profiles and validate build numbers and ABIs
- *(inputs)* preserve fractional endpoints and infer scripts for regional translations
- *(editing)* preserve rejected selections, CRLF boundaries and Markdown heading text
- *(windows)* reset held navigation and follow the live primary window
- *(text-view)* keep streamed selections valid and batch log trimming
- *(build)* align the media stack on oxideav-core 0.3 and exercise fresh consumers in CI

### Other

- use the published lockfile for Stipple 0.0.16 API checks
- resolve tag names to normal
- *(layout)* reuse unconstrained label sizes for overflow checks and different parent widths
- *(android)* restore accessibility services and touch exploration after device checks
- compile navigation, game input and web examples and verify tutorial excerpts
- *(text)* shape left-to-right paragraphs without bidi indexing and reordering
- *(images)* share thumbnail decoding and speed up alpha-aware half-size previews
- *(images)* include the generated APNG despite the screenshot ignore rule
- *(render)* reuse software frames and blit translated sprites by row
- *(text)* cache cluster positions and expose display line geometry
- *(render)* convert borrowed YUV planes directly and reuse RGBA buffers
- *(text)* reuse glyph masks and atlas entries for ordinary labels
- require image loading, playback, stream and software codec checks
- *(camera)* precompute preview sampling offsets and copy packed rows
- *(render)* cache rounded box coverage and antialias rectangle edges directly
- *(render)* keep sprite and glyph blits inside clipped translucent layers
- *(render)* reuse rasterizer buffers and move pending nodes into frames
- *(accessibility)* share alert matching and skip old trees without new announcements
- compile standalone guides in CI and update platform and renderer coverage

## [0.0.16](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.15...stipple-v0.0.16) - 2026-12-27

### Added

- *(video)* a Matroska file's ASS track is typeset over the picture in its attached fonts
- *(video)* an ASS script is drawn over the picture as it's typeset
- *(subtitles)* an ASS or SSA file is read as cues with its styles' italics, colors and placement

### Fixed

- *(video)* an ASS line's first position, alignment, origin and fade are the ones it keeps

### Other

- the ASS typeset tests fail the job, and run the subtitles tests with the ass feature too
- *(video)* the typeset reader's comments say what's shown when, and which flag stops it
- *(video)* a Matroska file's ASS track typeset, its fonts, the choice of cues, and its tests
- *(video)* a Matroska ASS track's blocks are typeset as read, in the font attached to the clip
- *(video)* ASS typeset over the picture, its fonts, when it's drawn again, and what isn't done
- *(video)* the view drawing a script is read at the rendering's own pixels
- *(video)* an ASS script's events are checked where they're drawn, how and when
- *(video)* the Subtitles section says how an ASS or SSA file and a Matroska ASS track are read

## [0.0.15](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.14...stipple-v0.0.15) - 2026-12-26

### Other

- *(images)* the cache test shows the picture that loads last, so one landing mid-build can't let go of another before it's seen

## [0.0.14](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.13...stipple-v0.0.14) - 2026-12-26

### Added

- *(web)* a page that asked for HDR output draws into an extended-range WebGPU canvas, a PQ or HLG picture's highlights at the screen's headroom
- *(vulkan)* an Android window that asked for HDR output presents to a half-float extended sRGB swapchain, a PQ or HLG picture's highlights at the display's headroom
- *(gles)* an Android window that asked for HDR output draws into a half-float scRGB surface, a PQ or HLG picture's highlights at the display's headroom
- *(android)* a window that asked for HDR output reads its display's headroom and sets its color mode to HDR
- *(d3d,windows)* a window that asked for HDR output shows its frames in scRGB on an output in HDR mode, a PQ or HLG picture's highlights at the display's headroom
- *(app)* a window's headroom is taken in 64ths, so the display's small moves don't each redraw it
- *(macos,ios)* a window that asked for HDR output reads its screen's EDR headroom and redraws when it may change
- *(metal)* a window that asked for HDR output draws into an EDR layer, a PQ or HLG picture's highlights at the display's headroom
- *(app)* a window can ask for HDR output, and its frames carry the display's headroom to the GPU
- *(gpu)* every renderer's YUV shader tone maps to the target's headroom, 1 for an SDR target
- *(render)* the tone curve can aim at a target's headroom, and a headroom of 1 is SDR exactly
- *(render)* GLES and Vulkan on Android import a 10-bit decoder's P010 hardware buffers
- *(video)* MediaCodec decodes a stream of more than 8 bits at 10, its pictures P010
- *(video)* Media Foundation gives a stream of more than 8 bits as P010, kept at 10 bits
- *(d3d11)* a shared P010 texture is sampled through 16-bit plane views at its 10 bits
- *(render)* a P010 image can be a DXGI shared texture or an AHardwareBuffer
- *(wayland)* a shortcut on a letter that isn't Latin in the group goes by the key's Latin letter
- *(wayland)* keys type in the group the compositor reports, at the level the keymap's own types select
- *(video)* a stream's light levels say its pictures' peak, read from its SEI, its metadata OBUs and its container
- *(video)* HDR frames converted on the player's thread are tone mapped as the 4:2:0 ones are
- *(video)* VideoToolbox gives a stream of more than 8 bits at 10, drawn from its 10-bit samples
- *(render)* a PQ picture's peak luminance moves its tone curve in every renderer, and a 10-bit IOSurface is drawn at 10 bits
- *(audio)* iOS plays surround on a route of more than two channels, asking the session for them
- *(video)* a stream's sound keeps its channels where they stand, on the device's own or folded down unscaled
- *(audio)* AC-3 and E-AC-3 play, a file's track, an MPEG-TS stream's and their elementary streams, each channel where it stands
- *(video)* MediaCodec's padded pictures are their hardware buffers with a crop, and planar output is copied once into I420
- *(render)* an external image can show a crop of its buffer, and every renderer samples only inside it
- *(text_area)* a page key moving a text area's caret scrolls its lines along, the caret keeping its place on screen
- *(combo_box)* PageUp and PageDown page an open combo box's suggestions, not the form behind it
- *(wayland)* AltGr and Level 5 pick their levels of the compositor's keymap, as on X11
- *(video)* a seek keeps its voice, the track going on from the new time in it
- *(audio)* surround plays on the device's own channels, each output asks for them, and folds down unscaled where it hasn't them
- *(audio)* what would go past full scale is turned down by a limiter, not clipped
- *(video)* decoded frames carry the stream's transfer and primaries, so HDR streams are tone mapped
- *(web)* 10-bit YUV planes go up as half floats, and PQ, HLG and BT.2020 pictures are tone mapped in the shaders
- *(d3d11)* 10-bit YUV planes go up as half floats, and PQ, HLG and BT.2020 pictures are tone mapped in the shader
- *(gles)* 10-bit YUV planes go up as half floats on GLES 3, and PQ, HLG and BT.2020 pictures are tone mapped in the shader
- *(vulkan)* 10-bit YUV planes go up as half floats, and PQ, HLG and BT.2020 pictures are tone mapped in the shader
- *(metal)* 10-bit YUV planes go up as half floats, and PQ, HLG and BT.2020 pictures are tone mapped in the shader
- *(render)* a YUV picture says its transfer and primaries, and the software renderer tone maps HDR and converts 10 bits in full
- *(examples)* videostream plays MPEG-TS segments with --ts, and its self-test checks them
- *(video)* MPEG-TS segments carry MP3, AC-3, E-AC-3 and MPEG-2, and packed audio is taken
- *(keys)* on Apple hosts Home and End scroll text to its ends and leave the caret, as AppKit's text views do
- *(text_area)* a text area scrolls its own lines, and the page keys scroll them before the form around it
- *(select)* PageUp and PageDown page an open select's list, not the form behind it
- *(keys)* the keypad's keys without Num Lock are the navigation keys they are marked with
- *(video)* a looping video's sound goes on into its next pass in the same voice
- *(audio)* more than two channels fold down to stereo, by the layout the decoder states
- *(video)* VP9 in software with the vp9 feature
- *(video)* AV1 and VP9 through the platforms' decoders
- *(video)* platform decoders say they refuse a stream when software can take it
- *(video)* a platform decoder that refuses the stream partway hands it to software
- *(video)* a stream's tracks take MPEG-TS segments, remuxed into fragmented MP4
- *(video)* a fed stream's segments are read by oxideav-mp4's FragmentDemuxer
- *(keys)* PageUp and PageDown page text and scroll lists on every host
- *(video)* decoded frames in memory reach the renderer as YUV, converted on the GPU
- *(render)* an external image can be a YUV picture in memory, and a scene draws it as one

### Fixed

- *(menus)* a fullscreen window's drawn menu bar is put away, and comes back over the view while it's in use
- *(video)* a sound started again while its voice plays stops that voice
- *(audio)* a video's sound its head start decoded whole keeps its thread, so a seek in it is made
- *(android,gles)* the HDR/SDR ratio listener is taken off a display only once it was on one, and a linear scRGB pass that doesn't build leaves frames SDR
- *(video)* a P010 buffer's stride in samples is told by the buffer's width, and a decoder not opened again says so
- *(render)* the crop's clamp is allowed unused where no GPU renderer is built
- *(render)* an external image's crop is set with `crop`, read with `crop_rect`, and its rectangle may grow fields
- *(render)* a cropped P010 image reads only its crop's chroma, and the color builders say they're P010's too
- *(keys)* PageUp and PageDown scroll a focused text_view off an Apple host, and Ctrl+Home and Ctrl+End go to its ends
- *(audio)* the limiter's gain gets all the way back to unity after an over
- *(audio)* a device that says it has a stereo pair is stereo, not a layout of its own
- *(video)* the remux's test-only helpers are left out where stream_tests.rs is
- *(video)* an ADTS frame shorter than its block positions is left out, not read past its end
- *(macos,ios)* the runtime's class_add functions are declared to return BOOL's byte
- *(audio)* the fold's order and channel count are allowed unused where nothing decodes
- *(video)* VideoToolbox's unsupported-data status refuses the stream, and says how
- *(video)* the handover goes back a group where the platform's decoder may hold its end
- *(video)* a segment counts as cut short when samples its runs list are missing
- *(macos,ios)* a BOOL that comes back from Objective-C is read as a byte

### Other

- *(menus)* the fullscreen bar is checked at the window's top by its own bounds, not its first title's
- *(video)* the Annex B test's SPS ends in a byte a unit can end in
- *(audio)* the limiter has its own heading, which the channels section links to
- *(video)* the refusing stand-in refuses an end past its frames, and the soft path's expectations are BT.2390's
- *(audio)* a fed stream's writer that doesn't come within 10 s isn't waited for again until it has
- *(hdr)* a 1000 cd/m² gray from a 4000 cd/m² peak is held to what BT.2390 gives
- *(gpu)* Metal's HDR output section points to Direct3D 11's beside Android's and the web's
- *(video,gpu)* HDR output on Android and the web, how each presents it, and what Wayland would need
- *(hdr)* the curves rise to within f32's rounding at their flat tops, as at their peaks
- *(d3d)* the output description's field offsets are checked where they hold, on 64-bit hosts
- *(video,gpu,windows)* HDR output on Windows, its scRGB swap chain and the headroom it reads
- *(video)* HDR output on Apple's EDR, how it's drawn, and what other platforms would need
- *(video)* the Media Foundation note's lines are wrapped
- *(video,gpu)* Media Foundation and MediaCodec give a 10-bit stream as P010
- *(video)* an HDR10 clip says its transfer, primaries and peak through whichever decoder takes it
- *(hdr)* the curve from a 10000 cd/m² peak rises to within f32's rounding
- *(keyboard)* Wayland types in the compositor's group, by the keymap's own types
- *(gpu)* the cropped NV12 surface's CoreFoundation declaration agrees with the others, so iOS builds the tests
- *(images)* a YuvImage's peak luminance is where its tone curve starts
- *(video,gpu)* a stream's peak luminance and where it's read, VideoToolbox's 10-bit surfaces, and HDR frames converted on the player's thread
- *(text_area)* the tests of a text area's own scrolling lay its lines out in a font, so they overflow it
- AC-3's and E-AC-3's decoding tests run on trial, with AAC's
- *(audio,video)* AC-3 and E-AC-3 decode natively, a stream's sound keeps its channels, and iOS asks its route for them
- external images' crops, and MediaCodec's padded pictures and planar output
- *(gpu)* cropped external images are drawn against the software renderer on every backend
- *(hdr)* PQ's 100 cd/m² is over the tone curve's knee, and is held to the curve
- *(yuv)* a PQ gray's channels are equal to an f32's rounding, not bit for bit
- *(audio)* a four-channel WAV folds down to stereo unscaled, as the fold now is
- *(wayland)* the raw key's level without AltGr is named for what it is, the logical key's
- *(keys)* Wayland's AltGr and Level 5 levels, a text area paging with its caret, and an open combo box's page keys
- *(audio,video)* the output's channels, the fold-down's level and the limiter, and a seek keeping its voice
- *(video)* the playback-rate test renders the slow part a little at a time, so its frames aren't dropped as late
- 10-bit YUV pictures go up at full precision, and HDR is tone mapped
- *(gpu)* HDR and wide-gamut YUV pictures, and true 10-bit codes, are in the GPU corpus
- *(video)* MPEG-TS's other codecs, packed audio and MPEG-2 in MP4 are described
- *(video)* MPEG-TS's other codecs, packed audio and MPEG-2 in MP4 remux and play
- *(macos)* the key checks reach a field's end with Cmd+Right, End only scrolling on a Mac
- *(keys)* Home and End on Apple hosts, a text area's own scrolling, an open select's paging and the keypad without Num Lock
- *(web)* the browser checks drive the physical PageUp and PageDown, in a text area and a table
- *(web)* the backend's imports table is one table, its notes after it
- the Linux rustdoc check builds with the vp9 feature too
- the API docs build without a warning on Linux and the web
- *(platform)* hidden modules' notes may link the private items they describe
- *(ios)* simulate's doc links accessibility_elements through its module
- *(android)* the backend's module doc names its private parts without linking them
- *(audio,video)* surround folds down to stereo, and a loop keeps its voice
- *(video)* the handover, AV1 and VP9 on the platforms, and software VP9
- *(video)* the subtitles notes name oxideav-mp4 0.1, the release Stipple now uses
- *(video)* captions in an MPEG-TS segment's SEI aren't shown, not left out
- *(video)* an MPEG-TS segment is remuxed without the feed's lock held
- *(video)* streams read with FragmentDemuxer, and MPEG-TS segments
- *(video)* MPEG-TS segments remux to the MP4 file's samples and play
- *(keys)* the page keys are listed with the other editing keys
- *(platform)* two links to Linux-only items are plain names, so other targets' docs resolve
- *(video)* frames decoded into memory are documented as YUV pictures the renderer converts

## [0.0.13](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.12...stipple-v0.0.13) - 2026-12-26

### Added

- *(video)* a choice of audio track, by language or by the app
- *(video)* a playback rate, the sound at its pitch and the picture following it
- *(audio)* a voice plays faster or slower at its own pitch
- *(render)* a YUV picture an app decodes itself is drawn from its planes, converted on the GPU
- *(examples)* gameservices signs in to Game Center or Play Games and asks for a review, with a self-test
- *(package)* cargo-stipple packages In-App Review, Play Games and the Game Center entitlement
- *(platform)* the store's review prompt and Game Center / Play Games sign-in are asked for from Rust
- *(examples)* imagefeed scrolls a feed whose thumbnails arrive later, with a self-test that needs no network
- *(widgets)* a picture whose bytes arrive later loads off the UI thread, fades in, and is kept in a cache bounded in bytes
- *(keys)* on Apple hosts Option+Up and Option+Down move by paragraph, and Ctrl+V pages down
- *(text)* COLR sweep gradients draw as the spec has them, and composite glyphs' outlines and shadows take their layers' shape
- *(video)* subtitles show over a video_view, read from SRT, WebVTT or the file's own text tracks
- *(examples)* videostream plays a stream it fetches as the video asks, with a quality switch and a self-test
- *(video)* a stream the app feeds plays segment by segment, picture and sound kept together
- *(render)* a rounded clip holding what it clips is dropped, and overlays keep rounded corners
- *(gpu)* a rounded clip is antialiased on every GPU renderer, as in software
- *(render)* a radius rounds an element's picture and its clip, antialiased
- *(macos)* the media keys reach an app without a media session as keys
- *(media)* an Android session shows in the shade and on the lock screen, and plays on in the foreground
- *(video)* VA-API decodes HEVC and AV1 too
- *(video)* H.264, HEVC and AV1 decode in software where the platform's decoder can't
- *(audio)* AAC plays, a video's sound and play_music's M4A and ADTS, at the decoder's rate and channels
- *(examples)* mediasession, a pretend player in the system's media controls, and CI checks of it on trial
- *(platform)* a MediaSession puts the app in the system's media controls, and App::on_media_command hears them
- *(keys)* the media keys have names, as raw keys and as Key events, on every backend
- *(examples)* audiostream feeds a tune into a stream and follows its clock
- *(audio)* an app plays sound it decodes itself through a stream it writes
- *(keys)* on Apple hosts Control takes Cocoa's text bindings, and the text's ends and a line's ends have their own commands
- *(ios)* a hardware keyboard on iOS follows Apple's conventions, Command for shortcuts and Option for words
- *(examples)* filedialog's folder mode picks through pick_folder_then and lists the folder
- *(android)* scroll containers take the directional scroll actions, say where they scrolled, and their bars announce their moves
- *(examples)* filedialog opens its dialog from a window with --window, and save writes the file

### Fixed

- *(video)* dropping a video lets go of the file its subtitle tracks are read from
- *(remote_image)* the placeholder shows under a fading picture and a failed one's mark
- *(site)* gameservices and imagefeed are listed as native examples
- *(audio)* the stream writer's producing flag is allowed unused where no video sound sets it
- *(video)* a stream asks for what playback waits on, a seek near the end is asked for, and tests wait for its sound
- *(video)* a catch-up shows the frame it lands on, and a voice's position counts across a stretcher's arrival
- *(gpu)* a YUV picture past the texture size limit is left out, not converted on the CPU for nothing
- *(android)* a Play task listener's signature is built before the listener is registered
- *(platform)* Game Center's answers are handled on the main queue, and request_review's docs name each platform
- *(a11y)* the label of the element a row or cell builder returns names its list item or cell
- *(focus)* a focus ring a clip would cut is drawn inside its element, following its corners
- *(video)* a closed stream lets go of the app's on_need callback, and the tests' times are exact
- *(gpu)* a rounded clip intersects a draw's coverage as the software renderer does
- *(app)* the hover follows what scrolls under a pointer at rest
- *(core)* what is drawn over an element is cut by the clips around it
- *(uia)* a table cell holding controls is a custom element, not text
- *(ios)* a list item or cell holding controls is no element, its controls are
- *(web)* a list whose items hold controls is an ARIA list of list items
- *(a11y)* a list item or table cell holding controls exposes its content as children
- *(audio)* implicitly signalled HE-AAC decodes at twice its core's rate, its whole band
- *(macos)* the Dock's reopen callback reads its hasVisibleWindows BOOL as a byte
- *(macos,ios)* a method returning a struct over 16 bytes is sent through objc_msgSend_stret on x86_64
- *(menus)* on Apple hosts Option alone, or with a letter, leaves the drawn menu bar alone
- *(render)* every COLR v1 composite mode combines its source and backdrop as the spec says
- *(ci)* the macOS wheel and keys script never presses Control twice in a row, the runner's Dictation shortcut
- *(macos)* a key that types its text reaches a raw-keys element as a press before its text
- *(keys)* on macOS and in a browser on an Apple host, Cmd+Left and Cmd+Right go to the line's start and end
- *(web)* a browser on a Mac, iPhone or iPad gets Command shortcuts, ⌘ labels and Option word moves
- *(a11y)* macOS and iOS scroll a container's columns sideways when it scrolls both ways
- *(a11y)* a container that scrolls both ways reports its sideways scrolling, and UIA's Scroll pattern moves it
- *(ci)* the sway wheel and keys script ends its virtual pointer even while an app holds the FIFO
- *(ci)* the web wheel and keys script sends no native key code, so Ctrl+C and Ctrl+V reach the page on Linux
- *(wayland)* a pointer that comes back to the seat reaches the app again
- *(render)* a COLR v1 paint kept inside another is clipped to its outline, and a glyph to its clip box
- *(build)* a frame whose view read by handles that moved is built again before it is drawn
- *(linux)* the theme reads the portal's color scheme on portals older than 1.18 too
- *(android)* a scroll bar is set with ACTION_SET_PROGRESS and stepped a page with scroll forward and backward
- *(uia)* a scroll bar's value moving raises its RangeValue change, and SetValue past its range is refused
- *(uia)* a child that comes in tells of itself with ChildAdded, and a window's root raises its structure changes with no runtime id

### Other

- *(video)* the picture following the sound at a playback rate is on trial
- *(virtual_list)* the labelled list sits in a column, not at the tree's root
- *(font)* test fonts carry their tables' checksums, so each is a face of its own
- *(web)* the GPU imports include the one a YUV picture's planes go up through
- YUV pictures an app decodes itself, how each GPU uploads and converts them, and what's left
- *(gpu)* YUV pictures are compared with the software renderer on every GPU, and upload only the planes written
- *(games)* game sign-in, achievements and the review prompt per platform; ads and skeletal animation left to other crates
- gameservices' self-test runs in the iOS simulator, on trial
- imagefeed's self-test runs on Linux, on trial
- *(widgets)* a remote image given only a width takes an aspect ratio so its placeholder has a height
- *(widgets)* an image loader and its requests cross threads, and the request example names its result's type
- *(images)* pictures that arrive later, from getting the bytes to the cache; the roadmap's entry
- *(video)* a subtitle track's reading stops when another is chosen or the video goes
- *(video)* subtitles, their look, the file's own tracks, the web and screen readers
- *(video)* subtitles' parsing, the cues showing, the tracks' samples and a drawn video_view are checked
- *(a11y)* which tests cover a row's label naming its item
- *(focus)* the list shows_whole is tested against has the rounded corners its test reads
- *(video)* ffmpeg's clips are held to the span of their own frame times
- *(video)* streams the app feeds, natively and through Media Source Extensions; what's left
- the stream tests, videostream's self-test and the web's Media Source Extensions check run on trial
- *(pointer)* overlays in a rounded clipping container keep its corners
- the hover follows what moves under a pointer at rest, and overlays are clipped
- *(app)* a list scrolled under a resting pointer moves its hover
- *(media)* Android's notification and foreground service, and macOS's media keys, are described
- the Android media session runs on the emulator, and macOS's media keys on the runner, both on trial
- *(a11y)* a list item or cell holding controls has them as its children
- the Intel Mac job, the media session on Windows and the web, audiostream and the Mac keys on the web are required
- the HE-AAC clips are optional, MPRIS's position parses, Escape is a named key
- *(video)* AAC's priming is cut where an MP4 edit list puts it, not in Matroska
- video plays H.264, HEVC and AV1 in software and AAC sound; what is left
- the software video decoders and AAC are tested on Linux, on trial, with clips ffmpeg makes
- the media session, its commands and the media keys have a guide, a row in the platform table and a roadmap entry
- *(audio)* streams the app decodes itself, their clock and the output's latency
- *(audio)* audiostream's selftest runs on the null output and on ALSA, on trial
- *(macos,ios)* Intel Macs run Stipple apps, and the x86_64 simulator's check is on trial
- *(macos,ios)* an Intel Mac job runs the x86_64 self-tests, on trial
- *(macos)* a script runs the examples' self-tests on an x86_64 build
- *(keys)* the editing keys table has an Apple column for macOS, iOS and a Mac's browser, with Cocoa's Control bindings and the text's ends
- *(keys)* the new wheel and keys checks are on trial until they pass on CI
- *(keys)* the wheel and keys scripts check Cocoa's Control bindings, the text's ends and a lone Option on a Mac
- *(fontdemo)* --emoji-strict checks each sequence's box as Android, iOS and the web do, and runs on every desktop
- the wheel and keys docs drop their note on steps on trial, none being left
- *(macos)* the wheel and modified keys step is required, and the docs say how keys meet the input method
- *(macos)* a typed key's raw event is taken, not cloned, before its text
- *(macos)* the wheel and keys script checks that a taken key types nothing and that a dead key composes
- *(macos)* a key the wheel and keys script misses says who had the keyboard then
- *(web)* the wheel and keys step's comment lists the AltGr and Mac browser passes
- *(web)* a Mac's browser gets macOS's shortcuts, and CI checks them as a Mac's browser
- *(web)* the wheel and keys script checks a Mac's browser too: Cmd shortcuts, Cmd clipboard keys, Option and Cmd arrows
- *(windows)* the file-dialog step's comment cites both probe runs it passed
- *(dialogs)* footnote 5, the platform pages and the roadmap say how CI drives the file and folder dialogs, and what is required
- *(macos)* the folder picker is driven through the AX API, on trial, beside the required open and save checks
- *(windows)* the file dialogs are found by control id and class, the folder picker is driven, and the step is required
- *(windows)* the wheel and modified keys step is required
- *(android)* the scroll bar step's comment says it drives the strip's sideways bar and checks the events
- *(a11y)* a container scrolling both ways, the directional actions and a bar's announcements are described, with what CI checks
- *(uia)* a horizontal scroll bar and a table's sideways scrolling are driven from outside
- Mutter and KWin's wheel and modified keys are driven in CI, Weston's aren't and why
- *(wayland)* Mutter and KWin drive the wheel and modified keys through their remote-desktop input
- *(wayland)* the sway wheel and keys step is required, its pointer coming back included
- the UIA scroll-bar actions, the Windows and Linux appearance checks and the macOS file dialogs are required
- *(wayland)* the wheel and keys step sizes each window as the X11 jobs' is, should sway configure it otherwise
- footnote 6 and the input docs say what CI drives with real input where, and which steps are on trial
- *(wayland)* a virtual pointer gives headless sway a wheel, a finger scroll and a drag, and wtype holds Shift and Ctrl, on trial
- *(macos)* CGEvents scroll in lines and pixels and hold Command, Control and Shift over the X11 jobs' examples, on trial
- *(windows)* SendInput's wheel, sideways wheel and modified keys drive the X11 jobs' examples, on trial
- *(web)* Chrome's own wheel and modified keys reach the apps on the site, through the DevTools input domain
- *(fonts)* what checks the emoji sequences on each platform, and what the web shows without an emoji font
- *(web)* webdemo's index.html#emoji checks the emoji sequences through an emoji font the page hands it, and CI requires it
- *(ios)* touchdemo's self-test checks the emoji sequences through Apple Color Emoji, and CI requires it
- *(android)* androiddemo's scripts self-test checks every emoji sequence fontdemo --emoji checks
- *(fontdemo)* the emoji sequences and their check live in emoji_sequences.rs, for other examples to include
- *(identity)* a build that read scroll offsets or drop states by handles that moved is built again before the frame is drawn
- *(rebuild)* the first frame after handles move shows what the view read by the right ones
- *(android)* the night mode check tells a recreation during the switches from one at start
- *(appearance)* what CI now checks of a live appearance switch, and which checks are required
- *(macos)* a light/dark appearance switch reaches a running app, checked on trial
- *(windows)* a light/dark app mode switch announced as Settings announces it reaches a running app, checked on trial
- *(x11)* a color-scheme change through the real desktop portal reaches a running app, checked on trial
- *(android)* night mode switched while androiddemo runs turns its theme dark and back, in the same process
- *(accessibility)* what each platform's scroll bar acts with, and which CI checks drive the range actions, required or on trial
- *(android)* the API 34 job sets androiddemo's list scroll bar through the accessibility framework and checks the list moved
- *(uia)* an on-trial step sets touchdemo's list scroll bar through RangeValue and checks the list moved
- *(uia)* uiademo --scroll-bars drives the scroll bars' RangeValue through their COM interfaces
- *(dialogs)* the macOS helper empties a field through AX before typing, and takes a search-styled Go To field
- *(examples)* filedialog's save writes the bytes CI checks for, and open and none write nothing
- *(dialogs)* footnote 5 and the platform pages say CI drives the open and save dialogs, on trial
- *(dialogs)* the open and save dialogs are driven from outside on Windows and macOS, on trial
- *(ios)* the real-touch test reads whether touchdemo came back from Safari by its state, not by activate()'s own timeout
- *(uia)* the structure-changed check logs which kinds came
- *(accessibility)* the structure changes a tree swap raises on UIA, and which ones tell of a toast
- *(uia)* a toast coming into touchdemo's view plans a ChildAdded from its layer, and no live control is made again

## [0.0.12](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.11...stipple-v0.0.12) - 2026-12-25

### Added

- *(a11y)* each accessibility node carries its element's identity, the same from frame to frame
- *(shapecheck)* stipple's glyphs are compared with hb-shape's, string by string, in Ubuntu's Noto, DejaVu and Liberation fonts
- *(fontdemo)* --scripts checks text in two dozen scripts as an app draws it from the system's fonts
- *(fonts)* text in any script falls back to the system's family for it ([#110](https://github.com/KarpelesLab/stipple/pull/110))
- *(text)* a soft hyphen shows a hyphen where a line breaks at it, and nothing in a line
- *(text)* a Latin word or a number inside Japanese, Chinese or Thai is a word
- *(locale)* plural rules are CLDR's table, through intl
- *(text)* grapheme clusters are Unicode's own, through intl
- *(text)* lines break where UAX #14 allows, through intl ([#109](https://github.com/KarpelesLab/stipple/pull/109))
- *(videoplayer)* an Android app, and a log of what plays against the sound
- *(audio)* each output says its latency, measured as it plays
- *(game)* ParticleSystem::draw_interpolated, between the last two steps
- *(game)* square particles turn with their rotation and spin
- *(prelude)* BlendMode, beside Color
- *(game)* a blend mode on particle emitters, one scope per system
- *(videoplayer)* mute and volume, and a sound track in the clips
- *(video)* sound on the web, muted where the browser won't start it
- *(video)* play the audio track, the picture following the sound (6g)
- *(audio)* a stream played for a video, with a clock of what the output played
- *(examples)* Lampwick as an Android app
- *(web)* blend modes on WebGPU and WebGL2
- *(d3d)* a blend state per blend mode
- *(metal)* a pipeline state per blend mode
- *(render)* blend scopes (add, multiply, screen) on the software, GLES2 and Vulkan renderers
- *(spritedemo)* dust and coin sparkles from particle systems, and a particle bench case
- *(game)* particles: a seeded emitter and a pooled system drawn as rects, discs or sheet frames

### Fixed

- *(camera)* on Android, a camera opened as the app comes to the front opens, asked again while the camera service's refusal clears by itself
- *(scroll)* a scroll container's offset, bar and fling follow its element, by the same rule as the focus
- *(focus)* an unkeyed field keeps the focus by its number when a label above moves its place, and a press or a context menu doesn't
- *(atspi)* a call that asks for an action answers once the UI thread took it, false when its node went first
- *(uia)* a property read on an element from an earlier tree answers from its node where it is now, or fails once it is gone
- *(native)* a live OS control and its fade are its element's, though a control before it took its handle's number
- *(focus)* keyboard focus, and what else a window keeps on an element, follows the element's identity from one build to the next
- *(macos)* the AX element classes are made once, whichever thread asks first
- *(uia)* a runtime id is its node's identity, and a pattern's action reaches that node wherever it moved
- *(web)* an overlay element is its node's while the node lives, wherever the node moves
- *(android)* a virtual view is its node's while the node lives, and an action reaches that node wherever it moved
- *(ios)* an element shows its node's identity, and VoiceOver's activation reaches that node wherever it moved
- *(macos)* an AX element is its node's while the node lives, and AXPress reaches that node wherever it moved
- *(atspi)* an object path names a node by its identity, and a press reaches that node wherever it moved
- *(indic)* the syllable loop's word-start flag has its type written out, so Rust 1.95 compiles it
- *(universal)* a syllable is matched however long, not cut at 63 characters
- *(shaping)* a syllable of more than 64 characters is shaped in pieces of 64, as HarfBuzz 15.2 shapes it
- *(indic)* a vowel sign drawn first takes its init form after a dotted circle, as HarfBuzz tells a word's start from the glyph before
- *(atspi)* a click is worked out by the UI thread as it takes it, from the window's tree then
- *(android)* an accessibility action is worked out by the UI thread as it takes it, so a gliding list is pressed where the row is
- *(site)* build.py site finds the web modules in $CARGO_TARGET_DIR when it is set, where cargo builds them
- *(ios)* simulate's double tap on an element that doesn't activate itself lifts with the touch, so a slow main thread can't make it a long press
- *(ios)* VoiceOver's double tap presses its node even while the list glides from a fling
- *(android)* a line written to stderr reaches logcat whole, however stdout's lines fall around it
- *(text)* a Myanmar run is cut into HarfBuzz's syllables, a sign with no consonant gets its dotted circle and each syllable is put in order by Microsoft's rules, as HarfBuzz shapes it
- *(text)* an Indic syllable's presentation forms stay within it, so a consonant's halant form takes no VIRAMA of the next syllable, as HarfBuzz forms them
- *(text)* a run of marks alone, of a script whose shaper the font picks, is shaped by the shaper of the font that draws them, as HarfBuzz shapes it
- *(text)* the Indic scripts' characters take HarfBuzz's categories, their syllables' features stay within the syllable, and a dot reph keeps its place before a dotted circle
- *(text)* a Khmer robat after a vowel sign, or with no consonant before it, begins a cluster on a dotted circle, as HarfBuzz's Khmer shaper cuts it
- *(text)* the shaper a run of an Indic script, Myanmar or a USE script goes through is the one its font's script tags pick, as HarfBuzz picks it
- *(text)* a vowel sign that would look like another vowel with the vowel before it is drawn on a dotted circle in the Indic scripts too, as HarfBuzz draws it
- *(text)* a mark after a ZWJ isn't stacked across it by a mark-to-mark lookup that steps over the marks between, as HarfBuzz stacks it
- *(text)* a ligature of a letter and the marks after it is positioned as a letter, a mark after it stacking on the marks it stepped over, as HarfBuzz positions it
- *(text)* the marks of the Universal Shaping Engine's scripts and Myanmar lose their advance before positioning, which can give them one back, as HarfBuzz takes it
- *(text)* positioning steps over joiners and other default-ignorable characters, drawn as a space with no advance, as HarfBuzz does
- *(text)* Hebrew in a font shaped with morx is normalized as Latin, its morx forming the pointed letters, as HarfBuzz does
- *(text)* marks after a Hangul syllable in a font with nothing to place them are placed by fallback, as HarfBuzz 12.2 and later place them
- *(text)* marks in a font with CFF outlines and nothing to place them are placed by fallback against the outlines' boxes, as HarfBuzz places them
- *(text)* a mark placed by fallback on a ligature goes over the part of it the mark follows, as HarfBuzz places it
- *(text)* a Hangul tone mark goes before its syllable, or on a dotted circle where none comes before it, as HarfBuzz's Hangul shaper puts it
- *(text)* a letter decomposed for a font that lacks it is composed again past the marks it brings in, as HarfBuzz 15.2 composes it
- *(text)* every script HarfBuzz shapes with its Universal Shaping Engine is normalized as it normalizes them, and New Tai Lue as the default shaper's
- *(text)* a dotted circle goes between a vowel and a vowel sign that would look like another vowel, as HarfBuzz puts one, in the USE scripts
- *(text)* a glyph a USE font's rphf or pref gives back unchanged is taken for a repha or a pre-base form, as HarfBuzz takes it
- *(text)* the scripts of HarfBuzz's Universal Shaping Engine are cut into syllables and reordered as it reorders them
- *(text)* a font with morx is shaped with it and not its GSUB, its characters mapped as they come, as HarfBuzz and Core Text shape it
- *(text)* Apple's kern formats 1 to 3 and kerx formats 1, 4 and 6 kern and attach as HarfBuzz reads them
- *(text)* morx subtables run in layout order and insert their glyphs, as HarfBuzz and Core Text run them
- *(text)* a mark stacks on a mark alone, not on a letter a mark-to-mark lookup has an anchor for
- *(text)* marks in a font with nothing to place them are placed by their class, as HarfBuzz places them
- *(text)* the glyphs of a font that classes none are classed by their characters, as HarfBuzz classes them
- *(text)* the Indic scripts and Khmer are reordered as HarfBuzz reorders them
- *(text)* accents written apart, Hebrew points and conjoining jamo are composed and ordered as HarfBuzz does
- *(text)* an emoji a strike lacks is drawn from the strike Core Text takes, at its size
- *(text)* Helvetica, Times, Optima and Apple's other fonts with a kern table in Apple's format are kerned, as Core Text kerns them
- *(text)* Helvetica Neue, Helvetica Light and Malayalam MN are kerned by their kerx table, as Core Text and HarfBuzz kern them
- *(text)* a Telugu or Kannada sign with no consonant is drawn on the dotted circle of its own font
- *(text)* Apple's SF fonts are spaced by their trak table, as Core Text and HarfBuzz space them
- *(text)* Telugu and Kannada vowel signs stay on their consonant, and conjuncts and reph form as HarfBuzz forms them
- *(text)* Persian, Urdu, Syriac, N'Ko, Mongolian and Adlam letters join as HarfBuzz joins them
- *(text)* a mark inside a ligature sits on the part of it the mark follows
- *(text)* Apple Color Emoji's people facing right draw, mirrored as Core Text draws them
- *(text)* emoji draw on iOS, whose Apple Color Emoji keeps them as emjc bitmaps
- *(text)* Khmer, Lao, Sinhala and Myanmar draw as HarfBuzz shapes them in the fonts Apple falls back to
- *(fonts)* on macOS and iOS a family Core Text keeps elsewhere is read from its files, and the simulator reads its own fonts
- *(fonts)* a family named in English in a Mac record alone is found by that name
- *(text)* a mark stacks on the marks of its own base, not on those of the base before
- *(text)* CJK punctuation keeps its width and marks sit on their base (#108, #110)
- *(fonts)* flags draw on Android 13 and later, from the font the system keeps them in
- *(bidi)* a zero-width mark inside a word doesn't cut the word in two runs
- *(android)* the run-time classes load on Android 7, their dex kept apart from the runtime's output
- *(flow)* text flowing around an object in no width hangs
- *(video)* VA-API keeps its display across seeks and loops
- *(gpu)* presents that block stop a window's frames (display asleep)
- *(gpu)* stats count a thread's shared GLES caches once
- *(gpu)* one Vulkan executor set up or torn down at a time
- *(video)* give up waiting for a player that doesn't stop
- *(video)* wait for the player's thread when the last handle is dropped
- *(bench)* time each web event from an app at rest and a GPU caught up
- *(android)* color the bars and the window's margin from the GPU's frames too
- *(android)* resume the frame clock when a recreated activity runs the app again
- *(x11)* don't take a Present notify short of its MSC for a vblank
- *(game)* ParticleSystem is non_exhaustive, as the API audit asks of public fields

### Other

- *(follow)* a handle several things hold is followed into the new frame once
- *(follow)* a scroll container's mark, and a handle followed, take one walk over the tree before
- *(layout)* an element is back to 1,024 bytes and a laid-out node to 992 with their identities
- *(cameraview)* turned away by the camera service as it starts, the app opens the camera once let, and a launch that doesn't open prints the camera service's reasons
- *(focus)* what is kept by number where an element is unkeyed, what goes by identity only, and scroll offsets following their containers
- *(focus)* keyboard focus, and what else hangs on an element, follows its identity; what an unkeyed element's place gives
- update screenshots from CI
- *(gpu)* the renderer-override test is left out of wasm32 builds, as the stand-in it sets is
- *(a11y)* a memoized row that moved has the identities of its new place
- *(a11y)* every bridge names a node by its identity and acts on that node wherever it is
- *(ios)* the iPad's kill test brings another app in front again until touchdemo goes to the background, and says so when it never does
- *(android)* a row activated right after a flick being the row tapped is required on API 34
- *(android)* the dead keys' é and ü are looked for at the field's caret, where they go, wherever the tap left it
- *(android)* the floating edit menu check runs and is required on API 34, 33 and 30, and strict runs require the input method's view of the number field
- *(a11yprobe)* the Menu service looks through the windows again while none has the item
- *(android)* test-fling.sh has the app read the animation scale it put back
- *(accessibility)* an activation is a pointer press placed when it's delivered, on every backend
- *(pages)* an example that fails in headless Chrome stops the deployment, so the site never publishes it broken
- *(web)* the two-app screenshot is required, taken under the simulated clock once both apps are idle, and each half of it must show its app
- *(visual)* the Android network test and androidservice's on API 34, with and without libraries, are required
- *(android)* with STIPPLE_ANDROID_STRICT=1 the keyboard's inset must reach the app
- *(android)* test-network.sh waits for Wi-Fi alone where mobile data isn't kept up behind it
- *(android)* test-network.sh starts on a validated Wi-Fi, and tells a change the app missed from one the emulator didn't make
- *(androidservice)* the script reads only its own run's log lines, by logcat's times
- *(androidservice)* the widget check waits for Android to parse the provider info, which it does when a host first asks
- *(check)* the glibc build's ALSA output is run through PipeWire's ALSA plugin where the kernel has no snd-dummy, and blocks the job
- *(static-linux)* the static fullrust and musl builds block the build
- *(static-linux)* the fullrust X11 checks start once Xvfb serves clients, not after a fixed 2 s
- *(windows)* the task dialog is looked for from the moment the app starts, and its screenshot is required
- *(ios)* the real lift and drop is required, and pbpaste is tried again until it reads the app's text
- *(ios)* the XCUITest waits for each key it types, as the keyboard relabels its keys after a capital
- *(touchdemo)* a row activated through its element while the list glides from a flick is tapped
- *(fonts)* Myanmar is shaped by HarfBuzz's Myanmar grammar and rules, with its dotted circles, and where HarfBuzz 8.3 and 15.2 differ on it is said
- *(shapecheck)* the corpus holds Myanmar's anusvara before a vowel sign below, vowel signs drawn first in reverse, selectors and placeholders, dotted circles, a kinzi with no consonant and joiners
- *(text)* the shaper choice and the vowel constraints look up no character's script, which takes 16 KB less code
- *(fonts)* the shaper a run of the Indic scripts, Khmer, Myanmar or the Universal Shaping Engine's goes through is the font's, and the vowel constraints and syllable-bound features are documented
- *(shapecheck)* the corpus holds the Indic scripts' and Sinhala's lookalike vowels, HarfBuzz's Indic categories, syllable-bound features, Khmer's robats and marks in a default-only font
- *(linux)* CI's fullrust audio goes through PipeWire's ALSA plugin, the runners having no ALSA dummy driver
- *(ios)* a scheduled notification's answer is read from the app's stderr, where it is, and required
- the macOS AX --links check is documented as required
- *(perf)* a GPU benchmark run that doesn't finish fails its job
- the virtual gamepad and the fullrust audio steps block their jobs
- the media browser's AT-SPI walk is documented as required
- *(android)* the emulator checks that passed their last 40 runs block the build
- the iOS edit menu and the iPad's closed session are documented as required
- *(ios)* the folder picker, Assets::open_fd and the edit menu in touchdemo's self-test are required
- *(os-integration)* an editor showing the opened .txt, the runner's Ethernet, the status item's window and Kotoeri's preedit are required
- *(web)* the overlay's rich text markup is required
- *(x11)* IBus's preedit for a pending dead key is required
- *(wayland)* frame pacing, the transparent window and urgency under sway, fcitx5's surrounding text and KWin's readback block the build
- *(gpu)* the dma-buf imports and Direct3D 11's device loss are documented as required
- the checks that block the build since the first batch are documented as required
- *(visual)* the 25 soft steps that passed every run they had block the build
- *(fonts)* positioning steps over default-ignorable characters, the Universal Shaping Engine's marks lose their advance first, a letter's ligature with its marks is a letter
- update screenshots from CI
- *(text)* a USE run's morx faces are shaped through their morx, as the engine's comment now says
- *(text)* the AAT paragraphs say how morx, kerx and Apple's kern are read now
- *(clippy)* the code passes Rust 1.101's clippy, its test modules last in their files
- *(ios)* an empty pbpaste after the app's copy is tried again before the step fails
- *(shaping)* shapecheck blocks the build, having passed twice on HarfBuzz 8.3
- *(macos)* the SF fonts' trak and Apple's kerx and kern tables are applied, as the fonts page says
- *(fonts)* why native text draws emoji lower, and bigger when small, and a test that checks it
- *(fonts)* Apple's kerx and kern tables are read, where and how, and how they were compared with Core Text
- update screenshots from CI
- *(fonts)* how joining scripts, Telugu, Kannada and SF tracking are shaped, and what was compared with HarfBuzz
- *(fonts)* emoji draw on iOS from Apple Color Emoji's emjc bitmaps, and how they were compared with Core Text
- *(fonts)* what shapecheck compares with HarfBuzz, what still differs, and where CI runs it
- *(shaping)* shapecheck compares with hb-shape on Ubuntu 24.04's fonts, not blocking until its first green run
- *(visual)* fontdemo --scripts blocks the Windows and X11 jobs, which it passed on their first run
- *(fonts)* what was run on macOS 26 and in the iOS 26.3 simulator, and what Apple's fonts still don't get
- *(fonts)* what androiddemo checks of every script on Android, and where it was run
- *(android)* androiddemo checks text in every script as it starts, and CI requires it
- *(fonts)* what fontdemo --scripts checks, and where CI runs it
- *(visual)* fontdemo --scripts runs on X11, Windows and macOS, not blocking until its first green run
- *(android)* the long press on "Stipple日本!" selects "Stipple", a word of its own since UAX #29 words
- update screenshots from CI
- *(fonts)* what glyph positioning does per script, and how it was checked
- *(fonts)* how a script's fallback family is found on each system, and how it was checked
- *(fonts)* the script fallbacks pass clippy, and ask nothing where no font is installed
- *(fonts)* fonts.xml reads the same as Android 11 and Android 16 ship it
- *(fonts)* what of soft hyphens has a test, and that plain text wraps at the cost it had
- *(text)* wrapping text with no soft hyphen costs what it did before them
- *(fonts)* what a soft hyphen does in a line and where a line breaks at it
- *(text)* a caret step in a long line with no ASCII reads the characters next to it
- *(android)* the class loader's comment says what its file is named
- *(android)* Android 7 is the oldest release run, and what was checked on API 24 and 25
- *(api)* the library's rustdoc builds without a warning on Linux
- *(performance)* what a frame's layout and text cost since the baselines, and what was fixed
- *(layout)* the test switch of what measuring keeps reads as one expression (clippy)
- *(text)* a glyph's cache key is hashed once, not each time it is drawn
- *(layout)* a stack with no aspect-ratio child settles nothing, and allocates nothing for it
- *(layout)* an element measured in some space once in a pass isn't measured again
- *(text)* a face's stable id is hashed once, not three times per glyph
- *(video)* VA-API's display, the H.264 tests under a refusing driver, Android run
- *(video)* skip where the decoder won't open, wait by condition, the drop's limit
- *(app)* the renderer override an app reads in tests is the test's own
- *(canvas)* why a vector export loses a blend scope's mode, and how the modes would map
- *(gpu)* blend scopes of one mode in a row are one change of state
- *(gpu)* a frame's vectors are kept for the next, its quads copied once
- *(gpu)* the Vulkan threads test is required only where the suite is on Vulkan
- *(gpu)* the driver's device limit is 64
- *(video)* the crash at exit, counted before and after
- *(video)* wait for the paused status, not just the first frame
- *(video, audio)* closing a video, the outputs' latency, what was run
- *(video)* the MP4 Opus header workaround, and that it applies once
- *(perf)* web events are timed from rest; a job no runner took fails the run
- the Android emulator follow-ups (bars on GPU builds, the flare, sound)
- *(app)* an app run again after one left frames suspended has frames
- particles' blend mode, turned squares, interpolated drawing, draw calls
- *(game)* draw calls of square, disc and mixed particle systems
- *(video)* what an AAC decoder would take
- *(video)* sound, what plays it and how the picture follows it
- record the real X server and Android emulator runs
- blend modes (canvas, games, gpu, roadmap)
- *(render)* only look for blend scopes in a group when the scene has one
- *(metal)* make a blend mode's pipeline states when it is first drawn with
- *(vk)* make a blend mode's pipelines when it is first drawn with
- particles in games.md and the Phase 9 roadmap

## [0.0.11](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.10...stipple-v0.0.11) - 2026-12-21

### Added

- *(audio)* a kind set while the output is open reopens the Android stream as its usage
- *(audio)* session::on_interruption returns an id that remove_handler takes
- *(audio)* follow iOS interruptions and Android audio focus
- *(audio)* a session that follows interruptions, as a host-tested state machine
- *(gpu)* translucent windows under the GPU renderers on Windows, Linux and Android ([#77](https://github.com/KarpelesLab/stipple/pull/77))
- *(text)* grapheme clusters: emoji sequences and marks are one character to the caret, selection, Delete and ellipsis ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(android)* platform::android::set_java_vm, for a process started without the activity ([#104](https://github.com/KarpelesLab/stipple/pull/104))
- *(widgets)* word edges (\b, \B) in text_view's regex find, a Regex toggle in logview ([#90](https://github.com/KarpelesLab/stipple/pull/90))
- *(widgets)* the on-screen keyboard lifts a bottom sheet, safe-area padding ([#42](https://github.com/KarpelesLab/stipple/pull/42))
- *(linux)* static, libc-free builds (fullrust), and static musl
- *(a11y)* text attribute runs in rich text, on every bridge
- *(ios)* data tables, captions, and acting on what's scrolled out of view
- *(a11y)* items' positions in their set on every bridge that has them
- *(table)* scroll wide tables sideways, header following, frozen columns
- *(package)* Android libraries (AARs, jars) and the app's own resources, no Gradle
- *(dialog)* folder picker on iOS and Android, a Folder read and written by name
- *(assets)* Assets::open_fd hands an asset out as a file range
- *(a11y)* range values, tables, captions and text attributes on every bridge
- *(a11y)* relations, the X root window's AT_SPI_BUS, and acting on what's scrolled out of view
- *(scroll-bar)* hold-to-page, arrow buttons, two-way areas, accessibility roles, skins
- *(window)* windows reopen where they were left (App::remember_window)
- *(window)* app badge and progress on the Windows taskbar and the Linux launcher
- *(window)* window size limits follow the content's layout
- *(text)* emoji sequences as one glyph: morx for Apple Color Emoji, GSUB fixes for Segoe and Noto ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(video)* H.264 and HEVC through Media Foundation (Windows) and MediaCodec (Android)
- *(widgets)* long lines scroll sideways in text_view ([#90](https://github.com/KarpelesLab/stipple/pull/90))
- *(widgets)* regex find in text_view ([#90](https://github.com/KarpelesLab/stipple/pull/90))
- *(widgets)* inline completion in the combo box ([#85](https://github.com/KarpelesLab/stipple/pull/85))
- *(platform)* D-Bus activation of a single instance, and cargo stipple linux ([#88](https://github.com/KarpelesLab/stipple/pull/88))
- *(wayland)* owned windows are xdg-dialog-v1 dialogs, modal ones set_modal ([#81](https://github.com/KarpelesLab/stipple/pull/81))

### Fixed

- *(android)* notify the input method after edits and respect nested batches
- *(android)* preserve Gboard's composing span when stale offsets follow a deletion
- *(macos)* keep the field editor attached when restacking native views
- *(android)* preserve reversed selections and handle empty and unchanged composing regions
- *(ios)* mirror the field's Backspace rule for emoji and combining accents
- *(windows)* enable client alpha for translucent windows without acrylic
- *(ios)* report native text focus loss after the final UIKit edit
- *(android)* replace words Gboard marks for recomposition without duplicating them
- *(text)* let a fallback join emoji sequences the first color font splits
- *(ime)* apply mobile selections at cluster boundaries and keep keyboard documents in sync
- *(audiodemo)* resume the held tune on one tap and document incoming calls on iPhone
- *(ios)* ignore unknown interruption types and exercise AVAudioSession observers through Foundation
- *(text)* delete-surrounding is around the selection, which stays, as each IME protocol defines it
- *(text)* length limits, word motion, inline completion, typewriter text, badges and the Wayland title go by grapheme cluster ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(a11y)* a character is a grapheme cluster to AT-SPI, UIA and an assistive selection ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(ime)* delete-surrounding keeps surrogate pairs whole; each protocol's rule is written down ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(platform)* secure input is counted per window's focused password field ([#91](https://github.com/KarpelesLab/stipple/pull/91))
- *(widgets)* a password field shows one bullet per grapheme cluster ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(text)* text_view selects, lands and finds by grapheme cluster ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(gpu)* a transparent window nothing composites shows its background's color, as on the CPU
- *(gpu)* a layer nothing was shown in gives the window back to its bitmap
- *(android)* premultiply the CPU's frames in a translucent window
- *(package)* a simulator build's signature carries the app groups alone; extensions link their entitlements too ([#105](https://github.com/KarpelesLab/stipple/pull/105))
- *(ios)* the picker self-test helpers see a picker that waits for the one before it to leave
- *(examples)* nativegallery's self-test steps run one after the other, from the app's first turn
- *(android)* Notifications is NotDetermined until asked on Android 13+, so request prompts ([#103](https://github.com/KarpelesLab/stipple/pull/103))
- *(platform)* an app's set_secure_input isn't undone by a password field's focus ([#91](https://github.com/KarpelesLab/stipple/pull/91))
- *(ios)* link a simulator build's entitlements into its executable, so the Keychain works; require the round trip
- *(touchdemo)* the field's "Note" caption on macOS too
- *(secure-store)* an unsigned macOS process reads the login keychain from its first call
- *(api)* WindowPlacement is #[non_exhaustive] with a builder; AccessRange::between(min, max).value(v) replaces new(value, min, max)
- *(camera)* Android's reader is deleted only once no frame callback runs
- *(gpu)* NVIDIA samples its own tiled dma-bufs and udmabufs on Vulkan and GLES (6g)

### Other

- *(windows)* keep the console out of screenshots and verify the visible window
- update screenshots from CI
- refresh Ubuntu package indexes without reaching unrelated runner feeds
- *(android)* finish Gboard's pending word before taking over the input connection
- reconcile mobile gestures, clipboard and accessibility checks with CI logs
- *(ios)* isolate native gallery drags from the previous gesture's fling
- *(windows)* keep the OLE drag source clear of the drop target near screen edges
- describe mobile input checks and stale Gboard offsets
- *(nativegallery)* cover the focus order that makes the second select live
- *(windows)* require the verified Direct3D and CPU translucency comparison
- *(nativegallery)* exercise both Tab directions on the existing first responder
- *(windows)* require Noto to join the family as well as the flags
- *(android)* target a visible row after flinging the list
- correct emulator density and Wayland modal coverage
- refresh platform coverage notes against the Visual run and local Gboard checks
- refresh roadmap from Visual logs and document Gboard sheet verification
- *(android)* wait for Gboard to finish opening on a cold start
- *(a11y)* verify Orca reads a joined emoji and a combining accent as single characters
- record accessibility and iOS coverage from the Visual runs
- *(android)* measure the sheet against the IME frame and tap Gboard Backspace
- record measured translucent window results from the visual tests
- *(windows)* sample what was behind Glass without changing window order
- *(nativegallery)* check Tab in both directions before opening the select menu
- *(text)* exercise family fallback between individually drawn emoji
- check Windows flag fallback with a pinned Noto Color Emoji font
- run the iOS audio observer test inside the booted simulator
- *(text)* require emoji caret stops on Windows even when Segoe draws parts
- *(a11y)* read joined emoji and combining marks via AT-SPI and UI Automation
- *(windows)* verify the backdrop behind each glass capture
- *(audio)* isolate process-wide interruption listeners and policy across tests
- update screenshots from CI
- *(ios)* touchdemo gives the notification center thirty seconds to answer
- UIA's SetValue check expects the caret put down first; touchdemo waits for the fling to end before activating a row
- *(text)* the emoji caret checks are required on macOS, where they passed
- update screenshots from CI
- *(audio)* the audio session, and what was run of it where
- *(text)* clusters in text_view, password bullets, a11y characters; what delete-surrounding honours per protocol ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- nativegallery's notes of a late start or step go to the job summary (iOS, macOS, Windows)
- *(android)* androidservice's service-only process on the API 30 emulator, where set_java_vm alone gives the JavaVM
- what was checked of translucent windows under the GPU renderers
- *(windows)* a transparent window's swap chain isn't opaque any more
- *(windows)* raise the transparent window before capturing it
- *(text)* emoji sequences as one character to the caret; what ran on which font ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(text)* the cluster scan back from the caret stops at the line's start ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(text)* fontdemo --emoji checks caret stops, more sequences and an emoji-test.txt sweep; rich editor edits sequences whole ([#76](https://github.com/KarpelesLab/stipple/pull/76))
- *(ios)* extensiondemo carries a restricted entitlement, and its simulator build must still launch ([#105](https://github.com/KarpelesLab/stipple/pull/105))
- *(android)* androiddemo asks for notifications through permission::request ([#103](https://github.com/KarpelesLab/stipple/pull/103))
- *(android)* hand the JavaVM over from JNI_OnLoad; androidservice uses the secure store from its service ([#104](https://github.com/KarpelesLab/stipple/pull/104))
- *(touch)* a touch scroll's fling is an anim::Decay
- load system libraries through dlsym
- update screenshots from CI
- drop a committed __pycache__ file and ignore them
- update screenshots from CI
- *(android)* click the floating edit menu's Copy through an accessibility service, and require it
- the CI checks that became required, and the fixed macOS/iOS ones
- make the non-blocking checks that passed in every recent run required
- *(ios)* open the URLs through XCUITest; print nativegallery's text trace
- update screenshots from CI
- *(text, window)* plain text skips the emoji-sequence scan; cheap shape-cache hits; size limits kept while the view measures alike
- update screenshots from CI
- update screenshots from CI
- *(a11y)* hold a keyboard in sway's seat for the AT-SPI walk; the depth walk scrolls to the end before "Row 20"
- quote the macOS Dock progress step's run line (invalid YAML broke every Visual run)
- update screenshots from CI
- update screenshots from CI

## [0.0.10](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.9...stipple-v0.0.10) - 2026-11-20

### Added

- *(native)* live Win32 checkboxes and radio buttons, showing their own labels
- *(native)* drags and wheels on live sliders and selects scroll their list; Tab from iPad fields
- *(widgets)* combo box, searchable select with on_change, aspect ratio, focus-visible, and small widget gaps
- *(windows)* a menu bar on every window, menu commands that know their window, Activate without a token, WM_CLASS and launch tokens, restored bounds (#78, #79, #80, #87)
- *(widgets)* virtual_list scrolls to a row from code, follows its end, fills its parent, plain rows and paging; text_view for large read-only text (#84, #98, #90)
- *(window)* translucent windows with blur behind ([#77](https://github.com/KarpelesLab/stipple/pull/77)); Wayland fractional scales and live X11 Xft.dpi changes ([#86](https://github.com/KarpelesLab/stipple/pull/86))
- *(text)* color emoji (sbix, COLR v0/v1), default ligatures only, max_lines and ellipsis (#76, #93, #95)
- *(platform)* one instance per app, and macOS's Dock and system menus (#88, #89)
- owned and modal windows, programmatic focus, dialog keys and width (#81, #82, #83)
- *(package)* cargo install stipple gives cargo stipple; iOS signing through Xcode's cloud-managed certificates ([#100](https://github.com/KarpelesLab/stipple/pull/100))
- *(video)* play MP4 and Matroska files, VideoToolbox frames drawn by Metal without a copy (6g, #54)
- *(gpu)* Renderer::Auto presents to Wayland windows on a hardware Vulkan device (6h, #54)
- *(native)* text fields as real OS text controls under Theme::native
- *(native)* a real select and per-scroll-area clipping of live controls
- *(macos)* live AppKit controls under Theme::native
- *(windows)* live Win32 controls under Theme::native
- *(ios)* live UIKit controls under Theme::native, glass buttons on iOS 26
- *(native)* real OS controls under Theme::native: the retained host, planning and fallback
- *(platform)* secure storage for secrets: Keychain, Android Keystore, Credential Manager, Secret Service ([#70](https://github.com/KarpelesLab/stipple/pull/70))
- *(platform)* network status and change events ([#71](https://github.com/KarpelesLab/stipple/pull/71))
- *(package)* an Android app's own Java classes, dex files and manifest fragment ([#67](https://github.com/KarpelesLab/stipple/pull/67))
- *(ios)* app extensions and app groups in cargo-stipple; platform::shared_dir and extension_main ([#69](https://github.com/KarpelesLab/stipple/pull/69))
- *(platform)* URLs that open the app: custom schemes, universal links and App Links ([#72](https://github.com/KarpelesLab/stipple/pull/72))
- *(android)* JNI access for apps and activities started for a result ([#68](https://github.com/KarpelesLab/stipple/pull/68))
- *(vk)* Android hardware buffers imported on Vulkan, the camera's YUV through a sampler YCbCr conversion (6g)
- *(wayland)* a window on a hidden sway workspace is occluded

### Fixed

- *(menu)* an unbundled app's menu is named after its window again, not its executable
- *(mediabrowser)* the loader isn't idle while a worker is still loading
- *(video)* a video that falls behind still ends on its last frame
- *(bench)* leave with _exit on Android, past the emulator's GLES translator's exit abort; Mutter and KWin presents passing in CI
- *(native)* the switch's size isn't asked of AppKit or UIKit off the main thread
- *(test)* native alerts allowed only once App::run starts the loop, not when a test builds a handler
- *(examples)* nativegallery's Android clippy allow as a crate attribute
- *(examples)* nativegallery clippy-clean on Android (thread_local false positive)
- *(native)* live controls reachable through UIA, NVDA and VoiceOver; iOS touches stay the app's
- *(platform)* network backends' test builds clippy-clean on Apple, Windows and Android
- *(web)* pass over a fallback WebGPU adapter; the site check keeps every example in view
- *(gles)* the GLES renderer comes up on the Android emulator

### Other

- *(windows)* compose through the Japanese IME into a live EDIT
- *(windows)* require the steps that pass on the runner
- *(windows)* the OLE drop harness drags from its own window
- *(windows)* uia-patterns subscribes to UIA events from C#
- *(text_view)* sample the find highlight between glyphs, not where a tall glyph may reach
- update screenshots from CI
- *(text)* shaping positions glyphs once
- the Android cross-compile builds the library (not the host-only cargo-stipple bin); the AT-SPI check reads the button as one leaf; plain virtual_list rows measured under an overlay bar
- *(render)* glyph runs from cached coverage masks and the GPU glyph atlas; scroll_canvas_rect moves a canvas's pixels (#74, #75)
- web_theme_switch scaled by the runner's calibration, as it is work rather than a wait for the display
- a hung Android or iOS device fails the GPU corpus job in 75 minutes, not six hours; the AT-SPI walk sends a lost key up to three times
- update screenshots from CI
- *(android)* the a11y probe knows a node by where it starts, as a counter's label widens from 8 s to 10 s
- update screenshots from CI
- *(gpu)* the comparison corpus and the benchmark on the iOS simulator and the Android emulator ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- the touch strip test asks for classic scroll bars, an anchored float may sit a line above its wrapped anchor; gl-only Linux builds clippy-clean
- the Wayland GPU present under headless Mutter and KWin (non-blocking) ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- *(roadmap)* the native theme's GPU check passed on Metal (M5 Max)
- type into nativegallery's real OS text field on iOS, macOS and Windows
- the native theme's real controls on iOS, macOS and Windows (non-blocking)
- *(android)* drag between apps and open-URL checks passed in a CI trial run on API 34, 33 and 30
- *(android)* the open-URL check proves the intent, past Chrome's first run
- *(android)* drag between apps in split screen on API 33
- a test clock, so no test sleeps or depends on the runner's speed
- *(wayland)* explicit sync run against a real compositor (sway on NVIDIA)
- *(touch)* the non-fling drag holds still before lifting

### Added

- *(gpu)* the GPU comparison corpus, device-loss test and benchmark on the iOS simulator (Metal) and the Android emulator (GLES, Vulkan): `tools/gpu-mobile.sh`, and non-blocking `gpu-ios-sim` / `gpu-android` CI jobs (6h)
- *(bench)* `--renderer vulkan`, and `--renderer gl` measures OpenGL ES in a build that also has Vulkan
- *(window)* translucent windows: `App::transparent` / `WindowAttributes::transparent` keep the frame's alpha to the screen (macOS, Windows' DWM, X11's ARGB visual under a compositing manager, Wayland's ARGB buffers; Metal too), and `blur` blurs what shows through (`NSVisualEffectView`, acrylic, KDE's blur, `ext-background-effect-v1`); the `glass` example (#77)
- *(wayland)* fractional scales: `wp_fractional_scale_v1` + `wp_viewporter`, buffers drawn at the preferred scale (#86)
- *(x11)* the scale follows `Xft.dpi` while the app runs (`RESOURCE_MANAGER` changes) (#86)
- *(windows)* every window has the menu bar (drawn in each on Linux, its own `HMENU` on Windows), and `MenuItem::for_window` commands get the window they were picked from (#78)
- *(windows)* `WindowRequest::Activate(None)` raises a window and gives it focus on every desktop, quoting the user's last input (X11's event time, Wayland's input serial; Windows flashes the taskbar button when refused) (#79)
- *(x11)* `WM_CLASS`, `_NET_WM_PID` and `WM_CLIENT_MACHINE` on every window; the launcher's `DESKTOP_STARTUP_ID` (X11) and `XDG_ACTIVATION_TOKEN` (Wayland) are used for the first window and removed from the environment (#80)
- *(windows)* `WindowInfo::restored_position` and `restored_size`: where a maximized or fullscreen window goes back to (#87)
- *(canvas)* `AppHandle::scroll_canvas_rect`: move what a canvas shows in a rect without repainting it, only what the move uncovers painted (#75)
- *(bench)* `canvas_full_1x`, `canvas_full_2x` (a whole 200×60 terminal grid redrawn) and `canvas_scroll` (scrolled a line), with 16 ms budgets
- *(video)* `stipple::video`: play MP4 and Matroska files (`Video`, `video_view`), H.264 and HEVC through VideoToolbox drawn by Metal from its `IOSurface`s without a copy, H.264 through VA-API, MPEG-2 in software (oxideav), the browser's `<video>` on the web (the `video` feature; 6g, #54)
- *(package)* `cargo install stipple` installs `cargo stipple`, which runs the packaging scripts the app's own Stipple ships; iOS signing through Xcode's cloud-managed certificates (`STIPPLE_IOS_TEAM_ID`, an App Store Connect API key, optional upload); bundletool fetched when missing (#100)

- *(window)* windows that belong to another: `WindowAttributes::parent`, `.modal` (the parent blocked) and `.sheet` (macOS), on X11, Wayland, Windows and macOS; `MessageBox::window` shows a message box in, on or owned by a given window (#81)
- *(focus)* `Element::autofocus`, `Cx::focus` / `Cx::blur` and `AppHandle::focus` / `AppHandle::blur` move keyboard focus by element key (#82)
- *(widgets)* `dialog`: Escape and Back dismiss it (`cancel_on_escape`), Enter runs `default_action` / `default_button`, and `width`, `min_width` and `max_width` size it, clamped to the window (#83)
- *(platform)* one instance per app: `App::single_instance`, `platform::forward_launch` and `Launch` (arguments, directory, environment, activation token), over a Unix socket on Linux and macOS and a named pipe on Windows; `WindowRequest::Activate` brings a window up with the launch's token (#88)
- *(macos)* `App::on_reopen` (a Dock click), `App::on_open_files` (files dropped on the Dock icon, opened from the Finder), `App::dock_menu`, and `Menu::role(MenuRole::Window | Services | Help)` for the system's Window, Services and Help menus (#89)
- *(examples)* instancedemo: single instance, reopen, opened files and the Dock menu
- *(text)* color emoji in Apple Color Emoji (`sbix`) and in `COLR`/`CPAL` fonts such as Segoe UI Emoji (version 0 layers and version 1 paint graphs), resampled or kept vector at the window's scale and cached (#76)
- *(text)* `Element::max_lines(n)` and `Element::ellipsis(Ellipsis::End | Middle)`: text cut to its lines and its box with "…", read in full by screen readers (#95)

- *(widgets)* `ListState::scroll_to_row` / `reveal` from any handler, and `VirtualList::stick_to_end` (#84)
- *(widgets)* `virtual_list` fills its parent unless given a height; `VirtualList::plain`, `on_end_reached` for paging, `scroll_key` and `Cx::register_scroll_keyed` (#98)
- *(widgets)* `text_view`: a virtualized read-only text (a log) with selection across lines, copy, live append with a line cap, and find; the `logview` example (#90)
- *(text)* `SpanStyle::background`: a color behind a run of rich text (#90)
- *(core)* `TextHit::leaf`: which of an element's texts a press or drag is in
- *(widgets)* `combo_box` + `ComboBox`: a text field with matching suggestions below it; `Select::searchable`, a search field atop a select's list; both lists build only the rows in view and follow the keyboard's highlight (#85)
- *(widgets)* `select(..).on_change(cx, ..)` (#97)
- *(layout)* `Element::aspect_ratio` (#96)
- *(widgets)* `NavStackView::on_change`, `BottomSheetView::a11y_label`, `SwipeAction::icon_only`, `SwipeRow::radius`, `Tabs` with `equal` widths, `RefreshState::set_label`, `App::state_mut`, `Anchor::BelowFocus` (#99)

### Changed

- *(widgets)* `Dialog` is generic over the state (`Dialog<S>`) and has the `Dialog` role and its title as its label (#83)
- *(text)* discretionary and historical ligatures (`dlig`, `hlig`) are no longer applied: only the default features (`liga`, `clig`, `rlig`, `calt`, and what complex scripts require) (#93)
- *(widgets)* `VirtualList` takes the app state type (`VirtualList<'_, S>`) and its `height` is an `Option` (#98)
- *(menus)* closing the first window no longer takes the menu bar from the others (#78)
- *(render)* glyph runs are drawn from glyph coverage masks kept by the software renderer and from the glyph atlas on the GPU: a full 200×60 terminal grid redraws in about 3 ms on the CPU, 16× faster, and 60× faster on Metal (#74)
- *(render)* `RasterStats` counts the pixels of each render (a whole frame or an area), not of each rasterizer run inside it
- *(gpu)* `Renderer::Auto` draws on a hardware Vulkan device for Wayland windows too, as for X11's (6h)
- *(macos)* the application menu is named after the app (`app_info().name`), not the primary window's title (#89)
- *(widgets)* a `select` is 200 px wide unless a column stretches it, as a `text_field` is (#97)
- *(a11y)* the focus ring shows for the keyboard only (`:focus-visible`), except on text fields, and is drawn under the sheets, scrims and popups over its element (#94)
- *(widgets)* `Button::view` is a `Role::Button` whatever is added to it; an untitled sheet has no English "Sheet" name; a press on a button laid over an `on_pointer` element no longer reaches that element; `App::press_key(KeyInput::Escape)` goes back as the keyboard does, and `press_key_code(Tab)` honors `captures_tab` (#99)

## [0.0.9](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.8...stipple-v0.0.9) - 2026-11-16

### Added

- *(dnd)* drag files and text out of the app on iOS and Android
- *(ios)* iPad trackpad momentum, secondary click and pointer shapes
- *(gpu)* NV12 on Vulkan and Direct3D 11, the Android camera through external textures, the web's resampled layers and external sources (6g, 9c)
- *(examples)* mediabrowser, the Phase 3 reference application
- *(widgets)* TableSpec::on_key; a focusable slider with Role::Slider
- *(audio)* a voice's position, seeking and paused state
- *(gpu)* Wayland dma-bufs under Stipple's title bar, with explicit sync, on the compositor's GPU (6c)
- *(gpu)* the GPU as the default on macOS and X11 (6h); occluded windows stop drawing (6a)
- *(gpu)* Vulkan and GLES present to Wayland windows as dma-bufs (6c)
- *(gpu)* external images imported without a copy: dma-buf, IOSurface, DXGI shared handles, AHardwareBuffer (6g)
- *(game)* draw games on the GPU without a CPU frame or per-frame upload (9c)
- *(gpu)* the native theme under the GPU renderers, compared with the CPU
- *(mobile)* drops from other apps, iPad trackpad scrolling, hardware dead keys
- *(widgets)* place, wrap and size the rich editor's images; resize and move them by the pointer
- *(a11y)* UIA Value, Toggle, Selection, ExpandCollapse, Scroll and Text patterns, property, structure and notification events
- *(a11y)* macOS AXValue, text ranges, checkbox values, change notifications and scroll areas; iOS accessibilityScroll
- *(a11y)* scroll containers say where they are scrolled; AT-SPI scroll panes and toast announcements
- *(text)* mobile text editing: touch caret, selection handles, the system's edit menu
- *(gpu)* pace frames from the swapchain and the display's vblank
- *(widgets)* float the rich editor's images left or right, text flowing around them
- *(widgets)* rich text editor with Markdown and HTML export and import
- *(text)* text flowing around floats, shapes and images' opaque pixels
- scroll bars on every scroll container

### Fixed

- *(damage)* text running past its box is repainted where it runs
- *(api)* EditAction, EditMenu and RelativeWidth are #[non_exhaustive]
- *(web)* redraw the whole frame when Chrome gives a 2D canvas back blank
- *(ios)* touchdemo's pickers, caret menu and file drop pass again
- *(text)* load system fallback fonts off the UI thread once a field takes text input
- *(macos)* drop the legacy action override, so AXPress is listed again
- *(macos)* list the protocol's actions (AXPress…) next to AXScrollToVisible

### Other

- *(clippy)* clean on Android
- *(gpu)* skip the tiled dma-buf import on Vulkan with NVIDIA's driver
- *(touch)* settle a fling before the tap in the scroll-over-a-field test
- *(mobile)* real touches, timers, clipboard and URLs on the iOS simulator and Android emulators
- update screenshots from CI
- *(macos)* the depth check no longer expects the list scrolled back (that was AXScrollToVisible, now gone)
- *(android)* the a11y probe scrolls the vertical list, not the first scrollable node
- *(a11y)* scrolling, toasts, UIA patterns, macOS values; the depth checks
- list the framepacing example (native)
- *(a11y)* a Space or Enter that presses nothing is sent once more, as a lost Tab is
- update screenshots from CI

## [0.0.8](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.7...stipple-v0.0.8) - 2026-11-16

### Added

- *(gpu)* a glyph atlas and batched draws in every executor ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- *(gpu)* redraw only what changed, and present only that where the platform can ([#54](https://github.com/KarpelesLab/stipple/pull/54))

### Fixed

- *(gpu)* dashes in user space under a scale, as the software renderer draws them; the site check retries a failed example once
- *(android)* a scheduled notification's tap is heard with other notifications up

### Other

- a lost Tab between the field and Row 0 is sent once more (as the first Tab is); the site check saves what a failed example drew
- update screenshots from CI
- update the baselines from run 43795871802
- minimum Rust 1.95, for the current (much faster) oxideav releases
- update screenshots from CI
- *(gpu)* canvases kept as textures, uploaded only where invalidated; benchmark scenarios and GPU targets ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- update screenshots from CI
- *(android)* grant the notification permission before the scheduled checks in quick mode; find a notification's title anywhere in dumpsys (Android groups several under a summary)
- update screenshots from CI

### Added

- *(gpu)* windows on the GPU redraw only what changed, over the frame kept from before, and present only that where the platform can (`VK_KHR_incremental_present`, DXGI `Present1` dirty rectangles, `eglSwapBuffersWithDamage`) ([#54](https://github.com/KarpelesLab/stipple/issues/54))
- *(gpu)* a glyph atlas and batched draws: glyphs are packed into one texture per backend (grown, then evicted by least recent use), and runs of boxes, images, sprites and text that share a texture are one draw call (a widget window is a handful of draws instead of hundreds); `gpu::last_frame_draw_calls`, and draw calls in the bench report ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- *(gpu)* canvases are kept as textures on the GPU renderers and re-rasterized and uploaded only where invalidated (sub-rect uploads on Metal, Direct3D 11, Vulkan, GLES2, WebGPU and WebGL2); `gpu::stats`, `gpu::device_name`, `gpu::draw_scene_scaled` ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- *(bench)* `gallery_4k`, `sprites_10k`, `canvas_row` and `transition` scenarios, the GPU device and texture memory in the reports, hardware-GPU and memory budgets ([#54](https://github.com/KarpelesLab/stipple/pull/54))

### Changed (breaking)

- The minimum Rust version is 1.95 (was 1.88), for the current oxideav releases: oxideav-raster 0.1.5 and oxideav-ttf 0.1.9 rasterize and shape many times faster than the 0.1.3 / 0.1.8 Rust 1.88 could build; oxideav-svg 0.2, oxideav-image 0.0.7 and the newer audio decoders come with it

### Fixed

### Fixed

- *(gpu)* dashed strokes under a scale (a HiDPI window) have the dash lengths the software renderer draws: the GPU renderers stroke in user space, as oxideav-raster 0.1.5 does, where they dashed in device pixels
- *(android)* a tap on a scheduled notification is heard with other notifications up: each is in a group of its own, so the system no longer bundles it under a summary whose tap opens the app without its id

## [0.0.7](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.6...stipple-v0.0.7) - 2026-11-15

### Added

- *(gpu)* Vulkan scene executor, GLES on EGL window surfaces ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- in-app purchases: StoreKit, Play Billing over JNI, a mock store ([#56](https://github.com/KarpelesLab/stipple/pull/56))
- *(gpu)* the web renders on WebGPU, with WebGL2 as the fallback ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- runtime permissions and camera capture (#35, #34)
- list gestures: swipe actions on rows, pull to refresh ([#44](https://github.com/KarpelesLab/stipple/pull/44))
- drag tabs between windows and out into windows of their own ([#24](https://github.com/KarpelesLab/stipple/pull/24))
- keyboard hints on text fields and keyboard avoidance (#39, #38)
- *(gpu)* Direct3D 11 scene executor and flip-model DXGI swap chain ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- store packaging with cargo-stipple: signed .aab/APK and .app/.ipa ([#50](https://github.com/KarpelesLab/stipple/pull/50))
- rich text with inline icons, text outline and shadow, selectable text (#61, #46)
- share sheet, haptics, scheduled notifications (#36, #37, #57)
- localization: the user's languages, locale-aware formatting, plurals ([#47](https://github.com/KarpelesLab/stipple/pull/47))
- *(gpu)* renderer seam, App::renderer, and Metal end to end ([#54](https://github.com/KarpelesLab/stipple/pull/54))
- *(widgets)* page stack with back-gesture transitions, app bar, bottom sheet
- *(core)* Back declared by the view, touch pull-down hand-off, claimed presses
- edge to edge with the safe area, orientation, keeping the screen awake (#38, #58, #62)
- nine-slice images, image backgrounds and widget skins ([#60](https://github.com/KarpelesLab/stipple/pull/60))
- packaged assets: platform::assets() and AppHandle::load_asset ([#59](https://github.com/KarpelesLab/stipple/pull/59))
- scrolls fill by default, labeled checkboxes and switches, find/click test helpers

### Fixed

- *(gpu)* don't release Direct3D objects while the process exits ([#54](https://github.com/KarpelesLab/stipple/pull/54))

### Other

- *(visual)* fix the checks that broke while Visual runs kept being cancelled
- update screenshots from CI
- *(web)* the examples answer within a frame (GPU by default on real GPUs, faster builds, no frames out of view)
- compare.py and update_baseline.py read and write UTF-8 (Windows' cp1252 console couldn't print the table)
- benchmarks on every push, native and web, CPU and GPU renderers
- *(android)* wait_top defined before quick mode needs it; billing check non-blocking at first
- android.billing packs the Play Billing Library (#56, #50)
- report a scheduled notification's tap while the activity runs ([#57](https://github.com/KarpelesLab/stipple/pull/57))
- font-independent blur check; skip the CJK test when the CJK family has no CJK glyphs
- update screenshots from CI
- mirror only an app that declares its languages
- *(android)* retry send-trim-memory while the trim level settles after resuming
- CFF and CFF2 outlines, CJK collections, lazy system fallbacks ([#48](https://github.com/KarpelesLab/stipple/pull/48))
- update screenshots from CI
- no [workspace] table at all; fix an unused variable and mut
- one package; the examples are Cargo examples
- interactive documentation and examples on Pages
- run in the browser
- *(getting-started)* cargo add stipple, no git dependency
- ship docs/getting-started.md, which the tutorial doctest includes
- a getting-started tutorial, compiled and run in CI
- *(widgets)* one way to compose containers
- plan hardware rendering (Phase 6): direct presentation on every platform

### Added

- Benchmarks on every push: `examples/bench` times a window of widgets'
  first frame (1x, 2x), a hover (and the pixels it rasterizes), a wheel step
  over a 10,000-row `virtual_list`, a typed character, a theme switch, 2000
  sprites, layout of a ~4,000-element tree, text layout (cached, cold, CJK)
  and startup, as medians and p95s after a warm-up, on the software renderer
  and the platform's GPU one (`--renderer metal|gl|d3d11`), with a JSON
  report. `tools/bench/` runs it in headless Chrome, plus events dispatched
  to the running app timed to the next presented frame on software, WebGL2
  and WebGPU. `tools/bench/compare.py` checks a run against
  `perf/baseline/<runner>-<renderer>.json` (scaled by a CPU calibration loop
  in both runs, re-measured before failing) and the latency budgets in
  `perf/budgets.json`, and writes the table to the GitHub step summary. The
  new Perf workflow runs it on Linux (software, blocking; GL on llvmpipe),
  macOS (software, Metal), Windows (software, D3D11 on WARP) and the web.
  `App::present_frame` presents a frame on a `Surface` as a window does
  (an animation-only frame without a build, only the damage rasterized),
  for benchmarks and tests. See `docs/performance.md#benchmarks`.
- Store packaging (#50): `cargo-stipple` (`tools/package`, Python standard
  library plus a small Rust helper built against the app's own Stipple)
  reads `[package.metadata.stipple]` from the app's `Cargo.toml` (id, name,
  version and build, one icon image, orientations, languages and localized
  names, permissions and iOS usage strings, assets, minimum OS and target
  SDK) and writes, for Android, a signed Android App Bundle (proto manifest
  and resources from `aapt2`, `lib/` for arm64-v8a, armeabi-v7a and x86_64
  linked for 16 KB pages, assets, the receiver dex, the native targeting and
  bundle config) and a universal APK, with adaptive and legacy launcher
  icons, `strings.xml` per language, a locale config, an Android 12 splash
  colour and target SDK 35; and for iOS a `.app` (Info.plist with the
  launch screen, scenes, orientations, device families, usage
  descriptions, encryption flag and the SDK keys; the icon catalog through
  `actool`, or loose icons without Xcode; `InfoPlist.strings` per
  language; `PrivacyInfo.xcprivacy` with Stipple's required-reason APIs;
  assets; a dSYM) signed with an identity and provisioning profile from the
  environment (ad hoc without), zipped into an `.ipa`, or built for the
  simulator. Signing keys come from `STIPPLE_ANDROID_KEYSTORE*` and
  `STIPPLE_IOS_*`. See `docs/packaging.md`. CI packages `touchdemo` and
  `androiddemo`, launches the simulator `.app`, and has bundletool validate
  and split the bundle.
- Keyboard hints on text fields (#39): `.input_kind(InputKind::Number)`
  (and `Decimal`, `Phone`, `Email`, `Url`, `Search`), `.autocapitalize(..)`,
  `.autocorrect(bool)`, `.enter_action(EnterAction::Done)` (and `Go`, `Next`,
  `Search`, `Send`) and `.autofill(Autofill::OneTimeCode)` (and others) on a
  `text_field`, `text_area` or `password_field`. They become Android's
  `EditorInfo.inputType` and `imeOptions`, iOS's `UITextInputTraits`
  (`keyboardType`, `autocapitalizationType`, `autocorrectionType`,
  `returnKeyType`, `secureTextEntry`, `textContentType`) and the web
  textarea's `inputmode`, `enterkeyhint`, `autocapitalize`, `autocorrect`,
  `spellcheck` and `autocomplete`; desktops ignore them. Only plain text is
  capitalized and corrected by default. Each action key submits the field;
  `Next` then moves focus on (Enter too, on every platform).
- Keyboard avoidance (#39, the rest of #38): `WindowInfo::keyboard_inset`
  and `Cx::keyboard_inset()` give the on-screen keyboard's height (iOS's
  keyboard frame notifications, Android's `ime()` insets, the web's
  `visualViewport`). The App lays the view out above it, shrinks the safe
  area's bottom by it, and scrolls the focused text field's scroll
  containers just far enough to show it (whenever focus, the caret or the
  keyboard changes, on every platform).
- Tabs between windows (#24): `TabBar::on_detach(|s, index, at|)` runs when
  a tab is dragged out of every window of the app and let go (at a desktop
  point, `None` on Wayland), for a window of its own, and
  `TabBar::on_receive(|s, from_bar, from, to|)` when another bar's tab (in
  another window, say) is dropped on this one. Underneath, an in-app drag of
  an `Internal` payload goes on over the app's other windows (their drop
  targets hover and take it), and `Element::on_drop_outside(cx, |s, data,
  at|)` tells a drag source it was let go outside them all; a picture of the
  source follows the pointer outside the windows on X11 and Windows.
  `sessionsdemo` detaches sessions into windows of their own and moves them
  between windows' bars.
- Android: a tap on a scheduled notification while the activity is alive is
  reported (#57), through the windowless `org.stipple.android.Tapped`
  activity the APK's `classes.dex` now also holds
  (`platform::android_receiver_dex`), declared next to the `Alarm` receiver
  (see docs/platforms/android.md). Without it, such a tap still only brings
  the app forward.
- The web renders on the GPU (#54, Phase 6e): a module built with the `gpu`
  feature draws its frames with WebGPU through the canvas's `"webgpu"`
  context, or WebGL2 where the browser has no WebGPU, straight into the canvas
  (no read-back). The scene is lowered in the module and handed to the new
  `web/gpu.js` (imported by `stipple.js`, served next to it) as a compact op
  buffer each frame; images and glyph rasters are textures kept by identity.
  `stipple.js`'s new `renderer` option (`auto`, `software`, `gpu`, `webgpu`,
  `webgl2`) and the page's `?renderer=` override `App::renderer` as
  `STIPPLE_RENDERER` does natively (which also takes `webgpu` and `webgl2`
  now); `app.renderer` says what drew, `app.snapshot()` copies the last
  frame. A lost device is set up again once, then the app draws on the CPU on
  a fresh canvas. `examples/webdemo/gpucompare.html` diffs the comparison
  corpus on both APIs with the software renderer (CI, on SwiftShader), and
  the site's examples are built with `gpu` and checked with `?renderer=gpu`
  too. 2560×1600 widget frame in Chrome on an M5 Max: 37 ms on the CPU,
  2.8 ms on WebGPU.

- List gestures (#44): `swipe_row(cx, &state, access, key, SwipeActions)`
  puts leading and trailing `SwipeAction`s (label, icon, color,
  `.destructive()`) behind a `virtual_list` or plain list row: it follows a
  sideways finger or mouse drag (a vertical one still scrolls), opens on its
  buttons or springs back, runs the side's primary action on a full swipe
  (`.full_swipe(false)` turns it off), and a destructive action's row slides
  out while the rows below glide up; a trackpad's two-finger sideways scroll
  opens and shuts it; the actions are in the row's context menu (and the
  focused `virtual_list`'s, for its cursor row). `SwipeState` holds which row
  is open. `pull_to_refresh(cx, &state, access, on_refresh).child(list)`
  refreshes a `scroll` or `virtual_list` pulled down at its top on a touch
  screen, with UIKit's spinner under the content on iOS and Material's disc
  elsewhere, spinning until `RefreshState::finish`; "Refresh" is in the list's
  and its rows' context menus. `MotionTokens::swipe` times both. Example
  `listgestures`.
- The Menu key and Shift+F10 open the nearest context menu around the focused
  element when it has none of its own.
- Runtime permissions (#35): `platform::permission::status(Permission)` →
  `PermissionStatus::{Granted, Denied, NotDetermined, Restricted}`,
  `request(permission, done)` and `open_settings()`, for the camera, the
  microphone, notifications, photos and the location, and
  `AppHandle::request_permission(permission, |state, status| …)` answering on
  the UI thread. `AVCaptureDevice`, `UNUserNotificationCenter`,
  `PHPhotoLibrary` and `CLLocationManager` on iOS (the frameworks loaded on
  first use), `AVCaptureDevice` on macOS, `checkSelfPermission` /
  `requestPermissions` through the results fragment on Android (any
  permission now, what was asked remembered to tell refused from not asked),
  the Permissions API, `getUserMedia`, `Notification` and geolocation on the
  web; granted where nothing gates it.
- The camera (#34): `stipple::camera`. `Camera::open(CameraOptions::new()
  .lens(Lens::Back).resolution(w, h))`, every frame to `Camera::on_frame` on
  the capture thread as a `Frame` (YUV 4:2:0 planes with strides, borrowed
  from the camera's buffer, or RGBA on the web; timestamp, rotation,
  mirroring), `camera_preview(cx, &camera)` as a live viewfinder element
  (repainting alone, through the renderer for now), `preview_mapping` between
  frame and preview coordinates, the torch, zoom, `focus_at` /
  `focus_at_preview`, `set_lens`, `start` / `stop`, and pausing in the
  background. `AVCaptureSession` with a sample-buffer delegate on iOS and
  macOS, Camera2 through the NDK (`ACameraCaptureSession` into an
  `AImageReader`, no Java) on Android, `getUserMedia` with a hidden `<video>`
  on the web; Windows and Linux report `Unsupported`. New `cameraview`
  example (also as an Android APK); see `docs/camera.md`.
- In-app purchases (#56): `platform::store()` → `Store` with
  `products(&[ProductId], |Result<Vec<Product>, StoreError>|)` (localized
  title, description and price, price micros and currency, a subscription's
  period), `purchase(id, |PurchaseResult|)` (`Purchased`, `Pending`,
  `Cancelled`, `Failed`), `finish(&Transaction)` (finish, consume or
  acknowledge), `restore_purchases()` and `kind()`; every transaction
  (bought, restored, pending, unfinished from an earlier run) reaches
  `App::on_transaction(|state, &Transaction|)`, with the purchase token or
  transaction id and the signed receipt for a server to check.
  `AppHandle::store()` runs the callbacks as state updates. iOS uses
  StoreKit's original API through the Objective-C runtime (build-checked);
  Android drives the Play Billing Library (6 to 9) over JNI, its listeners
  `java.lang.reflect.Proxy` objects over a native `InvocationHandler` the
  backend defines in its run-time dex, so Stipple ships no Java; the library
  must be in the APK (Gradle, or `tools/android/billing.py`, which
  `STIPPLE_BILLING=1 build-apk.sh` uses). Desktops and the web answer
  `StoreError::Unavailable`. `Store::mock(MockStore)` (or
  `STIPPLE_STORE=mock`) is an in-memory store with scripted outcomes (Ask to
  Buy, interrupted purchases, owned items), and `App::run_pending` delivers
  its transactions in tests. New `storedemo` example and
  `docs/purchases.md`; CI runs the Android driver end to end against a
  stand-in for the library.
- Packaged assets (#59): `platform::assets()` reads files the app was
  packaged with by relative path (`read`, `open` as a `Read + Seek` reader,
  `exists`, `list`, and the `image`, `svg`, `font`, `sound` and `text`
  loaders): the APK's `assets/` through the `AAssetManager` on Android, the
  bundle's `assets/` on iOS and macOS, `assets/` next to the executable on
  Windows and Linux, `$STIPPLE_ASSETS`, and the directory given to
  `platform::set_assets_dir` (the source tree's, for `cargo run`). On the web
  `stipple.js` fetches them from its new `assets` URL, preloading its
  `preload` list for the blocking calls. `Assets::load` and
  `AppHandle::load_asset(path, decode, apply)` read and decode on worker
  threads (on the web, once the fetch is done) and hand the result to the
  state. `build-apk.sh` packs `examples/androiddemo/assets/`, the site serves
  and preloads each example's `assets/`, and `imagedemo` loads its PNG and
  SVG this way instead of `include_bytes!`.
- Nine-slice images (#60): `NineSlice::new(image, insets)` with `.region`
  (a part of an atlas), `.edges` / `.center` (`SliceFill::Stretch`, `Tile`,
  `Round`, `Hidden`), `.scale` (pixel art, hi-DPI), `.nearest()`, `.tint`,
  `.opacity` and `.padding`, drawn by `Scene::draw_nine_slice(dst, &slice)`:
  corners at their size, pieces snapped to physical pixels, on the software
  blit's fast paths and as quads on the GPU.
- `Element::background_image(...)`: a `NineSlice` frame, or a picture placed
  per an `ImageFit` (`BackgroundImage::image`), behind any element's content;
  the padding grows to the frame's insets, and per-state overrides
  (`.hovered(|e| e.background_image(&lit))`) swap it. An element with a
  background image gets no theme hover highlight.
- Skins (#60): `style::Skin` (buttons per state with `StateSkin`, panels,
  the dialogue box, bars with `BarSkin`, checkboxes and switches with
  `ToggleSkin`) on `Theme::skin` / `GameStyle::skin` dresses `button`,
  `menu_button`, `panel`, `dialog`, `pause_menu`, `GameOverScreen`,
  `DialogueBox`, `stat_bar` / `health_bar`, `progress_bar`, `checkbox` and
  `switch` in its frames. `gameui` has a "Painted" look ("Look" on its title menu).

- `NavStack` and `nav_stack` (#40): a stack of pages the app pushes and pops,
  the covered ones kept alive off stage, moving the platform's way
  (`PageTransition::Slide` under `Theme::native()` on iOS, `SharedAxis`
  under the Material motion, `Fade` elsewhere), the top page following iOS's
  edge swipe and Android's predictive back gesture; it takes Back while it
  can pop. `app_bar(cx, title)`: a back button, the title and actions, in
  Material's or `UINavigationBar`'s proportions.
- `BottomSheet` and `bottom_sheet` (#42): a modal sheet from the bottom edge
  on `SheetDetent`s (`Fit`, `Half`, `Full`, `Height`), with a grab handle,
  dragged and flung between detents or away, its content's scroll handing a
  pull at the top to the sheet on touch screens; the scrim, Back and Escape
  close it; a centered dialog on windows at least `SHEET_WIDE` wide.
- `Cx::on_back(BackHandler)`: a view takes Back (and the back gesture's
  progress, and optionally an unused Escape) while it's on screen; the last
  one declared gets it, before the App's `on_back` hook, and the App tells
  the system it would go back meanwhile.
- `MotionTokens::page` and `MotionTokens::sheet`, in every preset.
- `examples/navdemo`, in the browser too.
- Choosing the renderer: `App::renderer(Renderer::{Auto, Software, Gpu})`
  (`stipple::render::Renderer`) and the `STIPPLE_RENDERER` environment
  override (`software`, `gpu`, `metal`, `gl`, `d3d11`, `auto`). Frames fall back to the
  CPU when there's no GPU backend or device, when setting it up fails, and
  when the device is lost (set up again once). `Auto` is still the CPU.
- Metal renders whole scenes (feature `mtl`): the GLES2 executor's shaders in
  MSL, compiled at run time, and frames presented straight to a
  `CAMetalLayer` over the window's view on macOS (and iOS, compile-checked),
  in sRGB at the display's scale. It matches the software renderer within the
  GL tolerances, and a busy 2560×1600 frame takes about 1 ms instead of
  38 ms. `stipple::gpu::render_scene_scaled` now uses Metal on macOS. See
  `docs/gpu.md`.
- Direct3D 11 renders whole scenes on Windows (feature `d3d`, #54): the
  same shaders in HLSL, compiled at run time with `D3DCompile` from
  `d3dcompiler_47.dll`, on a hardware device or WARP, presented through a
  flip-model DXGI swap chain on the window (`CreateSwapChainForHwnd`,
  resized with the window and on DPI changes, at most one frame queued).
  A removed device falls back to the CPU as on Metal.
  `STIPPLE_RENDERER=d3d11` (or `d3d`) picks it; `Renderer::Gpu` and
  `render_scene_scaled` use it on Windows. CI compares it with the software
  renderer on WARP and screenshots a window drawn with it.
- Localization (#47). `platform::preferred_languages()` gives the user's
  languages as BCP 47 tags in order, `platform::locale()` their formatting
  conventions (the region's, with the OS's 12/24-hour clock, first weekday,
  and on macOS, iOS and Windows the separators and date/time formats), and
  `Event::LocaleChanged` / `App::on_locale_change` say when they change;
  `platform::set_preferred_languages` is an app's own language setting.
  `stipple::locale` formats numbers, percentages, money, dates and times
  (`Locale::format_number`, `format_currency`, `format_date`, …) from a
  built-in subset of CLDR, the same on every platform, with CLDR plural rules
  (`Locale::plural`), language negotiation (`locale::negotiate`) and a small
  message `Catalog` (`key = template` lines, plural forms, fallbacks).
  `DateTime` is a calendar date and time (`from_unix_local`, `now`). See
  `docs/localization.md` and the `localedemo` example.
- The layout direction follows the language shown: right to left for
  Arabic, Hebrew, Persian, Urdu… once `App::languages(["en", "he"])` says
  which languages the app ships. An app that doesn't declare them is never
  mirrored, since its UI's language is unknown.
  `Theme::follows_locale`, on in every preset, is turned off by
  `Theme::layout_direction`.
- A message box's default "OK" button and iOS's accessibility values
  ("on", "checked", "expanded"…) are in the user's language.
- The system's share sheet: `AppHandle::share(Share::new().text(..).url(..)
  .file(name, bytes, mime), |state, outcome| ..)` (or `platform::share`), with
  an anchor for an iPad's popover: `UIActivityViewController` on iOS, the
  `ACTION_SEND` chooser on Android (files through `MediaStore`),
  `NSSharingServicePicker` on macOS and `navigator.share` on the web;
  `ShareOutcome::Unavailable` elsewhere.
- Haptic feedback: `platform::haptic(Haptic::Success)` (selection, light,
  medium, heavy, success, warning, error) through UIKit's feedback
  generators, `View.performHapticFeedback`, `NSHapticFeedbackManager` and
  `navigator.vibrate`.
- Scheduled notifications: `platform::schedule_notification(
  &ScheduledNotification::new(id, notification).after(d))` (`.at(time)`,
  `.repeating(interval)`), `cancel_notification`, `cancel_all_notifications`,
  `pending_notifications`, `request_notification_permission`, and
  `App::on_notification_tapped` / `Event::NotificationTapped` for the one the
  user tapped. iOS through `UNUserNotificationCenter` triggers, Android through
  `AlarmManager` and a broadcast receiver (shown with the process gone when
  the APK carries the receiver from `platform::android_receiver_dex`), timers
  while the app or page runs on the desktops and the web.

- Test helpers on `App` that find elements as a screen reader knows them:
  `app.find(Role::CheckBox, "Buy milk")` (where it is, whether it's checked),
  `find_all` (every match), `find_text("1 left")` and
  `app.click(Role::Button, "Add")`, which clicks the element's middle. They
  lay a changed state out first, so no `render_once` is needed between a
  change and a lookup. `Role` is in the prelude.
- `Toggle`, the spec behind `checkbox`, `switch` and `radio`, for a control
  whose label isn't shown (`.label_visible(false)`) but still names it.
- Fonts with CFF or CFF2 (PostScript) outlines: `.otf` files and collections
  such as `NotoSansCJK-Regular.ttc` (Android, Linux) and Hiragino (macOS,
  iOS), CID-keyed ones included, load, shape, fall back and draw like
  TrueType fonts; system font discovery no longer skips them (#48).
- Text falls back to the system's CJK, emoji and symbol fonts by default:
  `Font::system_default()` has the system fallbacks, and each is loaded the
  first time text needs it, so Japanese, Chinese and Korean draw without the
  app asking. A Korean family follows a CJK one without Hangul.
- On the web, `stipple.js`'s `font` option takes a list of URLs: the first is
  the app's font, the rest its fallbacks (a CJK font, say).
- Edge to edge on phones (#38): `App::edge_to_edge(true)` draws under the
  status bar, the notch and the home indicator (iOS) or the system bars
  (Android, which go transparent, their icons dark or light to suit what's
  under them), and `cx.safe_area()` (also `WindowInfo::safe_area`) says how
  far in to keep the controls, updated as the device turns; `safe_area(cx)`
  is a column padded by it. `navigation_bar` runs its background under the
  home indicator and `toasts` keep clear of it by themselves. On the web,
  a page with `viewport-fit=cover` reports `env(safe-area-inset-*)`.
- Orientation (#58): the iOS view follows a rotation (and iPad split view
  or Stage Manager), with a new size and safe area inside the rotation's
  animation; `WindowInfo::orientation()`; `App::orientations(..)` and
  `AppHandle::set_orientations(..)` (`Orientations::PORTRAIT`,
  `LANDSCAPE`, ...) restrict or lock it on iOS and Android.
- Keeping the screen awake (#62): `AppHandle::set_keep_awake(true)` on iOS,
  Android, the web (Screen Wake Lock), macOS, Windows and Linux.
- `examples/screendemo`: edge to edge with the safe area outlined, the
  orientation locked and the screen kept awake.
- Rich text (#61): `RichText::new().push("Sold ").bold("Potion").icon(coin)`,
  runs with their own `SpanStyle` (color, font, weight, slant, size,
  decoration) and images in the line (`InlineIcon`, with alt text), wrapped
  and reordered for right-to-left text as one text. `label`, `heading` and
  `paragraph` take one (or a string, as before); `Element::rich_text` and
  `Scene::fill_rich_text` too.
- Text outlines and shadows: `Element::text_outline(TextOutline::new(2.0,
  black))` and `.text_shadow(TextShadow::new(offset, color).blur(2.0))`, and
  the same on `TextPaint` (`Scene::outline_layout` / `shadow_layout` for a
  `TextLayout`). Drawn from the glyphs' outlines, so the GPU path caches
  them as it caches glyphs.
- Selectable text (#46): `.selectable()` on a label or paragraph (or a
  container of them) lets the user select it with the mouse (drag,
  double-click a word, triple-click a line), extend it with Shift+arrows,
  copy it with Ctrl/Cmd+C or the context menu (Copy, Select All), and on a
  touch screen select a word with a long press. It shows the I-beam, becomes
  the primary selection on Linux, and reaches screen readers (AT-SPI).
- Vulkan (#54, Phase 6c): the scene executor on Vulkan (feature `vk`, Linux
  and Android; `libvulkan` loaded at run time), drawing everything the GLES2
  and Metal ones do, with its shaders as GLSL and checked-in SPIR-V
  (`tools/shaders.sh`, glslang pinned, and a CI job that fails on drift). It
  presents straight to X11 windows (`VK_KHR_xcb_surface`, on a libxcb
  connection of its own) and Android's (`VK_KHR_android_surface`); Wayland
  windows get the frame read back. `STIPPLE_RENDERER=vulkan`, and
  `Renderer::Gpu` tries Vulkan, then OpenGL ES, on Linux and Android. It also
  builds on macOS over MoltenVK, for working on it.
- The GLES2 executor presents straight to an EGL window surface on X11 (EGL's
  XCB platform) and Android instead of reading back, and builds for Android.
- CI runs the GPU corpus on Vulkan under lavapipe, screenshots `widgetsdemo`
  presented with each of Vulkan and GLES under Xvfb, and starts androiddemo
  built with `vk` on the emulator (`STIPPLE_APK_FEATURES=vk` for
  `build-apk.sh`, then `test-renderer.sh`).

### Changed (breaking)

- Android: the content rectangle no longer shrinks for the soft keyboard;
  its height is `keyboard_inset` and the App lays the view out above it,
  as on iOS and the web. A plain text field's `inputType` is now
  `0xc001` (sentences capitalized, auto-correct) instead of `0x4001`.
- `platform::request_notification_permission` is gone:
  `platform::permission::request(Permission::Notifications, |status| …)`
  replaces it (and `status` reads it without asking).
- `NavigationBar::bottom_inset` is gone: the bar takes the window's safe
  area by itself.
- `MotionTokens` has two more fields, `page` and `sheet`.
- `App::touch` hands the finger's pointer events to `on_pointer` handlers
  first, as the run loop does.
- `TextLayout` lines can differ in height (each is as tall as its tallest
  run or image): `TextLayout::line_height(line)` gives one. `Font::layout`
  no longer ties the layout's lifetime to the font.
- `scroll(cx)` and `scroll_horizontal(cx)` take no length: a scroll
  container fills the space its column (or, sideways, its row) leaves free,
  shrinks first when its siblings need the room (down to 100 px or its
  content), and elsewhere is as long as its content up to the space there
  is. `.height(h)` / `.width(w)` fix the length, as for any element.
  `scroll(cx, 200.0).grow(1.0)` is now `scroll(cx)`.
- `checkbox`, `switch` and `radio` take a label:
  `checkbox(cx, "Buy milk", checked, on_toggle)`. It is drawn next to the
  control (after a checkbox or radio button, before a switch), a click on it
  toggles the control, and it is the control's accessible name. Text styles
  set on the control (`.strikethrough()`, `.weight(..)`) reach the label,
  not the check mark.

### Changed

- The web is faster (docs/performance.md#on-the-web): `Renderer::Auto`
  draws with WebGPU / WebGL2 when the browser runs them on a hardware GPU
  (`stipple.js` checks once per page; SwiftShader stays on the CPU); an app
  scrolled out of view, in an iframe off its page or in a hidden tab draws
  no frames (`stipple_visible`); the site builds its modules with SIMD, LTO
  and `wasm-opt -O2`, and with the newest oxideav its toolchain can build
  (raster and shaping several times faster). On the examples at a pixel
  ratio of 2, a hover went from up to 380 ms to under 2 ms of work.
- The CPU renderer: a floating overlay that stays up (a toast) no longer
  makes every frame a whole one, and a rectangular clip around content well
  inside it is left out (it cost a mask the size of the repainted area).
- `Font::with_system_fallbacks()` loads each system fallback when text first
  needs it rather than at once.
- Stipple says on stderr which GPU API it draws with whenever it sets one
  up (not only with `STIPPLE_RENDERER`), and, once, when frames go straight
  to the window. `render_scene_scaled` uses the API `STIPPLE_RENDERER` names.

### Fixed

- Android: reading an asset that isn't there no longer crashes on Android 15
  (`AAsset_close` was called on the null asset).

### Other

- The repository is one package, no longer a workspace: the examples are
  Cargo examples (`cargo run --example todo`), each in `examples/NAME/main.rs`,
  and what each shows is in `tools/site/examples.toml`. The published crate
  is unchanged.

## [0.0.6](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.5...stipple-v0.0.6) - 2026-11-15

### Added

- sensible defaults — a system font, centered rows, stretched columns, placeholders, PNG export

### Fixed

- placeholders reach every screen reader; text paints inside its padding; align_self in grids

### Other

- *(widgets)* widgets take cx; one button, one text input
- update screenshots from CI
- *(api)* one naming convention for setters
- *(api)* one public path per item; menu and tray plumbing private; audit in CI
- *(atspi)* send the first Tab again if a fresh virtual keyboard lost it
- *(api)* platform follows the API guidelines
- *(api)* core, layout, geometry and anim follow the API guidelines
- *(api)* widgets, style, render and the crate root follow the API guidelines
- *(api)* game and audio follow the API guidelines
- API guidelines, and a rustdoc-JSON audit of the public API

### Changed (breaking)

- Widgets take the view's `cx` first and read the theme from it: no more
  `let theme = *cx.theme();` and `&theme` on every call. `label(cx, "Hi")`,
  `heading(cx, ..)`, `checkbox(cx, checked, on_toggle)`,
  `select(cx, options, &state, field)`, `NavigationBar::…view(cx)`,
  `TitleScreen::…view(cx)`, and so on for every widget in `widgets` and
  `game::ui`. Widgets that only draw take `&Cx<S>`, those that register
  handlers `&mut Cx<S>`, so `row(vec![label(cx, ..), button(cx, ..).on_tap(cx, ..)])`
  compiles.
- One way to compose containers: build the frame, then add its children with
  the new `Element::children(vec![…])` and `Element::child(el)` (for any
  stack, grid or layers). The frame's call has released `cx` by the time the
  children are built, so they can register handlers; no more closures or
  `let`s built ahead for the borrow's sake. `row(vec![…])`, `column(…)` and
  `grid(…)` keep taking their children.

  | Before | After |
  |---|---|
  | `panel(cx, \|cx\| vec![…])` | `panel(cx).children(vec![…])` |
  | `toolbar(cx, \|cx\| vec![…])` | `toolbar(cx).children(vec![…])` |
  | `scroll(cx, h, \|cx\| content)`, `scroll_horizontal(cx, w, …)` | `scroll(cx, h).child(content)` (or `.children(…)`) |
  | `game::ui::menu_list(cx, \|cx\| vec![…])` | `menu_list(cx).children(vec![…])` |
  | `game::ui::setting_row(cx, label, \|cx\| control)` | `setting_row(cx, label).child(control)` |
  | `split_pane(cx, &state, field, first, second)` | `split_pane(cx, &state, field).panes(first, second)` |
  | `open_dialog(cx, title, body, actions, on_dismiss)` | `dialog(cx, title, on_dismiss).child(body).actions(actions).open(cx)` |
  | `game::ui::pause_menu(cx, title, buttons, on_resume)` | `pause_menu(cx, title, on_resume).children(buttons).open(cx)` |

  `panel`, `toolbar`, `menu_list` and `setting_row` now take `&Cx`. A dialog
  without actions no longer leaves an empty row (and its gap) at its bottom.
- `Cx::themed(theme, |cx| …)` builds part of a view under another theme (for
  previews and theme galleries); `Cx::theme()` returns the theme in effect.
- One button: `button(cx, "Save")`, and the `Button` spec for the other
  variants and custom content
  (`Button::new("Delete").variant(Variant::Danger).view(cx)`,
  `Button::from_content(icon).view(cx)`). Removed `button(theme)` (the empty
  button-colored box), `button_labeled` and `button_variant`.
- One text input: `text_field(cx, &state.name, |s| &mut s.name)` and
  `text_area(…)` edit a new `TextInput` state (an `EditBuffer`, with
  `max_length` and `read_only`, and `text`, `set_text`, `clear`, `take`).
  `Element::on_submit(cx, ..)` runs on Enter in a single-line field (or a
  password field) and `Element::on_change(cx, ..)` after each edit; a
  single-line field no longer inserts a newline on Enter. Removed
  `text_editor`, the `&str` + `on_key` `text_field`, and `edit_string`. A
  field clips text and placeholders longer than it.
- Toolbar buttons: `tool_button(cx, "Save")` and the `ToolButton` spec
  (`ToolButton::from_icon(icon, name)`, `.selected(on)`), made to act with
  `.on_tap`; removed `tool_icon_button` and `tool_toggle`.
- `open_menu(cx, at, menu, on_close)` takes a `Menu` of `MenuItem`s (the same
  data as the menu bar and context menus), drawn like a context menu; picking
  an item runs it and then `on_close`. Removed `menu_item` and `menu`.
- Removed `widgets::setting_row` (a demo composite: a swatch, a spacer and a
  button).
- Handlers and accessors need no type annotations where `cx` comes first:
  `|s| s.n += 1`, `|s| &mut s.name`. The README, docs and examples drop them.

- One naming convention for setters (see "Naming" in
  `docs/api-guidelines.md`; `api-audit.py` now flags `with_*` builders and
  `get_*` getters). Chainable setters take the bare property name, `&mut self`
  setters are `set_*`, getters have no `get_` (this also renames the `with_*`
  setters added earlier in this release):

  | Before | After |
  |---|---|
  | `Theme::with_{accent, palette, typography, spacing, radius, font_size, motion, focus, layout_direction, follows_system}` | `Theme::{accent, palette, …}` |
  | `Theme::with_native(bool)` | `Theme::native_controls(bool)` (`Theme::native()` stays the preset) |
  | `GameStyle::with_{font, font_bytes, accent, background, surface, text, text_muted, danger, success, warning, radius, font_size, focus}` | `GameStyle::{font, font_bytes, accent, …}` |
  | `WindowAttributes::with_{title, logical_size, position, min_size, max_size, maximized, fullscreen, icon, decorations, resize_increments, focus, dark, background}` | `WindowAttributes::{title, logical_size, …}` |
  | `FileDialog::with_{title, file_name, accept}` | `FileDialog::{title, file_name, accept}` |
  | `ClipboardContent::text(t)`, `::image(i)` / `.with_{text, html, image}` | `ClipboardContent::from_text(t)`, `::from_image(i)` / `.{text, html, image}` |
  | `Decoration::underline(s)`, `::strikethrough()`, `::overline()` / `.with_{underline, strikethrough, overline, color}` | `Decoration::NONE.underline(s)`, `.strikethrough()`, `.overline()`, `.color(c)` |
  | `FontStyle::with_{weight, italic}` | `FontStyle::{weight, italic}` |
  | `Camera2D::at`, `with_{zoom, rotation, snap, shake}`; `Camera2D::shake(amount)` | `Camera2D::{position, zoom, rotation, snap, shake}`; `Camera2D::add_trauma(amount)` |
  | `Tilemap::at` | `Tilemap::origin` |
  | `Toasts::with_{placement, bottom_offset}` (and the `placement()`, `bottom_offset()` getters) | `Toasts::{placement, bottom_offset}` (getters removed; `set_*` stay) |
  | `ColorPicker::with_alpha(bool)`, `with_swatches` | `ColorPicker::alpha_strip(bool)`, `swatches` |
  | `PasswordField::with_{label, reveal_button}` | `PasswordField::{label, reveal_button}` |
  | `TouchControls::with_{stick, button}` | `TouchControls::{stick, button}` |
  | `Typewriter::with_speed`, `RebindCapture::with_timeout` (and its `timeout()` getter) | `Typewriter::speed`, `RebindCapture::timeout` (getter removed) |
  | `GamepadInfo::with_ids`; `GamepadState::with_{button, axis}` | `GamepadInfo::ids`; `GamepadState::set_{button, axis}` (`&mut self`) |
  | `ScrollDelta::with_phase`, `TextLayout::with_align_width`, `SoftwareRenderer::with_background` | `phase`, `align_width`, `background` |
  | `Spring::with_params` (and the `params()` getter) | `Spring::params` (getter removed) |
  | `App::with_viewport_content` | `App::viewport_content` |
  | `EditBuffer::with_direction` | removed: `set_direction` |
  | `Cx::window_title(t)` | `Cx::set_window_title(t)` |
  | `MenuItem::get_shortcut`, `get_submenu` | crate-internal |

  Kept: `Color::with_alpha` (derives a copy of a plain value), the `Font`
  derivations (`with_fallback`, `with_fallbacks`, `with_system_fallbacks`,
  `with_face`, `with_weight`), `with_*` constructors (`Spring::with_velocity`,
  `SpringParams::with_response`, `SpriteAnimation::with_durations`,
  `Cx::with_handle`) and `KeyValues::get_or`.
- One public path per item: gamepads are only at `stipple::gamepad` (not
  `stipple::platform::gamepad`), `Shortcut` only at `stipple::core`. The
  `Native*` menu and tray types, `TRAY_ID_BASE`, `App::native_tray` and
  `Tray::activate_command` (platform plumbing) are no longer public.
- *(game, audio)* the public API follows `docs/api-guidelines.md`:
  - `#[non_exhaustive]` on `audio::{PlayParams, MusicParams, Tone, AudioStats, AudioError, Waveform}`, `game::{Camera2D, PixelViewport, PixelLayout, Tilemap, TouchButton, TouchStick, TouchPoint, ParseBindingError, Playback, ShowTouch}`, `game::save::{Loaded, SaveInfo, SlotInfo, SlotState, ParseKeyValuesError}` and `game::ui::{GameStyle, Bar, RebindCapture, BindingRowState, Capture}`: build them with their constructors and setters (fields stay public to read and assign), and match the enums with a `_` arm.
  - New setters: `Camera2D::{at, with_zoom, with_rotation, with_snap, with_shake}`, `Tilemap::at`, `GameStyle::{with_background, with_surface, with_text, with_text_muted, with_danger, with_success, with_warning}`, `BindingRowState::{capturing, conflicts}`.
  - `SpriteSheet::grid_spaced(image, w, h, margin, spacing)` is `SpriteSheet::from_grid(image, SpriteGrid::new(w, h).margin(m).spacing(s))`.
  - `Actions::axis2(left, right, up, down)` is `axis2((left, right), (up, down))`.
  - `game::ui::title_screen(theme, title, subtitle, menu, footer)` is `TitleScreen::new(title, menu).subtitle(..).footer(..).view(theme)`, and `game_over_screen(theme, title, lines, menu)` is `GameOverScreen::new(title, menu).line(label, value).view(theme)`; both take `.backdrop(None)` to show the game behind them instead of the theme's opaque background.
  - `game::ui::dialogue_box(cx, theme, speaker, &text, portrait, on_activate)` is `DialogueBox::new(&text, on_activate).speaker(..).portrait(..).view(cx, theme)`.
  - `game::ui::fullscreen_row` takes an `on_change(&mut S, bool)`, so the game can save the setting.
- *(style)* `Theme`, `Palette`, `Typography`, `Spacing`, `MotionTokens` and `FocusLook` are `#[non_exhaustive]`: build them from a preset and chainable setters (`MotionTokens::standard().press_scale(1.0)`, `Palette::dark().primary(c)`, `Theme::light().with_palette(p)`, new `with_typography`, `with_spacing`, `with_native`, `with_follows_system`) or assign fields. New `Palette::light`/`dark` and `Default`.
- *(render)* `Scene::fill_text(text, origin, &TextPaint)` replaces `fill_text(font, text, origin, size, color)`; `TextPaint::new(&font, size, color)` can carry a `Decoration`. `Scene::draw_decoration(baseline, width, &TextPaint)` replaces the five-argument form (the metrics come from the paint's font).
- *(render)* `Decoration`, `FontStyle`, `ImageOptions`, `FontMetrics`, `FontFamilyInfo` and `RasterStats` are `#[non_exhaustive]` (use the constructors and `with_*` setters); `DrawCmd`, `Filter`, `ImageError`, `ImageFit`, `ImageSource`, `LineJoin`, `TextDirection` and `UnderlineStyle` are `#[non_exhaustive]`. `Scene::primitive_count` is crate-internal; `Scene::into_vector_frame_region` and `vector_frame_region` are gone.
- *(widgets)* `table` takes the sort callback on the spec: `TableSpec::new(..).on_sort(f)` (`TableSpec` is now `TableSpec<'a, S>`). `tree` takes the model on the spec: `TreeSpec::new(&model)` replaces `TreeSpec::default()` plus a model argument.
- *(widgets)* `Toasts::push_for` is replaced by `push` followed by `Toasts::dismiss_after(id, duration, &handle, field)`.
- *(widgets)* `Column`, `TableSpec`, `TableState`, `TreeSpec`, `TreeRow`, `VirtualList`, `RowInfo`, `DisplayText` and `Toast` are `#[non_exhaustive]`, as are `NavBadge`, `NavIcon`, `NavLook`, `RowHeight`, `SelectionMode`, `TabIndicator`, `ToastKind`, `ToastPlacement` and `Variant`.
- *(app)* `CloseResponse` is `#[non_exhaustive]`. The `FrameRenderer`, `MenuFn`, `ThemeFn`, `TrayFn`, `ViewFn`, `ViewportInputFn` and `WindowChangeFn` aliases are crate-internal (no public signature used them), and `stipple::Lifecycle` is only at its canonical path, `stipple::platform::Lifecycle` (and in the prelude).
- *(core)* `Element`'s fields are private: build elements with their
  constructors and modifiers. `LayoutStyle`, `SizeOverride`, `TextStyle`,
  `ElementKind`, `Semantics`, `KeyConfig` and `Reactive` are internal.
- *(core)* `LayoutNode`'s fields are private; read a laid-out tree with
  `bounds()`, `children()`, `rtl()`, `transform()`, `opacity()`, `affine()`
  and `to_local()`. `NodeContent` and `ScrollTargets` are internal.
- *(core)* The runtime's plumbing is internal: the `*_at`, `find_*` and
  `collect_*` tree queries (`hit_test`, `local_point` and `node_to_window`
  stay), `diff_trees`, `apply_scroll`, `mark_native_states`, `caret_index_at`,
  `paint_focus`, `paint_focus_look`, `paint_hover`, `paint_preedit`,
  `ime_state`, `secure_focused`, `promote_tap_focus`, `MemoCache`,
  `Handlers::dispatch_*` (`Handlers::dispatch` stays), and the `Cx` methods
  the app drives a build with (`take_overlays`, `take_context_menus`,
  `set_scroll_state`, `set_drop_states`, `take_drop_queried`,
  `take_window_title`, `window_info_read`, `frame_requested`,
  `set_window_size`, the memo-cache seeding), `ScrollRequests::take` and
  `Menu`/`MenuBar`/`Tray::to_native`.
- *(core)* One path per item: the `core::a11y`, `core::keys`, `core::menu`,
  `core::runtime` and `core::tab_focus` modules are private (their public
  items are at `stipple::core::*`). `Axis`, `LayoutDirection` and `Track` are
  only at `stipple::layout` (and the prelude), `Font` only at
  `stipple::render`, `set_pointer_modifiers` only at `stipple::platform`.
- *(core)* `#[non_exhaustive]`: `Align`, `Anchor`, `KeyInput`,
  `ViewportEvent`, `Role`, `FocusGroup`, `PointerEventKind`, `PinchPhase`,
  `Damage` (match them with a `_` arm), and `BoxStyle`, `Effect`,
  `OverlaySpec`, `Shortcut`, `AccessNode`, `DragMotion`, `DropState`,
  `PointerEvent`, `WheelEvent`, `PinchEvent`, `PointerInfo`. Build a
  `BoxStyle` with `BoxStyle::filled(color).radius(r).border(c, w)` and an
  overlay with `OverlaySpec::new(content, anchor).modal(true).dismiss(id)`;
  `Effect` gains `opacity()` and `transform()` setters, `DragMotion` a
  `new()` for tests.
- *(layout)* The flex and grid solvers (`Constraints`, `FlexItem`, `Span`,
  `TrackItem`, `solve_main_axis`, `solve_tracks`, `break_lines`,
  `place_cells`, `span_extent`, `mirror_spans`, `clamp_len`) are internal;
  `Track` is `#[non_exhaustive]`.
- *(geometry)* `Transform` is `#[non_exhaustive]`: start from
  `Transform::IDENTITY` (or `default()`) and chain its builders.
- *(anim)* `Easing` and `Motion` are `#[non_exhaustive]`, and so are
  `Tween`, `Spring`, `SpringParams`, `Decay`, `Delay` and `Repeat`: build
  them with `new`, the presets and the `AnimationExt` combinators.
- *(render)* `Font::layout_in(text, size, max_width, ui)` drops its
  `direction` parameter: it lays out with `TextDirection::Auto`, the only
  direction the UI's affects (use `Font::layout` for an explicit one).
- *(platform)* follows `docs/api-guidelines.md`. The backend plumbing is no
  longer public: the `Window` trait, `ControlFlow`, `backend::run` and the
  per-OS backend modules (`headless`, `macos`, `windows`, `wayland`),
  `A11yNode` / `A11yRole` (the `access` module), `wake`,
  `MenuPopup`, `clipboard::ClipboardRead`, `clipboard::format`,
  `frame::{request, suspended, wanted, elapsed}`,
  `native::{render, clear_cache, watch, motion_scale}`, `WindowRequest::apply`,
  and on Android `ARect`, `ANativeActivityCallbacks`, `log`,
  `present_to_native_window` and `ANativeActivity`'s fields. The modules the
  repository's harness examples drive (`a11y`, `uia`, `scm`, `shm`, `sandbox`,
  `backend::x11`, `backend::ios`, `backend::web`) are `#[doc(hidden)]`.
- *(platform)* `platform::menu` and `platform::shell` are no longer public
  modules: use `platform::{Shortcut, NativeMenu, …, mnemonic, mnemonic_at,
  mnemonic_range}` and `platform::{notify, open_url, open_path, Notification,
  tray_shown}`.
- *(platform)* `#[non_exhaustive]` structs: `Modifiers` (build with
  `Modifiers::CTRL | Modifiers::SHIFT`, or `Modifiers::COMMAND`), `KeyEvent`,
  `ScrollDelta`, `Touch` (new `Touch::new`), `DragOffer`, `WindowAttributes`
  (new `with_dark`, `with_background`), `WindowInfo`, `ImeState`, `DoubleClick`,
  `Shortcut`, `NativeMenu`, `NativeMenuBar`, `NativeTray`, `Notification`,
  `FileDialog`, `FileContents`, `MessageBox`, `MessageInput`, `MessageResponse`,
  `ClipboardContent`, `ClipboardFormats` (new `NONE`, `HTML`, `IMAGE`, `|`),
  `FrameStats`, `NativeDeco`, `NativeState`, `SystemLook`.
- *(platform)* `#[non_exhaustive]` enums (add a `_` arm when matching):
  `PointerButton`, `ScrollUnit`, `ScrollPhase`, `TouchPhase`, `DropData`, `Ime`,
  `KeyLocation`, `OptionAsMeta`, `CursorIcon`, `UserAttention`, `BackGesture`,
  `BackEdge`, `NativeMenuItem`, `ClipboardKind`, `MessageKind`,
  `GamepadButton`, `GamepadAxis`, `NativeControl`.
- *(core)* Stacks align like CSS flexbox: a row (`row`, a horizontal
  `Element::stack`) centers its children across by default, and a column
  stretches the ones without a width to its own (a row in a column spans
  it, so a `spacer()` in it pushes). Cross-axis `Stretch` now leaves a child
  sized on that axis alone, as grid cells already did; a text field's default
  width yields to it. Children that relied on sitting at the top of a row or
  at a column's left need `.align(Align::Start, Align::Start)` on the stack
  or `.align_self(Align::Start)`.
- *(app)* An app draws text with the system's default font
  (`Font::system_default()`) when it sets none, instead of drawing no text;
  where there's none (or on the web without the page's `font` option) it says
  so once on stderr, logcat or the console. `App::no_font()` draws no text,
  for font-independent pixel tests.

### Added

- *(docs)* [Getting started](docs/getting-started.md): a todo list built step
  by step, from `cargo new` to a headless test. Its Rust blocks are doctests
  or excerpts of the new `examples/todo` (checked by that crate's tests), and
  CI runs `todo --selftest`, which types, ticks, deletes and saves a PNG.
- *(core)* `Element::align_self(Align)`: a child's own cross-axis alignment
  in a stack, and its vertical alignment in a grid cell (CSS's `align-self`);
  `Element::justify_self(Align)` is its horizontal alignment in a grid cell
  (`justify-self`). Neither affects children of `layers`.
- *(widgets)* `Element::placeholder(text)` on `text_field`, `text_editor`,
  `text_area` and `password_field`: a muted hint while the field is empty and
  not composing, exposed to accessibility as `AccessNode::placeholder`: the
  AT-SPI description, `AXPlaceholderValue` on macOS, UI Automation's
  `HelpText` on Windows, `accessibilityHint` on iOS, the node's hint text on
  Android 8.0 and later (`setHintText`), and `aria-placeholder` on the web.

### Fixed

- `motiondemo`'s code field drew two borders; the field itself turns red now,
  and Enter checks the code.

- *(core)* A text element's `.padding(..)` now places its glyphs inside the
  padding (they were drawn at the box's corner, as in `motiondemo`'s list
  labels); the caret, selection, underline, click-to-caret and input-method
  positions follow, and right to left the padding mirrors as an image's does.
- *(render)* `Pixmap::encode_png()` and `Pixmap::save_png(path)`. The
  examples' `--shots`/`--png` modes and `themegallery`, `material3demo` and
  `gpudemo` write PNGs instead of PPM or raw RGBA files.

## [0.0.5](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.4...stipple-v0.0.5) - 2026-11-15

### Added

- *(game)* saving — atomic settings and save slots (Phase 9f)
- *(toasts)* snackbar placement, an action button, swipe to dismiss ([#43](https://github.com/KarpelesLab/stipple/pull/43))
- *(platform)* app directories and bundle information ([#49](https://github.com/KarpelesLab/stipple/pull/49))
- *(game)* game UI — theme, spatial navigation, menus, settings rows, HUD (Phase 9e)
- *(game)* gamepad and pointer-lock input in Actions, touch controls (Phase 9b)
- *(audio)* audio output on every platform and a mixer (Phase 9d)
- *(game)* sprites, pixel-art scaling, tilemaps, a camera and fast blits (Phase 9c)
- *(pointer)* pointer lock with relative motion (Phase 9b)
- *(gamepad)* gamepads on every platform (Phase 9b)
- *(game)* the game loop, input state and actions (Phase 9a/9b)
- *(widgets)* bottom navigation bar ([#41](https://github.com/KarpelesLab/stipple/pull/41))
- *(widgets)* chips — choice and filter groups ([#45](https://github.com/KarpelesLab/stipple/pull/45))
- *(focus)* buttons and other tap-activated controls take keyboard focus
- *(atspi)* register again when the registry or the accessibility bus restarts
- *(atspi)* caret, selection and labelled-by relations for text fields
- *(a11y)* X11 and Wayland windows serve their tree over AT-SPI, registered with the registry
- *(ios)* saved state only comes back after a system kill, not a swipe-away
- *(core)* memoized subtrees with handlers, derived values, animation frames without a rebuild
- *(motion)* modal scrims fade in with their dialog; OS-drawn controls cross-fade
- *(mobile)* iOS back swipe, saved state on iOS and the web, picker receive-side test
- *(mobile)* document pickers on iOS and Android, notifications on Android
- *(motion)* overlays animate out, and the segmented tabs slide their indicator
- *(android)* predictive back and state saved across process death
- *(android)* InputConnection, accessibility node provider, Back and app lifecycle
- *(widgets)* stateless popups and toasts use the core's enter and layout animations
- *(widgets)* built-in widgets animate by default, with per-theme motion tokens
- *(ios)* UITextInput composition, UIAccessibility, live appearance, notifications and app lifecycle
- *(windows)* input methods through the Text Services Framework
- *(anim)* enter/exit transitions and layout animations for keyed elements
- *(windows)* runtime windows, titles and geometry on every desktop backend
- *(widgets)* middle-click closes a tab, double-click renames it
- *(widgets)* tab bar, password field, color picker and message boxes
- *(keys)* raw key events, key repeat and IME for custom elements
- *(clipboard)* X11 paste, primary selection, HTML and images
- *(canvas)* custom-paint elements with partial invalidation
- confirm close and quit, window focus, attention, Wayland decorations
- *(input)* raw pointer and wheel events for custom elements
- *(text)* system fonts by name, bold/italic, per-element fonts, fallbacks, metrics and decorations

### Fixed

- *(a11ydemo)* map Role::RadioButton
- *(native/macos)* draw native controls on the main thread only
- *(ios)* drop the saved state when the app closes its own scene session
- *(android)* don't report the host view focusable to accessibility, so TalkBack stops on labels
- *(ios)* a scene app's launch isn't a return to the foreground
- *(windows)* deliver events queued by sent messages before waiting again
- *(uia)* don't panic dropping a window's provider tree while its thread exits
- *(uia)* a window's root provider answers with the current tree; the walk hit-tests with the window in front
- *(uia)* …Fragment and …FragmentRoot are interfaces of their own, with their own vtables
- *(uia)* providers say they're server-side (0x2), with COM threading
- *(ios)* a document picker whose presentation UIKit delays still counts as shown
- *(ios)* check a document picker presentation took, and present again if not
- *(macos/a11y)* keep the vended accessibility elements alive between requests
- *(uia)* QueryInterface answers only the interfaces the provider implements
- *(ios)* present a document picker once the previous one has finished leaving
- *(a11y)* what an out-of-process screen reader needs on Windows, macOS, iOS
- *(touch)* a pinch can start with a finger that caught a fling; androiddemo's test finds its button
- *(ios)* accessibility frames in screen coordinates, set directly
- *(ime)* an empty field reports no text, so TSF compositions survive the App's echo
- *(android)* keep typed keys as text while an input method is connected
- *(windows/tsf)* try every way to start the self-test's composition, log it, and fall back to IMM32 on failure
- *(wayland)* name keys a virtual keymap types, and don't guess their position

### Other

- *(android)* a uiautomator dump that misses a node retries instead of ending the script
- gamedemo, a small game on Phase 9
- a newer push cancels the CI and Visual runs still going for the older one
- quote a run line ending in a colon (the workflow didn't parse)
- *(games)* point to pointer lock and gamepads
- Phase 9 — 2D games (loop, input, gamepads, sprites, audio, game UI)
- *(pages)* deploy the web demo to GitHub Pages
- oxideav-raster 0.1.3, for preserveAspectRatio (image fit)
- *(async)* Android wakes its looper with ALooper_wake
- update screenshots from CI
- *(a11y-dbus)* check caret, selection, relations and a registry restart
- *(ios)* verify swipe-away discard on an iPad simulator
- screen-reader checks required (NVDA, VoiceOver, Orca, TalkBack, the sway AT-SPI walk)
- update screenshots from CI
- TalkBack's footnote says it passes in CI
- TalkBack passes in CI
- *(ime-windows)* required, after three passing runs in a row
- NVDA, VoiceOver, Orca and the AT-SPI walks pass in CI
- update screenshots from CI
- *(android)* drive the edge swipe step by step so its progress reaches the app
- *(talkback)* grant the demo's notification permission so its dialog doesn't hold TalkBack's focus
- update screenshots from CI
- *(nvda)* bring the navigator back to the focus after say-all; the window name on foreground is only reported
- drive real screen readers in CI (NVDA, VoiceOver, TalkBack)
- *(ime-windows)* stop the foreground trick's Alt tap from putting the window in menu mode
- update screenshots from CI
- *(uia)* pass a real null class to FindWindowW
- wait for a document picker to be really on screen before accepting a delayed presentation
- *(uia)* take the window found by title and process without requiring its UIA name to be the title, and say what it found
- *(uia)* find touchdemo's window by title (checked to be the started process's)
- *(roadmap)* macOS animates at full rate on CI now (36 frames during asyncdemo's load)
- *(uia)* take the window from its handle instead of searching the desktop
- *(ime)* Windows PowerShell 5 has no [ushort] type accelerator; use [uint16]
- android CI: API 33 and 30 emulators, the edge swipe for real, and a two-finger pinch
- *(ime)* real input methods on Wayland (fcitx5 under sway), attempts on Windows and macOS
- *(a11y)* check accessibility from outside the app, as screen readers do
- *(macos)* present only the damage, as native-layout sRGB; frame clock stats
- androiddemo test: wait for gesture navigation to settle, and only report when the emulator doesn't take an edge swipe as back
- pinch, long-press context menus, sideways scrolling and touch on the web
- update screenshots from CI
- *(text)* cache glyph outlines when painting text, and drop glyph cache keys for the software rasterizer
- update screenshots from CI
- *(roadmap)* the iOS and Android checks now pass in CI
- don't count frames in the selftest; a slow runner draws few
- update screenshots from CI
- render whole scenes on the GPU: images, paths, layers, canvases
- don't attach a buffer before the window's first configure
- say which object and error a protocol error names
- *(fonts)* the underline's centre, not its top, must sit below the baseline
- Payload::is_empty is only used by the Linux backends
- publish the sessionsdemo screenshots
- *(x11)* wait for IBus to register its XIM server before starting the app
- update screenshots from CI

## [0.0.4](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.3...stipple-v0.0.4) - 2026-11-10

### Added

- *(core)* interaction states, per-state overrides and implicit transitions
- *(anim)* interruptible animations, keyframes, staggers and effects
- transforms and group opacity for any element and its subtree

### Other

- Reduced motion from the OS, and theme changes that cross-fade
- transforms are Animatable; CI runs motiondemo's selftest
- transforms guide and transformdemo; mark the Phase 8 item done
- update screenshots from CI
- *(roadmap)* spell out the IME and mobile gaps
- update screenshots from CI

## [0.0.3](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.2...stipple-v0.0.3) - 2026-11-08

### Fixed

- fix wrapped-text sizing, Wayland resize and the macOS title; publish screenshots

### Other

- *(windows)* report the OLE drop without failing the job, with progress lines
- a click that only moves focus repaints; touchdemo waits for the keyboard
- *(windows)* fix the OLE drop script's compile and exit code
- *(windows)* drive the OLE drag with synthesized mouse input
- a click or tap on a plain text field focuses it
- *(windows)* keep the OLE drag loop turning and bound it in time
- *(web)* the two-app screenshot is for the record; the selftest checks it renders
- *(ios)* print the input part of the app's debug log and upload the logs
- give the emulator 90 s to type a word
- chain the iOS self-test's steps; log the app's debug output in CI
- real-time multi-app web screenshot; timestamped debug logs and a patient widgets check
- cache shaped runs per font, by text and size
- *(scroll)* wait for wheel scrolling to settle before the mouse-drag check
- drag and drop
- drag and drop on X11 (XDND), Windows (OLE) and macOS (dragging methods)
- windows, macos: receive drops
- receive drops through wl_data_device
- receive drops over XDND; dropdemo example and an XDND source script
- drag-and-drop events, drop targets with readable drag-over state, in-app drags
- touch scrolling and the iOS keyboard
- android, ios: report every finger, and the iOS keyboard (UIKeyInput)
- Event::Touch for every finger, and drag-to-scroll with fling in the toolkit
- tray icons, notifications and opening URLs
- traydemo, and CI checks for the tray, notifications and open_url
- os integration: open_url, notifications and tray icons
- mirrored right-to-left layouts
- a mirrored UI (--mirror), checked in CI on X11, Windows and macOS
- mirrored right-to-left layouts (LayoutDirection)
- *(menus)* native context menus, mnemonic underlines, how menus are tested
- *(menus)* drive the native menus on Windows and macOS, check Alt cues on X11
- native context menus on macOS and Windows, underlined mnemonics
- a looser spinner frame count, for slow headless Chrome in CI
- web accessibility, input methods, theme and several apps
- webdemo, ci(web): check IME, ARIA, the color scheme and a second app
- ARIA overlay, IME and dead keys, prefers-color-scheme, several apps per page
- checkbox and switch roles, a checked state, and every role in the platform tree
- Phase 8, a rich animated reactive UI
- update screenshots from CI
- *(web)* run the selftest in real time and read its report from the server log
- *(web)* a 60 s virtual-time budget for the selftest
- poll the connection even when a wake is due
- *(menus)* open File with Alt+F, since the runner's xdotool sends F10 with Alt held
- update screenshots from CI
- report web selftest errors, parse newer compare output, log App presses and presents
- a real NativeActivity backend
- menudemo, a Menus X11 visual check and docs/menus.md
- a declarative menu model, native menu bars on macOS and Windows, a drawn one elsewhere, and context menus
- docs, ci: input methods, dead keys and compose
- NSTextInputClient on the view for input methods and dead keys
- IMM32 input methods with inline composition
- preedit and commit events, inline composition, and compose sequences on X11 and Wayland
- bididemo, visual-bidi CI job and docs for bidirectional text
- right-to-left and bidirectional layout and editing
- update screenshots from CI
- the web backend, and what works where
- a real backend, with exports in the library
- update screenshots from CI
- ask only for more frames than the timer builds
- *(x11)* diagnose the widgets demo by its own pid
- understand keysyms named by value; asyncdemo: start the selftest's work once the loop runs
- fix a timing-dependent hover test, relax the spinner frame count, log input
- select, number input, split pane, toolbar and toast
- display-driven frame clock and a turning spinner
- virtualized lists, table and tree
- size limits, maximize, fullscreen, icon and cursor shapes
- wayland clipboard, and following theme changes live
- update screenshots from CI
- image and svg
- grid, wrapping and min/max constraints
- scroll, modifiers and more keys on Wayland, Windows and macOS
- text editing: undo/redo, word movement, double-click selection
- clipboard and file dialogs on Windows and macOS
- update screenshots from CI
- add AppHandle: timers and background work wake the event loop
- update screenshots from CI
- *(web)* install ImageMagick for the canvas check
- record platform-fidelity work; plan Phase 7, app-ready parity
- update screenshots from CI
- make the repository root the stipple crate; the wasm target is an example
- add platform guides, the native theme, high-DPI and CI
- make the repository root the stipple crate; the wasm target is an example
- run full-screen, and fill the safe area with the theme's background
- update screenshots from CI
- render at the display's scale; center text in its line
- render at full resolution on high-DPI macOS and Windows
- fill the screen at full resolution, add touch input; fix self-drawn widgets
- update screenshots from CI
- *(windows)* pass a real null class name to FindWindowW
- add Theme::native: OS-drawn controls on Windows, macOS and iOS
- *(windows)* find the window by title; a hidden start hid the app too
- remove stray empty .log files and ignore *.log
- *(readme)* add CI, crates.io, docs.rs and license badges
- fix intra-doc links left over from the crate merge

### Added

- Native context menus on macOS (`NSMenu`) and Windows (`TrackPopupMenuEx`):
  `Element::context_menu` shows the system's popup there, through the new
  `Window::popup_menu` and `Menu::to_native` / `Menu::commands`; Linux, and
  `menu_bar_in_window(true)`, keep the drawn one.
- The drawn menus underline mnemonics while the keyboard drives them (Alt held,
  F10, Alt+letter, a key in an open menu), as Windows does, through the new
  `Element::underline` and `menu::mnemonic_at`.
- CI drives the native menus: on Windows from PowerShell (the `HMENU` read back,
  `WM_COMMAND`, Alt+E plus a mnemonic, Ctrl+D, the native context menu), on
  macOS through an in-process self-test (`STIPPLE_COCOA_MENU_SELFTEST`).
- `menudemo` logs each command it runs and has a note field and an Edit >
  Copy Summary item on Ctrl+C / ⌘C.

- Tray icons, notifications and opening URLs. `App::tray` declares a tray
  icon (`Tray`: tooltip, icon, a `Menu`, a click action) as a function of the
  state: a notification-area icon on Windows, an `NSStatusItem` on macOS, and a
  `StatusNotifierItem` with a dbusmenu menu over D-Bus on Linux; picks arrive
  as `Event::MenuCommand`, clicks as the new `Event::TrayActivated`, and
  backends implement `Window::set_tray`. `platform::notify` (and
  `AppHandle::notify`) shows a desktop notification, and `platform::open_url` /
  `open_path` (and `AppHandle::open_url`) open a URL or file in its default app,
  through the XDG portal or `xdg-open`, `ShellExecuteW`, `NSWorkspace`,
  `UIApplication`, an Android intent or `window.open`. `web/stipple.js` gains
  the `open_url` and `notify` imports (and `openUrl` / `notify` options). See
  `docs/os-integration.md` and `examples/traydemo`, which CI runs on Linux
  (against a mock desktop on D-Bus), Windows and macOS.

- Touch scrolling on Android and iOS: a finger dragged in a scroll container
  scrolls it once past an 8 px slop (taps still click, and the press is
  cancelled when it scrolls), flings on when it lifts while moving, stops at
  the ends, and a touch stops a fling. Every finger is reported as the new
  `Event::Touch` (`Touch { id, phase, position }`, `TouchPhase`); the first is
  still the pointer, so mice, wheels and existing widgets are unchanged.
  `App::touch` and `App::advance_fling` drive it in tests.
- The iOS keyboard: the view adopts `UIKeyInput` and becomes first responder
  (showing the on-screen keyboard) while a text input has focus;
  `insertText:` types, `deleteBackward` deletes, and a hardware keyboard's
  arrows, Escape, Tab, F-keys and Ctrl/Cmd shortcuts arrive as key events.
  `backend::ios::simulate` drives the view for simulator self-tests.
- `touchdemo`: a text field over a list a finger scrolls, with a self-test the
  iOS simulator job runs; `androiddemo` gains a list the emulator job swipes.
- Drag and drop. Files and text dropped from other applications arrive as
  `Event::DragEnter` / `DragOver` / `DragLeave` / `Drop` (`DragOffer`,
  `DropData`) over XDND on X11, `wl_data_device` on Wayland, OLE
  `IDropTarget` and `WM_DROPFILES` on Windows and `NSDraggingDestination` on
  macOS. `Element::on_drop` and `on_drop_of` make drop targets; views read a
  target's `DropState` (over, accepted, pointer position and an eased level)
  with `Cx::register_drop` + `Cx::drop_state` + `Element::drop_target` to
  animate it, or get the app's highlight; `Element::drag_source` drags items
  inside the app. `examples/dropdemo` shows an animated drop zone. See
  `docs/drag-and-drop.md`.
- The web catches up with the desktops: `stipple::web_app!(app)` generates a
  web app's exports and `web/stipple.js` is its whole page side, so an app no
  longer copies the glue. Timers and `AppHandle::update` wake the app through
  `setTimeout`, `requestAnimationFrame` drives animations (and stops when
  idle), `devicePixelRatio` sets the scale, the canvas follows resizes, and
  keys, modifiers, the wheel, cursor shapes and the clipboard (through paste
  and copy events) work. See `docs/platforms/web.md`.
- `dialog::open_file_contents` and `dialog::save_file_contents`: open a file's
  name and bytes through a callback, and save bytes, on every platform, the web
  included (an `<input type=file>` and a download). `FileDialog` gains
  `file_name` and `accept`.
- `stipple::platform::time::Instant`: std's `Instant` natively, and a
  `performance.now()` clock on the web, where std's panics.
- `webdemo` shows a spinner, timers, a text editor and file buttons, and its
  `index.html#selftest` checks them in headless Chrome in CI.
- Accessibility on the web: `web/stipple.js` mirrors the accessibility tree as
  ARIA elements in an invisible overlay over the canvas; clicking one (a
  screen reader's "activate") taps its node, and focus is kept in step both
  ways.
- Input methods and dead keys on the web, through a hidden `<textarea>` at the
  caret: composition events become `Ime::Preedit` and `Ime::Commit`.
- `Theme::native()` on the web follows `prefers-color-scheme` (live, as
  `Event::ThemeChanged`) and the CSS `AccentColor` where the browser has one.
- Several apps on one page: each `start` call in `web/stipple.js` runs its own
  instance of the module (compiled once); `start` takes `label` and
  `title: false`. `examples/webdemo/multi.html` runs two.
- `Role::CheckBox`, `Role::Switch` and `Element::checked`: checkboxes and
  switches report their state to assistive technologies (`AccessNode::checked`).
  The platform tree (`A11yNode`) carries `selected`, `expanded` and `checked`
  and names every role; the desktop bridges report the new ones as before.

- Right-to-left and bidirectional text, through `oxideav-scribe`'s Unicode
  Bidirectional Algorithm: labels, paragraphs and editors lay out Hebrew,
  Arabic and mixed lines in visual order, with the paragraph direction detected
  from the first strong character or set with `Element::direction` /
  `TextDirection`; right-to-left paragraphs align right and wrap correctly.
  In `EditBuffer`, Left and Right move visually, selections in mixed text show
  as several rectangles, and clicks map to logical positions. New
  `Font::layout` / `TextLayout` (caret positions, hit-testing, selection
  rectangles) and `Scene::fill_layout`. See `docs/bidi.md` and
  `examples/bididemo`.
- Mirrored layouts for right-to-left UIs: `Theme::with_layout_direction`
  (`LayoutDirection::Ltr` by default, `LayoutDirection::from_env` and
  `for_language` to follow a locale) and `Element::layout_direction` for a
  subtree. Right to left, rows run from the right, horizontal `Align::Start`
  is the right edge, grid columns count from the right, the `left` padding
  inset lands on the right, and `Auto` text lines up on the right
  (`Font::layout_in`). Sliders and progress bars fill from the right and drags
  on mirrored elements are mirrored (`DragMotion::mirrored`); tree triangles
  and submenu arrows point left; Left/Right swap in trees, split panes and
  menus; popups, submenus, dropdowns and toasts open from the right. New
  `layout_with_direction`, `LayoutNode::rtl`, `Span::mirrored`,
  `mirror_spans` and `Insets::mirrored`. `drag_hit_at` also returns whether
  the element was mirrored. `bididemo --mirror` shows a mirrored UI, checked in
  CI on X11, Windows and macOS. See `docs/bidi.md`.
- Menus: `App::menu` declares a menu bar (`MenuBar`, `Menu`, `MenuItem`) as a
  function of the state, with shortcuts (`Shortcut`), enabled and checked
  states, separators and submenus; `Element::context_menu` attaches a context
  menu. macOS shows a native `NSMenu` menu bar with the standard application
  menu, Windows a native `HMENU`, and Linux a menu bar drawn in the window with
  keyboard navigation. See `docs/menus.md` and `examples/menudemo`.
- `Role::MenuBar`, `Role::Menu` and `Role::MenuItem`, mapped by the
  accessibility bridges; `KeyCode::Alt`, `KeyCode::ContextMenu`,
  `Event::MenuCommand`, `Window::set_menu_bar`, `Anchor::Popup` and
  `Anchor::RightOf`; `App::press_key_code`, `App::release_key_code`,
  `App::right_click_at` and `App::menu_command` for scripted input.
- A real Android backend: `android::start` runs the app's `main` on a UI thread
  from `ANativeActivity_onCreate`, and `App::run` drives it from an `ALooper`
  through the whole `NativeActivity` lifecycle (window created, resized and
  destroyed, focus, pause and resume, configuration changes, destroy). Touch
  and mouse input, hardware keys and the soft keyboard, `AppHandle` wakeups and
  timers, `AChoreographer` frames, the screen density as the scale factor,
  night mode and the Android 12 accent color (followed live), system bars in the
  app's colors, fullscreen, and the clipboard through JNI. `androiddemo` is now
  a full app, and CI drives it on an emulator (tap, typing, timers) and uploads
  screenshots. See `docs/platforms/android.md`.
- `Window::set_text_input_active`, which the app calls with whether a text
  input has focus, so touch platforms can show their on-screen keyboard.

- System clipboard on Wayland, through `wl_data_device`.
- Following dark mode and accent-color changes while the app runs, on Windows,
  macOS and Linux: `Event::ThemeChanged`, `Window::set_dark` and
  `Theme::follows_system`.
- window control: minimum and maximum size, maximize, fullscreen and the window
  icon (`App::min_size` & co., `WindowAttributes::with_*`, `AppHandle::window`)
  on X11, Wayland, Windows and macOS
- mouse cursor shapes (`CursorIcon`, `Element::cursor`): I-beam over text
  inputs, pointing hand over tap and drag targets, resize arrows and more
- Virtualized lists (`virtual_list`), tables (`table`: sortable, resizable
  columns, multi-selection, striped rows) and trees (`tree`), building only the
  rows on screen; see `docs/lists-and-tables.md` and `examples/tabledemo`.
- Accessibility roles for lists, tables, rows, cells, column headers, trees and
  tree items, with selected/expanded state; `Element::role`, `.selected()`,
  `.expanded()`.
- `Cx::scroll_offset` and `Cx::scroll_requests`, so a view can read a scroll
  container's offset and a handler can scroll it.
- `stipple::core::pointer()`: the pointer position, drag origin and the modifier
  keys held at the last button press (for Shift/Ctrl+click).
- A display-driven frame clock: `Cx::request_frame` and `Cx::frame_time` animate
  at the refresh rate (`wl_surface.frame`, `DwmFlush`, `CVDisplayLink`,
  `CADisplayLink`, a RandR-rate timer on X11) and stop when idle.
  `App::animating` reports whether a frame asked for another.
- The spinner turns, and hover and press highlights fade in and out.
- `asyncdemo` shows a spinner while its background work runs; its `--selftest`
  checks the spinner animated and then stopped.
- Widgets: `select` (a dropdown list, with keyboard navigation), `number_input`
  (steppers, min/max/step), `split_pane` (a draggable divider), `toolbar`, and
  `toasts` (with auto-dismiss on a timer). See `docs/widgets.md` and
  `examples/widgetsdemo`.
- Accessibility roles `ComboBox`, `SpinButton`, `Splitter`, `Toolbar`,
  `Separator` and `Alert`, and `Element::a11y_label` to name an element that
  has no text (an icon button).
- `Element::on_drag_motion`: drags that receive the pointer position, the press
  origin, and the element's and its parent's bounds.
- `Anchor::Below` (an overlay dropped under an element) and `Anchor::Aligned`
  (an overlay against the window's edges).
- Input methods (IME) for Chinese, Japanese and Korean: `Event::Ime` (preedit,
  commit, delete-surrounding), shown inline and underlined in `text_editor` and
  `text_area` without entering the undo history until committed;
  `Window::set_ime` passes the caret rectangle and surrounding text to
  `zwp_text_input_v3` on Wayland, IMM32 on Windows and `NSTextInputClient` on
  macOS. See `docs/ime.md`.
- Dead keys and compose sequences on X11 and Wayland, from the libX11 Compose
  file for the locale (`XCOMPOSEFILE`, `~/.XCompose`), with the pending
  sequence shown as preedit. Both backends also type legacy keysyms such as
  `eacute` or `Cyrillic_a`.
- `EditBuffer::set_preedit`, `preedit`, `clear_preedit`, `delete_surrounding`,
  `display` and `display_to_text`; `Element::preedit`.

### Changed

- `App::run` requires `S: 'static` (the web keeps the app after `run` returns).
- `webdemo` no longer defines the `stipple_*` exports; `stipple::web_app!` does,
  with a different set (see `docs/platforms/web.md`).

- `core::Role` and `platform::A11yRole` have new variants; `AccessNode` has
  `selected` and `expanded`; `Element` and `LayoutNode` have a `semantics`
  field (`Semantics`: role, label, selected, expanded).
- `spinner` takes the `Cx`: `spinner(cx, &theme)`.
- `KeyInput` has `Preedit` and `DeleteSurrounding` variants; `Element` and
  `LayoutNode` have a `preedit` field.
- Alt+letter now arrives as a `KeyCode::Char` shortcut on X11, Wayland and
  Windows instead of typing the letter. AltGr still types.
- `App` methods now need the state type to be `'static`.

### Fixed

- On macOS, a shortcut whose key AppKit and Stipple read differently (⌘⌫, whose
  key equivalent is a backspace while the key types a delete) no longer runs
  twice: the backend now drops AppKit's key-equivalent pick whenever Stipple's
  own matching took the key, instead of comparing the characters.
- Pointer hit-testing respects clipping, so content scrolled out of a scroll
  container can't be clicked where it isn't drawn.
- A press on an overlay's dismiss area no longer reaches the text fields,
  sliders or focusables underneath it.
- X11 follows keyboard mapping changes (`MappingNotify`) instead of keeping the
  keymap read at startup.
- Windows delivers characters outside the Basic Multilingual Plane (emoji, rare
  CJK ideographs), which `WM_CHAR` sends as two surrogates.
- A press inside an overlay (a gap in a select's list) no longer falls through
  to its press-outside catcher and closes it, and hovering outside an open
  overlay no longer tints the whole window.

## [0.0.2](https://github.com/KarpelesLab/stipple/compare/stipple-v0.0.1...stipple-v0.0.2) - 2026-11-07

### Fixed

- fix clippy chunks_exact_to_as_chunks lint (new in stable clippy)

### Other

- merge the toolkit into a single stipple crate
