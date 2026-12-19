//! Audio focus and the "becoming noisy" broadcast, for the
//! [audio session](crate::audio::session).
//!
//! The focus is asked of the `AudioManager` when the session says so (an
//! output is open and the app is in the foreground), with an
//! `AudioFocusRequest` on Android 8 and later and the stream form before.
//! Its `OnAudioFocusChangeListener` is a `java.lang.reflect.Proxy` answered
//! by the run-time [`Invoke`](crate::platform::dex::INVOKE) class, like
//! [`billing`](super::billing)'s listeners; headphones coming out reach the
//! run-time [`Receiver`](crate::platform::dex::RECEIVER) as
//! `ACTION_AUDIO_BECOMING_NOISY`. What they hear goes to the session, which
//! decides. All the JNI here runs on the main thread, where the listener is
//! called too.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::jni::{JObject, JValue, Jni};
use super::{classes, log, run_on_main};
use crate::audio::session::{self, SessionKind, Signal};

const AUDIOFOCUS_GAIN: i32 = 1;
const AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK: i32 = 3;
const AUDIOFOCUS_LOSS: i32 = -1;
const AUDIOFOCUS_LOSS_TRANSIENT: i32 = -2;
const AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK: i32 = -3;
const AUDIOFOCUS_REQUEST_GRANTED: i32 = 1;
const STREAM_MUSIC: i32 = 3;
const USAGE_MEDIA: i32 = 1;
const USAGE_ASSISTANCE_SONIFICATION: i32 = 13;
const USAGE_GAME: i32 = 14;
const CONTENT_TYPE_MUSIC: i32 = 2;
const CONTENT_TYPE_SONIFICATION: i32 = 4;
/// `AudioManager.ACTION_AUDIO_BECOMING_NOISY`.
pub(super) const NOISY_ACTION: &str = "android.media.AUDIO_BECOMING_NOISY";

/// What a kind asks for: the focus gain, the usage and the content type.
fn attributes(kind: SessionKind) -> (i32, i32, i32) {
    match kind {
        SessionKind::Media => (AUDIOFOCUS_GAIN, USAGE_MEDIA, CONTENT_TYPE_MUSIC),
        SessionKind::Transient => (
            AUDIOFOCUS_GAIN_TRANSIENT_MAY_DUCK,
            USAGE_ASSISTANCE_SONIFICATION,
            CONTENT_TYPE_SONIFICATION,
        ),
        _ => (AUDIOFOCUS_GAIN, USAGE_GAME, CONTENT_TYPE_SONIFICATION),
    }
}

/// Global references, kept as addresses: the listener proxy (for the
/// process) and the `AudioFocusRequest` in force (Android 8 and later).
#[derive(Default)]
struct Focus {
    listener: usize,
    request: usize,
    /// The focus is asked for (the stream form has no request object).
    asked: bool,
}

static FOCUS: Mutex<Focus> = Mutex::new(Focus {
    listener: 0,
    request: 0,
    asked: false,
});

fn focus() -> std::sync::MutexGuard<'static, Focus> {
    FOCUS.lock().unwrap_or_else(|e| e.into_inner())
}

fn manager(jni: &Jni, activity: JObject) -> Option<JObject> {
    let app = jni.call_object(
        activity,
        c"getApplicationContext",
        c"()Landroid/content/Context;",
        &[],
    )?;
    let name = jni.string("audio")?;
    jni.call_object(
        app,
        c"getSystemService",
        c"(Ljava/lang/String;)Ljava/lang/Object;",
        &[JValue { l: name }],
    )
}

