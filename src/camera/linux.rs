//! Single-planar V4L2 capture. libv4l2 negotiates YU12 (including from
//! MJPEG and YUYV) and emulates read on streaming-only devices. We own one
//! nonblocking descriptor and reuse the same frame buffer until stopped.

use super::{CameraError, CameraOptions, CameraStatus, Caps, Frame, Lens, Plane, Session, Sink};
use crate::geometry::{PhysicalSize, Point};
use crate::render::external::YuvColorSpace;
use std::ffi::{c_int, c_ulong, c_void};
use std::fs::OpenOptions;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, IntoRawFd, RawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const SUPPORTED: bool = true;

/// A Linux camera node reported by [`super::Camera::linux_device_info`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct LinuxCameraInfo {
    /// The N in `/dev/videoN`, accepted by [`CameraOptions::linux_device`].
    pub index: u32,
    /// The device's display name, or its path if the name is empty.
    pub name: String,
    /// The V4L2 driver name, for example `uvcvideo`.
    pub driver: String,
    /// The bus location reported by the driver, useful for distinguishing
    /// identical cameras. May be empty and can change when moving ports.
    pub bus: String,
}

dlsym::library! {
    struct V4l2 {
        unsafe extern "C" {
            fn v4l2_fd_open(fd: c_int, flags: c_int) -> c_int;
            fn v4l2_close(fd: c_int) -> c_int;
            fn v4l2_ioctl(fd: c_int, request: c_ulong, ...) -> c_int;
            fn v4l2_read(fd: c_int, dest: *mut c_void, len: usize) -> isize;
        }
    }
}

fn library() -> Result<&'static V4l2, CameraError> {
    static LIB: OnceLock<Option<V4l2>> = OnceLock::new();
    LIB.get_or_init(|| {
        // SAFETY: the system camera library, signatures from libv4l2.h.
        unsafe { <V4l2 as dlsym::Bindings>::open("libv4l2.so.0") }.ok()
    })
    .as_ref()
    .ok_or(CameraError::Unsupported)
}

const CAPTURE: u32 = 1; // V4L2_CAP_VIDEO_CAPTURE and V4L2_BUF_TYPE_VIDEO_CAPTURE
const YU12: u32 = u32::from_le_bytes(*b"YU12");

// linux/videodev2.h. The format union has a 200-byte raw_data member
// and is pointer-aligned. Only fmt.pix is used here.
#[repr(C)]
#[derive(Default)]
struct Capability {
    driver: [u8; 16],
    card: [u8; 32],
    bus: [u8; 32],
    version: u32,
    capabilities: u32,
    device_caps: u32,
    reserved: [u32; 3],
}

impl Capability {
    fn flags(&self) -> u32 {
        if self.capabilities & 0x8000_0000 != 0 {
            self.device_caps
        } else {
            self.capabilities
        }
    }

    fn captures(&self) -> bool {
        self.flags() & CAPTURE != 0
    }

    fn info(&self, index: u32) -> LinuxCameraInfo {
        fn field(raw: &[u8]) -> String {
            let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
            String::from_utf8_lossy(&raw[..end]).trim().to_owned()
        }
        let name = field(&self.card);
        LinuxCameraInfo {
            index,
            name: if name.is_empty() {
                format!("/dev/video{index}")
            } else {
                name
            },
            driver: field(&self.driver),
            bus: field(&self.bus),
        }
    }
}

#[repr(C)]
#[cfg_attr(target_pointer_width = "64", repr(align(8)))]
struct Format {
    kind: u32,
    #[cfg(target_pointer_width = "64")]
    pad: u32,
    pix: Pixels,
    rest: [u8; 200 - size_of::<Pixels>()],
}

#[repr(C)]
#[derive(Default)]
struct Pixels {
    width: u32,
    height: u32,
    fourcc: u32,
    field: u32,
    stride: u32,
    size_image: u32,
    colorspace: u32,
    private: u32,
    flags: u32,
    ycbcr_enc: u32,
    quantization: u32,
    xfer_func: u32,
}

// _IOR('V', 0, struct v4l2_capability), _IOWR('V', 5, struct v4l2_format).
const QUERY_CAP: c_ulong = 0x8068_5600;
const SET_FORMAT: c_ulong = 0xc000_5605 | ((size_of::<Format>() as c_ulong) << 16);

fn camera_error(error: io::Error) -> CameraError {
    match error.kind() {
        io::ErrorKind::PermissionDenied => CameraError::NotPermitted,
        io::ErrorKind::NotFound => CameraError::NoCamera,
        _ => CameraError::Os(error.to_string()),
    }
}

