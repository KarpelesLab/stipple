//! The input method's side of a text field: the host view's
//! `onCreateInputConnection`, and the `InputConnection` it returns, whose
//! methods (native, see [`classes`](super::classes)) run on the main thread.
//!
//! The editable they read and edit is an [`Editor`], shared with the UI
//! thread: its edits go to the field as [`Event::Ime`] (through the command
//! queue), and the field's state comes back through [`Window::set_ime`]
//! (`sync`), after which the input method hears of selection moves
//! (`updateSelection`) and of changes it didn't make (`restartInput`). Key
//! events an input method sends (`sendKeyEvent`, Backspace and Enter on most
//! keyboards) stay with `BaseInputConnection`, which posts them to the
//! window's input queue like any key.
//!
//! [`Window::set_ime`]: crate::platform::Window::set_ime

use std::cell::Cell;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use super::classes;
use super::jni::{self, Env, JObject, JValue, Jni};
use super::{Command, log, post_command};
use crate::platform::InputHints;
use crate::platform::event::{ButtonState, Event, KeyCode, Modifiers};
use crate::platform::input_connection::{Editor, Sync};
use crate::platform::input_hints::android;
use crate::platform::window::ImeState;

pub(super) mod anchor;

static EDITOR: Mutex<Editor> = Mutex::new(Editor::EMPTY);

thread_local! {
    // InputConnection callbacks and IMM notifications run on the main thread.
    static BATCH_DEPTH: Cell<u32> = const { Cell::new(0) };
    // A monitoring keyboard supplies a token and an approximate window
    // length. A new connection must not inherit a previous field's token.
    static EXTRACT_MONITOR: Cell<Option<(i32, i32)>> = const { Cell::new(None) };
}

/// Whether a text input has focus, so the keyboard should show and the view
/// is a text editor.
static TEXT_INPUT: AtomicBool = AtomicBool::new(false);

fn editor() -> std::sync::MutexGuard<'static, Editor> {
    EDITOR.lock().unwrap_or_else(|e| e.into_inner())
}

/// The focused field's keyboard hints, from `Window::set_input_hints`.
static HINTS: Mutex<InputHints> = Mutex::new(InputHints {
    kind: crate::platform::InputKind::Text,
    autocapitalize: None,
    autocorrect: None,
    action: None,
    autofill: None,
    multiline: false,
    secure: false,
});

fn hints() -> InputHints {
    *HINTS.lock().unwrap_or_else(|e| e.into_inner())
}

// EditorInfo's action codes (the rest are in `input_hints::android`).
const IME_ACTION_NEXT: i32 = android::IME_ACTION_NEXT;
const IME_ACTION_PREVIOUS: i32 = 7;

// ---- The UI thread's side ------------------------------------------------------

/// The field's state changed (see [`Editor::sync`]): what to tell the input
/// method.
pub(super) fn sync(state: Option<&ImeState>, content: super::ARect, scale: f64) -> Sync {
    let moved = anchor::sync(state.and_then(|s| s.geometry.as_ref()), content, scale);
    let change = editor().sync(state);
    if change == Sync::Unchanged && moved {
        Sync::Selection
    } else {
        change
    }
}

/// The focused field's keyboard hints. Returns whether they changed.
pub(super) fn set_hints(new: InputHints) -> bool {
    let mut h = HINTS.lock().unwrap_or_else(|e| e.into_inner());
    std::mem::replace(&mut *h, new) != new
}

/// Whether a text input has focus. Returns whether that changed.
pub(super) fn set_text_input(active: bool) -> bool {
    TEXT_INPUT.swap(active, Ordering::AcqRel) != active
}

/// A key is about to reach the field (see [`Editor::key_typed`]): returns
/// the edit that ends a composition first, and has the input method hear of
/// it.
pub(super) fn key_typed() -> Vec<crate::platform::event::Ime> {
    let edits = editor().key_typed();
    if !edits.is_empty() {
        request_selection();
    }
    edits
}

fn request_selection() {
    let current = super::CURRENT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clone();
    if let Some(instance) = current {
        instance.request(|r| {
            r.ime.get_or_insert(Sync::Selection);
        });
    }
}

