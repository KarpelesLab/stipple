//! The media session's notification, and the foreground service that keeps
//! a playing app going in the background where the app's manifest declares
//! it.
//!
//! **The notification** is a `Notification.MediaStyle` with the session's
//! token, on a channel of its own (`stipple-media`, "Media playback", low
//! importance: no sound, no badge), public on the lock screen: the title,
//! the artist, the album and the artwork, and a button for each command
//! offered ([`media_buttons`](super::media_buttons)). From Android 13 the
//! system draws its media controls (the shade's player, the lock screen's)
//! from the session itself, its metadata, `PlaybackState` and actions, and
//! sends the session's callback the commands; before, it shows the
//! notification's actions, broadcasts to the run-time
//! [`Receiver`](crate::platform::dex::RECEIVER) (registered here, not
//! exported) that [`pressed`] hands the app. It's posted again as the
//! session changes, ongoing while it plays, and cancelled when the session
//! ends. A media session's notification needs no `POST_NOTIFICATIONS`: it
//! is exempt from the permission (Android 13 and later) and posts even with
//! the app's other notifications off.
//!
//! **The foreground service**, `org.stipple.android.MediaPlayback` (in the
//! APK's `classes.dex`, from
//! [`receiver_dex`](crate::platform::android_receiver_dex)), runs while the
//! session plays, when the manifest declares it with
//! `foregroundServiceType="mediaPlayback"` and the app has
//! `FOREGROUND_SERVICE` (and `FOREGROUND_SERVICE_MEDIA_PLAYBACK` on Android 14
//! and later): `startForegroundService` when playback starts, and the
//! service's `onStartCommand` (this library's
//! [`Java_org_stipple_android_MediaPlayback_onStartCommand`]) shows the
//! notification with `startForeground`. While it runs, the app's process is
//! a foreground one, which Android neither freezes nor ends to reclaim
//! memory, so the app plays on and hears its commands in the background.
//! When playback pauses or stops the service leaves the foreground, its
//! notification left in place (`STOP_FOREGROUND_DETACH`), and stops; when
//! the session ends, the notification goes with it. Without the service, the
//! notification and the session work the same, but only for as long as
//! Android lets the app's process run once it's in the background.
//!
//! Everything here runs on Stipple's UI thread (from the session's `apply`)
//! or on the main thread (the service's callbacks, the receiver), under
//! [`SHOWN`]'s lock.

use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use super::jni::{self, Env, JObject, JValue, Jni};
use super::media_buttons::{self, Button};
use super::{classes, log};
use crate::platform::PlaybackState;
use crate::platform::media::SessionState;

/// The notification's channel.
const CHANNEL: &str = "stipple-media";
/// Its id: `notify`'s count up from 1, the scheduled ones are negative.
const NOTIFICATION_ID: i32 = 0x5354_4d01;
/// The foreground service's class, as the manifest names it.
pub(super) const SERVICE_CLASS: &str = "org.stipple.android.MediaPlayback";
/// `ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK`.
const TYPE_MEDIA_PLAYBACK: i32 = 2;
/// `Service.STOP_FOREGROUND_REMOVE`, `STOP_FOREGROUND_DETACH`.
const STOP_FOREGROUND_REMOVE: i32 = 1;
const STOP_FOREGROUND_DETACH: i32 = 2;
/// `Service.START_NOT_STICKY`: not started again after the process dies.
const START_NOT_STICKY: i32 = 2;
/// `Notification.VISIBILITY_PUBLIC`: all of it on the lock screen.
const VISIBILITY_PUBLIC: i32 = 1;
/// `NotificationManager.IMPORTANCE_LOW`; `Notification.PRIORITY_LOW` before
/// channels.
const IMPORTANCE_LOW: i32 = 2;
const PRIORITY_LOW: i32 = -1;

