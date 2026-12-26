//! Android: AAudio (Android 8, API 26, and later), from `libaaudio.so`
//! loaded at run time, so older devices start fine and play silence.
//!
//! A low-latency shared float stream with a data callback, with the usage
//! of the [session's kind](crate::audio::session::SessionKind). When the
//! stream is disconnected (headphones unplugged, the route changed), it's
//! reopened on another thread, as AAudio asks, at the same rate. A stream
//! keeps the usage it was opened with, so when the kind changes to one of
//! another usage the session has the stream opened again
//! ([`Device::reopen`]): the new one is opened while the old one plays, and
//! started as soon as the old one is closed. The audio
//! focus is the [session](crate::audio::session)'s business, through
//! `backend::android::audio_focus`; it pauses this stream while the focus
//! is away.
//!
//! The device's channels are asked of a stream opened without a channel
//! count (AAudio picks the device's), with their mask from API 32
//! (`AAudioStream_getChannelMask`), Android's usual layout for the count
//! before. Where that's more than two, the stream is opened with them
//! (by mask where it can be) and keeps them when it's opened again;
//! stereo otherwise, or if it won't take them.

use super::{Device, Make, Render};
use crate::audio::downmix::Speakers;
use crate::audio::session::Usage;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

type Stream = *mut c_void;
type Builder = *mut c_void;
type DataCallback = unsafe extern "C" fn(Stream, *mut c_void, *mut c_void, i32) -> i32;
type ErrorCallback = unsafe extern "C" fn(Stream, *mut c_void, i32);

const AAUDIO_FORMAT_PCM_FLOAT: i32 = 2;
const AAUDIO_PERFORMANCE_MODE_LOW_LATENCY: i32 = 12;
const AAUDIO_SHARING_MODE_SHARED: i32 = 1;
const AAUDIO_USAGE_MEDIA: i32 = 1;
const AAUDIO_USAGE_ASSISTANCE_SONIFICATION: i32 = 13;
const AAUDIO_USAGE_GAME: i32 = 14;
const AAUDIO_CALLBACK_RESULT_CONTINUE: i32 = 0;
const AAUDIO_ERROR_DISCONNECTED: i32 = -899;
const CLOCK_MONOTONIC: i32 = 1;

#[repr(C)]
struct Timespec {
    sec: std::ffi::c_long,
    nsec: std::ffi::c_long,
}

unsafe extern "C" {
    fn clock_gettime(clock: i32, time: *mut Timespec) -> i32;
}

/// Now on the clock AAudio's timestamps are asked on, in nanoseconds.
fn monotonic_ns() -> Option<i64> {
    let mut t = Timespec { sec: 0, nsec: 0 };
    // SAFETY: a valid `timespec` to fill.
    if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut t) } != 0 {
        return None;
    }
    // (`c_long` is 32 bits on 32-bit Android.)
    #[allow(clippy::useless_conversion)]
    i64::from(t.sec)
        .checked_mul(1_000_000_000)?
        .checked_add(i64::from(t.nsec))
}
dlsym::library! {
    struct Lib {
        unsafe extern "C" {
            #[link_name = "AAudio_createStreamBuilder"]
            fn create_builder(b: *mut Builder) -> i32;
            #[link_name = "AAudioStreamBuilder_setFormat"]
            fn set_format(b: Builder, format: i32);
            #[link_name = "AAudioStreamBuilder_setChannelCount"]
            fn set_channel_count(b: Builder, count: i32);
            /// API 32 and later.
            #[optional]
            #[link_name = "AAudioStreamBuilder_setChannelMask"]
            fn set_channel_mask(b: Builder, mask: u32);
            #[link_name = "AAudioStreamBuilder_setSampleRate"]
            fn set_sample_rate(b: Builder, rate: i32);
            #[link_name = "AAudioStreamBuilder_setPerformanceMode"]
            fn set_performance_mode(b: Builder, mode: i32);
            #[link_name = "AAudioStreamBuilder_setSharingMode"]
            fn set_sharing_mode(b: Builder, mode: i32);
            /// API 28 and later.
            #[optional]
            #[link_name = "AAudioStreamBuilder_setUsage"]
            fn set_usage(b: Builder, usage: i32);
            #[link_name = "AAudioStreamBuilder_setDataCallback"]
            fn set_data_callback(b: Builder, cb: DataCallback, user: *mut c_void);
            #[link_name = "AAudioStreamBuilder_setErrorCallback"]
            fn set_error_callback(b: Builder, cb: ErrorCallback, user: *mut c_void);
            #[link_name = "AAudioStreamBuilder_openStream"]
            fn open_stream(b: Builder, s: *mut Stream) -> i32;
            #[link_name = "AAudioStreamBuilder_delete"]
            fn delete_builder(b: Builder) -> i32;
            #[link_name = "AAudioStream_getSampleRate"]
            fn get_sample_rate(s: Stream) -> i32;
            #[optional]
            #[link_name = "AAudioStream_getChannelCount"]
            fn get_channel_count(s: Stream) -> i32;
            /// API 32 and later.
            #[optional]
            #[link_name = "AAudioStream_getChannelMask"]
            fn get_channel_mask(s: Stream) -> u32;
            #[optional]
            #[link_name = "AAudioStream_getBufferSizeInFrames"]
            fn get_buffer_size(s: Stream) -> i32;
            #[optional]
            #[link_name = "AAudioStream_getFramesWritten"]
            fn get_frames_written(s: Stream) -> i64;
            /// A frame's position and the time (on `clock`) it was, or will
            /// be, played at.
            #[optional]
            #[link_name = "AAudioStream_getTimestamp"]
            fn get_timestamp(s: Stream, clock: i32, position: *mut i64, time_ns: *mut i64) -> i32;
            #[link_name = "AAudioStream_requestStart"]
            fn request_start(s: Stream) -> i32;
            #[link_name = "AAudioStream_requestPause"]
            fn request_pause(s: Stream) -> i32;
            #[link_name = "AAudioStream_requestStop"]
            fn request_stop(s: Stream) -> i32;
            #[link_name = "AAudioStream_close"]
            fn close(s: Stream) -> i32;
        }
    }
}

