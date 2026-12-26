//! macOS and iOS: an output `AudioUnit` (the default output on macOS,
//! RemoteIO on iOS) with a render callback, through AudioToolbox.
//!
//! On macOS the unit takes as many channels as the device's preferred
//! channel layout names (`kAudioDevicePropertyPreferredChannelLayout`:
//! a 5.1 receiver's six, in its channel order), where that's more than
//! two with a front left and right among them; two otherwise. The unit
//! follows the system's default output to another device, handing it the
//! channels in order (it doesn't fold them down), so while the default
//! output is a device without those speakers the mix is folded into the
//! first two, a stereo device's left and right (a listener on the default
//! output says when).
//!
//! On iOS the `AVAudioSession` is asked for as many output channels as its
//! route takes, up to eight, where that's more than two (HDMI, AirPlay to
//! a receiver: `maximumOutputNumberOfChannels`,
//! `setPreferredOutputNumberOfChannels:error:`), and the unit takes those
//! it then gives (`outputNumberOfChannels`) where the route's outputs
//! label them (their channel descriptions' `channelLabel`), with a front
//! left and right among them; two otherwise, the preference given back.
//! While a later route hasn't those speakers (the receiver unplugged) the
//! mix is folded into the first two, as on macOS; the route change
//! notification says when.
//!
//! On iOS the app's `AVAudioSession` is given the category of the
//! [session's kind](crate::audio::session::SessionKind) first (ambient for a
//! game: its audio mixes with other apps' and follows the silent switch),
//! and its notifications are observed: interruptions, the old output going
//! away, the media services restarting. They go to the
//! [session](crate::audio::session), which stops and restarts the unit
//! through [`Device::set_paused`] and has it made again after a reset.

use super::{Device, Make, Render};
use crate::audio::downmix::{Route, Speakers};
use std::ffi::c_void;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[repr(C)]
struct AudioComponentDescription {
    component_type: u32,
    component_sub_type: u32,
    component_manufacturer: u32,
    component_flags: u32,
    component_flags_mask: u32,
}

#[repr(C)]
#[derive(Default)]
struct AudioStreamBasicDescription {
    sample_rate: f64,
    format_id: u32,
    format_flags: u32,
    bytes_per_packet: u32,
    frames_per_packet: u32,
    bytes_per_frame: u32,
    channels_per_frame: u32,
    bits_per_channel: u32,
    reserved: u32,
}

#[repr(C)]
struct AudioBuffer {
    number_channels: u32,
    data_byte_size: u32,
    data: *mut c_void,
}

#[repr(C)]
struct AudioBufferList {
    number_buffers: u32,
    buffers: [AudioBuffer; 1],
}