/// The notification and the service, as last arranged.
struct Shown {
    /// The notification last built (a global reference; 0 for none): what
    /// is posted, and what the service shows when it starts.
    notification: usize,
    /// Whether the service should be in the foreground: the session plays,
    /// and the manifest declares the service.
    wanted: bool,
    /// Whether the service was asked to start and hasn't been stopped
    /// since.
    requested: bool,
    /// The running service (a global reference; 0 between `onDestroy` and
    /// the next `onStartCommand`).
    service: usize,
}

static SHOWN: Mutex<Shown> = Mutex::new(Shown {
    notification: 0,
    wanted: false,
    requested: false,
    service: 0,
});

fn shown() -> std::sync::MutexGuard<'static, Shown> {
    SHOWN.lock().unwrap_or_else(|e| e.into_inner())
}

/// Whether the manifest declares the service, as found the first time it's
/// asked: unknown, yes, no.
static DECLARED: AtomicU8 = AtomicU8::new(0);
/// Whether the channel was made, and the receiver registered, in this
/// process.
static CHANNEL_MADE: AtomicBool = AtomicBool::new(false);
static RECEIVER: AtomicBool = AtomicBool::new(false);

/// Show the session as `state` says, `session` being the
/// `MediaSession` and `art` its artwork's `Bitmap` (null for none), and
/// put the service in the foreground or out of it as it plays. On the UI
/// thread.
pub(super) fn show(
    jni: &Jni,
    context: JObject,
    session: JObject,
    art: JObject,
    state: &SessionState,
) {
    let sdk = super::alarm::sdk(jni);
    if sdk < 33 {
        register_receiver(jni, context, sdk);
    }
    let playing = state.playback.state == PlaybackState::Playing;
    let Some(notification) = build(jni, context, sdk, session, art, state, playing) else {
        log("stipple: the media notification wasn't built");
        return;
    };
    let declared = declared(jni, context, sdk);
    let mut shown = shown();
    if shown.notification != 0 {
        jni.delete_global(shown.notification as JObject);
    }
    shown.notification = jni.global(notification) as usize;
    if post(jni, context, notification).is_none() {
        log("stipple: the media notification wasn't posted");
    }
    shown.wanted = playing && declared;
    if shown.wanted && !shown.requested {
        shown.requested = start_service(jni, context, sdk);
    } else if !shown.wanted && shown.service != 0 && shown.requested {
        // Paused or stopped: out of the foreground, the notification kept.
        leave(jni, shown.service as JObject, STOP_FOREGROUND_DETACH);
        shown.requested = false;
    }
}

/// The session ended: out of the foreground, and the notification gone. On
/// the UI thread.
pub(super) fn hide(jni: &Jni, context: JObject) {
    let mut shown = shown();
    shown.wanted = false;
    if shown.service != 0 {
        leave(jni, shown.service as JObject, STOP_FOREGROUND_REMOVE);
    }
    shown.requested = false;
    if let Some(manager) = super::notify::manager(jni, context) {
        jni.call_void(
            manager,
            c"cancel",
            c"(I)V",
            &[JValue { i: NOTIFICATION_ID }],
        );
    }
    if shown.notification != 0 {
        jni.delete_global(shown.notification as JObject);
        shown.notification = 0;
    }
    log("stipple: media notification removed");
}

/// A notification button's broadcast (before Android 13): its command, to
/// the app. On the main thread.
pub(super) fn pressed(action: &str) {
    if let Some(button) = Button::from_action(action) {
        let (forward, backward) = super::media_session::skips();
        let command = button.command(forward, backward);
        log(&format!("stipple: media notification button {command:?}"));
        crate::platform::media::post(command);
    }
}

/// Post `notification` (again) under the session's id.
fn post(jni: &Jni, context: JObject, notification: JObject) -> Option<()> {
    let manager = super::notify::manager(jni, context)?;
    jni.call_void(
        manager,
        c"notify",
        c"(ILandroid/app/Notification;)V",
        &[JValue { i: NOTIFICATION_ID }, JValue { l: notification }],
    )
}