/// libaaudio, or `None` before Android 8 (no such library).
fn lib() -> Option<&'static Lib> {
    static LIB: std::sync::OnceLock<Option<Lib>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        // SAFETY: a system library, trusted like the rest of the platform.
        unsafe { <Lib as dlsym::Bindings>::open("libaaudio.so") }.ok()
    })
    .as_ref()
}

/// The channels a stream is opened with: a count (0: AAudio's choice),
/// and a channel mask where the API takes one (0: none).
#[derive(Clone, Copy, Debug, PartialEq)]
struct Channels {
    count: i32,
    mask: u32,
}

impl Channels {
    const STEREO: Channels = Channels { count: 2, mask: 0 };
    const ANY: Channels = Channels { count: 0, mask: 0 };
}

/// What the callbacks share with the device.
struct State {
    render: Mutex<Render>,
    /// The open stream (null while reopening or after a failed reopen).
    stream: Mutex<StreamPtr>,
    rate: u32,
    /// The channels it plays, as asked for and as many.
    channels: Channels,
    samples_per_frame: usize,
    paused: AtomicBool,
    closed: AtomicBool,
    /// How long after a callback its first frame is played: from the
    /// stream's timestamps, its buffer's size until it has one.
    latency: super::Latency,
    /// Frames the callbacks were asked for since the latency was last
    /// measured.
    since_measured: AtomicU32,
}

struct StreamPtr(Stream);

// SAFETY: AAudio streams may be controlled from any thread.
unsafe impl Send for StreamPtr {}

/// Measure how long until the frame the next callback writes is played:
/// the stream says which frame it played when (`AAudioStream_getTimestamp`),
/// and how many were written. Nothing is taken in while the stream has no
/// timestamp yet (just started) or says something that can't be.
fn measure_latency(lib: &Lib, s: Stream, state: &State) {
    let (mut position, mut time) = (0i64, 0i64);
    // SAFETY: the stream is open (this is its callback), the pointers are
    // to locals.
    let Some(0) = (unsafe { lib.get_timestamp(s, CLOCK_MONOTONIC, &mut position, &mut time) })
    else {
        return;
    };
    let (Some(written), Some(now)) = (unsafe { lib.get_frames_written(s) }, monotonic_ns()) else {
        return;
    };
    let rate = i64::from(state.rate.max(1));
    let ahead = written.saturating_sub(position);
    if !(0..=rate * 2).contains(&ahead) {
        return;
    }
    // The frame `written` plays `ahead` frames after `position` did.
    let ns = time.saturating_add(ahead * 1_000_000_000 / rate) - now;
    if ns >= 0 {
        state.latency.measure(ns as u64);
    }
}

unsafe extern "C" fn data_cb(s: Stream, user: *mut c_void, data: *mut c_void, frames: i32) -> i32 {
    // SAFETY: `user` is the `State` the device keeps alive until the stream
    // is closed.
    if user.is_null() || data.is_null() || frames <= 0 {
        return AAUDIO_CALLBACK_RESULT_CONTINUE;
    }
    let state = unsafe { &*user.cast::<State>() };
    // A few times a second is plenty (and the first callbacks have no
    // timestamp to give).
    let since = state.since_measured.load(Ordering::Relaxed) + frames as u32;
    if since >= state.rate / 4 {
        state.since_measured.store(0, Ordering::Relaxed);
        if let Some(lib) = lib() {
            measure_latency(lib, s, state);
        }
    } else {
        state.since_measured.store(since, Ordering::Relaxed);
    }
    // SAFETY: AAudio hands `frames` frames of the stream's format (float,
    // of the channels it was opened with).
    let out = unsafe {
        std::slice::from_raw_parts_mut(
            data.cast::<f32>(),
            frames as usize * state.samples_per_frame,
        )
    };
    match state.render.try_lock() {
        Ok(mut r) => super::render_guarded(&mut r, out),
        Err(_) => out.fill(0.0),
    }
    AAUDIO_CALLBACK_RESULT_CONTINUE
}

