//! The camera: a live preview in the layout, every frame handed to the app on
//! a capture thread (for a barcode decoder), the torch, zoom, tap to focus
//! and switching lenses.
//!
//! ```no_run
//! use stipple::camera::{Camera, CameraOptions, Lens, camera_preview};
//! use stipple::prelude::*;
//!
//! struct State {
//!     camera: Option<Camera>,
//! }
//!
//! fn view(state: &State, cx: &mut Cx<State>) -> Element {
//!     match &state.camera {
//!         Some(camera) => camera_preview(cx, camera),
//!         None => label(cx, "No camera"),
//!     }
//! }
//!
//! // After the permission is granted (`platform::permission`):
//! let camera = Camera::open(CameraOptions::new().lens(Lens::Back)).unwrap();
//! camera.on_frame(|frame| {
//!     // On the capture thread: the luminance plane, borrowed, not copied.
//!     if let Some(y) = frame.luma() {
//!         let _ = (y.data, y.row_stride, frame.size);
//!     }
//! });
//! # let _ = State { camera: Some(camera) };
//! ```
//!
//! - [`Camera::open`] starts capturing from a lens, at about the resolution
//!   asked for. It needs the [camera permission](crate::platform::permission)
//!   first. [`stop`](Camera::stop) and [`start`](Camera::start) pause and
//!   resume it; it also pauses by itself while the app is in the background,
//!   and closes when the last clone is dropped.
//! - [`Camera::on_frame`] hears every frame, on the capture thread, as a
//!   [`Frame`]: YUV 4:2:0 planes on phones, macOS and Linux, RGBA on the web, with
//!   their strides, a timestamp and the rotation that turns them upright.
//! - [`camera_preview`] is the viewfinder: an element showing the latest
//!   frame, filling its box (cropped to cover it).
//!   [`Camera::preview_mapping`] maps frame coordinates to it and back, to
//!   draw over what a decoder found or to focus where the user tapped.
//! - [`set_torch`](Camera::set_torch), [`set_zoom`](Camera::set_zoom) (within
//!   [`zoom_range`](Camera::zoom_range)), [`focus_at`](Camera::focus_at) and
//!   [`set_lens`](Camera::set_lens) control it while it runs.
//!
//! | | Capture | Frames |
//! |---|---|---|
//! | iOS | `AVCaptureSession` with an `AVCaptureVideoDataOutput` | NV12 (`CVPixelBuffer`, locked, not copied) |
//! | macOS | the same | NV12 |
//! | Android | Camera2 through the NDK (`ACameraManager`, `ACaptureSession`) into an `AImageReader` | `YUV_420_888` (`AImage` planes, not copied) |
//! | Web | `getUserMedia`, a `<video>` drawn into a canvas each frame | RGBA, on the page's thread |
//! | Linux | V4L2 through the system `libv4l2.so.0` | planar YUV420 |
//! | Windows, fullrust | not yet: [`Camera::open`] says [`Unsupported`](CameraError::Unsupported) | |
//!
//! **The preview's cost.** The first version draws the preview through the
//! renderer: each frame is converted on the capture thread to an upright RGBA
//! image no bigger than the element (and at most 960 pixels on its long
//! side), then the element repaints alone, without rebuilding the view
//! ([`AppHandle::invalidate_canvas`](crate::core::AppHandle::invalidate_canvas)).
//! Frames that arrive before the last one was painted aren't converted,
//! so the preview runs at whatever rate the renderer keeps up with, while
//! [`on_frame`](Camera::on_frame) still sees every frame. A zero-copy path (the
//! camera's buffer as a GPU texture) is on the roadmap. See `docs/camera.md`.

mod frame;
mod preview;
#[cfg(any(target_os = "android", test))]
mod retry;

pub(crate) use frame::yuv_to_rgb;
pub use frame::{Frame, FrameFormat, Plane, PreviewMapping};
#[cfg(target_os = "linux")]
pub use os::LinuxCameraInfo;
pub use preview::camera_preview;

use crate::geometry::{PhysicalSize, Point, Size};
use crate::render::{ExternalFormat, ExternalImage, Pixmap};
use std::fmt;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Weak};

#[cfg(any(target_os = "ios", target_os = "macos"))]
#[allow(unsafe_code)]
#[path = "avf.rs"]
mod os;

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
#[path = "android.rs"]
mod os;

#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
#[path = "linux.rs"]
mod os;

#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
pub(crate) mod os;

#[cfg(not(any(
    target_os = "linux",
    target_os = "ios",
    target_os = "macos",
    target_os = "android",
    target_arch = "wasm32"
)))]
#[path = "none.rs"]
mod os;

/// Which camera.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Lens {
    /// The main camera on the back of a phone or tablet.
    #[default]
    Back,
    /// The camera facing the user (a laptop's built-in one). Its preview is
    /// mirrored.
    Front,
    /// A camera plugged in (a USB webcam on a Mac or an Android device).
    External,
}

