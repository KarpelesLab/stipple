//! `--emoji`: emoji sequences drawn through the system's fonts, off screen.
//!
//! The sequences and their check are `emoji_sequences.rs`'s (which
//! androiddemo, touchdemo on iOS and webdemo share): each is measured and
//! drawn after a Latin letter in the system's default font, which loads the
//! system's emoji family for it (Apple Color Emoji's `sbix` and `morx` on
//! macOS, Segoe UI Emoji's `COLR` on Windows, Noto Color Emoji's `CBDT` on
//! Linux). A sequence passes when it is one emoji wide (one glyph, not its
//! parts side by side), drawn in color, and one character to the caret (a
//! click lands before or after it, never inside). With Segoe UI Emoji the
//! country flag may draw as letters and the family may be wider. Both must
//! still draw and have the same caret stops as on other systems. With
//! `--emoji-strict` (CI on Linux and macOS, and on Windows with Noto Color
//! Emoji available as a fallback) the rules are androiddemo's, touchdemo's
//! and webdemo's: the country flag must be in color, the tag flag must
//! differ from a plain black flag, the family must be one emoji wide, and
//! what each sequence draws must stay within its box and fill an emoji's
//! worth of it (`emoji_sequences.rs`), so a sequence drawn in pieces or
//! inking too little fails.
//!
//! A heart with the text selector (U+FE0E) is reported, not checked: it is
//! drawn in the text's color where a text font has it. `--emoji-sweep FILE`
//! also reports how many sequences of a Unicode `emoji-test.txt` are one
//! emoji wide, and lists those that aren't (newer than the font, mostly).

use crate::emoji_sequences::{self as sequences, FAMILY, JAPAN, Rules, SEQUENCES, SIZE};
use stipple::prelude::*;

/// Run the checks, printing a line per sequence; `out` saves the strip of
/// every sequence there.
pub fn check(out: Option<&str>, strict: bool) -> Result<(), String> {
    let font = Font::system_default().ok_or("no system font")?;
    let lenient = Rules {
        report_only: if cfg!(windows) { &[JAPAN, FAMILY] } else { &[] },
        tag_flag: false,
        in_box: false,
    };
    let rules = if strict { &Rules::STRICT } else { &lenient };
    let checked = sequences::check(&font, rules, |line| println!("fontdemo: emoji {line}"));
    if let Some(path) = out {
        let strip: String = SEQUENCES.iter().map(|s| s.1).collect::<Vec<_>>().join(" ");
        let text = format!("a{strip}");
        let pm = sequences::draw(&font, &text, font.measure(&text, SIZE).width.ceil() + 8.0);
        pm.save_png(path).map_err(|e| e.to_string())?;
    }
    checked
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
        let (stops, want) = sequences::caret_stops(&font, &seq);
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
