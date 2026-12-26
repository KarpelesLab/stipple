//! Google Play's libraries that come as AARs (In-App Review here, Play Games
//! in [`play_games`](super::play_games)), driven over JNI, and the task
//! listeners they answer through.
//!
//! Stipple can't bundle them: the app adds them to its APK (Gradle, or
//! cargo-stipple's `play-review` and `play-games`; see
//! `docs/game-services.md`). As with the Play Billing Library
//! ([`billing`](super::billing)), their classes are looked up in the app's
//! class loader at run time and called by name, and their asynchronous
//! answers, `Task`s, are heard through an `OnCompleteListener` that is a
//! `java.lang.reflect.Proxy` over the native invocation handler
//! ([`billing::invoke`](super::billing::invoke) hands each `onComplete` to
//! [`completed`]). Both task APIs are read: Google Play services'
//! (`com.google.android.gms.tasks`, In-App Review 2 and Play Games) and the
//! old monolithic Play Core library's (`com.google.android.play.core.tasks`).
//!
//! **In-App Review.** [`request_review`] checks, on the calling thread, that
//! `ReviewManagerFactory` is in the APK; then, on the main thread,
//! `ReviewManagerFactory.create(activity).requestReviewFlow()`, and with its
//! `ReviewInfo`, `launchReviewFlow(activity, info)`. Google Play decides
//! whether the card shows; the flow's end says nothing either way. Without
//! the library it opens the app's Play Store page instead.

use std::ffi::{CString, c_void};
use std::sync::Mutex;

use super::jni::{self, JObject, JValue, Jni};
use super::{classes, log, run_on_main, with_activity};
use crate::platform::review::{ReviewRequest, play_store_urls};

/// The In-App Review library's entry point.
const REVIEW_FACTORY: &str = "com.google.android.play.core.review.ReviewManagerFactory";

/// Which task API a library answers with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tasks {
    /// Google Play services' (`com.google.android.gms.tasks`).
    Gms,
    /// The monolithic Play Core library's (`com.google.android.play.core.tasks`).
    PlayCore,
}

impl Tasks {
    /// The package, as a JNI path.
    fn package(self) -> &'static str {
        match self {
            Tasks::Gms => "com/google/android/gms/tasks",
            Tasks::PlayCore => "com/google/android/play/core/tasks",
        }
    }

    /// The JNI type of its `Task`.
    pub(super) fn task_type(self) -> String {
        format!("L{}/Task;", self.package())
    }
}

/// How a task ended: its result (a local reference, valid during the
/// callback; null for a `Task<Void>`), or its exception's status code (an
/// `ApiException`'s, a `ReviewException`'s) and message.
pub(super) type Outcome = Result<JObject, Failure>;

/// A failed task's exception.
#[derive(Clone, Debug, Default)]
pub(super) struct Failure {
    pub(super) code: Option<i32>,
    pub(super) message: String,
}

type Done = Box<dyn FnOnce(&Jni, Outcome) + Send>;

/// The app's class loader and an instance of the native invocation handler
/// (global references, as addresses), made once.
#[derive(Clone, Copy)]
struct Shared {
    loader: usize,
    handler: usize,
}

static SHARED: Mutex<Option<Shared>> = Mutex::new(None);

/// Listener proxies waiting for their task (global references, as
/// addresses), and what each answers.
static WAITING: Mutex<Vec<(usize, Done)>> = Mutex::new(Vec::new());

/// The loader and the handler, made the first time (on the main thread).
fn shared(jni: &Jni, activity: JObject) -> Option<Shared> {
    let mut s = SHARED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(have) = *s {
        return Some(have);
    }
    let loader = jni.call_object(
        activity,
        c"getClassLoader",
        c"()Ljava/lang/ClassLoader;",
        &[],
    )?;
    let handler = jni.new_object(classes::invoke_class()?, c"()V", &[])?;
    let made = Shared {
        loader: jni.global(loader) as usize,
        handler: jni.global(handler) as usize,
    };
    *s = Some(made);
    Some(made)
}

/// Class `name` (binary: `com.x.Y`) through `loader`; `None` (the
/// `ClassNotFoundException` cleared) when the APK hasn't got it.
fn load_with(jni: &Jni, loader: JObject, name: &str) -> Option<JObject> {
    let jname = jni.string(name)?;
    jni.call_object(
        loader,
        c"loadClass",
        c"(Ljava/lang/String;)Ljava/lang/Class;",
        &[JValue { l: jname }],
    )
}

/// Class `name` of the app's class loader (once [`shared`] ran).
pub(super) fn load(jni: &Jni, activity: JObject, name: &str) -> Option<JObject> {
    let loader = shared(jni, activity)?.loader as JObject;
    load_with(jni, loader, name)
}