struct Device {
    lib: &'static V4l2,
    fd: RawFd,
    extended: bool,
}

impl Drop for Device {
    fn drop(&mut self) {
        // SAFETY: sole owner of a descriptor registered by v4l2_fd_open.
        unsafe { self.lib.v4l2_close(self.fd) };
    }
}

impl Device {
    fn open(index: u32) -> Result<(Self, Capability), CameraError> {
        let lib = library()?;
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0o4000) // O_NONBLOCK
            .open(format!("/dev/video{index}"))
            .map_err(camera_error)?;
        // SAFETY: this descriptor is live and exclusively owned. Failure
        // leaves ownership with File, success transfers it to Device.
        if unsafe { lib.v4l2_fd_open(file.as_raw_fd(), 0) } < 0 {
            return Err(camera_error(io::Error::last_os_error()));
        }
        let mut device = Self {
            lib,
            fd: file.into_raw_fd(),
            extended: false,
        };
        let mut caps = Capability::default();
        // SAFETY: matching request and writable v4l2_capability.
        let rc = unsafe {
            lib.v4l2_ioctl()
                .with(|call| call(device.fd, QUERY_CAP, &raw mut caps))
        };
        if rc < 0 {
            return Err(camera_error(io::Error::last_os_error()));
        }
        if !caps.captures() {
            return Err(CameraError::NoCamera);
        }
        device.extended = caps.flags() & 0x0020_0000 != 0; // V4L2_CAP_EXT_PIX_FORMAT
        Ok((device, caps))
    }

    fn configure(&self, size: PhysicalSize) -> Result<Layout, CameraError> {
        let mut format = Format {
            kind: CAPTURE,
            #[cfg(target_pointer_width = "64")]
            pad: 0,
            pix: Pixels {
                width: size.width,
                height: size.height,
                fourcc: YU12,
                // V4L2_PIX_FMT_PRIV_MAGIC requests extended colorimetry.
                private: if self.extended { 0xfeed_cafe } else { 0 },
                ..Default::default()
            },
            rest: [0; 200 - size_of::<Pixels>()],
        };
        // SAFETY: matching request and writable v4l2_format, including
        // the entire union even if the driver chooses a different format.
        let rc = unsafe {
            self.lib
                .v4l2_ioctl()
                .with(|call| call(self.fd, SET_FORMAT, &raw mut format))
        };
        if rc < 0 {
            return Err(camera_error(io::Error::last_os_error()));
        }
        Layout::new(&format.pix)
    }
}

impl Read for Device {
    fn read(&mut self, bytes: &mut [u8]) -> io::Result<usize> {
        // SAFETY: this thread owns the descriptor and the writable buffer.
        let n = unsafe {
            self.lib
                .v4l2_read(self.fd, bytes.as_mut_ptr().cast(), bytes.len())
        };
        if n < 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(n as usize)
        }
    }
}

impl Pixels {
    fn color_space(&self) -> YuvColorSpace {
        // V4L2_MAP_QUANTIZATION_DEFAULT and V4L2_MAP_YCBCR_ENC_DEFAULT.
        // In particular a JPEG webcam typically uses full-range BT.601.
        let full = self.quantization == 1 || (self.quantization == 0 && self.colorspace == 7);
        let encoding = match (self.ycbcr_enc, self.colorspace) {
            (0, 3 | 12) => 2, // REC709, DCI-P3
            (0, 10) => 6,     // BT2020
            (enc, _) => enc,
        };
        match (encoding, full) {
            (2 | 4, true) => YuvColorSpace::Bt709Full,
            (2 | 4, false) => YuvColorSpace::Bt709Limited,
            (6, true) => YuvColorSpace::Bt2020Full,
            (6, false) => YuvColorSpace::Bt2020Limited,
            (_, true) => YuvColorSpace::Bt601Full,
            (_, false) => YuvColorSpace::Bt601Limited,
        }
    }
}

struct Layout {
    size: PhysicalSize,
    stride: usize,
    y_bytes: usize,
    capacity: usize,
    color_space: YuvColorSpace,
}

impl Layout {
    fn new(pix: &Pixels) -> Result<Self, CameraError> {
        let stride = if pix.stride == 0 {
            pix.width
        } else {
            pix.stride
        };
        let invalid = || CameraError::Os("invalid V4L2 YUV420 format".into());
        // YU12 has two chroma planes with half the row stride and half
        // as many rows as Y. Bound the allocation even for a bad driver.
        if pix.fourcc != YU12
            || pix.width == 0
            || pix.height == 0
            || (pix.width | pix.height | stride) & 1 != 0
            || stride < pix.width
        {
            return Err(invalid());
        }
        let y_bytes = (stride as usize)
            .checked_mul(pix.height as usize)
            .ok_or_else(invalid)?;
        let required = y_bytes.checked_add(y_bytes / 2).ok_or_else(invalid)?;
        let capacity = required.max(pix.size_image as usize);
        if capacity > 128 << 20 {
            return Err(invalid());
        }
        Ok(Self {
            size: PhysicalSize::new(pix.width, pix.height),
            stride: stride as usize,
            y_bytes,
            capacity,
            color_space: pix.color_space(),
        })
    }

