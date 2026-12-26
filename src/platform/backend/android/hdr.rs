//! HDR output on Android, for an app that asked for it
//! ([`WindowAttributes::hdr`](crate::platform::WindowAttributes::hdr)): how
//! far past SDR white the activity's display shows light, read over JNI on
//! the main thread and kept here for the UI thread's frames.
//!
//! A display that says it is HDR (`Display.isHdr()`, Android 8 and later)
//! takes extended-range frames: the window's color mode is set to
//! `ActivityInfo.COLOR_MODE_HDR` (`Window.setColorMode`) and the GPU
//! renderer draws into a half-float surface in extended sRGB (scRGB, where
//! 1 is SDR white). The headroom it draws at is, on Android 14 and later,
//! the display's HDR/SDR ratio (`Display.getHdrSdrRatio()`, followed with
//! `registerHdrSdrRatioChangedListener`: a change redraws the frame); before,
//! and where the ratio isn't available, the most the display shows over SDR
//! white, from its HDR capabilities' desired peak
//! (`HdrCapabilities.getDesiredMaxLuminance()`) over BT.2408's reference
//! white of 203 cd/m², or [`ASSUMED_HEADROOM`] where it gives none. The
//! sums are in [`headroom`], free of the JVM and tested on every host.

use crate::platform::Headroom;

/// The headroom taken for an HDR display that says nothing of its peak:
/// twice SDR white, which every HDR panel shows.
pub(super) const ASSUMED_HEADROOM: f32 = 2.0;

/// The most headroom taken, whatever a display says (a peak of 10000
/// cd/m² over 203 is about 49).
const MAX_HEADROOM: f32 = 64.0;

/// What a display says of its high dynamic range, as read over JNI.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct DisplayHdr {
    /// The system's API level.
    pub(super) sdk: i32,
    /// `Display.isHdr()` (Android 8 and later).
    pub(super) hdr: bool,
    /// `HdrCapabilities.getDesiredMaxLuminance()`, in cd/m² (0 or less:
    /// not said).
    pub(super) peak_nits: f32,
    /// `Display.getHdrSdrRatio()` where `isHdrSdrRatioAvailable()`
    /// (Android 14 and later): how many times SDR white it shows now.
    pub(super) ratio: Option<f32>,
}

/// How far past SDR white a display of `d` shows light: SDR for one that
/// isn't HDR or a system before Android 8 (which has no HDR color mode for
/// a window); else at most its desired peak over SDR white (or
/// [`ASSUMED_HEADROOM`]), and now its HDR/SDR ratio where the system has
/// one (Android 14), that most where it hasn't.
pub(super) fn headroom(d: DisplayHdr) -> Headroom {
    if !d.hdr || d.sdk < 26 {
        return Headroom::SDR;
    }
    let white = crate::platform::external::hdr::WHITE_NITS;
    let most = if d.peak_nits.is_finite() && d.peak_nits > white {
        d.peak_nits / white
    } else {
        ASSUMED_HEADROOM
    };
    let now = match d.ratio {
        Some(r) if d.sdk >= 34 && r.is_finite() => r.max(1.0),
        _ => most,
    };
    Headroom {
        potential: most.max(now).min(MAX_HEADROOM),
        current: now.min(MAX_HEADROOM),
    }
}

/// What the activity's display said last (an SDR one's until read).
#[cfg(target_os = "android")]
static DISPLAY: std::sync::Mutex<DisplayHdr> = std::sync::Mutex::new(DisplayHdr {
    sdk: 0,
    hdr: false,
    peak_nits: 0.0,
    ratio: None,
});

#[cfg(target_os = "android")]
fn display_hdr() -> std::sync::MutexGuard<'static, DisplayHdr> {
    DISPLAY.lock().unwrap_or_else(|e| e.into_inner())
}

/// The headroom of the activity's display, as last read (see
/// [`Window::headroom`](crate::platform::Window::headroom)).
#[cfg(target_os = "android")]
pub(super) fn current() -> Headroom {
    headroom(*display_hdr())
}

#[cfg(target_os = "android")]
pub(super) use device::{changed, is_listener, read_and_apply};

#[cfg(target_os = "android")]
mod device {
    use super::super::jni::{JObject, JValue, Jni};
    use super::super::{Command, classes, post_command};
    use super::{DisplayHdr, display_hdr};