/// What [`Camera::open`] opens.
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CameraOptions {
    /// The lens; [`Lens::Back`] by default. Where there's none of that kind
    /// (a Mac has no back camera), the one facing the user, else the first.
    pub lens: Lens,
    /// The frame size to aim for, in pixels as the sensor delivers them
    /// (landscape on a phone: 1920×1080 is about 1080p): the closest the
    /// camera offers is chosen. 1280×720 by default.
    pub resolution: PhysicalSize,
    /// A specific `/dev/videoN` index on Linux. By default the first
    /// usable capture device is opened. Ignored elsewhere.
    pub linux_device: Option<u32>,
}

impl Default for CameraOptions {
    fn default() -> Self {
        Self {
            lens: Lens::Back,
            resolution: PhysicalSize::new(1280, 720),
            linux_device: None,
        }
    }
}

impl CameraOptions {
    /// The back lens at 1280×720.
    pub fn new() -> Self {
        Self::default()
    }

    /// Choose the lens.
    pub fn lens(mut self, lens: Lens) -> Self {
        self.lens = lens;
        self
    }

    /// Open only `/dev/videoN` on Linux, without falling back to another
    /// camera if the requested one is absent or busy. Ignored elsewhere.
    pub fn linux_device(mut self, index: u32) -> Self {
        self.linux_device = Some(index);
        self
    }

    /// Choose the frame size to aim for.
    pub fn resolution(mut self, width: u32, height: u32) -> Self {
        self.resolution = PhysicalSize::new(width, height);
        self
    }
}

/// Why the camera couldn't be opened or controlled.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraError {
    /// Stipple has no camera support here (Windows, fullrust, Linux without libv4l2).
    Unsupported,
    /// There's no camera (the iOS simulator), or none for the lens asked for.
    NoCamera,
    /// The user didn't grant the camera
    /// [permission](crate::platform::permission::Permission::Camera).
    NotPermitted,
    /// The camera can't do that (no torch, no focus point).
    NotAvailable,
    /// The system refused, or the camera failed (another app has it, it was
    /// unplugged).
    Os(String),
}

impl fmt::Display for CameraError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("no camera support on this platform"),
            Self::NoCamera => f.write_str("no camera"),
            Self::NotPermitted => f.write_str("the camera permission isn't granted"),
            Self::NotAvailable => f.write_str("the camera can't do that"),
            Self::Os(e) => write!(f, "camera error: {e}"),
        }
    }
}

impl std::error::Error for CameraError {}

/// Where a [`Camera`] stands.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CameraStatus {
    /// Opened, frames not flowing yet (the web's prompt may be up).
    Starting,
    /// Frames are coming.
    Running,
    /// Paused while the app is in the background.
    Paused,
    /// Stopped by [`Camera::stop`].
    Stopped,
    /// It stopped working.
    Failed(CameraError),
}

/// What a camera can do, as its backend found out when it opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Caps {
    pub(crate) torch: bool,
    pub(crate) focus: bool,
    pub(crate) zoom: (f32, f32),
    /// The lens it actually opened.
    pub(crate) lens: Lens,
}

impl Default for Caps {
    fn default() -> Self {
        Self {
            torch: false,
            focus: false,
            zoom: (1.0, 1.0),
            lens: Lens::Back,
        }
    }
}

/// A platform's open camera.
pub(crate) trait Session: Send {
    fn start(&mut self) -> Result<(), CameraError>;
    fn stop(&mut self);
    fn set_torch(&mut self, on: bool) -> Result<(), CameraError>;
    fn set_zoom(&mut self, factor: f32);
    /// Focus (and expose) at `point`, in `0..1` of the frame as delivered.
    fn focus_at(&mut self, point: Point);
}