/// The key has reached the field, including one that moved no caret.
pub(super) fn key_handled() {
    editor().key_handled();
}

/// An edit is about to reach the field.
pub(super) fn handled() {
    editor().handled();
}

// ---- The main thread's side ------------------------------------------------------

fn input_method_manager(jni: &Jni, activity: JObject) -> Option<JObject> {
    let name = jni.string("input_method")?;
    jni.call_object(
        activity,
        c"getSystemService",
        c"(Ljava/lang/String;)Ljava/lang/Object;",
        &[JValue { l: name }],
    )
}

/// Tell the input method what changed in the field (`restartInput` or
/// `updateSelection`). Returns `false` without a host view.
pub(super) fn notify(jni: &Jni, what: Sync) -> bool {
    let host = classes::host();
    let view = host.view.get();
    if view.is_null() {
        return false;
    }
    (|| {
        let imm = input_method_manager(jni, host.activity.get())?;
        match what {
            Sync::Unchanged => Some(()),
            // endBatchEdit will report the final selection and marked span.
            Sync::Selection if BATCH_DEPTH.get() > 0 => Some(()),
            Sync::Restart => {
                EXTRACT_MONITOR.set(None);
                anchor::reset();
                jni.call_void(
                    imm,
                    c"restartInput",
                    c"(Landroid/view/View;)V",
                    &[JValue { l: view }],
                )
            }
            Sync::Selection => {
                anchor::notify(jni, imm, view);
                if let Some((token, hint)) = EXTRACT_MONITOR.get()
                    && let Some(snapshot) = extracted_text(jni, hint)
                {
                    let _ = jni.call_void(
                        imm,
                        c"updateExtractedText",
                        c"(Landroid/view/View;ILandroid/view/inputmethod/ExtractedText;)V",
                        &[
                            JValue { l: view },
                            JValue { i: token },
                            JValue { l: snapshot },
                        ],
                    );
                }
                let (s, e, cs, ce) = {
                    let ed = editor();
                    let (s, e) = ed.selection16();
                    let (cs, ce) = ed.composing16();
                    (s, e, cs, ce)
                };
                jni.call_void(
                    imm,
                    c"updateSelection",
                    c"(Landroid/view/View;IIII)V",
                    &[
                        JValue { l: view },
                        JValue { i: s },
                        JValue { i: e },
                        JValue { i: cs },
                        JValue { i: ce },
                    ],
                )
            }
        }
    })();
    true
}

/// Show or hide the soft keyboard for the host view. Returns `false` without
/// one (the caller falls back to the decor view).
pub(super) fn soft_input(jni: &Jni, show: bool) -> bool {
    let host = classes::host();
    let view = host.view.get();
    if view.is_null() {
        return false;
    }
    (|| {
        let imm = input_method_manager(jni, host.activity.get())?;
        if show {
            jni.call_bool(view, c"requestFocus", c"()Z", &[])?;
            jni.call_bool(
                imm,
                c"showSoftInput",
                c"(Landroid/view/View;I)Z",
                &[JValue { l: view }, JValue { i: 0 }],
            )
        } else {
            let token = jni.call_object(view, c"getWindowToken", c"()Landroid/os/IBinder;", &[])?;
            jni.call_bool(
                imm,
                c"hideSoftInputFromWindow",
                c"(Landroid/os/IBinder;I)Z",
                &[JValue { l: token }, JValue { i: 0 }],
            )
        }
    })()
    .is_some()
}

