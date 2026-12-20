//! `--emoji`: emoji sequences drawn through the system's fonts, off screen.
//!
//! Each sequence (a skin tone, a flag, a keycap, ZWJ sequences, a tag flag,
//! a heart with its selector) is measured and drawn after a Latin letter in
//! the system's default font, which loads the system's emoji family for it
//! (Apple Color Emoji's `sbix` and `morx` on macOS, Segoe UI Emoji's `COLR`
//! on Windows, Noto Color Emoji's `CBDT` on Linux). A sequence passes when
//! it is one emoji wide (one glyph, not its parts side by side), drawn in
//! color, and one character to the caret (a click lands before or after it,
//! never inside). With Segoe UI Emoji the country flag may draw as letters
//! and the family may be wider. Both must still draw and have the same
//! caret stops as on other systems. With `--require-flags` (Windows CI
//! with Noto Color Emoji available as a fallback), the country flag must
//! be in color and the tag flag must differ from a plain black flag.
//!
//! A heart with the text selector (U+FE0E) is reported, not checked: it is
//! drawn in the text's color where a text font has it. `--emoji-sweep FILE`
//! also reports how many sequences of a Unicode `emoji-test.txt` are one
//! emoji wide, and lists those that aren't (newer than the font, mostly).

use stipple::prelude::*;
use stipple::render::{Scene, SoftwareRenderer, TextDirection, TextPaint};

const SIZE: f64 = 40.0;

#[derive(Clone, Copy)]
enum Appearance {
    Colored,
    // The pirate flag is black and some fonts draw families in gray.
    Joined,
    // Segoe UI Emoji lacks country flags, and the family on Windows CI
    // measures wider than the other sequences. Report their appearance.
    Report,
}

use Appearance::{Colored, Joined, Report};

const JAPAN: &str = "\u{1F1EF}\u{1F1F5}";
const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";

const SEQUENCES: &[(&str, &str, Appearance)] = &[
    ("grinning face", "\u{1F600}", Colored),
    ("skin tone", "\u{1F44D}\u{1F3FD}", Colored),
    ("flag", JAPAN, Colored),
    ("keycap", "1\u{FE0F}\u{20E3}", Colored),
    (
        "technologist",
        "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}",
        Colored,
    ),
    (
        "couple with heart",
        "\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F468}",
        Colored,
    ),
    (
        "rainbow flag",
        "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}",
        Colored,
    ),
    ("England", ENGLAND, Colored),
    ("heart", "\u{2764}\u{FE0F}", Colored),
    (
        "people holding hands",
        "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FF}",
        Colored,
    ),
    (
        "firefighter",
        "\u{1F9D1}\u{1F3FD}\u{200D}\u{1F692}",
        Colored,
    ),
    ("keycap #", "#\u{FE0F}\u{20E3}", Colored),
    (
        "family",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
        if cfg!(windows) { Report } else { Joined },
    ),
    ("pirate flag", "\u{1F3F4}\u{200D}\u{2620}\u{FE0F}", Joined),
];

/// The caret positions a click anywhere along `a{seq}b` can give: those
/// around the sequence, when it is one character to the caret.
fn caret_stops(font: &Font, seq: &str) -> (Vec<usize>, Vec<usize>) {
    let text = format!("a{seq}b");
    let layout = font.layout(&text, SIZE, TextDirection::Ltr, None);
    let mut stops: Vec<usize> = (0..=(layout.size().width as usize + 4) * 2)
        .map(|x| layout.index_at(Point::new(x as f64 / 2.0, SIZE / 2.0)))
        .collect();
    stops.dedup();
    (stops, vec![0, 1, 1 + seq.len(), text.len()])
}

/// Ink on the white background, and how much of it is saturated.
fn ink(pm: &Pixmap) -> (usize, usize) {
    let size = pm.size();
    let (mut marked, mut colored) = (0, 0);
    for y in 0..size.height {
        for x in 0..size.width {
            let [r, g, b, _] = pm.pixel(x, y).unwrap();
            let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
            marked += usize::from(lo < 250);
            colored += usize::from(hi - lo > 24);
        }
    }
    (marked, colored)
}

fn draw(font: &Font, text: &str, width: f64) -> Pixmap {
    let mut scene = Scene::new(Size::new(width, SIZE * 1.6));
    scene.fill_text(
        text,
        Point::new(4.0, 4.0),
        &TextPaint::new(font, SIZE, Color::BLACK),
    );
    SoftwareRenderer::new()
        .background(Color::WHITE)
        .render(scene, ScaleFactor::IDENTITY)
}

