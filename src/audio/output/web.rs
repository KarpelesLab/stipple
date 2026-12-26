//! The web: Web Audio, driven by `web/stipple.js`.
//!
//! The module has no threads, so the page pulls: `audio_open` makes an
//! `AudioContext` with a `ScriptProcessorNode` whose callback (on the page's
//! main thread) calls the exported `stipple_audio_render` for each buffer
//! and copies the mix out of the module's memory. Browsers start a context
//! suspended until the user interacts with the page (the autoplay policy);
//! `stipple.js` resumes it on the first click, tap or key press.
//!
//! The page offers the destination's channels as it opens
//! (`stipple_audio_channels`, given `maxChannelCount`): where there are six
//! or more, the mixer fills 5.1 (L R C LFE SL SR), four or five quad, and
//! the page has its destination take them with the "speakers"
//! interpretation, which names those layouts; two otherwise, and where a
//! page's `stipple.js` doesn't offer them.
//!
//! The latency is the page's, handed over before each buffer
//! (`stipple_audio_latency`): from the callback to the buffer's
//! `playbackTime`, plus the context's `baseLatency` and `outputLatency`
//! where the browser has them. A page whose `stipple.js` doesn't hand it
//! over gets none.

use super::{Device, Make, Render};
use crate::audio::downmix::Speakers;
use std::cell::{Cell, RefCell};

#[link(wasm_import_module = "stipple")]
unsafe extern "C" {
    /// Make the page's audio context: its sample rate, or 0 without Web
    /// Audio.
    fn audio_open() -> f64;
    /// Suspend (1) or resume (0) the context.
    fn audio_pause(paused: u32);
}

thread_local! {
    /// The mixer, and the buffer it fills for the page.
    static OUT: RefCell<Option<(Render, Vec<f32>)>> = const { RefCell::new(None) };
    /// How long after the page asks for a buffer it's heard, in seconds, as
    /// of its last buffer.
    static LATENCY: Cell<f64> = const { Cell::new(0.0) };
    /// The channels the mixer fills, as agreed with the page.
    static SPEAKERS: Cell<Speakers> = const { Cell::new(Speakers::STEREO) };
    /// The app asked for stereo.
    static STEREO: Cell<bool> = const { Cell::new(false) };
}

struct Web;

pub(super) fn open(make: Make<'_>, stereo: bool) -> Option<Box<dyn Device>> {
    STEREO.set(stereo);
    SPEAKERS.set(Speakers::STEREO);
    // (The page offers its channels meanwhile.)
    let rate = unsafe { audio_open() };
    if !(8000.0..=384_000.0).contains(&rate) {
        return None;
    }
    let render = make(rate.round() as u32, SPEAKERS.get());
    OUT.with_borrow_mut(|o| *o = Some((render, Vec::new())));
    Some(Box::new(Web))
}

/// The page's destination can take up to `max` channels: how many the
/// page is to have it take, and give in each buffer (see the
/// [module](self)). Asked while the output opens.
#[doc(hidden)]
#[unsafe(no_mangle)]
pub extern "C" fn stipple_audio_channels(max: u32) -> u32 {
    let speakers = if STEREO.get() {
        Speakers::STEREO
    } else {
        super::layout::web(max).unwrap_or(Speakers::STEREO)
    };
    SPEAKERS.set(speakers);
    speakers.len() as u32
}

/// Mix `frames` frames for the page, of the channels agreed; a pointer to
/// them (interleaved `f32`) in the module's memory, valid until the next
/// call, or null when no audio is open.
#[doc(hidden)]
#[unsafe(no_mangle)]
pub extern "C" fn stipple_audio_render(frames: u32) -> *const f32 {
    let channels = SPEAKERS.get().len();
    OUT.with_borrow_mut(|o| match o {
        Some((render, buf)) => {
            buf.resize(frames as usize * channels, 0.0);
            super::render_guarded(render, buf);
            buf.as_ptr()
        }
        None => std::ptr::null(),
    })
}

/// How long after this callback its buffer is heard, in seconds: what the
/// page says before it asks for each buffer.
#[doc(hidden)]
#[unsafe(no_mangle)]
pub extern "C" fn stipple_audio_latency(seconds: f64) {
    LATENCY.set(seconds);
}

impl Device for Web {
    fn name(&self) -> &'static str {
        "webaudio"
    }

    fn set_paused(&mut self, paused: bool) {
        unsafe { audio_pause(u32::from(paused)) }
    }

    fn latency(&self) -> std::time::Duration {
        let s = LATENCY.get();
        // Beyond two seconds it's a mistake, as for the other outputs.
        if s.is_finite() && s > 0.0 && s <= 2.0 {
            std::time::Duration::from_secs_f64(s)
        } else {
            std::time::Duration::ZERO
        }
    }
}

impl Drop for Web {
    fn drop(&mut self) {
        unsafe { audio_pause(1) };
        OUT.with_borrow_mut(|o| *o = None);
    }
}