/// Whether the APK has class `name`, asked on the calling thread with the
/// current activity's class loader. `None` without an activity.
pub(super) fn has_class(name: &str) -> Option<bool> {
    with_activity(|a| unsafe {
        jni::with_env(a.vm, |jni| {
            let loader = jni.call_object(
                a.clazz,
                c"getClassLoader",
                c"()Ljava/lang/ClassLoader;",
                &[],
            )?;
            Some(load_with(jni, loader, name).is_some())
        })
    })
}

/// `CallStaticVoidMethodA`'s slot in the JNI function table.
const CALL_STATIC_VOID_METHOD_A: usize = 143;

/// Call static method `name` of signature `sig` (returning `void`) on
/// `class` (a class object). `None` if it isn't there or threw.
pub(super) fn call_static_void_on(
    jni: &Jni,
    class: JObject,
    name: &std::ffi::CStr,
    sig: &std::ffi::CStr,
    args: &[JValue],
) -> Option<()> {
    let m = jni.static_method(class, name, sig)?;
    unsafe {
        let f: unsafe extern "C" fn(jni::Env, JObject, *mut c_void, *const JValue) =
            std::mem::transmute(jni.f(CALL_STATIC_VOID_METHOD_A));
        f(jni.0, class, m, args.as_ptr());
    }
    (!jni.failed("a static call")).then_some(())
}

/// Hear `task` end: `done` runs once, on the main thread, with how it
/// ended. `None` if the listener couldn't be added (`done` is dropped).
pub(super) fn listen(
    jni: &Jni,
    activity: JObject,
    task: JObject,
    tasks: Tasks,
    done: impl FnOnce(&Jni, Outcome) + Send + 'static,
) -> Option<()> {
    let s = shared(jni, activity)?;
    let pkg = tasks.package();
    let sig = CString::new(format!("(L{pkg}/OnCompleteListener;)L{pkg}/Task;")).ok()?;
    let iface = load_with(
        jni,
        s.loader as JObject,
        &format!("{}.OnCompleteListener", tasks.package().replace('/', ".")),
    )?;
    let class_class = jni.find_class(c"java/lang/Class")?;
    let ifaces = jni.object_array(class_class, &[iface])?;
    let proxy = jni.call_static_object(
        c"java/lang/reflect/Proxy",
        c"newProxyInstance",
        c"(Ljava/lang/ClassLoader;[Ljava/lang/Class;Ljava/lang/reflect/InvocationHandler;)Ljava/lang/Object;",
        &[
            JValue {
                l: s.loader as JObject,
            },
            JValue { l: ifaces },
            JValue {
                l: s.handler as JObject,
            },
        ],
    )?;
    let global = jni.global(proxy) as usize;
    WAITING
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .push((global, Box::new(done)));
    if jni
        .call_object(task, c"addOnCompleteListener", &sig, &[JValue { l: proxy }])
        .is_none()
    {
        jni.failed("addOnCompleteListener");
        let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        waiting.retain(|(g, _)| *g != global);
        drop(waiting);
        jni.delete_global(global as JObject);
        return None;
    }
    Some(())
}

/// `OnCompleteListener.onComplete(task)` on one of [`listen`]'s proxies
/// (from the invocation handler, on the main thread).
pub(super) fn completed(jni: &Jni, proxy: JObject, task: JObject) {
    let found = {
        let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        waiting
            .iter()
            .position(|(g, _)| jni.same(*g as JObject, proxy))
            .map(|at| waiting.remove(at))
    };
    let Some((global, done)) = found else {
        return;
    };
    jni.delete_global(global as JObject);
    let outcome = if task.is_null() {
        Err(Failure::default())
    } else if jni
        .call_bool(task, c"isSuccessful", c"()Z", &[])
        .unwrap_or(false)
    {
        Ok(jni
            .call_object(task, c"getResult", c"()Ljava/lang/Object;", &[])
            .unwrap_or(std::ptr::null_mut()))
    } else {
        Err(failure(jni, task))
    };
    done(jni, outcome);
}

/// What a failed (or cancelled) task's exception says.
fn failure(jni: &Jni, task: JObject) -> Failure {
    let Some(e) = jni.call_object(task, c"getException", c"()Ljava/lang/Exception;", &[]) else {
        return Failure {
            code: None,
            message: "cancelled".into(),
        };
    };
    // `ApiException.getStatusCode`; In-App Review's `ReviewException`
    // has `getErrorCode`.
    let code = jni
        .call_int(e, c"getStatusCode", c"()I", &[])
        .or_else(|| jni.call_int(e, c"getErrorCode", c"()I", &[]));
    let message = jni
        .call_object(e, c"getMessage", c"()Ljava/lang/String;", &[])
        .or_else(|| jni.call_object(e, c"toString", c"()Ljava/lang/String;", &[]))
        .and_then(|s| jni.to_rust16(s))
        .unwrap_or_default();
    Failure { code, message }
}