type FrameFn = Box<dyn FnMut(&Frame<'_>) + Send>;
type WakeFn = Box<dyn Fn() + Send + Sync>;

/// A frame handed to the preview as the camera's own buffer (an
/// `IOSurface`, an `AHardwareBuffer`, the page's `<video>`), drawn by a GPU
/// renderer without a copy.
#[derive(Clone)]
pub(crate) struct ExternalFrame {
    pub image: Arc<ExternalImage>,
    /// Clockwise degrees to upright, and whether it's mirrored then, as
    /// [`Frame`]'s.
    pub rotation: u32,
    pub mirrored: bool,
}

/// The preview's latest image and who repaints it.
#[derive(Default)]
struct Preview {
    image: Option<Arc<Pixmap>>,
    /// The latest frame as the camera's buffer, instead of `image`, while
    /// the renderer imports it without a copy.
    external: Option<ExternalFrame>,
    /// Converted but not painted yet: the next frame isn't converted.
    fresh: bool,
    /// The element's physical size, as last painted.
    wanted: PhysicalSize,
    /// Repaints the preview element (set by [`camera_preview`]).
    wake: Option<WakeFn>,
}

/// What the capture thread shares with the camera's handle and preview:
/// what a backend delivers frames to.
pub(crate) struct Sink {
    on_frame: Mutex<Option<FrameFn>>,
    preview: Mutex<Preview>,
    /// Degrees the screen's content is turned counterclockwise from the
    /// device's natural orientation (Android's `Display.getRotation`).
    display_rotation: AtomicU32,
    frames: AtomicU64,
    /// The last frame's size, rotation and mirroring.
    last: Mutex<Option<(PhysicalSize, u32, bool)>>,
    status: Mutex<CameraStatus>,
    /// What the camera can do (the web finds out once the stream starts).
    caps: Mutex<Caps>,
    /// Whether the preview was handed the camera's buffer yet (said once).
    handed: std::sync::atomic::AtomicBool,
}

impl Sink {
    fn new() -> Self {
        Self {
            on_frame: Mutex::new(None),
            preview: Mutex::new(Preview::default()),
            display_rotation: AtomicU32::new(0),
            frames: AtomicU64::new(0),
            last: Mutex::new(None),
            status: Mutex::new(CameraStatus::Starting),
            caps: Mutex::new(Caps::default()),
            handed: std::sync::atomic::AtomicBool::new(false),
        }
    }

    pub(crate) fn caps(&self) -> Caps {
        *self.caps.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// What the camera turned out to be able to do.
    pub(crate) fn set_caps(&self, caps: Caps) {
        *self.caps.lock().unwrap_or_else(|e| e.into_inner()) = caps;
    }

    /// The rotation (clockwise degrees to upright) and mirroring of a frame
    /// from a sensor mounted `sensor` degrees from the device's natural
    /// orientation (`ACAMERA_SENSOR_ORIENTATION`), facing the user or not;
    /// `raw_mirrored` when its buffers come mirrored already (the iOS front
    /// camera's), so the preview doesn't mirror them again.
    #[cfg_attr(
        not(any(target_os = "ios", target_os = "macos", target_os = "android")),
        allow(dead_code)
    )]
    pub(crate) fn orient(&self, sensor: u32, front: bool, raw_mirrored: bool) -> (u32, bool) {
        let display = self.display_rotation.load(Ordering::Relaxed) % 360;
        let rotation = if front {
            (sensor + display) % 360
        } else {
            (sensor + 360 - display) % 360
        };
        (rotation, front != raw_mirrored)
    }

    pub(crate) fn set_status(&self, status: CameraStatus) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
        self.wake_preview();
    }

    fn wake_preview(&self) {
        if let Some(wake) = &self.preview.lock().unwrap_or_else(|e| e.into_inner()).wake {
            wake();
        }
    }

    /// A frame arrived (on the capture thread): count it, hand it to the
    /// app, and convert it for the preview unless the last one is still to
    /// be painted. (The backends all hand their buffers over too, through
    /// [`deliver_with`](Self::deliver_with).)
    #[cfg(test)]
    pub(crate) fn deliver(&self, frame: &Frame<'_>) {
        self.deliver_with(frame, None);
    }

    /// [`deliver`](Self::deliver) a frame whose buffer `external` can hand
    /// over as an [`ExternalImage`] of the given format: while the renderer
    /// imports that format without a copy, the preview gets the buffer
    /// instead of a converted image.
    #[cfg_attr(
        not(any(
            target_os = "ios",
            target_os = "macos",
            target_os = "android",
            target_arch = "wasm32"
        )),
        allow(dead_code)
    )]
    pub(crate) fn deliver_with(
        &self,
        frame: &Frame<'_>,
        external: Option<(ExternalFormat, &mut dyn FnMut() -> Option<ExternalImage>)>,
    ) {
        let n = self.frames.fetch_add(1, Ordering::Relaxed);
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((frame.size, frame.rotation, frame.mirrored));
        if n == 0 {
            let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
            if *status == CameraStatus::Starting {
                *status = CameraStatus::Running;
            }
        }
        if let Some(f) = self
            .on_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_mut()
        {
            f(frame);
        }
        let wanted = {
            let p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
            if p.fresh || p.wake.is_none() || p.wanted.width == 0 || p.wanted.height == 0 {
                return;
            }
            p.wanted
        };
        if let Some((format, make)) = external
            && crate::platform::external::imported_natively(format)
            && let Some(image) = make()
        {
            self.show_external(image, frame.rotation, frame.mirrored);
            return;
        }
        let image = Arc::new(frame.convert(frame::preview_size(frame.upright_size(), wanted)));
        let mut p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        p.image = Some(image);
        p.external = None;
        p.fresh = true;
        if let Some(wake) = &p.wake {
            wake();
        }
    }

    /// Hand the preview the camera's buffer `image` as the latest frame.
    fn show_external(&self, image: ExternalImage, rotation: u32, mirrored: bool) {
        if !self.handed.swap(true, Ordering::Relaxed) {
            let msg = format!(
                "stipple: the camera preview draws the camera's own {:?} buffers on the GPU",
                image.format()
            );
            #[cfg(target_arch = "wasm32")]
            crate::platform::backend::web::log(&msg, false);
            #[cfg(not(target_arch = "wasm32"))]
            eprintln!("{msg}");
        }
        let mut p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
        p.external = Some(ExternalFrame {
            image: Arc::new(image),
            rotation,
            mirrored,
        });
        p.image = None;
        p.fresh = true;
        if let Some(wake) = &p.wake {
            wake();
        }
    }

    /// A frame of `size` whose pixels the backend hasn't read (the page's
    /// `<video>`, reading which costs a copy back from the GPU), only as a
    /// buffer `make` hands over as an [`ExternalImage`] of `format`: taken
    /// (counted, shown by the preview) when nothing needs its pixels, that
    /// is, the app has no frame callback and the renderer imports `format`
    /// without a copy. `false`: read the pixels and
    /// [`deliver`](Self::deliver) them instead.
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    pub(crate) fn deliver_external(
        &self,
        size: PhysicalSize,
        rotation: u32,
        mirrored: bool,
        format: ExternalFormat,
        make: impl FnOnce() -> ExternalImage,
    ) -> bool {
        if self
            .on_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .is_some()
            || !crate::platform::external::imported_natively(format)
        {
            return false;
        }
        let n = self.frames.fetch_add(1, Ordering::Relaxed);
        *self.last.lock().unwrap_or_else(|e| e.into_inner()) = Some((size, rotation, mirrored));
        if n == 0 {
            let mut status = self.status.lock().unwrap_or_else(|e| e.into_inner());
            if *status == CameraStatus::Starting {
                *status = CameraStatus::Running;
            }
        }
        let wanted = {
            let p = self.preview.lock().unwrap_or_else(|e| e.into_inner());
            !p.fresh && p.wake.is_some()
        };
        if wanted {
            self.show_external(make(), rotation, mirrored);
        }
        true
    }
}

