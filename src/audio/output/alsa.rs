//! Linux: ALSA's `default` PCM, through `libasound.so.2` loaded at run time
//! (so the program starts on systems without it, and plays silence there).
//!
//! On desktops `default` is PulseAudio's or PipeWire's ALSA plugin, so this
//! reaches the sound server too. A thread of ours writes interleaved float
//! frames with `snd_pcm_writei`, which blocks while the device's buffer is
//! full, and recovers from underruns and suspends with `snd_pcm_recover`.

use super::{Device, Render};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The rate asked for; ALSA's plug layer (or the sound server) converts if
/// the hardware runs at another.
const RATE: u32 = 48_000;
/// The latency asked for, in microseconds.
const LATENCY_US: c_uint = 40_000;

const SND_PCM_STREAM_PLAYBACK: c_int = 0;
const SND_PCM_FORMAT_FLOAT_LE: c_int = 14;
const SND_PCM_ACCESS_RW_INTERLEAVED: c_int = 3;
const SND_PCM_STATE_RUNNING: c_int = 3;
type Pcm = *mut c_void;

dlsym::library! {
    /// The few libasound entry points used.
    struct Lib {
        unsafe extern "C" {
            #[link_name = "snd_pcm_open"]
            fn open(pcm: *mut Pcm, name: *const c_char, stream: c_int, mode: c_int) -> c_int;
            #[link_name = "snd_pcm_set_params"]
            fn set_params(
                pcm: Pcm,
                format: c_int,
                access: c_int,
                channels: c_uint,
                rate: c_uint,
                resample: c_int,
                latency_us: c_uint,
            ) -> c_int;
            #[link_name = "snd_pcm_get_params"]
            fn get_params(pcm: Pcm, buffer: *mut c_ulong, period: *mut c_ulong) -> c_int;
            /// Frames between one written now and the device playing it.
            #[optional]
            #[link_name = "snd_pcm_delay"]
            fn delay(pcm: Pcm, frames: *mut c_long) -> c_int;
            #[optional]
            #[link_name = "snd_pcm_state"]
            fn state(pcm: Pcm) -> c_int;
            #[link_name = "snd_pcm_writei"]
            fn writei(pcm: Pcm, buf: *const c_void, frames: c_ulong) -> c_long;
            #[link_name = "snd_pcm_recover"]
            fn recover(pcm: Pcm, err: c_int, silent: c_int) -> c_int;
            #[link_name = "snd_pcm_drop"]
            fn drop(pcm: Pcm) -> c_int;
            #[link_name = "snd_pcm_prepare"]
            fn prepare(pcm: Pcm) -> c_int;
            #[link_name = "snd_pcm_close"]
            fn close(pcm: Pcm) -> c_int;
        }
    }
}

/// libasound, or `None` where it isn't installed (or lacks one of these).
fn lib() -> Option<&'static Lib> {
    static LIB: std::sync::OnceLock<Option<Lib>> = std::sync::OnceLock::new();
    LIB.get_or_init(|| {
        // SAFETY: a system library, trusted like the rest of the platform.
        unsafe { <Lib as dlsym::Bindings>::open("libasound.so.2") }.ok()
    })
    .as_ref()
}

struct PcmHandle(Pcm);

// SAFETY: the handle is used by one thread at a time (the writer, then the
// closer after it's joined).
unsafe impl Send for PcmHandle {}

struct Ctl {
    stop: AtomicBool,
    paused: AtomicBool,
    /// What `snd_pcm_delay` says is queued as each period is asked for
    /// (the device's buffer until it has).
    latency: super::Latency,
}

struct Alsa {
    ctl: Arc<Ctl>,
    thread: Option<std::thread::JoinHandle<()>>,
}

/// Whether the sound server is PulseAudio itself (its socket, without
/// PipeWire's next to it), so ALSA's `default` is likely its plugin.
///
/// In a static fullrust build every thread calls into the loaded libraries
/// under one borrowed thread identity, and libpulse's priority-inheriting
/// mutexes, which the kernel checks against the real thread, abort the
/// process there; the null output plays instead.
#[cfg(target_os = "fullrust")]
fn pulseaudio_server() -> bool {
    if std::env::var_os("PULSE_SERVER").is_some() {
        return true;
    }
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return false;
    };
    let dir = std::path::Path::new(&dir);
    dir.join("pulse/native").exists() && !dir.join("pipewire-0").exists()
}