// ---- In-App Review ------------------------------------------------------------

pub(crate) fn request_review() -> ReviewRequest {
    // On the calling thread: whether the library is in the APK, and the
    // package (for the store page otherwise).
    let found = with_activity(|a| unsafe {
        jni::with_env(a.vm, |jni| {
            let loader = jni.call_object(
                a.clazz,
                c"getClassLoader",
                c"()Ljava/lang/ClassLoader;",
                &[],
            )?;
            let has = load_with(jni, loader, REVIEW_FACTORY).is_some();
            let package = jni
                .call_object(a.clazz, c"getPackageName", c"()Ljava/lang/String;", &[])
                .and_then(|s| jni.to_rust16(s))?;
            Some((has, package))
        })
    });
    let Some((has, package)) = found else {
        log("stipple: review: no activity to ask from");
        return ReviewRequest::Unavailable;
    };
    if has {
        let queued = run_on_main(|jni, activity| {
            if start_review(jni, activity).is_none() {
                jni.failed("requestReviewFlow");
                log("stipple: review: the In-App Review flow didn't start");
            }
        });
        if queued {
            return ReviewRequest::Requested;
        }
        log("stipple: review: no activity to ask from");
        return ReviewRequest::Unavailable;
    }
    log(
        "stipple: review: In-App Review isn't in the APK (com.google.android.play:review): \
         opening the app's Play Store page",
    );
    for url in play_store_urls(&package) {
        if super::open_url(&url) {
            return ReviewRequest::StorePage;
        }
    }
    log("stipple: review: nothing opened the Play Store page");
    ReviewRequest::Unavailable
}

/// On the main thread: `ReviewManagerFactory.create(activity).requestReviewFlow()`,
/// then [`launch`] with its `ReviewInfo`.
fn start_review(jni: &Jni, activity: JObject) -> Option<()> {
    let factory = load(jni, activity, REVIEW_FACTORY)?;
    let manager = jni.call_static_object_on(
        factory,
        c"create",
        c"(Landroid/content/Context;)Lcom/google/android/play/core/review/ReviewManager;",
        &[JValue { l: activity }],
    )?;
    let mut found = None;
    for tasks in [Tasks::Gms, Tasks::PlayCore] {
        let sig = CString::new(format!("(){}", tasks.task_type())).ok()?;
        if let Some(task) = jni.call_object(manager, c"requestReviewFlow", &sig, &[]) {
            found = Some((task, tasks));
            break;
        }
    }
    let (task, tasks) = found?;
    let manager = jni.global(manager) as usize;
    let heard = listen(
        jni,
        activity,
        task,
        tasks,
        move |jni, outcome| match outcome {
            Ok(info) if !info.is_null() => {
                let info = jni.global(info) as usize;
                let queued = run_on_main(move |jni, activity| {
                    if launch(jni, activity, manager as JObject, info as JObject, tasks).is_none() {
                        jni.failed("launchReviewFlow");
                        log("stipple: review: launchReviewFlow didn't start");
                    }
                    jni.delete_global(info as JObject);
                    jni.delete_global(manager as JObject);
                });
                if !queued {
                    jni.delete_global(info as JObject);
                    jni.delete_global(manager as JObject);
                }
            }
            Ok(_) => {
                log("stipple: review: requestReviewFlow gave no ReviewInfo");
                jni.delete_global(manager as JObject);
            }
            Err(f) => {
                log(&format!(
                    "stipple: review: requestReviewFlow failed: {} {}",
                    f.code.map_or_else(String::new, |c| c.to_string()),
                    f.message
                ));
                jni.delete_global(manager as JObject);
            }
        },
    );
    if heard.is_none() {
        jni.delete_global(manager as JObject);
    }
    heard
}

/// On the main thread: `manager.launchReviewFlow(activity, info)`.
fn launch(
    jni: &Jni,
    activity: JObject,
    manager: JObject,
    info: JObject,
    tasks: Tasks,
) -> Option<()> {
    let sig = CString::new(format!(
        "(Landroid/app/Activity;Lcom/google/android/play/core/review/ReviewInfo;){}",
        tasks.task_type()
    ))
    .ok()?;
    let task = jni.call_object(
        manager,
        c"launchReviewFlow",
        &sig,
        &[JValue { l: activity }, JValue { l: info }],
    )?;
    log("stipple: review: the In-App Review flow launched");
    listen(jni, activity, task, tasks, |_, outcome| match outcome {
        Ok(_) => log("stipple: review: the In-App Review flow ended"),
        Err(f) => log(&format!(
            "stipple: review: the In-App Review flow failed: {}",
            f.message
        )),
    })
}
