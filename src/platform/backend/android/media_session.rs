//! Android: the session as an `android.media.session.MediaSession`, which
//! the media keys, Bluetooth headsets and cars, and the system's media
//! controls talk to.
//!
//! The session's callback is a class of its own, assembled by
//! [`dex`](crate::platform::dex) and loaded apart from the backend's other
//! classes (only an app with a media session needs it): a subclass of the
//! abstract `MediaSession.Callback` whose `onPlay`, `onPause`, `onStop`,
//! `onSkipToNext`, `onSkipToPrevious`, `onFastForward`, `onRewind` and
//! `onSeekTo` are native, run on the main looper (a `Handler` of its), and
//! [`post`](crate::platform::media) each as a
//! [`MediaCommand`]. The Play/Pause key reaches `onPlay` or `onPause` as the
//! playback state has it (`MediaSession.Callback.onMediaButtonEvent`'s
//! default).
//!
//! The metadata goes in as a `MediaMetadata` (title, artist, album,
//! duration, and the artwork as a `Bitmap`, the session scaling it down),
//! the state and the commands as a `PlaybackState` (its actions say which
//! commands). The session is active while it lives, made with the
//! application context (it outlives an activity Android recreates), its
//! session activity the app's launch intent (what tapping the system's
//! controls opens); ending it releases it, even with no activity left.
//!
//! Each change also goes to the session's `MediaStyle` notification, which
//! shows it in the notification shade and on the lock screen, and puts the
//! app's media playback service in the foreground while it plays, where
//! the manifest declares one (see
//! [`media_notification`](super::media_notification)).

use std::ffi::{CString, c_void};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::jni::{self, Env, JObject, JValue, Jni};
use super::{ANativeActivity, log, with_activity};
use crate::platform::dex;
use crate::platform::media::{Changed, SessionState};
use crate::platform::{MediaCommand, PlaybackState};

const CALLBACK: dex::Class = dex::Class {
    name: "Lorg/stipple/android/MediaCallback;",
    superclass: "Landroid/media/session/MediaSession$Callback;",
    interfaces: &[],
    ctor: &[],
    natives: &[
        dex::Native {
            name: "onPlay",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onPause",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onStop",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onSkipToNext",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onSkipToPrevious",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onFastForward",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onRewind",
            params: &[],
            ret: "V",
        },
        dex::Native {
            name: "onSeekTo",
            params: &["J"],
            ret: "V",
        },
    ],
    load_library: None,
};

// `PlaybackState`'s states and actions.
const STATE_STOPPED: i32 = 1;
const STATE_PAUSED: i32 = 2;
const STATE_PLAYING: i32 = 3;
const ACTION_STOP: i64 = 1;
const ACTION_PAUSE: i64 = 2;
const ACTION_PLAY: i64 = 4;
const ACTION_REWIND: i64 = 8;
const ACTION_SKIP_TO_PREVIOUS: i64 = 16;
const ACTION_SKIP_TO_NEXT: i64 = 32;
const ACTION_FAST_FORWARD: i64 = 64;
const ACTION_SEEK_TO: i64 = 256;
const ACTION_PLAY_PAUSE: i64 = 512;
/// `FLAG_HANDLES_MEDIA_BUTTONS | FLAG_HANDLES_TRANSPORT_CONTROLS` (always
/// on since Android 8; asked for before).
const FLAGS: i32 = 1 | 2;

/// The callback class (a global reference, as an address; 0 until loaded),
/// the session (likewise; 0 without one) and its artwork's `Bitmap` (0 for
/// none), which the notification shows too.
struct Held {
    class: usize,
    session: usize,
    art: usize,
}

static HELD: Mutex<Held> = Mutex::new(Held {
    class: 0,
    session: 0,
    art: 0,
});

/// The offered skips, in milliseconds, for `onFastForward` and `onRewind`.
static SKIP_FORWARD_MS: AtomicU64 = AtomicU64::new(10_000);
static SKIP_BACKWARD_MS: AtomicU64 = AtomicU64::new(10_000);

/// The offered skips, forward and back.
pub(super) fn skips() -> (Duration, Duration) {
    (
        Duration::from_millis(SKIP_FORWARD_MS.load(Ordering::Relaxed)),
        Duration::from_millis(SKIP_BACKWARD_MS.load(Ordering::Relaxed)),
    )
}