/// Make the channel, once per process: `stipple-media`, "Media playback",
/// low importance (no sound), no badge. Android 8 and later.
fn ensure_channel(jni: &Jni, context: JObject) -> Option<()> {
    if CHANNEL_MADE.load(Ordering::Acquire) {
        return Some(());
    }
    let manager = super::notify::manager(jni, context)?;
    let id = jni.string(CHANNEL)?;
    let name = jni.string("Media playback")?;
    let channel = jni.new_named(
        c"android/app/NotificationChannel",
        c"(Ljava/lang/String;Ljava/lang/CharSequence;I)V",
        &[
            JValue { l: id },
            JValue { l: name },
            JValue { i: IMPORTANCE_LOW },
        ],
    )?;
    jni.call_void(channel, c"setShowBadge", c"(Z)V", &[JValue { z: 0 }]);
    jni.call_void(
        manager,
        c"createNotificationChannel",
        c"(Landroid/app/NotificationChannel;)V",
        &[JValue { l: channel }],
    )?;
    CHANNEL_MADE.store(true, Ordering::Release);
    Some(())
}

/// A `Notification.Builder` on the media channel, with the app's icon.
fn builder(jni: &Jni, context: JObject, sdk: i32) -> Option<JObject> {
    const SET_INT: &std::ffi::CStr = c"(I)Landroid/app/Notification$Builder;";
    let builder = if sdk >= 26 {
        ensure_channel(jni, context)?;
        let channel = jni.string(CHANNEL)?;
        jni.new_named(
            c"android/app/Notification$Builder",
            c"(Landroid/content/Context;Ljava/lang/String;)V",
            &[JValue { l: context }, JValue { l: channel }],
        )?
    } else {
        let builder = jni.new_named(
            c"android/app/Notification$Builder",
            c"(Landroid/content/Context;)V",
            &[JValue { l: context }],
        )?;
        jni.call_object(
            builder,
            c"setPriority",
            SET_INT,
            &[JValue { i: PRIORITY_LOW }],
        )?;
        builder
    };
    let icon = super::notify::small_icon(jni, context);
    jni.call_object(builder, c"setSmallIcon", SET_INT, &[JValue { i: icon }])?;
    Some(builder)
}

/// The notification for `state`.
fn build(
    jni: &Jni,
    context: JObject,
    sdk: i32,
    session: JObject,
    art: JObject,
    state: &SessionState,
    playing: bool,
) -> Option<JObject> {
    const BUILDER: &str = "Landroid/app/Notification$Builder;";
    let b = builder(jni, context, sdk)?;
    // `b.name(value)`, `arg` the one parameter's type.
    let set = |name: &std::ffi::CStr, arg: &str, value: JValue| -> Option<JObject> {
        let sig = std::ffi::CString::new(format!("({arg}){BUILDER}")).ok()?;
        jni.call_object(b, name, &sig, &[value])
    };
    let meta = &state.metadata;
    let text = |s: &str| jni.string16(s);
    set(
        c"setContentTitle",
        "Ljava/lang/CharSequence;",
        JValue {
            l: text(&meta.title)?,
        },
    )?;
    if let Some(artist) = &meta.artist {
        set(
            c"setContentText",
            "Ljava/lang/CharSequence;",
            JValue { l: text(artist)? },
        )?;
    }
    if let Some(album) = &meta.album {
        set(
            c"setSubText",
            "Ljava/lang/CharSequence;",
            JValue { l: text(album)? },
        )?;
    }
    if !art.is_null() {
        set(
            c"setLargeIcon",
            "Landroid/graphics/Bitmap;",
            JValue { l: art },
        )?;
    }
    set(
        c"setVisibility",
        "I",
        JValue {
            i: VISIBILITY_PUBLIC,
        },
    )?;
    set(c"setShowWhen", "Z", JValue { z: 0 })?;
    set(c"setOnlyAlertOnce", "Z", JValue { z: 1 })?;
    set(
        c"setOngoing",
        "Z",
        JValue {
            z: u8::from(playing),
        },
    )?;
    set(
        c"setCategory",
        "Ljava/lang/String;",
        JValue {
            l: jni.string("transport")?,
        },
    )?;
    if let Some(open) = super::notify::launch_intent(jni, context, None) {
        set(
            c"setContentIntent",
            "Landroid/app/PendingIntent;",
            JValue { l: open },
        )?;
    }
    let (buttons, compact) = media_buttons::buttons(&state.commands, playing);
    for button in buttons {
        let icon = jni
            .static_int(c"android/R$drawable", button.icon())
            .unwrap_or(0);
        let intent = broadcast(jni, context, button.action())?;
        let title = jni.string(button.title())?;
        jni.call_object(
            b,
            c"addAction",
            c"(ILjava/lang/CharSequence;Landroid/app/PendingIntent;)Landroid/app/Notification$Builder;",
            &[JValue { i: icon }, JValue { l: title }, JValue { l: intent }],
        )?;
    }
    let style = jni.new_named(c"android/app/Notification$MediaStyle", c"()V", &[])?;
    let token = jni.call_object(
        session,
        c"getSessionToken",
        c"()Landroid/media/session/MediaSession$Token;",
        &[],
    )?;
    jni.call_object(
        style,
        c"setMediaSession",
        c"(Landroid/media/session/MediaSession$Token;)Landroid/app/Notification$MediaStyle;",
        &[JValue { l: token }],
    )?;
    let compact = jni.int_array_of(&compact)?;
    jni.call_object(
        style,
        c"setShowActionsInCompactView",
        c"([I)Landroid/app/Notification$MediaStyle;",
        &[JValue { l: compact }],
    )?;
    set(
        c"setStyle",
        "Landroid/app/Notification$Style;",
        JValue { l: style },
    )?;
    jni.call_object(b, c"build", c"()Landroid/app/Notification;", &[])
}