/// Drive the host view's `InputConnection` from the app, the way an input
/// method would (through the Java objects, so through the natives' binding),
/// and log what the editable reads back. For CI, which has no composing
/// keyboard to type with; needs a focused text field. On a field with an
/// action key, it presses that instead (`performEditorAction`).
pub(super) fn self_test(jni: &Jni) {
    let view = classes::host().view.get();
    let result = (|| {
        let info = jni.new_named(c"android/view/inputmethod/EditorInfo", c"()V", &[])?;
        let ic = jni.call_object(
            view,
            c"onCreateInputConnection",
            c"(Landroid/view/inputmethod/EditorInfo;)Landroid/view/inputmethod/InputConnection;",
            &[JValue { l: info }],
        );
        let Some(ic) = ic else {
            return Some("no connection (no text field has focus)".to_string());
        };
        let input_type = jni.int_field(info, c"inputType")?;
        let ime_options = jni.int_field(info, c"imeOptions")?;
        // A field with an action key: press it, as the keyboard would.
        if hints().action.is_some() {
            let action = ime_options & 0xff;
            jni.call_bool(ic, c"performEditorAction", c"(I)Z", &[JValue { i: action }])?;
            return Some(format!(
                "inputType 0x{input_type:x}, imeOptions 0x{ime_options:x}, action {action}"
            ));
        }
        // Keyboards bracket a sequence of edits, sometimes with nested
        // batches. Only the outermost end should report no batch left.
        let begin = || jni.call_bool(ic, c"beginBatchEdit", c"()Z", &[]);
        let end = || jni.call_bool(ic, c"endBatchEdit", c"()Z", &[]);
        if !begin()? || !begin()? {
            return None;
        }
        // The real keyboard can still be marking a word typed via key
        // events. Reproduce Gboard's late mark on "Stippl" with the
        // caret already after "Stipple", even on a fast emulator.
        if before(jni, ic)? == "Stipple"
            && !jni.call_bool(
                ic,
                c"setComposingRegion",
                c"(II)Z",
                &[JValue { i: 0 }, JValue { i: 6 }],
            )?
        {
            return None;
        }
        // We are taking over from that keyboard. Finish its mark before
        // starting an independent composition at the current caret.
        if !jni.call_bool(ic, c"finishComposingText", c"()Z", &[])? {
            return None;
        }
        let text = |s: &str| jni.string16(s);
        let seq = c"(Ljava/lang/CharSequence;I)Z";
        jni.call_bool(
            ic,
            c"setComposingText",
            seq,
            &[JValue { l: text("にほ")? }, JValue { i: 1 }],
        )?;
        let composing = before(jni, ic)?;
        // Select the last kana inside the preedit, then return to its
        // end. The committing keyboard must still replace both kana.
        let mark_end = editor().composing16().1;
        let select = |a, b| {
            jni.call_bool(
                ic,
                c"setSelection",
                c"(II)Z",
                &[JValue { i: a }, JValue { i: b }],
            )
        };
        if !select(mark_end, mark_end - 1)? {
            return None;
        }
        let request = jni.new_named(
            c"android/view/inputmethod/ExtractedTextRequest",
            c"()V",
            &[],
        )?;
        jni.set_int_field(request, c"hintMaxChars", 2)?;
        let snapshot = jni.call_object(
            ic,
            c"getExtractedText",
            c"(Landroid/view/inputmethod/ExtractedTextRequest;I)Landroid/view/inputmethod/ExtractedText;",
            &[JValue { l: request }, JValue { i: 0 }],
        )?;
        if jni.char_sequence(jni.object_field(snapshot, c"text", c"Ljava/lang/CharSequence;")?)?
            != "にほ"
            || jni.int_field(snapshot, c"selectionStart")? != 2
            || jni.int_field(snapshot, c"selectionEnd")? != 1
            || jni.int_field(snapshot, c"startOffset")? != mark_end - 2
        {
            return None;
        }
        // Read a marker for the selection while our batch is still
        // open. The field's next frame has not landed yet.
        if !jni.call_bool(ic, c"requestCursorUpdates", c"(I)Z", &[JValue { i: 1 }])?
            || !jni.call_bool(
                ic,
                c"requestCursorUpdates",
                c"(II)Z",
                &[JValue { i: 1 }, JValue { i: 16 }],
            )?
        {
            return None;
        }
        let marker = anchor::info(jni)?;
        let top = jni.call_float(marker, c"getInsertionMarkerTop", c"()F", &[])?;
        let bottom = jni.call_float(marker, c"getInsertionMarkerBottom", c"()F", &[])?;
        let baseline = jni.call_float(marker, c"getInsertionMarkerBaseline", c"()F", &[])?;
        if !(top < baseline && baseline <= bottom)
            || jni.call_int(marker, c"getSelectionEnd", c"()I", &[])? != mark_end - 1
            || jni.call_int(marker, c"getComposingTextStart", c"()I", &[])? != mark_end - 2
        {
            return None;
        }
        let kana = jni.call_object(
            ic,
            c"getSelectedText",
            c"(I)Ljava/lang/CharSequence;",
            &[JValue { i: 0 }],
        )?;
        if jni.char_sequence(kana)? != "ほ" || !select(mark_end, mark_end)? {
            return None;
        }
        jni.call_bool(
            ic,
            c"commitText",
            seq,
            &[
                JValue {
                    l: text("日本🎉")?
                },
                JValue { i: 1 },
            ],
        )?;
        let committed = before(jni, ic)?;
        // The emoji is two UTF-16 units.
        jni.call_bool(
            ic,
            c"deleteSurroundingText",
            c"(II)Z",
            &[JValue { i: 2 }, JValue { i: 0 }],
        )?;
        let deleted = before(jni, ic)?;
        if !end()? {
            return None;
        }
        // Select the joined emoji, then delete just the two UTF-16 units
        // after the selection. The next composition replaces the emoji.
        let start = deleted.encode_utf16().count() as i32;
        jni.call_bool(
            ic,
            c"commitText",
            seq,
            &[
                JValue {
                    l: text("👩‍🚒e\u{301}")?,
                },
                JValue { i: 1 },
            ],
        )?;
        if !jni.call_bool(
            ic,
            c"setSelection",
            c"(II)Z",
            &[JValue { i: start }, JValue { i: start + 5 }],
        )? {
            return None;
        }
        let selected = jni.call_object(
            ic,
            c"getSelectedText",
            c"(I)Ljava/lang/CharSequence;",
            &[JValue { i: 0 }],
        )?;
        if jni.char_sequence(selected)? != "👩‍🚒" {
            return None;
        }
        jni.call_bool(
            ic,
            c"deleteSurroundingText",
            c"(II)Z",
            &[JValue { i: 0 }, JValue { i: 2 }],
        )?;
        jni.call_bool(
            ic,
            c"setComposingText",
            seq,
            &[JValue { l: text("!")? }, JValue { i: 1 }],
        )?;
        jni.call_bool(ic, c"finishComposingText", c"()Z", &[])?;
        if end()? {
            return None;
        }
        let finished = before(jni, ic)?;
        Some(format!(
            "inputType 0x{input_type:x}, imeOptions 0x{ime_options:x}, composing {composing:?}, \
             committed {committed:?}, deleted {deleted:?}, finished {finished:?}"
        ))
    })();
    log(&format!(
        "stipple: input connection self-test: {}",
        result.as_deref().unwrap_or("failed")
    ));
}