/// The live cameras, for pausing them in the background.
static CAMERAS: Mutex<Vec<Weak<Inner>>> = Mutex::new(Vec::new());

/// The next camera's number (its preview's canvas id).
static NEXT_ID: AtomicU32 = AtomicU32::new(1);

struct State {
    options: CameraOptions,
    session: Option<Box<dyn Session>>,
    /// The app wants it running (it's paused in the background).
    running: bool,
    background: bool,
    torch: bool,
    zoom: f32,
}

impl State {
    /// A backend can report a failure from a capture thread before
    /// start() itself returns. Never overwrite that failure with Running.
    fn resume(&mut self, sink: &Sink) -> Result<(), CameraError> {
        sink.set_status(CameraStatus::Starting);
        let started = self
            .session
            .as_mut()
            .ok_or(CameraError::NoCamera)
            .and_then(|session| {
                session.start()?;
                if self.torch {
                    let _ = session.set_torch(true);
                }
                Ok(())
            });
        if let Err(e) = started {
            sink.set_status(CameraStatus::Failed(e.clone()));
            return Err(e);
        }
        let mut status = sink.status.lock().unwrap_or_else(|e| e.into_inner());
        if *status == CameraStatus::Starting {
            *status = CameraStatus::Running;
        }
        drop(status);
        sink.wake_preview();
        Ok(())
    }
}

struct Inner {
    id: u32,
    sink: Arc<Sink>,
    state: Mutex<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        let state = self.state.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Some(mut s) = state.session.take() {
            s.stop();
        }
    }
}

/// An open camera. Clones share it; it closes when the last one is dropped.
/// Its methods can be called from any thread.
#[derive(Clone)]
pub struct Camera {
    inner: Arc<Inner>,
}

impl fmt::Debug for Camera {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Camera")
            .field("id", &self.inner.id)
            .field("status", &self.status())
            .finish()
    }
}

impl PartialEq for Camera {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.inner, &other.inner)
    }
}

impl Camera {
    /// The kinds of camera this device has (empty where there's none, or no
    /// support: the iOS simulator, Windows, fullrust).
    pub fn lenses() -> Vec<Lens> {
        os::lenses()
    }

    /// The accessible single-planar V4L2 capture nodes, in numeric order.
    /// Pass an index to [`CameraOptions::linux_device`] to select one.
    /// For names as well, see [`Self::linux_device_info`].
    #[cfg(target_os = "linux")]
    pub fn linux_devices() -> Vec<u32> {
        os::devices()
    }

    /// List Linux capture devices by index, with names for a camera picker.
    /// Like [`Self::linux_devices`], this opens each node briefly to probe
    /// its capabilities without starting a stream. Refresh the list when
    /// devices change, as Linux can reassign indices.
    #[cfg(target_os = "linux")]
    pub fn linux_device_info() -> Vec<LinuxCameraInfo> {
        os::device_info()
    }