    fn deliver(&self, sink: &Sink, data: &[u8], timestamp: Duration) -> Result<(), CameraError> {
        let Some(data) = data.get(..self.y_bytes + self.y_bytes / 2) else {
            return Err(CameraError::Os("incomplete V4L2 frame".into()));
        };
        let (y, uv) = data.split_at(self.y_bytes);
        let (u, v) = uv.split_at(self.y_bytes / 4);
        let planes = [
            Plane::new(y, self.stride, 1),
            Plane::new(u, self.stride / 2, 1),
            Plane::new(v, self.stride / 2, 1),
        ];
        let mut frame = Frame::yuv(self.size, &planes);
        frame.timestamp = timestamp;
        frame.color_space = self.color_space;
        sink.deliver_with(&frame, None);
        Ok(())
    }
}

fn indices() -> Vec<u32> {
    let mut indices = Vec::new();
    if let Ok(files) = std::fs::read_dir("/dev") {
        for file in files.flatten() {
            let name = file.file_name();
            if let Some(name) = name.to_str().and_then(|s| s.strip_prefix("video"))
                && let Ok(index) = name.parse::<u32>()
                && name == index.to_string()
            {
                indices.push(index);
            }
        }
    }
    indices.sort_unstable();
    indices
}

fn capture_nodes() -> impl Iterator<Item = (u32, Capability)> {
    indices().into_iter().filter_map(|i| {
        let (_, caps) = Device::open(i).ok()?;
        Some((i, caps))
    })
}

pub(super) fn devices() -> Vec<u32> {
    capture_nodes().map(|(i, _)| i).collect()
}

pub(super) fn device_info() -> Vec<LinuxCameraInfo> {
    capture_nodes().map(|(i, caps)| caps.info(i)).collect()
}

pub(super) fn lenses() -> Vec<Lens> {
    if capture_nodes().next().is_some() {
        vec![Lens::External]
    } else {
        Vec::new()
    }
}

pub(super) fn display_rotation() -> u32 {
    0
}

impl AsRawFd for Device {
    fn as_raw_fd(&self) -> RawFd {
        self.fd
    }
}

// libv4l2_read may first need to start streaming, so wait for readability
// only after EAGAIN. Closing the other end of the socket interrupts the
// wait even when the camera stalls.
fn wait(fd: RawFd, stop: RawFd) -> io::Result<bool> {
    #[repr(C)]
    struct PollFd {
        fd: c_int,
        events: i16,
        revents: i16,
    }
    unsafe extern "C" {
        fn poll(fds: *mut PollFd, n: c_ulong, timeout: c_int) -> c_int;
    }
    let mut fds = [fd, stop].map(|fd| PollFd {
        fd,
        events: 1,
        revents: 0,
    });
    // SAFETY: poll receives exactly two live, writable pollfd entries.
    if unsafe { poll(fds.as_mut_ptr(), 2, -1) } < 0 {
        let e = io::Error::last_os_error();
        if e.kind() != io::ErrorKind::Interrupted {
            return Err(e);
        }
    }
    Ok(fds[1].revents == 0)
}

struct Worker {
    stopped: Arc<AtomicBool>,
    signal: UnixStream,
    thread: thread::JoinHandle<()>,
}

impl Worker {
    fn spawn(
        mut source: impl Read + AsRawFd + Send + 'static,
        layout: Layout,
        sink: Arc<Sink>,
        epoch: Instant,
    ) -> Result<Self, CameraError> {
        let (signal, interrupt) = UnixStream::pair().map_err(camera_error)?;
        let stopped = Arc::new(AtomicBool::new(false));
        let quit = stopped.clone();
        let thread = thread::Builder::new()
            .name("stipple-v4l2".into())
            .spawn(move || {
                let mut capture = || -> Result<(), CameraError> {
                    let mut buffer = vec![0; layout.capacity];
                    while !quit.load(Ordering::Acquire) {
                        match source.read(&mut buffer) {
                            Ok(n) => {
                                if !quit.load(Ordering::Acquire) {
                                    layout.deliver(&sink, &buffer[..n], epoch.elapsed())?;
                                }
                            }
                            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                                if !wait(source.as_raw_fd(), interrupt.as_raw_fd())
                                    .map_err(camera_error)?
                                {
                                    break;
                                }
                            }
                            Err(e) => return Err(camera_error(e)),
                        }
                    }
                    Ok(())
                };
                if let Err(error) = capture() {
                    sink.set_status(CameraStatus::Failed(error));
                }
            })
            .map_err(camera_error)?;
        Ok(Self {
            stopped,
            signal,
            thread,
        })
    }

    fn stop(self) {
        self.stopped.store(true, Ordering::Release);
        drop(self.signal);
        if self.thread.thread().id() != thread::current().id() {
            let _ = self.thread.join();
        }
    }
}