/// The listener proxy, made the first time.
fn listener(jni: &Jni, activity: JObject) -> Option<JObject> {
    let have = focus().listener;
    if have != 0 {
        return Some(have as JObject);
    }
    let handler = jni.new_object(classes::invoke_class()?, c"()V", &[])?;
    let loader = jni.call_object(
        activity,
        c"getClassLoader",
        c"()Ljava/lang/ClassLoader;",
        &[],
    )?;
    let iface = jni.find_class(c"android/media/AudioManager$OnAudioFocusChangeListener")?;
    let class_class = jni.find_class(c"java/lang/Class")?;
    let ifaces = jni.object_array(class_class, &[iface])?;
    let proxy = jni.call_static_object(
        c"java/lang/reflect/Proxy",
        c"newProxyInstance",
        c"(Ljava/lang/ClassLoader;[Ljava/lang/Class;Ljava/lang/reflect/InvocationHandler;)Ljava/lang/Object;",
        &[
            JValue { l: loader },
            JValue { l: ifaces },
            JValue { l: handler },
        ],
    )?;
    let global = jni.global(proxy) as usize;
    focus().listener = global;
    Some(global as JObject)
}

/// `requestAudioFocus`; its result code.
fn ask(jni: &Jni, activity: JObject, kind: SessionKind) -> Option<i32> {
    let am = manager(jni, activity)?;
    let listener = listener(jni, activity)?;
    let (gain, usage, content) = attributes(kind);
    if super::alarm::sdk(jni) < 26 {
        return jni.call_int(
            am,
            c"requestAudioFocus",
            c"(Landroid/media/AudioManager$OnAudioFocusChangeListener;II)I",
            &[
                JValue { l: listener },
                JValue { i: STREAM_MUSIC },
                JValue { i: gain },
            ],
        );
    }
    let b = jni.new_named(c"android/media/AudioAttributes$Builder", c"()V", &[])?;
    jni.call_object(
        b,
        c"setUsage",
        c"(I)Landroid/media/AudioAttributes$Builder;",
        &[JValue { i: usage }],
    )?;
    jni.call_object(
        b,
        c"setContentType",
        c"(I)Landroid/media/AudioAttributes$Builder;",
        &[JValue { i: content }],
    )?;
    let attrs = jni.call_object(b, c"build", c"()Landroid/media/AudioAttributes;", &[])?;
    let b = jni.new_named(
        c"android/media/AudioFocusRequest$Builder",
        c"(I)V",
        &[JValue { i: gain }],
    )?;
    jni.call_object(
        b,
        c"setAudioAttributes",
        c"(Landroid/media/AudioAttributes;)Landroid/media/AudioFocusRequest$Builder;",
        &[JValue { l: attrs }],
    )?;
    jni.call_object(
        b,
        c"setOnAudioFocusChangeListener",
        c"(Landroid/media/AudioManager$OnAudioFocusChangeListener;)Landroid/media/AudioFocusRequest$Builder;",
        &[JValue { l: listener }],
    )?;
    let request = jni.call_object(b, c"build", c"()Landroid/media/AudioFocusRequest;", &[])?;
    let result = jni.call_int(
        am,
        c"requestAudioFocus",
        c"(Landroid/media/AudioFocusRequest;)I",
        &[JValue { l: request }],
    )?;
    focus().request = jni.global(request) as usize;
    Some(result)
}

/// `abandonAudioFocus`, for what [`ask`] asked.
fn give_up(jni: &Jni, activity: JObject) -> Option<()> {
    let (request, listener, asked) = {
        let mut f = focus();
        (
            std::mem::take(&mut f.request),
            f.listener,
            std::mem::take(&mut f.asked),
        )
    };
    if !asked {
        return Some(());
    }
    let am = manager(jni, activity)?;
    if request != 0 {
        let r = jni.call_int(
            am,
            c"abandonAudioFocusRequest",
            c"(Landroid/media/AudioFocusRequest;)I",
            &[JValue {
                l: request as JObject,
            }],
        );
        jni.delete_global(request as JObject);
        r?;
    } else if listener != 0 {
        jni.call_int(
            am,
            c"abandonAudioFocus",
            c"(Landroid/media/AudioManager$OnAudioFocusChangeListener;)I",
            &[JValue {
                l: listener as JObject,
            }],
        )?;
    }
    log("stipple: audio focus abandoned");
    Some(())
}