/// `getTextBeforeCursor(64, 0)`, read back.
fn before(jni: &Jni, ic: JObject) -> Option<String> {
    let s = jni.call_object(
        ic,
        c"getTextBeforeCursor",
        c"(II)Ljava/lang/CharSequence;",
        &[JValue { i: 64 }, JValue { i: 0 }],
    )?;
    jni.char_sequence(s)
}

// ---- The natives ---------------------------------------------------------------------

/// Send the editor's edits to the field.
fn send(events: Vec<crate::platform::event::Ime>) {
    if events.is_empty() {
        return;
    }
    for ime in events {
        post_command(Command::Ime(ime));
    }
    // The editor already mirrors these changes. The field echoing them
    // back won't trigger Sync::Selection, but Android still needs the
    // new caret and composing range to interpret the next keystroke.
    if BATCH_DEPTH.get() == 0 {
        request_selection();
    }
}

/// Press and release `code` with `modifiers`, as the field's key handling
/// takes it.
fn key(code: KeyCode, modifiers: Modifiers) {
    for state in [ButtonState::Pressed, ButtonState::Released] {
        post_command(Command::Deliver(Event::Key {
            code,
            state,
            modifiers,
        }));
    }
}

fn boolean(b: bool) -> u8 {
    u8::from(b)
}

pub(super) unsafe extern "C" fn on_check_is_text_editor(_env: Env, _this: JObject) -> u8 {
    boolean(TEXT_INPUT.load(Ordering::Acquire))
}