/// A `PendingIntent` broadcasting `action` to the app's own package (its
/// run-time receiver).
fn broadcast(jni: &Jni, context: JObject, action: &str) -> Option<JObject> {
    let name = jni.string(action)?;
    let intent = jni.new_named(
        c"android/content/Intent",
        c"(Ljava/lang/String;)V",
        &[JValue { l: name }],
    )?;
    let package = jni.call_object(context, c"getPackageName", c"()Ljava/lang/String;", &[])?;
    jni.call_object(
        intent,
        c"setPackage",
        c"(Ljava/lang/String;)Landroid/content/Intent;",
        &[JValue { l: package }],
    )?;
    jni.call_static_object(
        c"android/app/PendingIntent",
        c"getBroadcast",
        c"(Landroid/content/Context;ILandroid/content/Intent;I)Landroid/app/PendingIntent;",
        &[
            JValue { l: context },
            JValue { i: 0 },
            JValue { l: intent },
            JValue {
                i: super::alarm::PENDING_FLAGS,
            },
        ],
    )
}

/// Hear the notification's buttons, once per process: the run-time receiver
/// for [`media_buttons::ACTIONS`], with the application context, not
/// exported (Android 13 and later have the session's own buttons, and
/// don't need it).
fn register_receiver(jni: &Jni, context: JObject, sdk: i32) {
    if RECEIVER.load(Ordering::Acquire) {
        return;
    }
    let registered = (|| {
        let receiver = jni.new_object(classes::receiver_class()?, c"()V", &[])?;
        let filter = jni.new_named(c"android/content/IntentFilter", c"()V", &[])?;
        for action in media_buttons::ACTIONS {
            let a = jni.string(action)?;
            jni.call_void(
                filter,
                c"addAction",
                c"(Ljava/lang/String;)V",
                &[JValue { l: a }],
            )?;
        }
        // Kept for the process: the registration holds the receiver.
        if sdk >= 33 {
            // Context.RECEIVER_NOT_EXPORTED.
            jni.call_object(
                context,
                c"registerReceiver",
                c"(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;I)Landroid/content/Intent;",
                &[JValue { l: receiver }, JValue { l: filter }, JValue { i: 4 }],
            );
        } else {
            jni.call_object(
                context,
                c"registerReceiver",
                c"(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;",
                &[JValue { l: receiver }, JValue { l: filter }],
            );
        }
        (!jni.failed("registering the media notification's receiver")).then_some(())
    })();
    if registered.is_some() {
        RECEIVER.store(true, Ordering::Release);
    }
}