/// Run the checks, printing a line per sequence; `out` saves the strip of
/// every sequence there.
pub fn check(out: Option<&str>, require_flags: bool) -> Result<(), String> {
    let font = Font::system_default().ok_or("no system font")?;
    let one = font.measure("\u{1F600}", SIZE).width;
    let letter = font.measure("a", SIZE).width;
    let mut failed = Vec::new();
    for &(name, seq, appearance) in SEQUENCES {
        let width = font.measure(&format!("a{seq}"), SIZE).width - letter;
        let appearance = if cfg!(windows) && !require_flags && seq == JAPAN {
            Report
        } else {
            appearance
        };
        let pm = draw(&font, seq, SIZE * 3.0);
        let (marked, color) = ink(&pm);
        // An unsupported tag flag can still be a single, colored glyph.
        if seq == ENGLAND && pm == draw(&font, "\u{1F3F4}", SIZE * 3.0) {
            println!("fontdemo: emoji England: same image as a plain black flag");
            if require_flags {
                failed.push(name);
            }
        }
        let single = (width - one).abs() < one * 0.25;
        let expected = match appearance {
            Colored => single && color > 100,
            Joined => single,
            Report => true,
        };
        let note = if matches!(appearance, Report) {
            " (width and color reported only)"
        } else {
            ""
        };
        let (stops, want) = caret_stops(&font, seq);
        println!(
            "fontdemo: emoji {name}: {width:.1} wide (one emoji {one:.1}), {color} colored pixels ({marked} inked){note}, caret stops {stops:?}"
        );
        // Even a sequence drawn as its parts must be visible and have
        // just one caret step.
        if width <= 0.0 || marked == 0 || !expected || stops != want {
            failed.push(name);
        }
    }
    // The text selector: the heart as a text font draws it, in the text's
    // color (black here), where one has it. Reported only.
    let text_heart = "\u{2764}\u{FE0E}";
    println!(
        "fontdemo: emoji text heart (U+FE0E): {:.1} wide, {} colored pixels",
        font.measure(&format!("a{text_heart}"), SIZE).width - letter,
        ink(&draw(&font, text_heart, SIZE * 3.0)).1
    );
    if let Some(path) = out {
        let strip: String = SEQUENCES.iter().map(|s| s.1).collect::<Vec<_>>().join(" ");
        let text = format!("a{strip}");
        let pm = draw(&font, &text, font.measure(&text, SIZE).width.ceil() + 8.0);
        pm.save_png(path).map_err(|e| e.to_string())?;
    }
    if one < SIZE * 0.5 {
        return Err(format!("the plain emoji is only {one:.1} wide"));
    }
    if !failed.is_empty() {
        return Err(format!("appearance or caret check failed: {failed:?}"));
    }
    Ok(())
}

/// Report how many of the fully-qualified sequences of Unicode's
/// `emoji-test.txt` at `path` are one emoji wide through the system's
/// fonts, and list those that aren't. Nothing fails: a font older than the
/// file lacks its newest sequences.
pub fn sweep(path: &str) -> Result<(), String> {
    let font = Font::system_default().ok_or("no system font")?;
    let data = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let one = font.measure("\u{1F600}", SIZE).width;
    let letter = font.measure("a", SIZE).width;
    let (mut total, mut multi, mut split) = (0, 0, Vec::new());
    for line in data.lines() {
        let Some((points, rest)) = line.split_once(';') else {
            continue;
        };
        if line.starts_with('#') || !rest.trim_start().starts_with("fully-qualified") {
            continue;
        }
        let seq: String = points
            .split_whitespace()
            .filter_map(|h| u32::from_str_radix(h, 16).ok().and_then(char::from_u32))
            .collect();
        total += 1;
        if seq.chars().count() < 2 {
            continue;
        }
        multi += 1;
        let width = font.measure(&format!("a{seq}"), SIZE).width - letter;
        let (stops, want) = caret_stops(&font, &seq);
        if (width - one).abs() >= one * 0.25 || stops != want {
            split.push(format!(
                "{} ({:.1} wide{})",
                rest.split('#').nth(1).unwrap_or(points).trim(),
                width,
                if stops != want { ", caret inside" } else { "" }
            ));
        }
    }
    println!(
        "fontdemo: emoji sweep: {} of {multi} sequences one emoji wide ({total} emoji in {path})",
        multi - split.len()
    );
    for s in &split {
        println!("fontdemo: emoji sweep: split: {s}");
    }
    Ok(())
}