    /// `ActivityInfo.COLOR_MODE_HDR`.
    const COLOR_MODE_HDR: i32 = 2;

    /// The ratio listener (a `Consumer<Display>` proxy) and the display it
    /// listens to, as global references (0: none).
    static LISTENING: std::sync::Mutex<(usize, usize)> = std::sync::Mutex::new((0, 0));

    fn listening() -> std::sync::MutexGuard<'static, (usize, usize)> {
        LISTENING.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The activity's display.
    fn display(jni: &Jni, activity: JObject, sdk: i32) -> Option<JObject> {
        if sdk >= 30 {
            return jni.call_object(activity, c"getDisplay", c"()Landroid/view/Display;", &[]);
        }
        let wm = jni.call_object(
            activity,
            c"getWindowManager",
            c"()Landroid/view/WindowManager;",
            &[],
        )?;
        jni.call_object(wm, c"getDefaultDisplay", c"()Landroid/view/Display;", &[])
    }

    /// `display`'s HDR/SDR ratio, where the system has one for it (Android
    /// 14).
    fn ratio(jni: &Jni, display: JObject, sdk: i32) -> Option<f32> {
        if sdk < 34 {
            return None;
        }
        jni.call_bool(display, c"isHdrSdrRatioAvailable", c"()Z", &[])?
            .then(|| jni.call_float(display, c"getHdrSdrRatio", c"()F", &[]))
            .flatten()
    }

    /// What `display` says of its high dynamic range.
    fn read(jni: &Jni, display: JObject, sdk: i32) -> DisplayHdr {
        let hdr = sdk >= 26 && jni.call_bool(display, c"isHdr", c"()Z", &[]) == Some(true);
        let peak_nits = if hdr {
            jni.call_object(
                display,
                c"getHdrCapabilities",
                c"()Landroid/view/Display$HdrCapabilities;",
                &[],
            )
            .filter(|c| !c.is_null())
            .and_then(|c| jni.call_float(c, c"getDesiredMaxLuminance", c"()F", &[]))
            .unwrap_or(0.0)
        } else {
            0.0
        };
        DisplayHdr {
            sdk,
            hdr,
            peak_nits,
            ratio: if hdr { ratio(jni, display, sdk) } else { None },
        }
    }

    /// Read the activity's display's HDR; on an HDR display set the window's
    /// color mode to HDR and, on Android 14 and later, follow its HDR/SDR
    /// ratio. The frame is drawn again for what was read. On the main
    /// thread, for an app that asked for HDR output.
    pub(in super::super) fn read_and_apply(jni: &Jni, activity: JObject, sdk: i32) {
        let Some(display) = display(jni, activity, sdk).filter(|d| !d.is_null()) else {
            return;
        };
        let d = read(jni, display, sdk);
        *display_hdr() = d;
        if super::headroom(d).potential > 1.0 {
            if let Some(window) =
                jni.call_object(activity, c"getWindow", c"()Landroid/view/Window;", &[])
            {
                jni.call_void(
                    window,
                    c"setColorMode",
                    c"(I)V",
                    &[JValue { i: COLOR_MODE_HDR }],
                );
            }
            if sdk >= 34 {
                listen(jni, activity, display);
            }
        }
        post_command(Command::RedrawNeeded);
    }

    /// Follow `display`'s HDR/SDR ratio with a `Consumer<Display>` proxy
    /// (its calls reach [`changed`] through the run-time `Invoke` handler),
    /// on the main thread's executor; once per display.
    fn listen(jni: &Jni, activity: JObject, display: JObject) -> Option<()> {
        let (listener, heard) = *listening();
        if heard != 0 && jni.same(heard as JObject, display) {
            return Some(());
        }
        let executor = jni.call_object(
            activity,
            c"getMainExecutor",
            c"()Ljava/util/concurrent/Executor;",
            &[],
        )?;
        let listener = if listener != 0 {
            // Another display now: off the old one (if it got on it).
            if heard != 0 {
                jni.call_void(
                    heard as JObject,
                    c"unregisterHdrSdrRatioChangedListener",
                    c"(Ljava/util/function/Consumer;)V",
                    &[JValue {
                        l: listener as JObject,
                    }],
                );
                jni.delete_global(heard as JObject);
            }
            listener as JObject
        } else {
            let handler = jni.new_object(classes::invoke_class()?, c"()V", &[])?;
            let loader = jni.call_object(
                activity,
                c"getClassLoader",
                c"()Ljava/lang/ClassLoader;",
                &[],
            )?;
            let iface = jni.find_class(c"java/util/function/Consumer")?;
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
            jni.global(proxy)
        };
        *listening() = (listener as usize, 0);
        jni.call_void(
            display,
            c"registerHdrSdrRatioChangedListener",
            c"(Ljava/util/concurrent/Executor;Ljava/util/function/Consumer;)V",
            &[JValue { l: executor }, JValue { l: listener }],
        )?;
        listening().1 = jni.global(display) as usize;
        Some(())
    }

