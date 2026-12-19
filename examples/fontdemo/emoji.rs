//! `--emoji`: emoji sequences drawn through the system's fonts, off screen.
//!
//! Each sequence (a skin tone, a flag, a keycap, ZWJ sequences, a tag flag,
//! a heart with its selector) is measured and drawn after a Latin letter in
//! the system's default font, which loads the system's emoji family for it
//! (Apple Color Emoji's `sbix` and `morx` on macOS, Segoe UI Emoji's `COLR`
//! on Windows, Noto Color Emoji's `CBDT` on Linux). A sequence passes when
//! it is one emoji wide (one glyph, not its parts side by side), drawn in
//! color, and one character to the caret (a click lands before or after it,
//! never inside). Windows' Segoe UI Emoji has no country flags, so they may
//! draw as their letters there.
//!
//! A heart with the text selector (U+FE0E) is reported, not checked: it is
//! drawn in the text's color where a text font has it. `--emoji-sweep FILE`
//! also reports how many sequences of a Unicode `emoji-test.txt` are one
//! emoji wide, and lists those that aren't (newer than the font, mostly).

use stipple::prelude::*;
use stipple::render::{Scene, SoftwareRenderer, TextDirection, TextPaint};

const SIZE: f64 = 40.0;

/// Name, text, whether the system's emoji font may lack it.
const SEQUENCES: &[(&str, &str, bool)] = &[
    ("grinning face", "\u{1F600}", false),
    ("skin tone", "\u{1F44D}\u{1F3FD}", false),
    ("flag", "\u{1F1EF}\u{1F1F5}", cfg!(windows)),
    ("keycap", "1\u{FE0F}\u{20E3}", false),
    ("technologist", "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}", false),
    (
        "couple with heart",
        "\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F468}",
        false,
    ),
    ("rainbow flag", "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}", false),
    (
        "England",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        false,
    ),
    ("heart", "\u{2764}\u{FE0F}", false),
    (
        "people holding hands",
        "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FF}",
        UNVERIFIED,
    ),
    (
        "firefighter",
        "\u{1F9D1}\u{1F3FD}\u{200D}\u{1F692}",
        UNVERIFIED,
    ),
    ("keycap #", "#\u{FE0F}\u{20E3}", UNVERIFIED),
];

/// The newer sequences and the caret's stops are required with Noto Color
/// Emoji and Apple Color Emoji, where they pass. With Segoe UI Emoji they are
/// reported only: CI's Windows image draws the family as its members, and the
/// font has no flags.
const UNVERIFIED: bool = cfg!(target_os = "windows");

/// Joined but not always in color (recent fonts draw families as gray
/// silhouettes, the pirate flag is black): one emoji wide is the check.
const GRAY: &[(&str, &str)] = &[
    (
        "family",
        "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}",
    ),
    ("pirate flag", "\u{1F3F4}\u{200D}\u{2620}\u{FE0F}"),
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

/// Saturated pixels in `pm`: drawn in color, not gray.
fn colored(pm: &Pixmap) -> usize {
    let size = pm.size();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            pm.pixel(x, y).is_some_and(|p| {
                let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
                hi as i32 - lo as i32 > 24
            })
        })
        .count()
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
pub fn check(out: Option<&str>) -> Result<(), String> {
    let font = Font::system_default().ok_or("no system font")?;
    let one = font.measure("\u{1F600}", SIZE).width;
    let letter = font.measure("a", SIZE).width;
    let mut failed = Vec::new();
    for &(name, seq, may_split) in SEQUENCES {
        let width = font.measure(&format!("a{seq}"), SIZE).width - letter;
        let pm = draw(&font, seq, SIZE * 3.0);
        let color = colored(&pm);
        let single = (width - one).abs() < one * 0.25;
        let ok = single && color > 100;
        println!(
            "fontdemo: emoji {name}: {width:.1} wide (one emoji {one:.1}), {color} colored pixels{}",
            if ok { "" } else { " -- SPLIT OR NOT IN COLOR" }
        );
        if !ok && !may_split {
            failed.push(name);
        }
        // One character to the caret, joined by the font or not.
        let (stops, want) = caret_stops(&font, seq);
        if stops != want {
            println!("fontdemo: emoji {name}: caret stops {stops:?}, not {want:?}");
            if !UNVERIFIED {
                failed.push(name);
            }
        }
    }
    for &(name, seq) in GRAY {
        let width = font.measure(&format!("a{seq}"), SIZE).width - letter;
        let single = (width - one).abs() < one * 0.25;
        let (stops, want) = caret_stops(&font, seq);
        println!(
            "fontdemo: emoji {name}: {width:.1} wide (one emoji {one:.1}){}",
            if single { "" } else { " -- SPLIT" }
        );
        if stops != want {
            println!("fontdemo: emoji {name}: caret stops {stops:?}, not {want:?}");
        }
        if (!single || stops != want) && !UNVERIFIED {
            failed.push(name);
        }
    }
    // The text selector: the heart as a text font draws it, in the text's
    // color (black here), where one has it. Reported only.
    let text_heart = "\u{2764}\u{FE0E}";
    println!(
        "fontdemo: emoji text heart (U+FE0E): {:.1} wide, {} colored pixels",
        font.measure(&format!("a{text_heart}"), SIZE).width - letter,
        colored(&draw(&font, text_heart, SIZE * 3.0))
    );
    if let Some(path) = out {
        let strip: String = SEQUENCES.iter().map(|s| s.1).collect::<Vec<_>>().join(" ");
        let pm = draw(&font, &format!("a{strip}"), SIZE * 20.0);
        pm.save_png(path).map_err(|e| e.to_string())?;
    }
    if one < SIZE * 0.5 {
        return Err(format!("the plain emoji is only {one:.1} wide"));
    }
    if !failed.is_empty() {
        return Err(format!("split or not in color: {failed:?}"));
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