/// The Rust function behind each native.
fn function(name: &str) -> Option<*const c_void> {
    Some(match name {
        "onPlay" => on_play as *const c_void,
        "onPause" => on_pause as *const c_void,
        "onStop" => on_stop as *const c_void,
        "onSkipToNext" => on_next as *const c_void,
        "onSkipToPrevious" => on_previous as *const c_void,
        "onFastForward" => on_fast_forward as *const c_void,
        "onRewind" => on_rewind as *const c_void,
        "onSeekTo" => on_seek_to as *const c_void,
        _ => return None,
    })
}

/// Load the callback class and bind its natives.
fn load(jni: &Jni, activity: &ANativeActivity) -> Option<JObject> {
    let loader = super::classes::loader(jni, activity, "media", dex::build(&[CALLBACK]))?;
    let name = jni.string(&dex::binary_name(CALLBACK.name))?;
    let Some(class) = jni.call_object(
        loader,
        c"loadClass",
        c"(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue { l: name }],
    ) else {
        log("stipple: can't load the media session's callback");
        return None;
    };
    let mut methods = Vec::new();
    for n in CALLBACK.natives {
        methods.push((
            CString::new(n.name).ok()?,
            CString::new(n.signature()).ok()?,
            function(n.name)?,
        ));
    }
    if !jni.register_natives(class, &methods) {
        log("stipple: can't bind the media session callback's natives");
        return None;
    }
    Some(jni.global(class))
}

pub(crate) fn apply(state: Option<&SessionState>, changed: Changed) -> bool {
    let Some(state) = state else {
        return end_anyway();
    };
    let done = with_activity(|activity| {
        // A failure inside (logged) isn't tried again until the session
        // changes; only a missing activity is.
        let _ = unsafe {
            jni::with_env(activity.vm, |jni| {
                let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
                let context = jni.call_object(
                    activity.clazz,
                    c"getApplicationContext",
                    c"()Landroid/content/Context;",
                    &[],
                )?;
                let mut changed = changed;
                if held.session == 0 {
                    held.session = start(jni, activity, context, &mut held)? as usize;
                    changed = Changed::ALL;
                }
                let session = held.session as JObject;
                if changed.metadata && set_metadata(jni, session, state, &mut held).is_none() {
                    log("stipple: the media session's metadata wasn't taken");
                }
                if (changed.playback || changed.commands)
                    && set_playback(jni, session, state).is_none()
                {
                    log("stipple: the media session's playback state wasn't taken");
                }
                if changed.any() {
                    super::media_notification::show(
                        jni,
                        context,
                        session,
                        held.art as JObject,
                        state,
                    );
                }
                Some(())
            })
        };
        Some(())
    });
    // No activity yet: again once there is.
    done.is_some()
}

/// End the session (if there is one), with the activity or without: an
/// activity Android destroyed may have taken the app's `main`, and its
/// session, with it.
fn end_anyway() -> bool {
    let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    if held.session == 0 {
        return true;
    }
    let vm = super::java::java_vm();
    let Some(context) = super::java::application_context() else {
        return false;
    };
    unsafe {
        jni::with_env(vm, |jni| {
            end(jni, context, &mut held);
            Some(())
        })
    }
    .is_some()
}

/// Make the session, hear its callback on the main looper, and make it
/// active.
fn start(
    jni: &Jni,
    activity: &ANativeActivity,
    context: JObject,
    held: &mut Held,
) -> Option<JObject> {
    if held.class == 0 {
        held.class = load(jni, activity)? as usize;
    }
    let tag = jni.string("stipple")?;
    let session = jni.new_named(
        c"android/media/session/MediaSession",
        c"(Landroid/content/Context;Ljava/lang/String;)V",
        &[JValue { l: context }, JValue { l: tag }],
    )?;
    let callback = jni.new_object(held.class as JObject, c"()V", &[])?;
    let looper = jni.call_static_object(
        c"android/os/Looper",
        c"getMainLooper",
        c"()Landroid/os/Looper;",
        &[],
    )?;
    let handler = jni.new_named(
        c"android/os/Handler",
        c"(Landroid/os/Looper;)V",
        &[JValue { l: looper }],
    )?;
    jni.call_void(
        session,
        c"setCallback",
        c"(Landroid/media/session/MediaSession$Callback;Landroid/os/Handler;)V",
        &[JValue { l: callback }, JValue { l: handler }],
    )?;
    jni.call_void(session, c"setFlags", c"(I)V", &[JValue { i: FLAGS }]);
    // What tapping the system's controls opens: the app.
    if let Some(open) = super::notify::launch_intent(jni, context, None) {
        jni.call_void(
            session,
            c"setSessionActivity",
            c"(Landroid/app/PendingIntent;)V",
            &[JValue { l: open }],
        );
    }
    jni.call_void(session, c"setActive", c"(Z)V", &[JValue { z: 1 }])?;
    log("stipple: media session active");
    Some(jni.global(session))
}