    /// Open the camera `options` asks for and start capturing.
    ///
    /// Needs the camera [permission](crate::platform::permission) granted
    /// beforehand ([`CameraError::NotPermitted`] otherwise), except on the
    /// web, where the browser asks as the camera opens. On the web frames
    /// start once the user answered; [`status`](Self::status) says
    /// [`Starting`](CameraStatus::Starting) until then.
    ///
    /// On Android the system turns the camera away for a moment as the app
    /// comes to the front (just started, or the permission just granted):
    /// `open` asks again then, for up to two seconds, before it answers, and
    /// says [`CameraError::Os`] if the camera is still refused (another app
    /// has it, or a device policy disables it).
    pub fn open(options: CameraOptions) -> Result<Camera, CameraError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            use crate::platform::permission::{self, Permission, PermissionStatus};
            if !os::SUPPORTED {
                return Err(CameraError::Unsupported);
            }
            // Linux opens the requested node directly to distinguish
            // missing devices, permission errors and absent libv4l2.
            #[cfg(not(target_os = "linux"))]
            if os::lenses().is_empty() {
                return Err(CameraError::NoCamera);
            }
            if permission::status(Permission::Camera) != PermissionStatus::Granted {
                return Err(CameraError::NotPermitted);
            }
        }
        let sink = Arc::new(Sink::new());
        let (mut session, caps) = os::open(sink.clone(), &options)?;
        sink.set_caps(caps);
        session.start()?;
        let inner = Arc::new(Inner {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            sink,
            state: Mutex::new(State {
                options: CameraOptions {
                    lens: caps.lens,
                    ..options
                },
                session: Some(session),
                running: true,
                background: false,
                torch: false,
                zoom: 1.0,
            }),
        });
        let mut cameras = CAMERAS.lock().unwrap_or_else(|e| e.into_inner());
        cameras.retain(|c| c.strong_count() > 0);
        cameras.push(Arc::downgrade(&inner));
        Ok(Camera { inner })
    }

    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.inner.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Hear every frame, on the capture thread (the page's thread on the
    /// web), replacing the last callback. The frame borrows the camera's
    /// buffer, which the camera waits for: return quickly (a decoder that
    /// takes longer than a frame drops the frames in between), and copy
    /// what must outlive the call. Don't call the camera's methods from it.
    pub fn on_frame(&self, f: impl FnMut(&Frame<'_>) + Send + 'static) {
        // Drop the old callback (and anything it captured) after unlocking.
        let previous = self
            .inner
            .sink
            .on_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .replace(Box::new(f));
        drop(previous);
    }

    /// Stop calling [`on_frame`](Self::on_frame) without stopping the
    /// preview. Returns whether there was a callback. This waits for any
    /// callback in progress, so call it from outside that callback.
    pub fn clear_on_frame(&self) -> bool {
        let previous = self
            .inner
            .sink
            .on_frame
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        previous.is_some()
    }

    /// Where it stands.
    pub fn status(&self) -> CameraStatus {
        self.inner
            .sink
            .status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Frames captured so far.
    pub fn frame_count(&self) -> u64 {
        self.inner.sink.frames.load(Ordering::Relaxed)
    }

    /// The size of the frames (before rotation), once one arrived.
    pub fn frame_size(&self) -> Option<PhysicalSize> {
        self.inner
            .sink
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .map(|(size, _, _)| size)
    }

    /// The latest frame as the preview shows it (upright, at most the
    /// preview's size), once one was shown by a [`camera_preview`]. A frame
    /// the GPU drew straight from the camera's buffer is read and turned
    /// upright here, at full size.
    pub fn preview_image(&self) -> Option<Arc<Pixmap>> {
        let p = self
            .inner
            .sink
            .preview
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match &p.external {
            Some(frame) => preview::upright(frame).map(Arc::new),
            None => p.image.clone(),
        }
    }

    /// Resume capturing after [`stop`](Self::stop).
    pub fn start(&self) -> Result<(), CameraError> {
        let mut state = self.state();
        if state.background {
            state.running = true;
            self.inner.sink.set_status(CameraStatus::Paused);
            return Ok(());
        }
        state.resume(&self.inner.sink)?;
        state.running = true;
        Ok(())
    }

    /// Stop capturing (the camera's light goes off). On Linux the device
    /// is released and [`start`](Self::start) reopens the same video node.
    pub fn stop(&self) {
        let mut state = self.state();
        state.running = false;
        if let Some(s) = state.session.as_mut() {
            s.stop();
        }
        self.inner.sink.set_status(CameraStatus::Stopped);
    }

    /// Whether the app wants it running (it may still be paused in the
    /// background).
    pub fn is_running(&self) -> bool {
        self.state().running
    }

    /// The lens it's capturing from.
    pub fn lens(&self) -> Lens {
        self.inner.sink.caps().lens
    }

    /// Switch to another lens: the camera closes and opens that one, at the
    /// same resolution; the zoom goes back to 1 and the torch off.
    pub fn set_lens(&self, lens: Lens) -> Result<(), CameraError> {
        let mut state = self.state();
        if self.inner.sink.caps().lens == lens {
            return Ok(());
        }
        let options = state.options.lens(lens);
        if let Some(mut old) = state.session.take() {
            old.stop();
        }
        let opened = os::open(self.inner.sink.clone(), &options);
        let (mut session, caps) = match opened {
            Ok(s) => s,
            Err(e) => {
                // Back to the lens it had.
                let previous = state.options;
                if let Ok((mut s, caps)) = os::open(self.inner.sink.clone(), &previous) {
                    if state.running && !state.background {
                        let _ = s.start();
                    }
                    state.session = Some(s);
                    self.inner.sink.set_caps(caps);
                }
                return Err(e);
            }
        };
        *self
            .inner
            .sink
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = None;
        let started = if state.running && !state.background {
            session.start()
        } else {
            Ok(())
        };
        state.options = options.lens(caps.lens);
        state.session = Some(session);
        self.inner.sink.set_caps(caps);
        state.torch = false;
        state.zoom = 1.0;
        started
    }

    /// Whether the lens has a torch (the flash, kept on).
    pub fn has_torch(&self) -> bool {
        self.inner.sink.caps().torch
    }

    /// Whether the torch is on.
    pub fn torch(&self) -> bool {
        self.state().torch
    }

    /// Turn the torch on or off. [`CameraError::NotAvailable`] if the lens
    /// has none.
    pub fn set_torch(&self, on: bool) -> Result<(), CameraError> {
        let mut state = self.state();
        if !self.inner.sink.caps().torch {
            return Err(CameraError::NotAvailable);
        }
        if let Some(s) = state.session.as_mut() {
            s.set_torch(on)?;
        }
        state.torch = on;
        Ok(())
    }

    /// The zoom factors the lens offers, from 1 (no zoom) up.
    pub fn zoom_range(&self) -> (f32, f32) {
        self.inner.sink.caps().zoom
    }

    /// The zoom factor.
    pub fn zoom(&self) -> f32 {
        self.state().zoom
    }

    /// Zoom by `factor` (clamped to [`zoom_range`](Self::zoom_range)).
    pub fn set_zoom(&self, factor: f32) {
        let mut state = self.state();
        let (lo, hi) = self.inner.sink.caps().zoom;
        let factor = if factor.is_finite() { factor } else { 1.0 }.clamp(lo, hi.max(lo));
        state.zoom = factor;
        if let Some(s) = state.session.as_mut() {
            s.set_zoom(factor);
        }
    }

    /// Whether the lens can focus on a point.
    pub fn can_focus(&self) -> bool {
        self.inner.sink.caps().focus
    }

    /// Focus (and set the exposure) at `point`, in `0..1` of the frame as
    /// delivered (before rotation: `(0, 0)` is the frame's top-left), then
    /// keep focusing continuously around it. [`CameraError::NotAvailable`]
    /// if the lens can't.
    pub fn focus_at(&self, point: Point) -> Result<(), CameraError> {
        let mut state = self.state();
        if !self.inner.sink.caps().focus {
            return Err(CameraError::NotAvailable);
        }
        let p = Point::new(point.x.clamp(0.0, 1.0), point.y.clamp(0.0, 1.0));
        if let Some(s) = state.session.as_mut() {
            s.focus_at(p);
        }
        Ok(())
    }

    /// [`focus_at`](Self::focus_at) the frame point shown at `point` of a
    /// preview of `preview` size: what a tap on the preview passes
    /// ([`PointerEvent::position`](crate::core::PointerEvent::position) and
    /// [`size`](crate::core::PointerEvent::size)).
    pub fn focus_at_preview(&self, point: Point, preview: Size) -> Result<(), CameraError> {
        let m = self
            .preview_mapping(preview)
            .ok_or(CameraError::NotAvailable)?;
        let p = m.to_frame(point);
        self.focus_at(Point::new(
            p.x / f64::from(m.frame.width.max(1)),
            p.y / f64::from(m.frame.height.max(1)),
        ))
    }

    /// How the frames map onto a [`camera_preview`] of `preview` size (its
    /// laid-out size), once a frame arrived.
    pub fn preview_mapping(&self, preview: Size) -> Option<PreviewMapping> {
        let last = *self
            .inner
            .sink
            .last
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        last.map(|(size, rotation, mirrored)| {
            PreviewMapping::new(size, rotation, mirrored, preview)
        })
    }
}

/// The app went to the background or came back: pause the cameras running,
/// or resume them.
pub(crate) fn set_app_background(background: bool) {
    let cameras: Vec<Arc<Inner>> = CAMERAS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter_map(Weak::upgrade)
        .collect();
    for inner in cameras {
        let mut state = inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.background == background {
            continue;
        }
        state.background = background;
        if !state.running {
            continue;
        }
        if background {
            if let Some(session) = state.session.as_mut() {
                session.stop();
            }
            inner.sink.set_status(CameraStatus::Paused);
        } else {
            // Keep the request active for the next foreground transition.
            let _ = state.resume(&inner.sink);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestSession {
        sink: Arc<Sink>,
        attempts: usize,
    }

    impl Session for TestSession {
        fn start(&mut self) -> Result<(), CameraError> {
            self.attempts += 1;
            match self.attempts {
                1 => return Err(CameraError::NoCamera),
                2 => self
                    .sink
                    .set_status(CameraStatus::Failed(CameraError::NotPermitted)),
                _ => {}
            }
            Ok(())
        }
        fn stop(&mut self) {}
        fn set_torch(&mut self, _: bool) -> Result<(), CameraError> {
            Err(CameraError::NotAvailable)
        }
        fn set_zoom(&mut self, _: f32) {}
        fn focus_at(&mut self, _: Point) {}
    }

    fn stopped_camera() -> Camera {
        let sink = Arc::new(Sink::new());
        let session = TestSession {
            sink: sink.clone(),
            attempts: 0,
        };
        Camera {
            inner: Arc::new(Inner {
                id: 0,
                sink,
                state: Mutex::new(State {
                    session: Some(Box::new(session)),
                    options: CameraOptions::default(),
                    running: false,
                    background: false,
                    torch: false,
                    zoom: 1.0,
                }),
            }),
        }
    }

    #[test]
    fn restart_reports_errors_and_can_be_retried() {
        let camera = stopped_camera();
        assert_eq!(camera.start(), Err(CameraError::NoCamera));
        assert!(!camera.is_running());
        assert_eq!(camera.status(), CameraStatus::Failed(CameraError::NoCamera));
        // The device opened but its worker immediately reported a failure.
        camera.start().unwrap();
        assert_eq!(
            camera.status(),
            CameraStatus::Failed(CameraError::NotPermitted)
        );
        camera.stop();
        camera.start().unwrap();
        assert!(camera.is_running());
        assert_eq!(camera.status(), CameraStatus::Running);
        camera.stop();
        camera.state().background = true;
        camera.start().unwrap();
        assert_eq!(camera.status(), CameraStatus::Paused);
        assert!(camera.is_running());
    }

    #[test]
    fn removing_the_frame_callback_keeps_capture_active() {
        let camera = stopped_camera();
        camera.on_frame(|_| panic!("removed callback"));
        assert!(camera.clear_on_frame());
        assert!(!camera.clear_on_frame());
        let planes = [Plane::new(&[50; 4], 2, 1)];
        camera
            .inner
            .sink
            .deliver(&Frame::yuv(PhysicalSize::new(2, 2), &planes));
        assert_eq!(camera.frame_count(), 1);
    }

    #[test]
    fn rotation_follows_the_sensor_and_the_screen() {
        let sink = Sink::new();
        // A phone upright: the back sensor's 90° turns frames a quarter
        // clockwise; the front one's 270° the other way, mirrored.
        assert_eq!(sink.orient(90, false, false), (90, false));
        assert_eq!(sink.orient(270, true, false), (270, true));
        // iOS's front camera: mirrored already.
        assert_eq!(sink.orient(90, true, true), (90, false));
        // Turned a quarter counterclockwise (Surface.ROTATION_90).
        sink.display_rotation.store(90, Ordering::Relaxed);
        assert_eq!(sink.orient(90, false, false), (0, false));
        assert_eq!(sink.orient(270, true, false), (0, true));
        assert_eq!(sink.orient(90, true, true), (180, false));
    }

    #[test]
    fn frames_reach_the_app_and_the_preview() {
        let sink = Arc::new(Sink::new());
        let seen = Arc::new(AtomicU64::new(0));
        let s = seen.clone();
        *sink.on_frame.lock().unwrap() = Some(Box::new(move |f: &Frame<'_>| {
            assert_eq!(f.luma().unwrap().at(1, 0), Some(200));
            s.fetch_add(1, Ordering::Relaxed);
        }));
        let woken = Arc::new(AtomicU64::new(0));
        let w = woken.clone();
        {
            let mut p = sink.preview.lock().unwrap();
            p.wanted = PhysicalSize::new(2, 2);
            p.wake = Some(Box::new(move || {
                w.fetch_add(1, Ordering::Relaxed);
            }));
        }
        let y = [0u8, 200, 0, 200];
        let uv = [128u8, 128];
        let planes = [
            Plane::new(&y, 2, 1),
            Plane::new(&uv, 2, 2),
            Plane::new(&uv[1..], 2, 2),
        ];
        let frame = Frame {
            size: PhysicalSize::new(2, 2),
            format: FrameFormat::Yuv420,
            color_space: Default::default(),
            planes: &planes,
            timestamp: std::time::Duration::ZERO,
            rotation: 0,
            mirrored: false,
        };
        sink.deliver(&frame);
        sink.deliver(&frame);
        assert_eq!(seen.load(Ordering::Relaxed), 2);
        assert_eq!(sink.frames.load(Ordering::Relaxed), 2);
        // The second frame came before the first was painted: one image.
        assert_eq!(woken.load(Ordering::Relaxed), 1);
        assert_eq!(*sink.status.lock().unwrap(), CameraStatus::Running);
        let image = sink.preview.lock().unwrap().image.clone().unwrap();
        assert_eq!(image.pixel(1, 0), Some([200, 200, 200, 255]));
    }

    #[test]
    fn the_preview_gets_the_buffer_while_the_renderer_imports_it() {
        use crate::platform::external::{NATIVE_TEST, note_native};
        let _lock = NATIVE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let sink = Arc::new(Sink::new());
        {
            let mut p = sink.preview.lock().unwrap();
            p.wanted = PhysicalSize::new(2, 2);
            p.wake = Some(Box::new(|| {}));
        }
        let y = [0u8, 200, 0, 200];
        let uv = [128u8, 128];
        let planes = [
            Plane::new(&y, 2, 1),
            Plane::new(&uv, 2, 2),
            Plane::new(&uv[1..], 2, 2),
        ];
        let frame = Frame {
            size: PhysicalSize::new(2, 2),
            format: FrameFormat::Yuv420,
            color_space: Default::default(),
            planes: &planes,
            timestamp: std::time::Duration::ZERO,
            rotation: 90,
            mirrored: false,
        };
        let buffer = || {
            let pixels = Pixmap::from_rgba8(PhysicalSize::new(2, 2), vec![9; 16]);
            Some(ExternalImage::from_pixels(Arc::new(pixels)))
        };
        // Nothing imports NV12: converted, as before.
        note_native(&[]);
        sink.deliver_with(&frame, Some((ExternalFormat::Nv12, &mut { buffer })));
        assert!(sink.preview.lock().unwrap().image.is_some());
        assert!(sink.preview.lock().unwrap().external.is_none());
        // The renderer imports it: the buffer goes to the preview.
        note_native(&[ExternalFormat::Nv12]);
        sink.preview.lock().unwrap().fresh = false;
        sink.deliver_with(&frame, Some((ExternalFormat::Nv12, &mut { buffer })));
        {
            let p = sink.preview.lock().unwrap();
            assert!(p.image.is_none());
            let ext = p.external.as_ref().expect("the buffer");
            assert_eq!(ext.rotation, 90);
        }
        // Another format than the renderer imports: converted.
        sink.preview.lock().unwrap().fresh = false;
        sink.deliver_with(&frame, Some((ExternalFormat::Yuv420, &mut { buffer })));
        assert!(sink.preview.lock().unwrap().image.is_some());
        note_native(&[]);
    }

    #[test]
    fn a_frame_without_pixels_is_taken_only_when_nothing_needs_them() {
        use crate::platform::external::{NATIVE_TEST, note_native};
        let _lock = NATIVE_TEST.lock().unwrap_or_else(|e| e.into_inner());
        let sink = Arc::new(Sink::new());
        sink.preview.lock().unwrap().wake = Some(Box::new(|| {}));
        let size = PhysicalSize::new(2, 2);
        let make = || {
            let pixels = Pixmap::from_rgba8(PhysicalSize::new(2, 2), vec![9; 16]);
            ExternalImage::from_pixels(Arc::new(pixels))
        };
        // The renderer doesn't import it: read the pixels instead.
        note_native(&[]);
        assert!(!sink.deliver_external(size, 0, true, ExternalFormat::Rgbx8, make));
        assert_eq!(sink.frames.load(Ordering::Relaxed), 0);
        // It does: taken, counted, shown.
        note_native(&[ExternalFormat::Rgbx8]);
        assert!(sink.deliver_external(size, 0, true, ExternalFormat::Rgbx8, make));
        assert_eq!(sink.frames.load(Ordering::Relaxed), 1);
        assert!(
            sink.preview
                .lock()
                .unwrap()
                .external
                .as_ref()
                .unwrap()
                .mirrored
        );
        // The app reads each frame's pixels: they're needed.
        *sink.on_frame.lock().unwrap() = Some(Box::new(|_| {}));
        assert!(!sink.deliver_external(size, 0, true, ExternalFormat::Rgbx8, make));
        note_native(&[]);
    }

    #[cfg(any(target_os = "fullrust", target_os = "windows"))]
    #[test]
    fn unsupported_platforms_report_no_camera() {
        assert!(Camera::lenses().is_empty());
        assert_eq!(
            Camera::open(CameraOptions::new()).unwrap_err(),
            CameraError::Unsupported
        );
    }
}
