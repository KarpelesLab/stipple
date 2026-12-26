//! Audio output: an `f32` stream at the device's preferred rate, of its
//! channels (stereo, or up to eight where it has more and says where they
//! stand), pulled by the OS (or a thread of ours) through a render
//! callback.
//!
//! | Platform | API |
//! |---|---|
//! | macOS | AudioToolbox: the default output `AudioUnit` |
//! | iOS | AudioToolbox: the RemoteIO `AudioUnit`, in the app's `AVAudioSession` |
//! | Windows | WASAPI, shared mode, event-driven |
//! | Linux | ALSA's `default` device (`libasound.so.2`, loaded at run time) |
//! | Linux, static (fullrust) | the same, loaded through the system's `ld.so` |
//! | Android | AAudio (`libaaudio.so`, loaded at run time; Android 8+) |
//! | Web | Web Audio, pulled by `web/stipple.js` |
//!
//! Where none opens, a null output plays silence at real-time pace.
//!
//! Each asks the device what speakers it has: Core Audio its preferred
//! channel layout (macOS) or the `AVAudioSession`'s route for its channels
//! and their labels (iOS), WASAPI its mix format's channel mask, ALSA its
//! channel maps, AAudio the channel count and mask it opens with, Web
//! Audio the destination's channel count. Where it has more than two
//! (and a front left and right among them), the mixer fills them all;
//! where it says nothing, or that can't be read, or the app asked for
//! stereo, two. See [`layout`] for how each one's answer is read.

use super::downmix::Speakers;
use std::sync::{Arc, Mutex, OnceLock, Weak};

/// The mixer's render function: fills interleaved `f32` frames of the
/// output's channels.
pub(crate) type Render = Box<dyn FnMut(&mut [f32]) + Send>;

/// Makes the mixer's render function, given the device's rate and
/// speakers.
pub(crate) type Make<'a> = &'a mut dyn FnMut(u32, Speakers) -> Render;

/// An open output stream.
pub(crate) trait Device: Send {
    /// Which backend this is ("coreaudio", "wasapi", ...).
    fn name(&self) -> &'static str;
    /// Stop pulling audio (the app went to the background, or the system
    /// interrupted it), or start again.
    fn set_paused(&mut self, paused: bool);
    /// How long after it asks for a buffer that buffer's start is heard,
    /// as far as the output knows now (what is queued ahead of the device,
    /// and what the system says it adds); zero where it doesn't know. Read
    /// often (a video asks each time it looks at its sound's clock), so it
    /// answers from what it has measured, without waiting for anything.
    fn latency(&self) -> std::time::Duration {
        std::time::Duration::ZERO
    }
    /// Make the OS's objects again, after the system's audio server
    /// restarted and took them with it (iOS's media services reset).
    fn rebuild(&mut self) {}
    /// Play as `usage` from now on, where a stream keeps the usage it was
    /// opened with and so has to be opened again (Android); stopped if the
    /// output is. Elsewhere the session's kind isn't the stream's business.
    fn reopen(&mut self, _usage: super::session::Usage) {}
}

#[cfg(target_os = "android")]
#[allow(unsafe_code)]
mod aaudio;
#[cfg(any(target_os = "linux", target_os = "fullrust"))]
#[allow(unsafe_code)]
mod alsa;
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[allow(unsafe_code)]
mod coreaudio;
pub(crate) mod layout;
mod null;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod wasapi;
#[cfg(target_arch = "wasm32")]
#[allow(unsafe_code)]
mod web;

/// The platform's output, if one opens. `make` gets the device's rate and
/// speakers (stereo if `stereo`) and returns the render function.
#[allow(unused_variables, clippy::needless_return)]
fn open_platform(make: Make<'_>, stereo: bool) -> Option<Box<dyn Device>> {
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    return coreaudio::open(make, stereo);
    #[cfg(target_os = "windows")]
    return wasapi::open(make, stereo);
    #[cfg(any(target_os = "linux", target_os = "fullrust"))]
    return alsa::open(make, stereo);
    #[cfg(target_os = "android")]
    return aaudio::open(make, stereo);
    #[cfg(target_arch = "wasm32")]
    return web::open(make, stereo);
    #[allow(unreachable_code)]
    None
}

/// Open the default output, falling back to the null output (straight away
/// with `null`, or when `STIPPLE_AUDIO=null` is set in the environment);
/// in stereo with `stereo` or `STIPPLE_AUDIO=stereo`.
pub(crate) fn open(make: Make<'_>, null: bool, stereo: bool) -> Arc<Mutex<Box<dyn Device>>> {
    let env = std::env::var_os("STIPPLE_AUDIO");
    let forced_null = null || env.as_ref().is_some_and(|v| v == "null");
    let stereo = stereo || env.as_ref().is_some_and(|v| v == "stereo");
    let device = (!forced_null)
        .then(|| open_platform(make, stereo))
        .flatten()
        .unwrap_or_else(|| null::open(make));
    let device = Arc::new(Mutex::new(device));
    let mut list = lock(registry());
    list.retain(|w| w.strong_count() > 0);
    list.push(Arc::downgrade(&device));
    if super::session::output_paused() {
        lock(&device).set_paused(true);
    }
    device
}