unsafe extern "C" fn error_cb(_s: Stream, user: *mut c_void, error: i32) {
    if error != AAUDIO_ERROR_DISCONNECTED || user.is_null() {
        return;
    }
    // SAFETY: `user` came from `Arc::as_ptr` on the device's state, alive
    // while its stream is open (closing waits for callbacks); the thread
    // below holds its own reference.
    let state = unsafe {
        Arc::increment_strong_count(user.cast::<State>().cast_const());
        Arc::from_raw(user.cast::<State>().cast_const())
    };
    // The stream can't be closed from its own callback: reopen elsewhere.
    let _ = std::thread::Builder::new()
        .name("stipple-audio-reopen".into())
        .spawn(move || reopen(&state));
}

/// The usage of the session's kind, now.
fn session_usage() -> Usage {
    crate::audio::session::kind().usage()
}

/// Open a stream at `rate` (0 for the device's own) of `channels`,
/// playing as `usage`, wired to `state`.
fn open_stream(
    lib: &Lib,
    rate: u32,
    channels: Channels,
    usage: Usage,
    user: *mut c_void,
) -> Option<Stream> {
    unsafe {
        let mut b: Builder = std::ptr::null_mut();
        if lib.create_builder(&mut b) != 0 || b.is_null() {
            return None;
        }
        lib.set_format(b, AAUDIO_FORMAT_PCM_FLOAT);
        // The mask where there's one (it says the count too), else the
        // count; neither for AAudio's choice.
        let masked = channels.mask != 0 && lib.set_channel_mask(b, channels.mask).is_some();
        if !masked && channels.count > 0 {
            lib.set_channel_count(b, channels.count);
        }
        if rate > 0 {
            lib.set_sample_rate(b, rate as i32);
        }
        lib.set_performance_mode(b, AAUDIO_PERFORMANCE_MODE_LOW_LATENCY);
        lib.set_sharing_mode(b, AAUDIO_SHARING_MODE_SHARED);
        // `None` before API 28, where streams keep the default usage.
        let usage = match usage {
            Usage::Media => AAUDIO_USAGE_MEDIA,
            Usage::Sonification => AAUDIO_USAGE_ASSISTANCE_SONIFICATION,
            Usage::Game => AAUDIO_USAGE_GAME,
        };
        let _ = lib.set_usage(b, usage);
        lib.set_data_callback(b, data_cb, user);
        lib.set_error_callback(b, error_cb, user);
        let mut s: Stream = std::ptr::null_mut();
        let r = lib.open_stream(b, &mut s);
        lib.delete_builder(b);
        (r == 0 && !s.is_null()).then_some(s)
    }
}

fn reopen(state: &State) {
    let Some(lib) = lib() else { return };
    let mut stream = super::lock(&state.stream);
    if state.closed.load(Ordering::Acquire) {
        return;
    }
    unsafe {
        if !stream.0.is_null() {
            lib.request_stop(stream.0);
            lib.close(stream.0);
        }
    }
    stream.0 = std::ptr::null_mut();
    let user = (state as *const State).cast_mut().cast();
    if let Some(s) = open_stream(lib, state.rate, state.channels, session_usage(), user) {
        if !state.paused.load(Ordering::Relaxed) {
            unsafe { lib.request_start(s) };
        }
        stream.0 = s;
    }
}

/// Play as `usage` from now on: a stream keeps the usage it was opened
/// with, so another is opened in its place. It is opened while the old one
/// still plays and started once that one is closed (two running streams
/// would take turns at the mixer), so what is heard of it is the time it
/// takes to close a stream. If none opens, the old stream plays on as it
/// was.
fn change_usage(state: &State, usage: Usage) {
    let Some(lib) = lib() else { return };
    // Held throughout: a disconnection meanwhile reopens after this, as
    // the session's kind by then.
    let mut stream = super::lock(&state.stream);
    if state.closed.load(Ordering::Acquire) {
        return;
    }
    let user = (state as *const State).cast_mut().cast();
    let Some(new) = open_stream(lib, state.rate, state.channels, usage, user) else {
        return;
    };
    unsafe {
        if !stream.0.is_null() {
            lib.request_stop(stream.0);
            // Returns once the old stream's callbacks are over.
            lib.close(stream.0);
        }
        if !state.paused.load(Ordering::Relaxed) {
            lib.request_start(new);
        }
    }
    stream.0 = new;
}