/// Whether the manifest declares the service, of type `mediaPlayback`, and
/// the app may start it: found once per process, and logged.
fn declared(jni: &Jni, context: JObject, sdk: i32) -> bool {
    match DECLARED.load(Ordering::Acquire) {
        1 => return true,
        2 => return false,
        _ => {}
    }
    let (ok, why) = match service_info(jni, context, sdk) {
        Ok(()) => (true, "declared"),
        Err(why) => (false, why),
    };
    DECLARED.store(if ok { 1 } else { 2 }, Ordering::Release);
    log(&format!("stipple: media playback service: {why}"));
    ok
}

fn service_info(jni: &Jni, context: JObject, sdk: i32) -> Result<(), &'static str> {
    const NONE: &str = "not in the manifest (the notification only)";
    let pm = jni
        .call_object(
            context,
            c"getPackageManager",
            c"()Landroid/content/pm/PackageManager;",
            &[],
        )
        .ok_or(NONE)?;
    let name = jni.string(SERVICE_CLASS).ok_or(NONE)?;
    let component = jni
        .new_named(
            c"android/content/ComponentName",
            c"(Landroid/content/Context;Ljava/lang/String;)V",
            &[JValue { l: context }, JValue { l: name }],
        )
        .ok_or(NONE)?;
    // NameNotFoundException (cleared) when it isn't declared.
    let info = jni
        .call_object(
            pm,
            c"getServiceInfo",
            c"(Landroid/content/ComponentName;I)Landroid/content/pm/ServiceInfo;",
            &[JValue { l: component }, JValue { i: 0 }],
        )
        .ok_or(NONE)?;
    if sdk >= 29 {
        let types = jni
            .call_int(info, c"getForegroundServiceType", c"()I", &[])
            .unwrap_or(0);
        if types & TYPE_MEDIA_PLAYBACK == 0 {
            return Err("declared without foregroundServiceType=\"mediaPlayback\"");
        }
    }
    let holds = |p: &str| super::permission::granted(jni, context, p);
    if sdk >= 28 && !holds("android.permission.FOREGROUND_SERVICE") {
        return Err("no android.permission.FOREGROUND_SERVICE in the manifest");
    }
    if sdk >= 34 && !holds("android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK") {
        return Err("no android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK in the manifest");
    }
    Ok(())
}

/// Ask for the service: `startForegroundService` (`startService` before
/// Android 8). Whether Android took it: from the background on Android 12
/// and later it may refuse (`ForegroundServiceStartNotAllowedException`)
/// unless the app was just in the foreground or a media control asked.
fn start_service(jni: &Jni, context: JObject, sdk: i32) -> bool {
    let started = (|| {
        let intent = jni.new_named(c"android/content/Intent", c"()V", &[])?;
        let name = jni.string(SERVICE_CLASS)?;
        jni.call_object(
            intent,
            c"setClassName",
            c"(Landroid/content/Context;Ljava/lang/String;)Landroid/content/Intent;",
            &[JValue { l: context }, JValue { l: name }],
        )?;
        let method = if sdk >= 26 {
            c"startForegroundService"
        } else {
            c"startService"
        };
        jni.call_object(
            context,
            method,
            c"(Landroid/content/Intent;)Landroid/content/ComponentName;",
            &[JValue { l: intent }],
        )
    })();
    if started.is_some() {
        log("stipple: media playback service starting");
    } else {
        log("stipple: the media playback service didn't start (refused in the background?)");
    }
    started.is_some()
}