type RenderProc = unsafe extern "C" fn(
    refcon: *mut c_void,
    flags: *mut u32,
    timestamp: *const c_void,
    bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> i32;

#[repr(C)]
struct AuRenderCallbackStruct {
    input_proc: RenderProc,
    input_proc_ref_con: *mut c_void,
}

type AudioUnit = *mut c_void;

#[link(name = "AudioToolbox", kind = "framework")]
unsafe extern "C" {
    fn AudioComponentFindNext(
        component: *mut c_void,
        desc: *const AudioComponentDescription,
    ) -> *mut c_void;
    fn AudioComponentInstanceNew(component: *mut c_void, out: *mut AudioUnit) -> i32;
    fn AudioComponentInstanceDispose(unit: AudioUnit) -> i32;
    fn AudioUnitInitialize(unit: AudioUnit) -> i32;
    fn AudioUnitUninitialize(unit: AudioUnit) -> i32;
    fn AudioUnitSetProperty(
        unit: AudioUnit,
        id: u32,
        scope: u32,
        element: u32,
        data: *const c_void,
        size: u32,
    ) -> i32;
    fn AudioUnitGetProperty(
        unit: AudioUnit,
        id: u32,
        scope: u32,
        element: u32,
        data: *mut c_void,
        size: *mut u32,
    ) -> i32;
    fn AudioOutputUnitStart(unit: AudioUnit) -> i32;
    fn AudioOutputUnitStop(unit: AudioUnit) -> i32;
}

/// The HAL's device properties, for the output's latency.
#[cfg(target_os = "macos")]
mod hal {
    use super::{AudioUnit, AudioUnitGetProperty, fourcc};
    use std::ffi::c_void;
    use std::time::Duration;

    #[repr(C)]
    struct AudioObjectPropertyAddress {
        selector: u32,
        scope: u32,
        element: u32,
    }

    type Listener =
        unsafe extern "C" fn(u32, u32, *const AudioObjectPropertyAddress, *mut c_void) -> i32;

    #[link(name = "CoreAudio", kind = "framework")]
    unsafe extern "C" {
        fn AudioObjectAddPropertyListener(
            object: u32,
            address: *const AudioObjectPropertyAddress,
            listener: Listener,
            client: *mut c_void,
        ) -> i32;
        fn AudioObjectRemovePropertyListener(
            object: u32,
            address: *const AudioObjectPropertyAddress,
            listener: Listener,
            client: *mut c_void,
        ) -> i32;
        fn AudioObjectGetPropertyDataSize(
            object: u32,
            address: *const AudioObjectPropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
        ) -> i32;
        fn AudioObjectGetPropertyData(
            object: u32,
            address: *const AudioObjectPropertyAddress,
            qualifier_size: u32,
            qualifier: *const c_void,
            size: *mut u32,
            data: *mut c_void,
        ) -> i32;
    }

    const K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE: u32 = 2000;
    const K_AUDIO_UNIT_SCOPE_GLOBAL: u32 = 0;
    const SCOPE_GLOBAL: u32 = fourcc(b"glob");
    const SCOPE_OUTPUT: u32 = fourcc(b"outp");
    /// `kAudioDevicePropertyLatency`, and `kAudioStreamPropertyLatency`.
    const LATENCY: u32 = fourcc(b"ltnc");
    const SAFETY_OFFSET: u32 = fourcc(b"saft");
    const BUFFER_FRAME_SIZE: u32 = fourcc(b"fsiz");
    const NOMINAL_SAMPLE_RATE: u32 = fourcc(b"nsrt");
    const STREAMS: u32 = fourcc(b"stm#");
    /// `kAudioDevicePropertyPreferredChannelLayout`.
    const PREFERRED_CHANNEL_LAYOUT: u32 = fourcc(b"srnd");
    /// `kAudioObjectSystemObject`, and its
    /// `kAudioHardwarePropertyDefaultOutputDevice`.
    const SYSTEM_OBJECT: u32 = 1;
    const DEFAULT_OUTPUT_DEVICE: u32 = fourcc(b"dOut");
    const DEFAULT_OUTPUT: AudioObjectPropertyAddress = AudioObjectPropertyAddress {
        selector: DEFAULT_OUTPUT_DEVICE,
        scope: SCOPE_GLOBAL,
        element: 0,
    };

    /// A property of `object` read into `out`; whether all of it came.
    ///
    /// # Safety
    /// `T` must be plain data the property's value may be written over.
    unsafe fn get<T>(object: u32, selector: u32, scope: u32, out: &mut T) -> bool {
        let address = AudioObjectPropertyAddress {
            selector,
            scope,
            element: 0,
        };
        let want = std::mem::size_of::<T>() as u32;
        let mut size = want;
        unsafe {
            AudioObjectGetPropertyData(
                object,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                std::ptr::from_mut(out).cast(),
            ) == 0
                && size == want
        }
    }

    /// The device `unit` plays through.
    fn device(unit: AudioUnit) -> Option<u32> {
        if unit.is_null() {
            return None;
        }
        let mut device: u32 = 0;
        let mut size = 4u32;
        let got = unsafe {
            AudioUnitGetProperty(
                unit,
                K_AUDIO_OUTPUT_UNIT_PROPERTY_CURRENT_DEVICE,
                K_AUDIO_UNIT_SCOPE_GLOBAL,
                0,
                (&raw mut device).cast(),
                &mut size,
            )
        };
        (got == 0 && size == 4 && device != 0).then_some(device)
    }

    /// The speakers of the device `unit` plays through, from its preferred
    /// channel layout; `None` where it has no more than two (or says
    /// nothing the mixer can use).
    pub(super) fn speakers(unit: AudioUnit) -> Option<crate::audio::downmix::Speakers> {
        speakers_of(device(unit)?)
    }

    /// The system's default output device.
    fn default_output() -> Option<u32> {
        let mut device = 0u32;
        // SAFETY: a `u32` is what the property holds.
        let got = unsafe {
            get(
                SYSTEM_OBJECT,
                DEFAULT_OUTPUT_DEVICE,
                SCOPE_GLOBAL,
                &mut device,
            )
        };
        (got && device != 0).then_some(device)
    }

    /// The default output changed: fold the mix down unless the new one
    /// has the mixer's speakers.
    unsafe extern "C" fn default_changed(
        _object: u32,
        _count: u32,
        _addresses: *const AudioObjectPropertyAddress,
        client: *mut c_void,
    ) -> i32 {
        // SAFETY: `client` is the `Watched` `watch` handed over, whose
        // count it keeps.
        let watched = unsafe { &*client.cast::<super::Watched>() };
        let same = default_output().and_then(speakers_of) == Some(watched.speakers);
        watched.folding.store(!same, super::Ordering::Relaxed);
        0
    }

    /// Have `watched` told when the system's default output changes; what
    /// to stop it with.
    pub(super) fn watch(watched: &super::Arc<super::Watched>) -> Option<*const super::Watched> {
        let client = super::Arc::into_raw(watched.clone());
        // SAFETY: the address is a constant, the client a counted pointer
        // kept until the listener is removed (and after: see `unwatch`).
        let ok = unsafe {
            AudioObjectAddPropertyListener(
                SYSTEM_OBJECT,
                &DEFAULT_OUTPUT,
                default_changed,
                client.cast_mut().cast(),
            )
        } == 0;
        if ok {
            Some(client)
        } else {
            // SAFETY: the count taken above, not handed over after all.
            drop(unsafe { super::Arc::from_raw(client) });
            None
        }
    }

    /// Stop telling `client` (from [`watch`]). Its count is kept: a
    /// notification may still be running as this returns.
    pub(super) fn unwatch(client: *const super::Watched) {
        // SAFETY: the listener and client `watch` added.
        unsafe {
            AudioObjectRemovePropertyListener(
                SYSTEM_OBJECT,
                &DEFAULT_OUTPUT,
                default_changed,
                client.cast_mut().cast(),
            );
        }
    }

    /// The speakers of `device`, from its preferred channel layout (see
    /// [`speakers`]).
    fn speakers_of(device: u32) -> Option<crate::audio::downmix::Speakers> {
        let address = AudioObjectPropertyAddress {
            selector: PREFERRED_CHANNEL_LAYOUT,
            scope: SCOPE_OUTPUT,
            element: 0,
        };
        let mut size = 0u32;
        // SAFETY: the address and the size are locals.
        let got = unsafe {
            AudioObjectGetPropertyDataSize(device, &address, 0, std::ptr::null(), &mut size)
        };
        if got != 0 || !(12..=64 * 1024).contains(&size) {
            return None;
        }
        // (In `u32`s, for the layout's alignment.)
        let mut buf = vec![0u32; (size as usize).div_ceil(4)];
        // SAFETY: `buf` has room for `size` bytes.
        let got = unsafe {
            AudioObjectGetPropertyData(
                device,
                &address,
                0,
                std::ptr::null(),
                &mut size,
                buf.as_mut_ptr().cast(),
            )
        };
        if got != 0 {
            return None;
        }
        let bytes: Vec<u8> = buf.iter().flat_map(|w| w.to_ne_bytes()).collect();
        super::super::layout::core_audio(&bytes[..(size as usize).min(bytes.len())])
    }

    /// The latency of the device `unit` plays through: its buffer, its
    /// safety offset, the device's own latency and its first output
    /// stream's, in frames at the device's rate. `None` if the device or
    /// its rate can't be asked; a part that can't be counts for nothing.
    pub(super) fn latency(unit: AudioUnit) -> Option<Duration> {
        let device = device(unit)?;
        unsafe {
            let mut rate = 0f64;
            if !get(device, NOMINAL_SAMPLE_RATE, SCOPE_GLOBAL, &mut rate)
                || !(8000.0..=768_000.0).contains(&rate)
            {
                return None;
            }
            let mut frames = 0u64;
            for selector in [BUFFER_FRAME_SIZE, SAFETY_OFFSET, LATENCY] {
                let mut n = 0u32;
                if get(device, selector, SCOPE_OUTPUT, &mut n) {
                    frames += u64::from(n);
                }
            }
            // The first output stream (there's room for one id).
            let mut stream = 0u32;
            if get(device, STREAMS, SCOPE_OUTPUT, &mut stream) && stream != 0 {
                let mut n = 0u32;
                if get(stream, LATENCY, SCOPE_GLOBAL, &mut n) {
                    frames += u64::from(n);
                }
            }
            let latency = Duration::from_secs_f64(frames as f64 / rate);
            (latency <= Duration::from_secs(2)).then_some(latency)
        }
    }
}

/// How long the latency last asked of the system is kept before it's asked
/// again (the device may have changed: headphones, a Bluetooth speaker).
const LATENCY_KEPT: std::time::Duration = std::time::Duration::from_secs(1);

const fn fourcc(s: &[u8; 4]) -> u32 {
    u32::from_be_bytes(*s)
}

const K_AUDIO_UNIT_TYPE_OUTPUT: u32 = fourcc(b"auou");
#[cfg(target_os = "macos")]
const K_AUDIO_UNIT_SUB_TYPE: u32 = fourcc(b"def "); // DefaultOutput
#[cfg(target_os = "ios")]
const K_AUDIO_UNIT_SUB_TYPE: u32 = fourcc(b"rioc"); // RemoteIO
const K_AUDIO_UNIT_MANUFACTURER_APPLE: u32 = fourcc(b"appl");
const K_AUDIO_FORMAT_LINEAR_PCM: u32 = fourcc(b"lpcm");
const K_AUDIO_FORMAT_FLAG_IS_FLOAT: u32 = 1;
const K_AUDIO_FORMAT_FLAG_IS_PACKED: u32 = 8;
const K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT: u32 = 8;
const K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK: u32 = 23;
const K_AUDIO_UNIT_SCOPE_INPUT: u32 = 1;
const K_AUDIO_UNIT_SCOPE_OUTPUT: u32 = 2;

/// Whether the device the unit plays through lacks the mixer's speakers
/// (so the mix is folded down), as the default output's listener (macOS)
/// or the route change notification (iOS) last found.
struct Watched {
    folding: AtomicBool,
    /// The mixer's (read by the listener).
    speakers: Speakers,
}

/// What the render callback has: the mixer's render function, and how to
/// fold its channels into the first two while `watched` says so.
struct Callback {
    render: Render,
    fold: Option<Route>,
    watched: Arc<Watched>,
}

/// Fold each frame of `out` (`channels` a frame) by `fold` into its first
/// two channels, the rest silent.
fn fold_to_front(fold: &Route, out: &mut [f32], channels: usize) {
    for f in out.chunks_exact_mut(channels) {
        let mut lr = [0.0f32; 2];
        fold.add(|c| f[c], &mut lr);
        f[0] = lr[0].clamp(-1.0, 1.0);
        f[1] = lr[1].clamp(-1.0, 1.0);
        f[2..].fill(0.0);
    }
}

/// The render callback: fill the unit's buffer from the mixer.
unsafe extern "C" fn render_cb(
    refcon: *mut c_void,
    _flags: *mut u32,
    _timestamp: *const c_void,
    _bus: u32,
    frames: u32,
    data: *mut AudioBufferList,
) -> i32 {
    // SAFETY: `refcon` is the `Box<Callback>` the unit was given, alive
    // until the unit is disposed; the unit calls this on one thread at a
    // time.
    let callback = unsafe { &mut *refcon.cast::<Callback>() };
    let list = unsafe { &mut *data };
    if list.number_buffers == 0 {
        return 0;
    }
    let buf = &mut list.buffers[0];
    // (Interleaved: one buffer of all the channels the unit was given.)
    let channels = buf.number_channels.max(1) as usize;
    let n = (frames as usize * channels).min(buf.data_byte_size as usize / 4);
    if buf.data.is_null() || n == 0 {
        return 0;
    }
    // SAFETY: the unit hands a buffer of `data_byte_size` bytes of
    // interleaved f32 (the format set on its input).
    let out = unsafe { std::slice::from_raw_parts_mut(buf.data.cast::<f32>(), n) };
    super::render_guarded(&mut callback.render, out);
    if let Some(fold) = &callback.fold
        && channels > 2
        && callback.watched.folding.load(Ordering::Relaxed)
    {
        fold_to_front(fold, out, channels);
    }
    0
}

struct CoreAudio {
    unit: AudioUnit,
    callback: *mut Callback,
    /// The default output's listener, while there's one.
    #[cfg(target_os = "macos")]
    watch: Option<*const Watched>,
    /// The rate the mixer renders at, which the unit is told to take, and
    /// its channels.
    rate: u32,
    channels: u32,
    running: bool,
    /// The latency the system last gave, and when it was asked.
    latency: std::cell::Cell<Option<(std::time::Instant, std::time::Duration)>>,
}

impl CoreAudio {
    /// The output's latency as the system says it now; zero if it doesn't.
    fn system_latency(&self) -> std::time::Duration {
        #[cfg(target_os = "macos")]
        let latency = hal::latency(self.unit);
        #[cfg(target_os = "ios")]
        let latency = ios::latency();
        latency.unwrap_or_default()
    }
}

// SAFETY: the unit may be started, stopped and disposed from any thread.
unsafe impl Send for CoreAudio {}

/// Have `unit` take interleaved `f32` frames of `channels` at `rate`;
/// whether it will.
///
/// # Safety
/// `unit` must be an uninitialized output unit.
unsafe fn set_format(unit: AudioUnit, rate: u32, channels: u32) -> bool {
    let format = AudioStreamBasicDescription {
        sample_rate: f64::from(rate),
        format_id: K_AUDIO_FORMAT_LINEAR_PCM,
        format_flags: K_AUDIO_FORMAT_FLAG_IS_FLOAT | K_AUDIO_FORMAT_FLAG_IS_PACKED,
        bytes_per_packet: 4 * channels,
        frames_per_packet: 1,
        bytes_per_frame: 4 * channels,
        channels_per_frame: channels,
        bits_per_channel: 32,
        reserved: 0,
    };
    unsafe {
        AudioUnitSetProperty(
            unit,
            K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
            K_AUDIO_UNIT_SCOPE_INPUT,
            0,
            (&raw const format).cast(),
            std::mem::size_of::<AudioStreamBasicDescription>() as u32,
        ) == 0
    }
}

/// A new output unit, taking stereo `f32` at `rate`, or at the session's or
/// the hardware's rate when `rate` is `None`; the unit and that rate.
fn new_unit(rate: Option<u32>, session_rate: Option<f64>) -> Option<(AudioUnit, u32)> {
    unsafe {
        let desc = AudioComponentDescription {
            component_type: K_AUDIO_UNIT_TYPE_OUTPUT,
            component_sub_type: K_AUDIO_UNIT_SUB_TYPE,
            component_manufacturer: K_AUDIO_UNIT_MANUFACTURER_APPLE,
            component_flags: 0,
            component_flags_mask: 0,
        };
        let component = AudioComponentFindNext(std::ptr::null_mut(), &desc);
        if component.is_null() {
            return None;
        }
        let mut unit: AudioUnit = std::ptr::null_mut();
        if AudioComponentInstanceNew(component, &mut unit) != 0 || unit.is_null() {
            return None;
        }
        let rate = rate.unwrap_or_else(|| {
            // The hardware's rate: the output side of the unit.
            let mut hw = AudioStreamBasicDescription::default();
            let mut size = std::mem::size_of::<AudioStreamBasicDescription>() as u32;
            let got = AudioUnitGetProperty(
                unit,
                K_AUDIO_UNIT_PROPERTY_STREAM_FORMAT,
                K_AUDIO_UNIT_SCOPE_OUTPUT,
                0,
                (&raw mut hw).cast(),
                &mut size,
            );
            session_rate
                .filter(|r| *r >= 8000.0)
                .or((got == 0 && hw.sample_rate >= 8000.0).then_some(hw.sample_rate))
                .unwrap_or(48_000.0)
                .round() as u32
        });
        if !set_format(unit, rate, 2) {
            AudioComponentInstanceDispose(unit);
            return None;
        }
        Some((unit, rate))
    }
}

/// Give `unit` its render callback and initialize it. Disposes of it if
/// that fails.
///
/// # Safety
/// `callback` must stay valid until the unit is disposed.
unsafe fn attach(unit: AudioUnit, callback: *mut Callback) -> bool {
    let callback = AuRenderCallbackStruct {
        input_proc: render_cb,
        input_proc_ref_con: callback.cast(),
    };
    unsafe {
        if AudioUnitSetProperty(
            unit,
            K_AUDIO_UNIT_PROPERTY_SET_RENDER_CALLBACK,
            K_AUDIO_UNIT_SCOPE_INPUT,
            0,
            (&raw const callback).cast(),
            std::mem::size_of::<AuRenderCallbackStruct>() as u32,
        ) != 0
            || AudioUnitInitialize(unit) != 0
        {
            AudioComponentInstanceDispose(unit);
            return false;
        }
    }
    true
}

/// The speakers of the device `unit` plays through (macOS) or of the
/// session's route (iOS), if it has more than two and takes them all;
/// stereo otherwise.
fn speakers(unit: AudioUnit, rate: u32) -> Speakers {
    #[cfg(target_os = "macos")]
    let found = hal::speakers(unit);
    #[cfg(target_os = "ios")]
    let found = ios::speakers();
    if let Some(s) = found
        // SAFETY: the unit isn't initialized yet.
        && unsafe { set_format(unit, rate, s.len() as u32) }
    {
        return s;
    }
    #[cfg(target_os = "ios")]
    if found.is_some() {
        ios::prefer(2);
    }
    Speakers::STEREO
}

pub(super) fn open(make: Make<'_>, stereo: bool) -> Option<Box<dyn Device>> {
    #[cfg(target_os = "ios")]
    let session_rate = ios::activate_session();
    #[cfg(not(target_os = "ios"))]
    let session_rate: Option<f64> = None;
    let (unit, rate) = new_unit(None, session_rate)?;
    let speakers = if stereo {
        Speakers::STEREO
    } else {
        speakers(unit, rate)
    };
    let watched = Arc::new(Watched {
        folding: AtomicBool::new(false),
        speakers,
    });
    let callback: *mut Callback = Box::into_raw(Box::new(Callback {
        render: make(rate, speakers),
        // (Stereo has nothing to fold.)
        fold: (speakers.len() > 2).then(|| Route::new(speakers.positions(), &Speakers::STEREO)),
        watched: watched.clone(),
    }));
    unsafe {
        if !attach(unit, callback) {
            drop(Box::from_raw(callback));
            return None;
        }
        if AudioOutputUnitStart(unit) != 0 {
            AudioUnitUninitialize(unit);
            AudioComponentInstanceDispose(unit);
            drop(Box::from_raw(callback));
            return None;
        }
    }
    #[cfg(target_os = "ios")]
    if speakers.len() > 2 {
        ios::watch(&watched);
    }
    Some(Box::new(CoreAudio {
        unit,
        callback,
        #[cfg(target_os = "macos")]
        watch: (speakers.len() > 2).then(|| hal::watch(&watched)).flatten(),
        rate,
        channels: speakers.len() as u32,
        running: true,
        latency: std::cell::Cell::new(None),
    }))
}

impl Device for CoreAudio {
    fn name(&self) -> &'static str {
        "coreaudio"
    }

    fn set_paused(&mut self, paused: bool) {
        if paused == !self.running {
            return;
        }
        self.running = !paused;
        if self.unit.is_null() {
            return;
        }
        unsafe {
            if paused {
                AudioOutputUnitStop(self.unit);
                #[cfg(target_os = "ios")]
                ios::set_active(false);
            } else {
                // Back from the background or an interruption: the session
                // must be active again.
                #[cfg(target_os = "ios")]
                ios::set_active(true);
                AudioOutputUnitStart(self.unit);
            }
        }
    }

    /// macOS: the device's buffer, safety offset and latency and its
    /// stream's, from the HAL. iOS: the session's `outputLatency` and
    /// `IOBufferDuration`. Asked again a second after the last time, so a
    /// change of device is followed.
    fn latency(&self) -> std::time::Duration {
        let now = std::time::Instant::now();
        if let Some((at, latency)) = self.latency.get()
            && now.saturating_duration_since(at) < LATENCY_KEPT
        {
            return latency;
        }
        let latency = self.system_latency();
        self.latency.set(Some((now, latency)));
        latency
    }

    fn rebuild(&mut self) {
        self.latency.set(None);
        unsafe {
            // The old unit is an orphan of the server that died; stopping
            // waits for a callback in progress all the same.
            if !self.unit.is_null() {
                AudioOutputUnitStop(self.unit);
                AudioUnitUninitialize(self.unit);
                AudioComponentInstanceDispose(self.unit);
                self.unit = std::ptr::null_mut();
            }
            #[cfg(target_os = "ios")]
            {
                if self.running {
                    ios::set_active(true);
                }
                // The new session hasn't the old one's preference.
                if self.channels > 2 {
                    ios::prefer(self.channels as isize);
                    ios::route_changed_to(ios::route());
                }
            }
            // At the mixer's rate, whatever the hardware's is now: the
            // unit converts.
            let Some((unit, _)) = new_unit(Some(self.rate), None) else {
                return;
            };
            // As many channels as the mixer fills, whatever the device has
            // now: the unit maps them onto its channels in order.
            if self.channels != 2 && !set_format(unit, self.rate, self.channels) {
                AudioComponentInstanceDispose(unit);
                return;
            }
            if !attach(unit, self.callback) {
                return;
            }
            self.unit = unit;
            if self.running {
                AudioOutputUnitStart(unit);
            }
        }
    }
}