struct AAudio {
    state: Arc<State>,
}

/// The speakers an open stream plays: its channel count, and its mask
/// from API 32.
fn speakers_of(lib: &Lib, s: Stream) -> Option<Speakers> {
    // SAFETY: an open stream.
    let (count, mask) = unsafe { (lib.get_channel_count(s)?, lib.get_channel_mask(s)) };
    super::layout::aaudio(count, mask.unwrap_or(0))
}

/// The channels to open the stream with: the device's where it has more
/// than two, and the stream, opened with them, has them; stereo
/// otherwise.
fn channels(lib: &Lib, rate: u32, probe: Stream) -> (Channels, Speakers) {
    let stereo = (Channels::STEREO, Speakers::STEREO);
    let Some(speakers) = speakers_of(lib, probe) else {
        return stereo;
    };
    // (By mask where the API takes one: from API 32, as it gives one.)
    // SAFETY: an open stream.
    let mask = unsafe { lib.get_channel_mask(probe) }
        .and_then(|_| speakers.mask())
        .unwrap_or(0);
    let wanted = Channels {
        count: speakers.len() as i32,
        mask,
    };
    let Some(s) = open_stream(lib, rate, wanted, session_usage(), std::ptr::null_mut()) else {
        return stereo;
    };
    // SAFETY: an open stream, closed once asked.
    let count = unsafe { lib.get_channel_count(s) };
    unsafe { lib.close(s) };
    if count == Some(wanted.count) {
        (wanted, speakers)
    } else {
        stereo
    }
}

pub(super) fn open(make: Make<'_>, stereo: bool) -> Option<Box<dyn Device>> {
    let lib = lib()?;
    // Open once to learn the device's rate and channels, then for real
    // with the render function in place.
    let probe = open_stream(lib, 0, Channels::ANY, session_usage(), std::ptr::null_mut())?;
    let rate = unsafe { lib.get_sample_rate(probe) };
    let rate = if rate >= 8000 { rate as u32 } else { 48_000 };
    let (channels, speakers) = if stereo {
        (Channels::STEREO, Speakers::STEREO)
    } else {
        channels(lib, rate, probe)
    };
    unsafe { lib.close(probe) };
    let state = Arc::new(State {
        render: Mutex::new(make(rate, speakers)),
        stream: Mutex::new(StreamPtr(std::ptr::null_mut())),
        rate,
        channels,
        samples_per_frame: speakers.len(),
        paused: AtomicBool::new(false),
        closed: AtomicBool::new(false),
        latency: super::Latency::new(),
        since_measured: AtomicU32::new(0),
    });
    let user = Arc::as_ptr(&state).cast_mut().cast();
    let s = open_stream(lib, rate, channels, session_usage(), user)?;
    // Until the stream has a timestamp: what its buffer holds.
    if let Some(frames) = unsafe { lib.get_buffer_size(s) }
        && frames > 0
    {
        state
            .latency
            .set(frames as u64 * 1_000_000_000 / u64::from(rate));
    }
    if unsafe { lib.request_start(s) } != 0 {
        unsafe { lib.close(s) };
        return None;
    }
    super::lock(&state.stream).0 = s;
    // Headphones coming out are the session's to hear of; so is the audio
    // focus, which it asks for once this output is counted.
    crate::platform::backend::android::audio_focus::output_opened();
    Some(Box::new(AAudio { state }))
}

impl Device for AAudio {
    fn name(&self) -> &'static str {
        "aaudio"
    }

    fn set_paused(&mut self, paused: bool) {
        let Some(lib) = lib() else { return };
        self.state.paused.store(paused, Ordering::Relaxed);
        let stream = super::lock(&self.state.stream);
        if !stream.0.is_null() {
            unsafe {
                if paused {
                    lib.request_pause(stream.0);
                } else {
                    lib.request_start(stream.0);
                }
            }
        }
    }

    fn reopen(&mut self, usage: Usage) {
        change_usage(&self.state, usage);
    }

    /// From the stream's timestamps (`AAudioStream_getTimestamp`: the frame
    /// it played and when, against the frames written), measured a few
    /// times a second from the data callback; the stream's buffer until it
    /// has given one.
    fn latency(&self) -> std::time::Duration {
        self.state.latency.get().unwrap_or_default()
    }
}

impl Drop for AAudio {
    fn drop(&mut self) {
        let Some(lib) = lib() else { return };
        let mut stream = super::lock(&self.state.stream);
        self.state.closed.store(true, Ordering::Release);
        if !stream.0.is_null() {
            unsafe {
                lib.request_stop(stream.0);
                lib.close(stream.0);
            }
            stream.0 = std::ptr::null_mut();
        }
    }
}