/// Take `service` out of the foreground (`how`: keep the notification or
/// remove it) and stop it.
fn leave(jni: &Jni, service: JObject, how: i32) {
    if super::alarm::sdk(jni) >= 24 {
        jni.call_void(service, c"stopForeground", c"(I)V", &[JValue { i: how }]);
    } else {
        // Before Android 7: whether to remove the notification. Kept, it
        // stays as the app posted it last.
        let remove = u8::from(how == STOP_FOREGROUND_REMOVE);
        jni.call_void(service, c"stopForeground", c"(Z)V", &[JValue { z: remove }]);
    }
    jni.call_void(service, c"stopSelf", c"()V", &[]);
    log("stipple: media playback service stopping");
}

// ---- The service's natives ----------------------------------------------------

/// `org.stipple.android.MediaPlayback.onStartCommand`: into the foreground
/// with the session's notification, at once (Android ends an app whose
/// service started with `startForegroundService` doesn't), then out again
/// if the session stopped playing meanwhile. Not started again after the
/// process dies. On the main thread.
///
/// # Safety
/// Called by the VM, with a valid `env` and references.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_stipple_android_MediaPlayback_onStartCommand(
    env: Env,
    this: JObject,
    _intent: JObject,
    _flags: i32,
    _start_id: i32,
) -> i32 {
    super::java::entered(env);
    unsafe {
        jni::in_native(env, |jni| {
            let sdk = super::alarm::sdk(jni);
            let mut shown = shown();
            if shown.service != 0 && !jni.same(shown.service as JObject, this) {
                jni.delete_global(shown.service as JObject);
                shown.service = 0;
            }
            if shown.service == 0 {
                shown.service = jni.global(this) as usize;
            }
            // The session's notification; a bare one on its channel if the
            // session ended meanwhile.
            let fallback = || -> Option<JObject> {
                let builder = builder(jni, this, sdk)?;
                jni.call_object(builder, c"build", c"()Landroid/app/Notification;", &[])
            };
            let notification = match shown.notification {
                0 => fallback(),
                n => Some(n as JObject),
            };
            let foreground = notification.and_then(|n| {
                let id = JValue { i: NOTIFICATION_ID };
                if sdk >= 29 {
                    jni.call_void(
                        this,
                        c"startForeground",
                        c"(ILandroid/app/Notification;I)V",
                        &[
                            id,
                            JValue { l: n },
                            JValue {
                                i: TYPE_MEDIA_PLAYBACK,
                            },
                        ],
                    )
                } else {
                    jni.call_void(
                        this,
                        c"startForeground",
                        c"(ILandroid/app/Notification;)V",
                        &[id, JValue { l: n }],
                    )
                }
            });
            if foreground.is_some() {
                log("stipple: media playback service in the foreground");
            } else {
                log("stipple: the media playback service couldn't enter the foreground");
            }
            if !shown.wanted || foreground.is_none() {
                let how = if shown.notification == 0 {
                    STOP_FOREGROUND_REMOVE
                } else {
                    STOP_FOREGROUND_DETACH
                };
                leave(jni, this, how);
                shown.requested = false;
            }
            Some(())
        });
    }
    START_NOT_STICKY
}

/// `org.stipple.android.MediaPlayback.onBind`: nothing binds to it.
///
/// # Safety
/// Called by the VM.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_stipple_android_MediaPlayback_onBind(
    env: Env,
    _this: JObject,
    _intent: JObject,
) -> JObject {
    super::java::entered(env);
    std::ptr::null_mut()
}

/// `org.stipple.android.MediaPlayback.onDestroy`: forget the service.
///
/// # Safety
/// Called by the VM, with a valid `env` and references.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn Java_org_stipple_android_MediaPlayback_onDestroy(env: Env, this: JObject) {
    super::java::entered(env);
    unsafe {
        jni::in_native(env, |jni| {
            let mut shown = shown();
            if shown.service != 0 && jni.same(shown.service as JObject, this) {
                jni.delete_global(shown.service as JObject);
                shown.service = 0;
                shown.requested = false;
            }
            log("stipple: media playback service stopped");
            Some(())
        });
    }
}