pub(super) fn open(make: &mut dyn FnMut(u32) -> Render) -> Option<Box<dyn Device>> {
    #[cfg(target_os = "fullrust")]
    if pulseaudio_server() {
        return None;
    }
    let lib = lib()?;
    let mut pcm: Pcm = std::ptr::null_mut();
    unsafe {
        if lib.open(&mut pcm, c"default".as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) < 0 || pcm.is_null()
        {
            return None;
        }
        if lib.set_params(
            pcm,
            SND_PCM_FORMAT_FLOAT_LE,
            SND_PCM_ACCESS_RW_INTERLEAVED,
            2,
            RATE,
            1,
            LATENCY_US,
        ) < 0
        {
            lib.close(pcm);
            return None;
        }
    }
    let mut buffer: c_ulong = 0;
    let mut period: c_ulong = 0;
    unsafe { lib.get_params(pcm, &mut buffer, &mut period) };
    let period = if period == 0 { 512 } else { period as usize }.clamp(64, 8192);
    let mut render = make(RATE);
    let ctl = Arc::new(Ctl {
        stop: AtomicBool::new(false),
        paused: AtomicBool::new(false),
        latency: super::Latency::new(),
    });
    // Until the device has said: its buffer, which a blocking write keeps
    // about full.
    let buffer = buffer.min(RATE as c_ulong) as u64;
    if buffer > 0 {
        ctl.latency.set(buffer * 1_000_000_000 / u64::from(RATE));
    }
    let c = ctl.clone();
    let handle = PcmHandle(pcm);
    let thread = std::thread::Builder::new()
        .name("stipple-audio".into())
        .spawn(move || {
            let handle = handle;
            let pcm = handle.0;
            let mut buf = vec![0.0f32; period * 2];
            let mut dropped = false;
            let mut lost = false;
            while !c.stop.load(Ordering::Relaxed) {
                if lost {
                    // The device went away: keep the mix moving at about
                    // real-time pace, as the null output does, so sounds
                    // still end.
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    let n = (RATE as usize / 100).min(period) * 2;
                    super::render_guarded(&mut render, &mut buf[..n]);
                    continue;
                }
                if c.paused.load(Ordering::Relaxed) {
                    if !dropped {
                        unsafe { lib.drop(pcm) };
                        dropped = true;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(20));
                    continue;
                }
                if dropped {
                    unsafe { lib.prepare(pcm) };
                    dropped = false;
                }
                // What is queued ahead of the period about to be mixed:
                // how long until its start is heard. Only while the device
                // runs: it starts once its buffer has filled, and what is
                // queued until then (or after an underrun) is less than the
                // wait.
                let mut queued: c_long = 0;
                if unsafe { lib.state(pcm) } == Some(SND_PCM_STATE_RUNNING)
                    && unsafe { lib.delay(pcm, &mut queued) } == Some(0)
                    && queued > 0
                {
                    c.latency
                        .measure(queued as u64 * 1_000_000_000 / u64::from(RATE));
                }
                super::render_guarded(&mut render, &mut buf);
                let mut done = 0usize;
                while done < period && !lost && !c.stop.load(Ordering::Relaxed) {
                    let n = unsafe {
                        lib.writei(
                            pcm,
                            buf[done * 2..].as_ptr().cast(),
                            (period - done) as c_ulong,
                        )
                    };
                    if n >= 0 {
                        done += n as usize;
                    } else if unsafe { lib.recover(pcm, n as c_int, 1) } < 0 {
                        lost = true;
                    }
                }
            }
            unsafe {
                lib.drop(pcm);
                lib.close(pcm);
            }
        })
        .ok()?;
    Some(Box::new(Alsa {
        ctl,
        thread: Some(thread),
    }))
}

impl Device for Alsa {
    fn name(&self) -> &'static str {
        "alsa"
    }

    fn set_paused(&mut self, paused: bool) {
        self.ctl.paused.store(paused, Ordering::Relaxed);
    }

    /// What `snd_pcm_delay` said was queued ahead of the last periods as
    /// they were asked for (through PipeWire's or PulseAudio's plugin that
    /// counts what the sound server holds too). Before it has said, or
    /// where libasound has no such call: the device's buffer.
    fn latency(&self) -> std::time::Duration {
        self.ctl.latency.get().unwrap_or_default()
    }
}

impl Drop for Alsa {
    fn drop(&mut self) {
        self.ctl.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