type Registry = Mutex<Vec<Weak<Mutex<Box<dyn Device>>>>>;

/// Every open device, to pause them with the app.
fn registry() -> &'static Registry {
    static DEVICES: OnceLock<Registry> = OnceLock::new();
    DEVICES.get_or_init(|| Mutex::new(Vec::new()))
}

fn devices() -> Vec<Arc<Mutex<Box<dyn Device>>>> {
    lock(registry()).iter().filter_map(Weak::upgrade).collect()
}

/// Stop (`true`) or restart every output: the app went to the background or
/// came back, or the session was interrupted (see
/// [`session`](super::session), which decides).
pub(crate) fn set_paused_all(paused: bool) {
    for d in devices() {
        lock(&d).set_paused(paused);
    }
}

/// Make every output's OS objects again.
pub(crate) fn rebuild_all() {
    for d in devices() {
        lock(&d).rebuild();
    }
}

/// Open every output's stream again as `usage`.
pub(crate) fn reopen_all(usage: super::session::Usage) {
    for d in devices() {
        lock(&d).reopen(usage);
    }
}

/// Apply the session's kind to the app's `AVAudioSession`.
#[cfg(target_os = "ios")]
pub(crate) fn configure_session(kind: super::session::SessionKind) {
    coreaudio::configure_session(kind);
}

/// The null output, alone.
#[cfg(test)]
pub(crate) fn null_for_tests(render: Render) -> Box<dyn Device> {
    let mut render = Some(render);
    null::open(&mut |_, _| render.take().expect("one render function"))
}

/// A latency an output measures as it plays, read from other threads:
/// nanoseconds in an atomic, smoothed so one odd reading (a buffer taken
/// late) doesn't move a video's clock.
#[cfg_attr(
    any(target_os = "macos", target_os = "ios", target_arch = "wasm32"),
    allow(dead_code)
)]
pub(crate) struct Latency(std::sync::atomic::AtomicU64);

/// A reading beyond this is taken for a mistake and left out.
#[cfg_attr(
    any(target_os = "macos", target_os = "ios", target_arch = "wasm32"),
    allow(dead_code)
)]
const MAX_LATENCY_NS: u64 = 2_000_000_000;

#[cfg_attr(
    any(target_os = "macos", target_os = "ios", target_arch = "wasm32"),
    allow(dead_code)
)]
impl Latency {
    /// Not measured yet.
    pub(crate) const fn new() -> Self {
        Self(std::sync::atomic::AtomicU64::new(0))
    }

    /// Start from `ns` (what the output expects before it has measured).
    #[cfg_attr(target_os = "windows", allow(dead_code))]
    pub(crate) fn set(&self, ns: u64) {
        use std::sync::atomic::Ordering;
        self.0.store(ns.clamp(1, MAX_LATENCY_NS), Ordering::Relaxed);
    }

    /// Take a reading of `ns` in: the first as it is, each later one moves
    /// the value an eighth of the way. The measuring thread only.
    pub(crate) fn measure(&self, ns: u64) {
        use std::sync::atomic::Ordering;
        if ns > MAX_LATENCY_NS {
            return;
        }
        let ns = ns.max(1);
        let now = match self.0.load(Ordering::Relaxed) {
            0 => ns,
            old if ns >= old => old + (ns - old).div_ceil(8),
            old => old - (old - ns).div_ceil(8),
        };
        self.0.store(now, Ordering::Relaxed);
    }

    /// The latency, if there's one.
    pub(crate) fn get(&self) -> Option<std::time::Duration> {
        match self.0.load(std::sync::atomic::Ordering::Relaxed) {
            0 => None,
            ns => Some(std::time::Duration::from_nanos(ns)),
        }
    }
}

pub(crate) fn lock<T: ?Sized>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Run `render` on `buf`, and play silence instead if it panics (a panic must
/// not unwind into the OS's audio thread).
pub(crate) fn render_guarded(render: &mut Render, buf: &mut [f32]) {
    let ok = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| render(buf))).is_ok();
    if !ok {
        buf.fill(0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::Latency;
    use std::time::Duration;

    #[test]
    fn a_measured_latency_follows_its_readings_smoothly() {
        let l = Latency::new();
        assert_eq!(l.get(), None);
        l.measure(80_000_000);
        assert_eq!(l.get(), Some(Duration::from_millis(80)));
        // One late buffer moves it an eighth of the way.
        l.measure(160_000_000);
        assert_eq!(l.get(), Some(Duration::from_millis(90)));
        // It gets all the way there, up and down.
        for _ in 0..200 {
            l.measure(160_000_000);
        }
        assert_eq!(l.get(), Some(Duration::from_millis(160)));
        for _ in 0..200 {
            l.measure(40_000_000);
        }
        assert_eq!(l.get(), Some(Duration::from_millis(40)));
        // A reading that can't be one is left out; zero is a latency.
        l.measure(u64::MAX);
        assert_eq!(l.get(), Some(Duration::from_millis(40)));
        for _ in 0..200 {
            l.measure(0);
        }
        assert_eq!(l.get(), Some(Duration::from_nanos(1)));
        l.set(20_000_000);
        assert_eq!(l.get(), Some(Duration::from_millis(20)));
    }
}
