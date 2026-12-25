//! Stipple on the web: an ordinary [`App`], made a web app by
//! [`stipple::web_app!`]. The library provides the exports, and
//! `web/stipple.js` (in the repository) the page side; no `wasm-bindgen`.
//!
//! It shows what the web backend does: a click counter, a spinner that turns
//! (driven by `requestAnimationFrame`) while a timer "loads" data, a repeating
//! timer, a text editor with clipboard support (and input methods), opening
//! and saving a file, and a checkbox. Its theme follows the page's
//! `prefers-color-scheme`, and screen readers see it through the ARIA overlay
//! `web/stipple.js` keeps (the notes' caption, rich text, as markup: a link,
//! a highlight, a language).
//!
//! A theme change (the page's color scheme flipping) cross-fades, and snaps
//! under `prefers-reduced-motion: reduce`.
//!
//! The counter has a context menu (right-click, or a long press on a touch
//! screen) that adds ten.
//!
//! The click count and the checkbox survive a reload of the tab
//! (`App::save_state`, kept in `sessionStorage`).
//!
//! `index.html#selftest` drives it with scripted DOM events and reports what
//! it saw (see the page); `index.html#restore` clicks, reloads and checks the
//! count came back; `index.html#emoji` hands the app an emoji font as its
//! font's fallback and checks the emoji sequences `fontdemo --emoji` checks
//! on desktops through them ([`webdemo_emoji_check`]). CI runs these in
//! headless Chrome. The page reads the state through [`webdemo_probe`].

// The crate's false positive on Android (see `src/lib.rs`).
#![cfg_attr(target_os = "android", allow(clippy::missing_const_for_thread_local))]

use std::cell::{Cell, RefCell};

use stipple::platform::dialog::{self, FileDialog};
use stipple::prelude::*;

// The emoji sequences `fontdemo --emoji` checks on desktops, which
// `index.html#emoji` checks through the page's fonts.
#[path = "../fontdemo/emoji_sequences.rs"]
mod emoji_sequences;

#[derive(Debug, Default)]
pub struct State {
    clicks: u32,
    ticks: u32,
    loaded: bool,
    notes: TextInput,
    file: Option<(String, usize)>,
    checked: bool,
}

thread_local! {
    /// Frames built while loading, and after (the selftest's spinner check).
    static FRAMES_LOADING: Cell<u32> = const { Cell::new(0) };
    static FRAMES_IDLE: Cell<u32> = const { Cell::new(0) };
    /// The state, mirrored for [`webdemo_probe`].
    static PROBE: Cell<[u32; 8]> = const { Cell::new([0; 8]) };
    /// The emoji check's report, for [`webdemo_emoji_report`].
    static EMOJI_REPORT: RefCell<String> = const { RefCell::new(String::new()) };
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    let handle = cx.handle();
    let counter = if state.loaded {
        &FRAMES_IDLE
    } else {
        &FRAMES_LOADING
    };
    counter.with(|c| c.set(c.get() + 1));
    PROBE.with(|p| {
        p.set([
            state.clicks,
            state.ticks,
            u32::from(state.loaded),
            state.file.as_ref().map_or(0, |f| f.1 as u32),
            state.notes.text().len() as u32,
            u32::from(theme.is_dark()),
            u32::from(state.checked),
            u32::from(cx.reduced_motion()),
        ])
    });

    let status = if state.loaded {
        label(cx, "Loaded.")
    } else {
        row(vec![spinner(cx), label(cx, "Loading…")]).gap(theme.spacing.sm)
    };
    let notes = text_field(cx, &state.notes, |s| &mut s.notes)
        .width(420.0)
        .height(44.0);
    let open = button(cx, "Open…").on_tap(cx, move |_| {
        let handle = handle.clone();
        dialog::open_file_contents(&FileDialog::new().accept(".txt,text/*"), move |file| {
            if let Some(file) = file {
                let text = String::from_utf8_lossy(&file.bytes).into_owned();
                handle.update(move |s| {
                    s.file = Some((file.name, file.bytes.len()));
                    s.notes = TextInput::from_text(text.lines().next().unwrap_or(""));
                });
            }
        });
    });
    let save = button(cx, "Save").on_tap(cx, |s| {
        let opts = FileDialog::new().file_name("notes.txt");
        dialog::save_file_contents(&opts, s.notes.text().as_bytes());
    });
    let file = match &state.file {
        Some((name, len)) => format!("Opened {name} ({len} bytes)"),
        None => "No file opened".to_string(),
    };
    column(vec![
        text_field_row(cx, notes),
        row(vec![
            button(cx, format!("Clicked {} times", state.clicks))
                .on_tap(cx, |s| s.clicks += 1)
                // Right-click, or a long press on a touch screen.
                .context_menu(
                    cx,
                    Menu::new("").item(MenuItem::new("Add ten", |s: &mut State| s.clicks += 10)),
                ),
            open,
            save,
        ])
        .gap(theme.spacing.sm),
        status,
        label(cx, format!("Ticks: {}", state.ticks)),
        label(cx, file),
        checkbox(cx, "A checkbox", state.checked, |s| s.checked = !s.checked),
    ])
    .gap(theme.spacing.md)
    .padding(Insets::uniform(theme.spacing.lg))
}

fn text_field_row<S>(cx: &Cx<S>, field: Element) -> Element {
    let theme = cx.theme();
    column(vec![label(cx, notes_caption(theme)), field]).gap(theme.spacing.xs)
}