/// Release the session, if there is one, and remove its notification.
fn end(jni: &Jni, context: JObject, held: &mut Held) {
    if held.session == 0 {
        return;
    }
    super::media_notification::hide(jni, context);
    let session = held.session as JObject;
    jni.call_void(session, c"setActive", c"(Z)V", &[JValue { z: 0 }]);
    jni.call_void(session, c"release", c"()V", &[]);
    jni.delete_global(session);
    held.session = 0;
    if held.art != 0 {
        jni.delete_global(held.art as JObject);
        held.art = 0;
    }
    log("stipple: media session released");
}

/// `setMetadata` with the title, artist, album, duration and artwork (kept
/// in `held` for the notification).
fn set_metadata(jni: &Jni, session: JObject, state: &SessionState, held: &mut Held) -> Option<()> {
    const BUILDER: &std::ffi::CStr = c"android/media/MediaMetadata$Builder";
    let meta = &state.metadata;
    let mut builder = jni.new_named(BUILDER, c"()V", &[])?;
    let put_string = |builder: JObject, key: &str, value: &str| -> Option<JObject> {
        let (key, value) = (jni.string(key)?, jni.string(value)?);
        jni.call_object(
            builder,
            c"putString",
            c"(Ljava/lang/String;Ljava/lang/String;)Landroid/media/MediaMetadata$Builder;",
            &[JValue { l: key }, JValue { l: value }],
        )
    };
    builder = put_string(builder, "android.media.metadata.TITLE", &meta.title)?;
    if let Some(artist) = &meta.artist {
        builder = put_string(builder, "android.media.metadata.ARTIST", artist)?;
    }
    if let Some(album) = &meta.album {
        builder = put_string(builder, "android.media.metadata.ALBUM", album)?;
    }
    if let Some(d) = meta.duration {
        let key = jni.string("android.media.metadata.DURATION")?;
        builder = jni.call_object(
            builder,
            c"putLong",
            c"(Ljava/lang/String;J)Landroid/media/MediaMetadata$Builder;",
            &[
                JValue { l: key },
                JValue {
                    j: d.as_millis().min(i64::MAX as u128) as i64,
                },
            ],
        )?;
    }
    let art = meta.artwork.as_deref().and_then(|art| bitmap(jni, art));
    if held.art != 0 {
        jni.delete_global(held.art as JObject);
    }
    held.art = art.map_or(0, |b| jni.global(b) as usize);
    if let Some(bitmap) = art {
        let key = jni.string("android.media.metadata.ART")?;
        builder = jni.call_object(
            builder,
            c"putBitmap",
            c"(Ljava/lang/String;Landroid/graphics/Bitmap;)Landroid/media/MediaMetadata$Builder;",
            &[JValue { l: key }, JValue { l: bitmap }],
        )?;
    }
    let metadata = jni.call_object(builder, c"build", c"()Landroid/media/MediaMetadata;", &[])?;
    jni.call_void(
        session,
        c"setMetadata",
        c"(Landroid/media/MediaMetadata;)V",
        &[JValue { l: metadata }],
    )
}

/// `art` as an ARGB_8888 `Bitmap`, at most 512 pixels a side.
fn bitmap(jni: &Jni, art: &crate::render::Pixmap) -> Option<JObject> {
    let art = crate::platform::window::fit_icon(art, 512);
    let size = art.size();
    if size.width == 0 || size.height == 0 {
        return None;
    }
    let stride = art.stride();
    let bytes = art.as_bytes();
    let mut colors = Vec::with_capacity((size.width * size.height) as usize);
    for y in 0..size.height as usize {
        let row = &bytes[y * stride..y * stride + size.width as usize * 4];
        for px in row.as_chunks::<4>().0 {
            let [r, g, b, a] = px.map(u32::from);
            colors.push(((a << 24) | (r << 16) | (g << 8) | b) as i32);
        }
    }
    let colors = jni.int_array_of(&colors)?;
    let name = jni.string("ARGB_8888")?;
    let config = jni.call_static_object(
        c"android/graphics/Bitmap$Config",
        c"valueOf",
        c"(Ljava/lang/String;)Landroid/graphics/Bitmap$Config;",
        &[JValue { l: name }],
    )?;
    jni.call_static_object(
        c"android/graphics/Bitmap",
        c"createBitmap",
        c"([IIILandroid/graphics/Bitmap$Config;)Landroid/graphics/Bitmap;",
        &[
            JValue { l: colors },
            JValue {
                i: size.width as i32,
            },
            JValue {
                i: size.height as i32,
            },
            JValue { l: config },
        ],
    )
}