struct Linux {
    index: u32,
    size: PhysicalSize,
    sink: Arc<Sink>,
    epoch: Instant,
    initial: Option<(Device, Layout)>,
    worker: Option<Worker>,
}

impl Session for Linux {
    fn start(&mut self) -> Result<(), CameraError> {
        if self
            .worker
            .as_ref()
            .is_some_and(|w| !w.thread.is_finished())
        {
            return Ok(());
        }
        let (device, layout) = match self.initial.take() {
            Some(first) => first,
            None => setup(self.index, self.size)?,
        };
        self.worker = Some(Worker::spawn(
            device,
            layout,
            self.sink.clone(),
            self.epoch,
        )?);
        Ok(())
    }

    fn stop(&mut self) {
        self.initial.take();
        if let Some(worker) = self.worker.take() {
            worker.stop();
        }
    }

    fn set_torch(&mut self, _: bool) -> Result<(), CameraError> {
        Err(CameraError::NotAvailable)
    }
    fn set_zoom(&mut self, _: f32) {}
    fn focus_at(&mut self, _: Point) {}
}

impl Drop for Linux {
    fn drop(&mut self) {
        self.stop();
    }
}

fn setup(index: u32, size: PhysicalSize) -> Result<(Device, Layout), CameraError> {
    let (device, _) = Device::open(index)?;
    let layout = device.configure(size)?;
    Ok((device, layout))
}