/// "Notes (type, copy, paste):" in runs, which the ARIA overlay writes as
/// markup (the selftest checks it): "Notes" bold, "type" a link, "copy"
/// highlighted, "paste" italic and in British English.
fn notes_caption(theme: &Theme) -> stipple::render::RichText {
    use stipple::render::{RichText, SpanStyle, UnderlineStyle};
    let link = SpanStyle::new()
        .color(theme.palette.primary)
        .underline(UnderlineStyle::Single)
        .link("https://stipple.rs");
    let mark = SpanStyle::new().background(theme.palette.warning.with_alpha(0x60));
    RichText::new()
        .bold("Notes")
        .push(" (")
        .styled("type", link)
        .push(", ")
        .styled("copy", mark)
        .push(", ")
        .styled("paste", SpanStyle::new().italic().language("en-GB"))
        .push("):")
}

/// The app. `web_app!` runs it in the page; natively it renders headless.
pub fn app() -> App<State> {
    let app = App::new(State::default(), view)
        .title("Stipple on the web")
        // The page's prefers-color-scheme, followed as it changes.
        .theme(Theme::native())
        // The count and the box survive a reload of the tab (kept in its
        // sessionStorage): four bytes of count, one of checkbox.
        .save_state(|s| {
            let mut bytes = s.clicks.to_le_bytes().to_vec();
            bytes.push(u8::from(s.checked));
            bytes
        })
        .restore_state(|s, bytes| {
            if let Ok(&[a, b, c, d, checked]) = <&[u8; 5]>::try_from(bytes) {
                s.clicks = u32::from_le_bytes([a, b, c, d]);
                s.checked = checked != 0;
            }
        });
    let handle = app.handle();
    // Pretend to load something for 1.5 s, while the spinner turns.
    handle.after(Duration::from_millis(1500), |s: &mut State| s.loaded = true);
    // Tick twice a second for 2.5 s, then stop (so the app goes idle, and the
    // screenshot CI takes is the same every time).
    let ticker = handle.every(Duration::from_millis(500), |s: &mut State| s.ticks += 1);
    let stop = handle.clone();
    handle.after(Duration::from_millis(2600), move |_: &mut State| {
        stop.cancel(ticker)
    });
    app
}

stipple::web_app!(app);

/// The state for the page's selftest: 0 clicks, 1 timer ticks, 2 loaded, 3 the
/// opened file's size, 4 the notes' length in bytes, 5 frames built while
/// loading, 6 frames built since, 7 whether the theme is dark, 8 whether the
/// checkbox is checked, 9 whether motion is reduced (`prefers-reduced-motion`).
#[unsafe(no_mangle)]
pub extern "C" fn webdemo_probe(what: u32) -> u32 {
    match what {
        5 => FRAMES_LOADING.with(Cell::get),
        6 => FRAMES_IDLE.with(Cell::get),
        7..=9 => PROBE.with(|p| p.get()[what as usize - 2]),
        i => PROBE.with(|p| p.get().get(i as usize).copied().unwrap_or(0)),
    }
}

/// Check the emoji sequences `fontdemo --emoji` checks on desktops
/// (`examples/fontdemo/emoji_sequences.rs`) through the page's fonts, the
/// app's and its fallbacks (`index.html#emoji` hands it an emoji font as
/// one): 1 when each is one emoji wide, in color and one caret step, else
/// 0. The report, a line each, is then at [`webdemo_emoji_report`],
/// [`webdemo_emoji_report_len`] bytes long.
#[unsafe(no_mangle)]
pub extern "C" fn webdemo_emoji_check() -> u32 {
    let mut report = String::new();
    let checked = match Font::system_default() {
        Some(font) => emoji_sequences::check(&font, &emoji_sequences::Rules::STRICT, |line| {
            report.push_str(line);
            report.push('\n');
        }),
        None => Err("the page handed the app no font".into()),
    };
    report.push_str(&match &checked {
        Ok(()) => "emoji ok".to_string(),
        Err(e) => format!("emoji FAILED: {e}"),
    });
    EMOJI_REPORT.with(|r| *r.borrow_mut() = report);
    u32::from(checked.is_ok())
}

/// Where the last [`webdemo_emoji_check`]'s report is, in the module's memory.
#[unsafe(no_mangle)]
pub extern "C" fn webdemo_emoji_report() -> *const u8 {
    EMOJI_REPORT.with(|r| r.borrow().as_ptr())
}

/// The last [`webdemo_emoji_check`]'s report's length in bytes.
#[unsafe(no_mangle)]
pub extern "C" fn webdemo_emoji_report_len() -> u32 {
    EMOJI_REPORT.with(|r| r.borrow().len() as u32)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_and_counts_clicks() {
        let mut app = app().logical_size(Size::new(480.0, 320.0));
        let frame = app.render_once();
        assert_eq!((frame.size().width, frame.size().height), (480, 320));
        assert_eq!(webdemo_probe(0), 0);
    }

    #[test]
    fn the_count_and_the_box_survive_a_reload() {
        let mut app = app();
        assert_eq!(app.saved_state(), Some(vec![0, 0, 0, 0, 0]));
        assert!(app.restore_saved_state(&[7, 0, 0, 0, 1]));
        assert_eq!(app.state().clicks, 7);
        assert!(app.state().checked);
        assert_eq!(app.saved_state(), Some(vec![7, 0, 0, 0, 1]));
        // Bytes from something else are ignored.
        app.restore_saved_state(b"junk");
        assert_eq!(app.state().clicks, 7);
    }
}