pub(super) unsafe extern "C" fn on_create_input_connection(
    env: Env,
    this: JObject,
    info: JObject,
) -> JObject {
    if !TEXT_INPUT.load(Ordering::Acquire) {
        return std::ptr::null_mut();
    }
    unsafe {
        jni::in_native_object(env, |jni| {
            // A password field keeps its text from the input method: no
            // editor state, and a password keyboard that learns nothing.
            let (password, (start, end)) = {
                let ed = editor();
                (!ed.is_focused(), ed.selection16())
            };
            let mut hints = hints();
            hints.secure |= password;
            let input_type = android::input_type(&hints);
            let ime_options = android::ime_options(&hints);
            jni.set_int_field(info, c"inputType", input_type)?;
            jni.set_int_field(info, c"imeOptions", ime_options)?;
            jni.set_int_field(info, c"initialSelStart", start)?;
            jni.set_int_field(info, c"initialSelEnd", end)?;
            let ic = jni.new_object(
                classes::input_class()?,
                c"(Landroid/view/View;Z)V",
                &[JValue { l: this }, JValue { z: 0 }],
            )?;
            BATCH_DEPTH.set(0);
            EXTRACT_MONITOR.set(None);
            anchor::reset();
            log(&format!(
                "stipple: input connection created (inputType 0x{input_type:x}, \
                 imeOptions 0x{ime_options:x}, selection {start}..{end})"
            ));
            Some(ic)
        })
    }
}

/// The text of a `CharSequence` argument.
fn text_of(env: Env, cs: JObject) -> Option<String> {
    unsafe { jni::in_native(env, |jni| jni.char_sequence(cs)) }
}

/// A Java string to return as a `CharSequence`.
fn java_string(env: Env, s: Option<String>) -> JObject {
    unsafe { jni::in_native_object(env, |jni| jni.string16(&s?)) }
}

pub(super) unsafe extern "C" fn begin_batch_edit(_env: Env, _this: JObject) -> u8 {
    BATCH_DEPTH.set(BATCH_DEPTH.get().saturating_add(1));
    1
}

pub(super) unsafe extern "C" fn end_batch_edit(_env: Env, _this: JObject) -> u8 {
    let Some(depth) = BATCH_DEPTH.get().checked_sub(1) else {
        return 0;
    };
    BATCH_DEPTH.set(depth);
    if depth == 0 {
        request_selection();
    }
    // Android asks whether a surrounding batch is still open.
    u8::from(depth != 0)
}

pub(super) unsafe extern "C" fn commit_text(
    env: Env,
    _this: JObject,
    text: JObject,
    cursor: i32,
) -> u8 {
    let text = text_of(env, text).unwrap_or_default();
    send(editor().replace_from_ime(&text, cursor, false));
    1
}

pub(super) unsafe extern "C" fn set_composing_text(
    env: Env,
    _this: JObject,
    text: JObject,
    cursor: i32,
) -> u8 {
    let text = text_of(env, text).unwrap_or_default();
    send(editor().replace_from_ime(&text, cursor, true));
    1
}

pub(super) unsafe extern "C" fn finish_composing_text(_env: Env, _this: JObject) -> u8 {
    send(editor().finish_composing());
    1
}

pub(super) unsafe extern "C" fn delete_surrounding_text(
    _env: Env,
    _this: JObject,
    before: i32,
    after: i32,
) -> u8 {
    send(editor().delete_surrounding(before.max(0) as usize, after.max(0) as usize));
    1
}

pub(super) unsafe extern "C" fn delete_surrounding_text_in_code_points(
    _env: Env,
    _this: JObject,
    before: i32,
    after: i32,
) -> u8 {
    send(editor().delete_surrounding_chars(before.max(0) as usize, after.max(0) as usize));
    1
}

pub(super) unsafe extern "C" fn set_composing_region(
    _env: Env,
    _this: JObject,
    start: i32,
    end: i32,
) -> u8 {
    let (edits, applied) =
        editor().set_composing_region(start.max(0) as usize, end.max(0) as usize);
    send(edits);
    u8::from(applied)
}

pub(super) unsafe extern "C" fn set_selection(
    _env: Env,
    _this: JObject,
    start: i32,
    end: i32,
) -> u8 {
    let Some(edits) = editor().set_selection(start.max(0) as usize, end.max(0) as usize) else {
        return 0;
    };
    send(edits);
    1
}