pub(super) fn open(
    sink: Arc<Sink>,
    options: &CameraOptions,
) -> Result<(Box<dyn Session>, Caps), CameraError> {
    library()?;
    let candidates = options.linux_device.map_or_else(indices, |i| vec![i]);
    let mut error = CameraError::NoCamera;
    for index in candidates {
        let size = options.resolution;
        match setup(index, size) {
            Ok(first) => {
                let session = Linux {
                    index,
                    size,
                    sink,
                    epoch: Instant::now(),
                    initial: Some(first),
                    worker: None,
                };
                return Ok((
                    Box::new(session),
                    Caps {
                        lens: Lens::External,
                        ..Default::default()
                    },
                ));
            }
            Err(e) if error == CameraError::NoCamera => error = e,
            Err(_) => {}
        }
    }
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::sync::mpsc;

    fn padded() -> Pixels {
        Pixels {
            width: 2,
            height: 2,
            fourcc: YU12,
            stride: 4,
            ..Default::default()
        }
    }

    #[test]
    fn format_and_capability_match_the_kernel_abi() {
        use std::mem::offset_of;
        assert_eq!(size_of::<Capability>(), 104);
        assert_eq!(offset_of!(Capability, device_caps), 88);
        assert_eq!(offset_of!(Format, pix), size_of::<usize>());
        assert_eq!(size_of::<Format>(), 200 + size_of::<usize>());
        assert_eq!(offset_of!(Pixels, size_image), 20);
        assert_eq!(offset_of!(Pixels, quantization), 40);
        assert_eq!(
            SET_FORMAT,
            if cfg!(target_pointer_width = "64") {
                0xc0d05605
            } else {
                0xc0cc5605
            }
        );
        let mut c = Capability {
            capabilities: CAPTURE,
            ..Default::default()
        };
        assert!(c.captures());
        // A camera can also expose a node that carries only metadata.
        c.capabilities |= 0x8000_0000;
        c.device_caps = 0x0080_0000;
        assert!(!c.captures());
    }

    #[test]
    fn names_handle_missing_terminators_padding_and_unavailable_fields() {
        let mut caps = Capability::default();
        assert_eq!(caps.info(11).name, "/dev/video11");
        caps.card[..10].copy_from_slice(b"Front  \0xx");
        caps.driver = *b"0123456789abcdef";
        caps.bus[..5].copy_from_slice(b"usb-\xff");
        let info = caps.info(2);
        assert_eq!(info.index, 2);
        assert_eq!(info.name, "Front");
        assert_eq!(info.driver, "0123456789abcdef");
        assert_eq!(info.bus, "usb-\u{fffd}");
    }

    #[test]
    fn layout_requires_a_complete_planar_frame() {
        for p in [
            Pixels {
                width: 0,
                ..padded()
            },
            Pixels {
                height: 1,
                ..padded()
            },
            Pixels {
                width: 6,
                ..padded()
            },
            Pixels {
                stride: 3,
                ..padded()
            },
            Pixels {
                fourcc: u32::from_le_bytes(*b"YUYV"),
                ..padded()
            },
            Pixels {
                size_image: u32::MAX,
                ..padded()
            },
            Pixels {
                height: u32::MAX - 1,
                stride: u32::MAX - 1,
                ..padded()
            },
        ] {
            assert!(Layout::new(&p).is_err());
        }
        let sink = Sink::new();
        assert!(
            Layout::new(&padded())
                .unwrap()
                .deliver(&sink, &[0; 11], Duration::ZERO)
                .is_err()
        );
        assert_eq!(sink.frames.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn driver_colorimetry_selects_range_and_matrix() {
        let mut p = padded();
        assert_eq!(p.color_space(), YuvColorSpace::Bt601Limited);
        p.colorspace = 7;
        assert_eq!(p.color_space(), YuvColorSpace::Bt601Full);
        p.colorspace = 3;
        assert_eq!(p.color_space(), YuvColorSpace::Bt709Limited);
        p.quantization = 1;
        assert_eq!(p.color_space(), YuvColorSpace::Bt709Full);
        p.ycbcr_enc = 6;
        assert_eq!(p.color_space(), YuvColorSpace::Bt2020Full);
    }

    #[test]
    fn a_nonblocking_camera_feeds_the_callback_and_preview_and_stops_while_idle() {
        let sink = Arc::new(Sink::new());
        let (tx, rx) = mpsc::channel();
        *sink.on_frame.lock().unwrap() = Some(Box::new(move |frame| {
            assert_eq!(frame.planes.len(), 3);
            assert_eq!(frame.luma().unwrap().at(1, 1), Some(235));
            assert_eq!(frame.planes[1].row_stride, 2);
            assert_eq!(frame.planes[2].data, [128, 99]);
            tx.send(frame.timestamp).unwrap();
        }));
        {
            let mut p = sink.preview.lock().unwrap();
            p.wake = Some(Box::new(|| {}));
            p.wanted = PhysicalSize::new(2, 2);
        }
        let epoch = Instant::now();
        let mut times = vec![];
        for _ in 0..2 {
            let (receive, mut send) = UnixStream::pair().unwrap();
            receive.set_nonblocking(true).unwrap();
            let worker = Worker::spawn(
                receive,
                Layout::new(&padded()).unwrap(),
                sink.clone(),
                epoch,
            )
            .unwrap();
            send.write_all(&[16, 235, 0, 0, 16, 235, 0, 0, 128, 99, 128, 99])
                .unwrap();
            times.push(rx.recv_timeout(Duration::from_secs(5)).unwrap());
            worker.stop();
            // The worker released the source on stop, even without EOF.
            let mut b = [0];
            assert_eq!(send.read(&mut b).unwrap(), 0);
        }
        assert!(times[1] >= times[0]);
        assert_eq!(sink.frames.load(Ordering::Relaxed), 2);
        let p = sink.preview.lock().unwrap();
        assert_eq!(
            &p.image.as_ref().unwrap().as_bytes()[..8],
            &[0, 0, 0, 255, 255, 255, 255, 255]
        );
    }

    #[test]
    fn disconnect_is_reported_without_delivering_a_partial_frame() {
        let sink = Arc::new(Sink::new());
        let (receive, send) = UnixStream::pair().unwrap();
        receive.set_nonblocking(true).unwrap();
        let worker = Worker::spawn(
            receive,
            Layout::new(&padded()).unwrap(),
            sink.clone(),
            Instant::now(),
        )
        .unwrap();
        drop(send);
        worker.thread.join().unwrap();
        assert!(matches!(
            *sink.status.lock().unwrap(),
            CameraStatus::Failed(CameraError::Os(_))
        ));
        assert_eq!(sink.frames.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn selecting_an_absent_device_does_not_fall_back_to_another_camera() {
        let err =
            super::super::Camera::open(CameraOptions::new().linux_device(u32::MAX)).unwrap_err();
        assert!(matches!(
            err,
            CameraError::NoCamera | CameraError::Unsupported
        ));
        assert_eq!(
            camera_error(io::ErrorKind::PermissionDenied.into()),
            CameraError::NotPermitted
        );
    }
}
