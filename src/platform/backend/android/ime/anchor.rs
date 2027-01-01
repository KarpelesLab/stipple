//! CursorAnchorInfo for the soft keyboard. The window thread supplies
//! layout and content offsets, and the connection thread adds the current
//! editable, so a request between a key and the next paint sees that key.

use super::{Env, JObject, JValue, Jni, editor, hints, request_selection};
use crate::core::ImeGeometry;
use crate::platform::backend::android::{ARect, a11y};
use crate::platform::input_connection::CursorUpdates;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, PartialEq)]
struct Field {
    geometry: Arc<ImeGeometry>,
    content: ARect,
    scale: f64,
}

static FIELD: Mutex<Option<Field>> = Mutex::new(None);
static MONITOR: AtomicBool = AtomicBool::new(false);
static IMMEDIATE: AtomicBool = AtomicBool::new(false);

pub(super) fn reset() {
    MONITOR.store(false, Ordering::Release);
    IMMEDIATE.store(false, Ordering::Release);
}

/// A scroll or a change of layout can move the marker without changing
/// the selection or text.
pub(super) fn sync(geometry: Option<&Arc<ImeGeometry>>, content: ARect, scale: f64) -> bool {
    let new = geometry.map(|g| Field {
        geometry: g.clone(),
        content,
        scale,
    });
    let mut field = FIELD.lock().unwrap_or_else(|e| e.into_inner());
    let changed = *field != new;
    *field = new;
    changed && MONITOR.load(Ordering::Acquire)
}

fn request(mode: i32, filter: i32) -> u8 {
    let Some(update) = CursorUpdates::request(mode, filter) else {
        return 0;
    };
    if (update.immediate || update.monitor)
        && (hints().secure || FIELD.lock().unwrap_or_else(|e| e.into_inner()).is_none())
    {
        return 0;
    }
    MONITOR.store(update.monitor, Ordering::Release);
    IMMEDIATE.store(update.immediate, Ordering::Release);
    if update.immediate {
        request_selection();
    }
    1
}

pub(in crate::platform::backend::android) unsafe extern "C" fn request_updates(
    _env: Env,
    _this: JObject,
    mode: i32,
) -> u8 {
    request(mode, 0)
}

pub(in crate::platform::backend::android) unsafe extern "C" fn request_filtered(
    _env: Env,
    _this: JObject,
    mode: i32,
    filter: i32,
) -> u8 {
    request(mode, filter)
}

pub(super) fn notify(jni: &Jni, imm: JObject, view: JObject) {
    if (IMMEDIATE.swap(false, Ordering::AcqRel) || MONITOR.load(Ordering::Acquire))
        && let Some(data) = info(jni)
    {
        let _ = jni.call_void(
            imm,
            c"updateCursorAnchorInfo",
            c"(Landroid/view/View;Landroid/view/inputmethod/CursorAnchorInfo;)V",
            &[JValue { l: view }, JValue { l: data }],
        );
    }
}

pub(super) fn info(jni: &Jni) -> Option<JObject> {
    if hints().secure {
        return None;
    }
    let field = FIELD.lock().unwrap_or_else(|e| e.into_inner()).clone()?;
    let snapshot = editor().cursor_snapshot(&field.geometry)?;
    let builder = jni.new_named(
        c"android/view/inputmethod/CursorAnchorInfo$Builder",
        c"()V",
        &[],
    )?;
    let (anchor, caret) = snapshot.selection;
    jni.call_object(
        builder,
        c"setSelectionRange",
        c"(II)Landroid/view/inputmethod/CursorAnchorInfo$Builder;",
        &[JValue { i: anchor }, JValue { i: caret }],
    )?;
    if let Some((start, text)) = snapshot.composition {
        jni.call_object(
            builder,
            c"setComposingText",
            c"(ILjava/lang/CharSequence;)Landroid/view/inputmethod/CursorAnchorInfo$Builder;",
            &[
                JValue { i: start },
                JValue {
                    l: jni.string16(&text)?,
                },
            ],
        )?;
    }
    // Marker coordinates are window pixels. The matrix translates to
    // screen pixels, including in split-screen and freeform windows.
    let (ox, oy) = a11y::window_origin(jni)?;
    let matrix = jni.new_named(c"android/graphics/Matrix", c"()V", &[])?;
    jni.call_void(
        matrix,
        c"setTranslate",
        c"(FF)V",
        &[JValue { f: ox as f32 }, JValue { f: oy as f32 }],
    )?;
    jni.call_object(
        builder,
        c"setMatrix",
        c"(Landroid/graphics/Matrix;)Landroid/view/inputmethod/CursorAnchorInfo$Builder;",
        &[JValue { l: matrix }],
    )?;
    let (rect, baseline, rtl) = snapshot.marker;
    let content = field.content;
    let x = (rect.min_x() * field.scale) as f32 + content.left as f32;
    let y = |value: f64| (value * field.scale) as f32 + content.top as f32;
    let (top, bottom) = (y(rect.min_y()), y(rect.max_y()));
    let inside = x >= content.left as f32 && x < content.right as f32;
    let visible = inside && top < content.bottom as f32 && bottom > content.top as f32;
    let hidden = !inside || top < content.top as f32 || bottom > content.bottom as f32;
    let flags = i32::from(visible) | (i32::from(hidden) << 1) | (i32::from(rtl) << 2);
    jni.call_object(
        builder,
        c"setInsertionMarkerLocation",
        c"(FFFFI)Landroid/view/inputmethod/CursorAnchorInfo$Builder;",
        &[
            JValue { f: x },
            JValue { f: top },
            JValue { f: y(baseline) },
            JValue { f: bottom },
            JValue { i: flags },
        ],
    )?;
    jni.call_object(
        builder,
        c"build",
        c"()Landroid/view/inputmethod/CursorAnchorInfo;",
        &[],
    )
}