impl Drop for CoreAudio {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(client) = self.watch.take() {
            hal::unwatch(client);
        }
        unsafe {
            // Stopping waits for a callback in progress, so the render
            // function is free to go after it.
            if !self.unit.is_null() {
                AudioOutputUnitStop(self.unit);
                AudioUnitUninitialize(self.unit);
                AudioComponentInstanceDispose(self.unit);
            }
            drop(Box::from_raw(self.callback));
        }
    }
}

/// Apply the session's kind to the app's `AVAudioSession`.
#[cfg(target_os = "ios")]
pub(super) fn configure_session(kind: crate::audio::session::SessionKind) {
    ios::configure(kind);
}

#[cfg(target_os = "ios")]
mod ios {
    //! The app's `AVAudioSession`: its category, its route's channels, and
    //! its notifications.

    use super::{Speakers, Watched};
    use crate::audio::downmix::MAX_CHANNELS;
    use crate::audio::output::layout;
    use crate::audio::session::{self, SessionKind, Signal};
    use crate::platform::native::objc::{Id, Sel, class, msg, sel, with_pool};
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex, Weak};

    #[link(name = "AVFoundation", kind = "framework")]
    unsafe extern "C" {
        static AVAudioSessionCategoryAmbient: Id;
        static AVAudioSessionCategoryPlayback: Id;
        static AVAudioSessionInterruptionNotification: Id;
        static AVAudioSessionInterruptionTypeKey: Id;
        static AVAudioSessionInterruptionOptionKey: Id;
        static AVAudioSessionRouteChangeNotification: Id;
        static AVAudioSessionRouteChangeReasonKey: Id;
        static AVAudioSessionMediaServicesWereResetNotification: Id;
    }

    #[link(name = "objc", kind = "dylib")]
    unsafe extern "C" {
        fn objc_allocateClassPair(superclass: Id, name: *const i8, extra: usize) -> Id;
        fn objc_registerClassPair(cls: Id);
        fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const i8) -> i8;
    }

    /// `AVAudioSessionCategoryOptionDuckOthers`.
    const DUCK_OTHERS: usize = 0x2;
    /// `AVAudioSessionInterruptionTypeEnded`.
    const INTERRUPTION_ENDED: usize = 0;
    /// `AVAudioSessionInterruptionTypeBegan`.
    const INTERRUPTION_BEGAN: usize = 1;
    /// `AVAudioSessionInterruptionOptionShouldResume`.
    const SHOULD_RESUME: usize = 1;
    /// `AVAudioSessionRouteChangeReasonNewDeviceAvailable`.
    const NEW_DEVICE_AVAILABLE: usize = 1;
    /// `AVAudioSessionRouteChangeReasonOldDeviceUnavailable`.
    const OLD_DEVICE_UNAVAILABLE: usize = 2;

    fn session() -> Id {
        unsafe { msg!(class("AVAudioSession"), "sharedInstance", () -> Id) }
    }

    /// Set the session's category for `kind`.
    pub(super) fn configure(kind: SessionKind) {
        let s = session();
        if s.is_null() {
            return;
        }
        unsafe {
            let (category, options) = match kind {
                SessionKind::Media => (AVAudioSessionCategoryPlayback, 0),
                SessionKind::Transient => (AVAudioSessionCategoryPlayback, DUCK_OTHERS),
                _ => (AVAudioSessionCategoryAmbient, 0),
            };
            let mut err: Id = std::ptr::null_mut();
            let e = &raw mut err;
            let _: bool = msg!(s, "setCategory:withOptions:error:",
                (category: Id, options: usize, e: *mut Id) -> bool);
        }
    }

    /// Set the category, activate the session and start observing it; the
    /// hardware's sample rate.
    pub(super) fn activate_session() -> Option<f64> {
        let s = session();
        if s.is_null() {
            return None;
        }
        observe(s);
        configure(session::kind());
        set_active(true);
        let rate: f64 = unsafe { msg!(s, "sampleRate", () -> f64) };
        Some(rate)
    }

    /// The route's speakers, where it takes more than two: the session
    /// asked for as many output channels as it takes, up to eight, and
    /// those it then gives, as the route labels them (see [`route`]).
    pub(super) fn speakers() -> Option<Speakers> {
        let s = session();
        if s.is_null() {
            return None;
        }
        let most: isize =
            with_pool(|| unsafe { msg!(s, "maximumOutputNumberOfChannels", () -> isize) });
        if most <= 2 {
            return None;
        }
        prefer(most.min(MAX_CHANNELS as isize));
        let found = route();
        if found.is_none() {
            prefer(2);
        }
        found
    }

    /// Ask the session for `channels` output channels (it gives what the
    /// route takes).
    pub(super) fn prefer(channels: isize) {
        let s = session();
        if s.is_null() {
            return;
        }
        let mut err: Id = std::ptr::null_mut();
        let e = &raw mut err;
        with_pool(|| unsafe {
            let _: bool = msg!(s, "setPreferredOutputNumberOfChannels:error:",
                (channels: isize, e: *mut Id) -> bool);
        });
    }

    /// The channels the session's route gives now (`outputNumberOfChannels`),
    /// where its outputs' channel descriptions label more than two of them
    /// with a front left and right among them.
    pub(super) fn route() -> Option<Speakers> {
        let s = session();
        if s.is_null() {
            return None;
        }
        with_pool(|| unsafe {
            let count: isize = msg!(s, "outputNumberOfChannels", () -> isize);
            if count <= 2 {
                return None;
            }
            let mut labels = Vec::new();
            let route: Id = msg!(s, "currentRoute", () -> Id);
            let outputs: Id = if route.is_null() {
                std::ptr::null_mut()
            } else {
                msg!(route, "outputs", () -> Id)
            };
            let ports: usize = if outputs.is_null() {
                0
            } else {
                msg!(outputs, "count", () -> usize)
            };
            for i in 0..ports {
                let port: Id = msg!(outputs, "objectAtIndex:", (i: usize) -> Id);
                let channels: Id = if port.is_null() {
                    std::ptr::null_mut()
                } else {
                    msg!(port, "channels", () -> Id)
                };
                if channels.is_null() {
                    continue;
                }
                let n: usize = msg!(channels, "count", () -> usize);
                for j in 0..n {
                    let d: Id = msg!(channels, "objectAtIndex:", (j: usize) -> Id);
                    if !d.is_null() {
                        labels.push(msg!(d, "channelLabel", () -> u32));
                    }
                }
            }
            layout::ios_route(count, &labels)
        })
    }

    /// The outputs whose mix is folded into the first two while the route
    /// hasn't their speakers.
    static WATCHED: Mutex<Vec<Weak<Watched>>> = Mutex::new(Vec::new());

    /// Fold `watched`'s mix into the first two while the route hasn't its
    /// speakers.
    pub(super) fn watch(watched: &Arc<Watched>) {
        let mut list = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        list.retain(|w| w.strong_count() > 0);
        list.push(Arc::downgrade(watched));
    }

    /// The route is now `to`'s speakers (or none of more than two): each
    /// output folds down unless it has its speakers.
    pub(super) fn route_changed_to(to: Option<Speakers>) {
        let list = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
        for w in list.iter().filter_map(Weak::upgrade) {
            w.folding
                .store(to != Some(w.speakers), std::sync::atomic::Ordering::Relaxed);
        }
    }

    /// The session's latency: what the hardware adds (`outputLatency`) and
    /// the buffer the unit is asked for at a time (`IOBufferDuration`).
    pub(super) fn latency() -> Option<std::time::Duration> {
        let s = session();
        if s.is_null() {
            return None;
        }
        let (output, buffer): (f64, f64) = unsafe {
            (
                msg!(s, "outputLatency", () -> f64),
                msg!(s, "IOBufferDuration", () -> f64),
            )
        };
        let total = output + buffer;
        (total.is_finite() && (0.0..=2.0).contains(&total))
            .then(|| std::time::Duration::from_secs_f64(total))
    }

    pub(super) fn set_active(active: bool) {
        let s = session();
        if s.is_null() {
            return;
        }
        let mut err: Id = std::ptr::null_mut();
        let e = &raw mut err;
        unsafe {
            let _: bool = msg!(s, "setActive:error:", (active: bool, e: *mut Id) -> bool);
        }
    }

    /// The unsigned integer under `key` in `notification`'s user info.
    fn info(notification: Id, key: Id) -> Option<usize> {
        if notification.is_null() {
            return None;
        }
        unsafe {
            let info: Id = msg!(notification, "userInfo", () -> Id);
            if info.is_null() {
                return None;
            }
            let number: Id = msg!(info, "objectForKey:", (key: Id) -> Id);
            if number.is_null() {
                return None;
            }
            Some(msg!(number, "unsignedIntegerValue", () -> usize))
        }
    }

    /// A call, an alarm, another app's playback took the output, or gave it
    /// back.
    extern "C" fn interrupted(_this: Id, _cmd: Sel, notification: Id) {
        let key = |k: Id| info(notification, k);
        let Some(kind) = key(unsafe { AVAudioSessionInterruptionTypeKey }) else {
            return;
        };
        if kind == INTERRUPTION_BEGAN {
            session::system(Signal::Began);
        } else if kind == INTERRUPTION_ENDED {
            let options = key(unsafe { AVAudioSessionInterruptionOptionKey }).unwrap_or(0);
            session::system(Signal::Ended {
                should_resume: options & SHOULD_RESUME != 0,
            });
        }
    }

    /// The route changed: a surround output folds down while it lacks the
    /// mixer's speakers (asking for them again where a new device takes as
    /// many), and the old output going away (headphones unplugged) is the
    /// session's.
    extern "C" fn route_changed(_this: Id, _cmd: Sel, notification: Id) {
        let reason = info(notification, unsafe { AVAudioSessionRouteChangeReasonKey });
        let wanted = {
            let list = WATCHED.lock().unwrap_or_else(|e| e.into_inner());
            list.iter()
                .filter_map(Weak::upgrade)
                .map(|w| w.speakers.len())
                .max()
        };
        if let Some(wanted) = wanted {
            let mut now = route();
            let s = session();
            let (most, gives): (isize, isize) = with_pool(|| unsafe {
                (
                    msg!(s, "maximumOutputNumberOfChannels", () -> isize),
                    msg!(s, "outputNumberOfChannels", () -> isize),
                )
            });
            let wanted = wanted as isize;
            // (Not on a change of configuration, which asking may cause.)
            if reason == Some(NEW_DEVICE_AVAILABLE) && gives < wanted && most >= wanted {
                prefer(wanted);
                now = route();
            }
            route_changed_to(now);
        }
        if reason == Some(OLD_DEVICE_UNAVAILABLE) {
            session::system(Signal::OutputRemoved);
        }
    }

    /// The audio server restarted: every unit is dead.
    extern "C" fn services_reset(_this: Id, _cmd: Sel, _notification: Id) {
        session::system(Signal::Reset);
    }

    /// Observe the session's notifications, once per process, with an
    /// object of a class made for it (kept for good).
    fn observe(s: Id) {
        static DONE: std::sync::Once = std::sync::Once::new();
        DONE.call_once(|| unsafe {
            let cls = objc_allocateClassPair(
                class("NSObject"),
                c"StippleAudioSessionObserver".as_ptr().cast(),
                0,
            );
            if cls.is_null() {
                return;
            }
            let handlers: [(&str, extern "C" fn(Id, Sel, Id), Id); 3] = [
                (
                    "stippleAudioInterrupted:",
                    interrupted,
                    AVAudioSessionInterruptionNotification,
                ),
                (
                    "stippleAudioRouteChanged:",
                    route_changed,
                    AVAudioSessionRouteChangeNotification,
                ),
                (
                    "stippleAudioServicesReset:",
                    services_reset,
                    AVAudioSessionMediaServicesWereResetNotification,
                ),
            ];
            for (name, imp, _) in handlers {
                class_addMethod(
                    cls,
                    sel(name),
                    imp as *const c_void,
                    c"v@:@".as_ptr().cast(),
                );
            }
            objc_registerClassPair(cls);
            let observer: Id = msg!(cls, "new", () -> Id);
            if observer.is_null() {
                return;
            }
            let center: Id = msg!(class("NSNotificationCenter"), "defaultCenter", () -> Id);
            for (name, _, notification) in handlers {
                let selector = sel(name);
                let _: () = msg!(center, "addObserver:selector:name:object:",
                    (observer: Id, selector: Sel, notification: Id, s: Id) -> ());
            }
        });
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::audio::{Audio, session::Interruption};
        use crate::platform::native::objc::with_pool;

        // Post through Foundation so a wrong selector, sender, name, key
        // or NSNumber conversion fails the test. Delivery is synchronous.
        fn post(name: Id, sender: Id, fields: &[(Id, usize)]) {
            unsafe {
                let center = msg!(class("NSNotificationCenter"), "defaultCenter", () -> Id);
                let mut info = std::ptr::null_mut();
                if !fields.is_empty() {
                    info = msg!(class("NSMutableDictionary"), "dictionary", () -> Id);
                    for &(key, value) in fields {
                        let n = msg!(class("NSNumber"), "numberWithUnsignedInteger:",
                            (value: usize) -> Id);
                        msg!(info, "setObject:forKey:", (n: Id, key: Id) -> ());
                    }
                }
                msg!(center, "postNotificationName:object:userInfo:",
                    (name: Id, sender: Id, info: Id) -> ());
            }
        }

        #[test]
        fn session_notifications() {
            use Interruption::{Began, Ended, OutputRemoved};
            let _lock = crate::audio::output::lock(&crate::platform::frame::SUSPEND_TEST_LOCK);
            with_pool(|| {
                let sender = session();
                assert!(!sender.is_null());
                // A simulator without an audio device can still exercise
                // the native observer. Use a silent mixer for this test.
                observe(sender);
                let audio = Audio::with_null_output();
                let policy = session::policy();
                session::set_policy(policy.pause_when_unplugged(true));
                let (tx, rx) = std::sync::mpsc::channel();
                let id = session::on_interruption(move |event| {
                    let _ = tx.send((event, session::output_paused()));
                });

                let ended = |should_resume| Ended { should_resume };
                let interrupt = unsafe { AVAudioSessionInterruptionNotification };
                let kind = unsafe { AVAudioSessionInterruptionTypeKey };
                let options = unsafe { AVAudioSessionInterruptionOptionKey };
                let route = unsafe { AVAudioSessionRouteChangeNotification };
                let reason = unsafe { AVAudioSessionRouteChangeReasonKey };
                let reset = unsafe { AVAudioSessionMediaServicesWereResetNotification };

                post(interrupt, sender, &[(kind, 1)]);
                assert_eq!(rx.try_recv().unwrap(), (Began, true));
                // Missing or unknown types mustn't release the hold.
                post(interrupt, sender, &[]);
                post(interrupt, sender, &[(kind, 99), (options, 1)]);
                assert!(session::is_interrupted() && rx.try_recv().is_err());
                post(interrupt, sender, &[(kind, 0), (options, 1)]);
                assert_eq!(rx.try_recv().unwrap(), (ended(true), false));

                // No ShouldResume bit: wait for the listener.
                post(interrupt, sender, &[(kind, 1)]);
                post(interrupt, sender, &[(kind, 0)]);
                assert_eq!(rx.try_recv().unwrap(), (Began, true));
                assert_eq!(rx.try_recv().unwrap(), (ended(false), true));
                session::resume();
                assert!(!session::output_paused());

                post(route, sender, &[(reason, 1)]); // new device available
                assert!(!audio.is_paused() && rx.try_recv().is_err());
                post(route, sender, &[(reason, 2)]); // old device unavailable
                assert_eq!(rx.try_recv().unwrap(), (OutputRemoved, false));
                assert!(audio.is_paused());

                // A reset ends the interruption but keeps the mixer's pause.
                post(interrupt, sender, &[(kind, 1)]);
                post(reset, sender, &[]);
                assert_eq!(rx.try_recv().unwrap(), (Began, true));
                assert_eq!(rx.try_recv().unwrap(), (ended(true), false));
                assert!(audio.is_paused() && rx.try_recv().is_err());
                assert!(session::remove_handler(id));
                session::set_policy(policy);
            });
        }
    }
}