    /// Whether `proxy` is the ratio listener.
    pub(in super::super) fn is_listener(jni: &Jni, proxy: JObject) -> bool {
        let listener = listening().0;
        listener != 0 && jni.same(listener as JObject, proxy)
    }

    /// The listener heard `display`'s HDR/SDR ratio change: keep the new
    /// one and draw the frame again at it. On the main thread.
    pub(in super::super) fn changed(jni: &Jni, display: JObject) {
        let sdk = display_hdr().sdk;
        let now = ratio(jni, display, sdk);
        let moved = {
            let mut d = display_hdr();
            let moved = d.ratio != now;
            d.ratio = now;
            moved
        };
        if moved {
            post_command(Command::RedrawNeeded);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display(sdk: i32, hdr: bool, peak_nits: f32, ratio: Option<f32>) -> DisplayHdr {
        DisplayHdr {
            sdk,
            hdr,
            peak_nits,
            ratio,
        }
    }

    /// A display that isn't HDR, or a system with no HDR color mode for a
    /// window, takes SDR frames.
    #[test]
    fn sdr_displays_and_old_systems_are_sdr() {
        assert_eq!(
            headroom(display(34, false, 1000.0, Some(3.0))),
            Headroom::SDR
        );
        assert_eq!(headroom(display(25, true, 1000.0, None)), Headroom::SDR);
        assert_eq!(headroom(DisplayHdr::default()), Headroom::SDR);
    }

    /// Before Android 14 the headroom is the desired peak over SDR white,
    /// at most and now alike; without a peak, the assumed one.
    #[test]
    fn before_android_14_the_peak_over_sdr_white() {
        let h = headroom(display(29, true, 812.0, None));
        assert!((h.potential - 4.0).abs() < 1e-6, "{h:?}");
        assert_eq!(h.current, h.potential);
        for nits in [0.0, -1.0, 150.0, f32::NAN] {
            let h = headroom(display(33, true, nits, None));
            assert_eq!(h.potential, ASSUMED_HEADROOM, "{nits}");
            assert_eq!(h.current, ASSUMED_HEADROOM, "{nits}");
        }
        // A ratio a system before Android 14 can't have is ignored.
        let h = headroom(display(33, true, 406.0, Some(5.0)));
        assert_eq!((h.potential, h.current), (2.0, 2.0));
    }

    /// On Android 14 and later the headroom now is the HDR/SDR ratio
    /// (1 until HDR content shows), and the most is at least that.
    #[test]
    fn android_14_takes_the_hdr_sdr_ratio() {
        let h = headroom(display(34, true, 1015.0, Some(1.0)));
        assert!((h.potential - 5.0).abs() < 1e-6, "{h:?}");
        assert_eq!(h.current, 1.0);
        let h = headroom(display(35, true, 1015.0, Some(3.25)));
        assert_eq!(h.current, 3.25);
        // A ratio past the stated peak raises the most.
        let h = headroom(display(34, true, 406.0, Some(6.0)));
        assert_eq!((h.potential, h.current), (6.0, 6.0));
        // Under 1, or not a number, as SDR white now.
        assert_eq!(headroom(display(34, true, 1015.0, Some(0.5))).current, 1.0);
        let h = headroom(display(34, true, 1015.0, Some(f32::NAN)));
        assert!((h.current - 5.0).abs() < 1e-6, "{h:?}");
        // No ratio available: the peak's.
        let h = headroom(display(34, true, 0.0, None));
        assert_eq!((h.potential, h.current), (2.0, 2.0));
    }

    /// A display's claims are bounded.
    #[test]
    fn the_headroom_is_bounded() {
        let h = headroom(display(34, true, 1.0e9, Some(1.0e9)));
        assert_eq!((h.potential, h.current), (MAX_HEADROOM, MAX_HEADROOM));
    }
}
