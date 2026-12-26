//! Linux: ALSA's `default` PCM, through `libasound.so.2` loaded at run time
//! (so the program starts on systems without it, and plays silence there).
//!
//! On desktops `default` is PulseAudio's or PipeWire's ALSA plugin, so this
//! reaches the sound server too. A thread of ours writes interleaved float
//! frames with `snd_pcm_writei`, which blocks while the device's buffer is
//! full, and recovers from underruns and suspends with `snd_pcm_recover`.
//!
//! It plays more than two channels where the PCM offers a channel map of
//! more (`snd_pcm_query_chmaps`: an HDMI receiver's, a surround card's)
//! and, opened with that many, says it has them (`snd_pcm_get_chmap`):
//! where a plugin between would mix them down to two its own way, or
//! doesn't say, it plays two, folded down by the mixer. (Not in a static
//! fullrust build, which has no `free` of libasound's to give the map
//! back with.)

use super::{Device, Make};
use crate::audio::downmix::Speakers;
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
            /// The channel maps the PCM offers: a null-ended list of
            /// `snd_pcm_chmap_query_t` (a type, a count, the positions).
            #[optional]
            #[link_name = "snd_pcm_query_chmaps"]
            fn query_chmaps(pcm: Pcm) -> *mut *mut c_uint;
            #[optional]
            #[link_name = "snd_pcm_free_chmaps"]
            fn free_chmaps(maps: *mut *mut c_uint);
            /// The channel map in effect (`snd_pcm_chmap_t`: a count, the
            /// positions), to `free`.
            #[optional]
            #[link_name = "snd_pcm_get_chmap"]
            fn get_chmap(pcm: Pcm) -> *mut c_uint;
        }
    }
}

#[cfg(target_os = "linux")]
unsafe extern "C" {
    fn free(p: *mut c_void);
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

/// The `default` PCM, opened; `None` if it won't open.
fn open_default(lib: &Lib) -> Option<Pcm> {
    let mut pcm: Pcm = std::ptr::null_mut();
    // SAFETY: a fresh handle to fill, a C string.
    let r = unsafe { lib.open(&mut pcm, c"default".as_ptr(), SND_PCM_STREAM_PLAYBACK, 0) };
    (r >= 0 && !pcm.is_null()).then_some(pcm)
}

/// Set `pcm` up for interleaved float frames of `channels` at [`RATE`];
/// whether it took them.
fn set_up(lib: &Lib, pcm: Pcm, channels: usize) -> bool {
    // SAFETY: an open PCM.
    unsafe {
        lib.set_params(
            pcm,
            SND_PCM_FORMAT_FLOAT_LE,
            SND_PCM_ACCESS_RW_INTERLEAVED,
            channels as c_uint,
            RATE,
            1,
            LATENCY_US,
        ) >= 0
    }
}

/// The best channel map `pcm` offers, of more than two channels.
#[cfg(target_os = "linux")]
fn offered(lib: &Lib, pcm: Pcm) -> Option<Speakers> {
    // SAFETY: an open PCM; the list is read up to its null end, each map
    // as its count says, and handed back.
    unsafe {
        let maps = lib.query_chmaps(pcm)?;
        if maps.is_null() {
            return None;
        }
        let mut list = Vec::new();
        for i in 0..64 {
            let m = *maps.add(i);
            if m.is_null() {
                break;
            }
            let kind = *m;
            let n = (*m.add(1)).min(64) as usize;
            list.push((kind, std::slice::from_raw_parts(m.add(2), n).to_vec()));
        }
        lib.free_chmaps(maps);
        super::layout::alsa_maps(&list)
    }
}

/// The channel map in effect on `pcm`, if it says, as an output's.
#[cfg(target_os = "linux")]
fn in_effect(lib: &Lib, pcm: Pcm) -> Option<Speakers> {
    // SAFETY: an open PCM; the map is read as its count says, and freed
    // as libasound asks.
    unsafe {
        let map = lib.get_chmap(pcm)?;
        if map.is_null() {
            return None;
        }
        let n = (*map).min(64) as usize;
        let s = super::layout::alsa_map(std::slice::from_raw_parts(map.add(1), n));
        free(map.cast());
        s
    }
}

/// The `default` PCM set up for the most channels it says it has (see the
/// [module](self)), or stereo; `None` if it won't open.
fn open_pcm(lib: &Lib, stereo: bool) -> Option<(Pcm, Speakers)> {
    let pcm = open_default(lib)?;
    #[cfg(target_os = "linux")]
    if !stereo && let Some(wanted) = offered(lib, pcm) {
        if set_up(lib, pcm, wanted.len())
            && let Some(got) = in_effect(lib, pcm).filter(|g| g.len() == wanted.len())
        {
            return Some((pcm, got));
        }
        // (Opened again, as it was.)
        unsafe { lib.close(pcm) };
        let pcm = open_default(lib)?;
        return set_up_stereo(lib, pcm);
    }
    let _ = stereo;
    set_up_stereo(lib, pcm)
}

fn set_up_stereo(lib: &Lib, pcm: Pcm) -> Option<(Pcm, Speakers)> {
    if set_up(lib, pcm, 2) {
        Some((pcm, Speakers::STEREO))
    } else {
        unsafe { lib.close(pcm) };
        None
    }
}

pub(super) fn open(make: Make<'_>, stereo: bool) -> Option<Box<dyn Device>> {
    #[cfg(target_os = "fullrust")]
    if pulseaudio_server() {
        return None;
    }
    let lib = lib()?;
    let (pcm, speakers) = open_pcm(lib, stereo)?;
    let ch = speakers.len();
    let mut buffer: c_ulong = 0;
    let mut period: c_ulong = 0;
    unsafe { lib.get_params(pcm, &mut buffer, &mut period) };
    let period = if period == 0 { 512 } else { period as usize }.clamp(64, 8192);
    let mut render = make(RATE, speakers);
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
            let mut buf = vec![0.0f32; period * ch];
            let mut dropped = false;
            let mut lost = false;
            while !c.stop.load(Ordering::Relaxed) {
                if lost {
                    // The device went away: keep the mix moving at about
                    // real-time pace, as the null output does, so sounds
                    // still end.
                    std::thread::sleep(std::time::Duration::from_millis(10));
                    let n = (RATE as usize / 100).min(period) * ch;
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
                            buf[done * ch..].as_ptr().cast(),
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