/// A complete (non-incremental), plain-text window around the selection.
fn extracted_text(jni: &Jni, hint: i32) -> Option<JObject> {
    let hints = hints();
    if hints.secure || !TEXT_INPUT.load(Ordering::Acquire) {
        return None;
    }
    let snapshot = editor().extracted(hint)?;
    let out = jni.new_named(c"android/view/inputmethod/ExtractedText", c"()V", &[])?;
    jni.set_text_field(out, c"text", &snapshot.text)?;
    jni.set_int_field(out, c"startOffset", snapshot.start)?;
    jni.set_int_field(out, c"partialStartOffset", -1)?;
    jni.set_int_field(out, c"partialEndOffset", -1)?;
    jni.set_int_field(out, c"selectionStart", snapshot.anchor)?;
    jni.set_int_field(out, c"selectionEnd", snapshot.caret)?;
    // ExtractedText.FLAG_SINGLE_LINE
    jni.set_int_field(out, c"flags", i32::from(!hints.multiline))?;
    Some(out)
}

pub(super) unsafe extern "C" fn get_extracted_text(
    env: Env,
    _this: JObject,
    request: JObject,
    flags: i32,
) -> JObject {
    if request.is_null() {
        return std::ptr::null_mut();
    }
    // SAFETY: Java invokes this method on the connection's thread with
    // its live JNI environment and an ExtractedTextRequest.
    unsafe {
        jni::in_native_object(env, |jni| {
            let hint = jni.int_field(request, c"hintMaxChars")?;
            let result = extracted_text(jni, hint)?;
            if flags & 1 != 0 {
                // InputConnection.GET_EXTRACTED_TEXT_MONITOR
                EXTRACT_MONITOR.set(Some((jni.int_field(request, c"token")?, hint)));
            }
            Some(result)
        })
    }
}

pub(super) unsafe extern "C" fn get_text_before_cursor(
    env: Env,
    _this: JObject,
    n: i32,
    _flags: i32,
) -> JObject {
    let text = editor().text_before(n.max(0) as usize);
    java_string(env, Some(text))
}

pub(super) unsafe extern "C" fn get_text_after_cursor(
    env: Env,
    _this: JObject,
    n: i32,
    _flags: i32,
) -> JObject {
    let text = editor().text_after(n.max(0) as usize);
    java_string(env, Some(text))
}

pub(super) unsafe extern "C" fn get_selected_text(
    env: Env,
    _this: JObject,
    _flags: i32,
) -> JObject {
    let text = editor().selected();
    java_string(env, text)
}

pub(super) unsafe extern "C" fn get_cursor_caps_mode(_env: Env, _this: JObject, req: i32) -> i32 {
    editor().caps_mode(req)
}

/// The keyboard's action key (Done, Next, ...) as the key it stands for:
/// Enter, which submits the field, and for a field whose action is Next
/// also moves focus on (the App does that). Next on a field that didn't
/// ask for it, and Previous, move focus like Tab and Shift+Tab.
pub(super) unsafe extern "C" fn perform_editor_action(
    _env: Env,
    _this: JObject,
    action: i32,
) -> u8 {
    send(editor().finish_composing());
    let asked = hints().enter() == Some(crate::platform::EnterAction::Next);
    match action {
        IME_ACTION_NEXT if !asked => key(KeyCode::Tab, Modifiers::default()),
        IME_ACTION_PREVIOUS => key(
            KeyCode::Tab,
            Modifiers {
                shift: true,
                ..Modifiers::default()
            },
        ),
        _ => key(KeyCode::Enter, Modifiers::default()),
    }
    1
}

/// The input method's Select all, Cut, Copy and Paste (`android.R.id.*`),
/// as their shortcuts.
pub(super) unsafe extern "C" fn perform_context_menu_action(
    _env: Env,
    _this: JObject,
    id: i32,
) -> u8 {
    let c = match id {
        0x0102_001f => 'a',
        0x0102_0020 => 'x',
        0x0102_0021 => 'c',
        0x0102_0022 => 'v',
        _ => return 0,
    };
    send(editor().finish_composing());
    key(
        KeyCode::Char(c),
        Modifiers {
            ctrl: true,
            ..Modifiers::default()
        },
    );
    1
}