/// Ask for the audio focus as `kind` does. From any thread; the answer (and
/// every later change) goes to the session.
pub(crate) fn request(kind: SessionKind) {
    run_on_main(move |jni, activity| {
        // One request at a time: a new kind replaces the old one's.
        give_up(jni, activity);
        let result = ask(jni, activity, kind);
        if result.is_none() {
            jni.failed("requesting the audio focus");
        }
        focus().asked = result.is_some();
        match result {
            Some(AUDIOFOCUS_REQUEST_GRANTED) => {
                log(&format!("stipple: audio focus granted ({kind:?})"));
            }
            Some(code) => {
                // Refused (a call is going on): as good as lost.
                log(&format!("stipple: audio focus refused ({code})"));
                session::system(Signal::Lost);
            }
            // No audio manager, no classes: play without the focus.
            None => log("stipple: can't ask for the audio focus"),
        }
    });
}

/// Give the audio focus back. From any thread.
pub(crate) fn abandon() {
    run_on_main(|jni, activity| {
        if give_up(jni, activity).is_none() {
            jni.failed("abandoning the audio focus");
        }
    });
}

/// `OnAudioFocusChangeListener.onAudioFocusChange`, from the invocation
/// handler: `change` is its `Integer`. On the main thread.
pub(super) fn changed(jni: &Jni, change: JObject) {
    if change.is_null() {
        return;
    }
    let Some(change) = jni.call_int(change, c"intValue", c"()I", &[]) else {
        return;
    };
    log(&format!(
        "stipple: audio focus change {change} ({})",
        match change {
            AUDIOFOCUS_LOSS => "loss",
            AUDIOFOCUS_LOSS_TRANSIENT => "transient loss",
            AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK => "transient loss, can duck",
            c if c > 0 => "gain",
            _ => "unknown",
        }
    ));
    for signal in signals(change) {
        session::system(signal);
    }
}

/// What a focus change means to the session.
fn signals(change: i32) -> Vec<Signal> {
    match change {
        AUDIOFOCUS_LOSS => vec![Signal::Lost],
        AUDIOFOCUS_LOSS_TRANSIENT => vec![Signal::Began],
        AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK => vec![Signal::Duck(true)],
        // A gain ends whichever loss came before.
        c if c > 0 => vec![
            Signal::Duck(false),
            Signal::Ended {
                should_resume: true,
            },
        ],
        _ => Vec::new(),
    }
}

/// The run-time receiver heard [`NOISY_ACTION`]: the headphones came out
/// and sound is about to play from the speaker.
pub(super) fn becoming_noisy() {
    log("stipple: audio becoming noisy");
    session::system(Signal::OutputRemoved);
}

/// An audio output opened: hear the "becoming noisy" broadcast from now on
/// (once per process). From any thread.
pub(crate) fn output_opened() {
    static DONE: AtomicBool = AtomicBool::new(false);
    if DONE.load(Ordering::Acquire) {
        return;
    }
    run_on_main(|jni, activity| {
        if DONE.load(Ordering::Acquire) {
            return;
        }
        let registered = (|| {
            let receiver = jni.new_object(classes::receiver_class()?, c"()V", &[])?;
            let app = jni.call_object(
                activity,
                c"getApplicationContext",
                c"()Landroid/content/Context;",
                &[],
            )?;
            let action = jni.string(NOISY_ACTION)?;
            let filter = jni.new_named(
                c"android/content/IntentFilter",
                c"(Ljava/lang/String;)V",
                &[JValue { l: action }],
            )?;
            // Kept for the process: the registration holds the receiver.
            if super::alarm::sdk(jni) >= 33 {
                // Context.RECEIVER_NOT_EXPORTED: the system's broadcasts
                // still arrive.
                jni.call_object(
                    app,
                    c"registerReceiver",
                    c"(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;I)Landroid/content/Intent;",
                    &[JValue { l: receiver }, JValue { l: filter }, JValue { i: 4 }],
                );
            } else {
                jni.call_object(
                    app,
                    c"registerReceiver",
                    c"(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;",
                    &[JValue { l: receiver }, JValue { l: filter }],
                );
            }
            (!jni.failed("registering the noisy receiver")).then_some(())
        })();
        if registered.is_some() {
            DONE.store(true, Ordering::Release);
        }
    });
}