/// `setPlaybackState`: the state, the position (as of now), the speed and
/// the actions the commands offer.
fn set_playback(jni: &Jni, session: JObject, state: &SessionState) -> Option<()> {
    const BUILDER: &std::ffi::CStr = c"android/media/session/PlaybackState$Builder";
    let c = &state.commands;
    let mut actions = 0;
    let mut offer = |on: bool, bits: i64| {
        if on {
            actions |= bits;
        }
    };
    offer(
        c.play_pause(),
        ACTION_PLAY | ACTION_PAUSE | ACTION_PLAY_PAUSE,
    );
    offer(c.has(MediaCommand::Stop), ACTION_STOP);
    offer(c.has(MediaCommand::Next), ACTION_SKIP_TO_NEXT);
    offer(c.has(MediaCommand::Previous), ACTION_SKIP_TO_PREVIOUS);
    offer(c.has(MediaCommand::SeekTo(Duration::ZERO)), ACTION_SEEK_TO);
    offer(c.has(c.skip_forward()), ACTION_FAST_FORWARD);
    offer(c.has(c.skip_backward()), ACTION_REWIND);
    SKIP_FORWARD_MS.store(c.forward.as_millis() as u64, Ordering::Relaxed);
    SKIP_BACKWARD_MS.store(c.backward.as_millis() as u64, Ordering::Relaxed);
    let p = &state.playback;
    let (code, speed) = match p.state {
        PlaybackState::Playing => (STATE_PLAYING, p.rate as f32),
        PlaybackState::Paused => (STATE_PAUSED, 0.0),
        _ => (STATE_STOPPED, 0.0),
    };
    let mut at = p.position_at(crate::platform::time::now());
    if let Some(d) = state.metadata.duration {
        at = at.min(d);
    }
    let builder = jni.new_named(BUILDER, c"()V", &[])?;
    let builder = jni.call_object(
        builder,
        c"setActions",
        c"(J)Landroid/media/session/PlaybackState$Builder;",
        &[JValue { j: actions }],
    )?;
    let builder = jni.call_object(
        builder,
        c"setState",
        c"(IJF)Landroid/media/session/PlaybackState$Builder;",
        &[
            JValue { i: code },
            JValue {
                j: at.as_millis().min(i64::MAX as u128) as i64,
            },
            JValue { f: speed },
        ],
    )?;
    let playback = jni.call_object(
        builder,
        c"build",
        c"()Landroid/media/session/PlaybackState;",
        &[],
    )?;
    jni.call_void(
        session,
        c"setPlaybackState",
        c"(Landroid/media/session/PlaybackState;)V",
        &[JValue { l: playback }],
    )
}

fn heard(command: MediaCommand) {
    log(&format!("stipple: media command {command:?}"));
    crate::platform::media::post(command);
}

unsafe extern "C" fn on_play(_env: Env, _this: JObject) {
    heard(MediaCommand::Play);
}
unsafe extern "C" fn on_pause(_env: Env, _this: JObject) {
    heard(MediaCommand::Pause);
}
unsafe extern "C" fn on_stop(_env: Env, _this: JObject) {
    heard(MediaCommand::Stop);
}
unsafe extern "C" fn on_next(_env: Env, _this: JObject) {
    heard(MediaCommand::Next);
}
unsafe extern "C" fn on_previous(_env: Env, _this: JObject) {
    heard(MediaCommand::Previous);
}
unsafe extern "C" fn on_fast_forward(_env: Env, _this: JObject) {
    heard(MediaCommand::SeekForward(skips().0));
}
unsafe extern "C" fn on_rewind(_env: Env, _this: JObject) {
    heard(MediaCommand::SeekBackward(skips().1));
}
unsafe extern "C" fn on_seek_to(_env: Env, _this: JObject, ms: i64) {
    if ms >= 0 {
        heard(MediaCommand::SeekTo(Duration::from_millis(ms as u64)));
    }
}
