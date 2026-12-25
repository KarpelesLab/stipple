//! The emoji sequences an emoji font must draw as one emoji, and the check
//! of them: shared by `fontdemo --emoji` (Linux, macOS, Windows),
//! androiddemo's scripts self-test, touchdemo's iOS self-test and webdemo's
//! `index.html#emoji`, which include this file by its path.
//!
//! Each sequence (a skin tone, a flag, a keycap, ZWJ sequences, a tag flag,
//! a heart with its selector) is measured and drawn after a Latin letter in
//! the font given, the system's default, which loads the system's emoji
//! family for it (on the web, the page's font and its fallbacks). A sequence
//! passes when it is one emoji wide (one glyph, not its parts side by side),
//! drawn in color, and one character to the caret (a click lands before or
//! after it, never inside). The pirate flag is black and some fonts draw
//! families in gray: those two need only be one emoji wide. With
//! [`Rules::STRICT`] (Android, iOS, the web), its ink must also stay within
//! its own box, a quarter emoji either side of its advance at most (a
//! color glyph's paint reaching past its outline shows as a box of color
//! around it).
//!
//! A heart with the text selector (U+FE0E) is reported, not checked: it is
//! drawn in the text's color where a text font has it.

use stipple::prelude::*;
use stipple::render::{Scene, SoftwareRenderer, TextDirection, TextPaint};

/// The size every sequence is drawn and measured at.
pub const SIZE: f64 = 40.0;

/// What a sequence must look like.
#[derive(Clone, Copy)]
pub enum Appearance {
    /// One emoji wide, in color.
    Colored,
    /// One emoji wide: the pirate flag is black and some fonts draw
    /// families in gray.
    Joined,
    /// Width and color reported only (see [`Rules::report_only`]).
    Report,
}

use Appearance::{Colored, Joined, Report};

pub const FAMILY: &str = "\u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467}\u{200D}\u{1F466}";
pub const JAPAN: &str = "\u{1F1EF}\u{1F1F5}";
pub const ENGLAND: &str = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";

/// Each sequence: its name in the report, its text, what it must look like.
pub const SEQUENCES: &[(&str, &str, Appearance)] = &[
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
    ("family", FAMILY, Joined),
    ("pirate flag", "\u{1F3F4}\u{200D}\u{2620}\u{FE0F}", Joined),
];

/// How strictly the sequences are checked.
pub struct Rules {
    /// Sequences whose width and color are reported only: they must still
    /// draw and take one caret step. (Windows' Segoe UI Emoji lacks
    /// country flags, and its family measures wider.)
    pub report_only: &'static [&'static str],
    /// The tag flag must draw differently from a plain black flag, as a
    /// font with England's flag draws it.
    pub tag_flag: bool,
    /// Each sequence's ink must stay within its box, which its line then
    /// reports.
    pub in_box: bool,
}

impl Rules {
    /// Every sequence as one colored emoji inside its box, England's flag
    /// its own.
    // (fontdemo has rules of its own.)
    #[allow(dead_code)]
    pub const STRICT: Rules = Rules {
        report_only: &[],
        tag_flag: true,
        in_box: true,
    };
}

/// The caret positions a click anywhere along `a{seq}b` can give, and
/// those it must: around the sequence, when it is one character to the
/// caret.
pub fn caret_stops(font: &Font, seq: &str) -> (Vec<usize>, Vec<usize>) {
    let text = format!("a{seq}b");
    let layout = font.layout(&text, SIZE, TextDirection::Ltr, None);
    let mut stops: Vec<usize> = (0..=(layout.size().width as usize + 4) * 2)
        .map(|x| layout.index_at(Point::new(x as f64 / 2.0, SIZE / 2.0)))
        .collect();
    stops.dedup();
    (stops, vec![0, 1, 1 + seq.len(), text.len()])
}

/// Ink on the white background, how much of it is saturated, and the
/// columns it spans.
fn ink(pm: &Pixmap) -> (usize, usize, Option<(u32, u32)>) {
    let size = pm.size();
    let (mut marked, mut colored, mut span) = (0, 0, None::<(u32, u32)>);
    for y in 0..size.height {
        for x in 0..size.width {
            let [r, g, b, _] = pm.pixel(x, y).unwrap();
            let (hi, lo) = (r.max(g).max(b), r.min(g).min(b));
            marked += usize::from(lo < 250);
            colored += usize::from(hi - lo > 24);
            if lo < 250 {
                span = Some(span.map_or((x, x), |(a, b)| (a.min(x), b.max(x))));
            }
        }
    }
    (marked, colored, span)
}

/// Where text drawn by [`draw`] starts.
const PEN: f64 = 4.0;

/// `text` drawn in black at [`SIZE`] on white, `width` wide.
pub fn draw(font: &Font, text: &str, width: f64) -> Pixmap {
    let mut scene = Scene::new(Size::new(width, SIZE * 1.6));
    scene.fill_text(
        text,
        Point::new(PEN, 4.0),
        &TextPaint::new(font, SIZE, Color::BLACK),
    );
    SoftwareRenderer::new()
        .background(Color::WHITE)
        .render(scene, ScaleFactor::IDENTITY)
}

/// Check every sequence through `font`, handing `line` a line for each
/// (and one for the text heart, reported only).
pub fn check(font: &Font, rules: &Rules, mut line: impl FnMut(&str)) -> Result<(), String> {
    let one = font.measure("\u{1F600}", SIZE).width;
    let letter = font.measure("a", SIZE).width;
    let mut failed = Vec::new();
    for &(name, seq, appearance) in SEQUENCES {
        let width = font.measure(&format!("a{seq}"), SIZE).width - letter;
        let appearance = if rules.report_only.contains(&seq) {
            Report
        } else {
            appearance
        };
        let pm = draw(font, seq, SIZE * 3.0);
        let (marked, color, span) = ink(&pm);
        // An unsupported tag flag can still be a single, colored glyph.
        let plain_flag = seq == ENGLAND && pm == draw(font, "\u{1F3F4}", SIZE * 3.0);
        if plain_flag {
            line("England: same image as a plain black flag");
        }
        let single = (width - one).abs() < one * 0.25;
        let expected = match appearance {
            Colored => single && color > 100 && !(rules.tag_flag && plain_flag),
            Joined => single,
            Report => true,
        };
        let note = if matches!(appearance, Report) {
            " (width and color reported only)"
        } else {
            ""
        };
        // Its box: its advance, and a quarter emoji either side.
        let (left, right) = (PEN - one * 0.25, PEN + width + one * 0.25);
        let in_box = span.is_none_or(|(x0, x1)| x0 as f64 >= left && x1 as f64 + 1.0 <= right);
        let extent = match (rules.in_box, span) {
            (false, _) => String::new(),
            (true, Some((x0, x1))) => {
                format!(", ink x {x0}..{} (its box {left:.0}..{right:.0})", x1 + 1)
            }
            (true, None) => ", no ink".into(),
        };
        let (stops, want) = caret_stops(font, seq);
        line(&format!(
            "{name}: {width:.1} wide (one emoji {one:.1}), {color} colored pixels ({marked} inked){note}{extent}, caret stops {stops:?}"
        ));
        // Even a sequence drawn as its parts must be visible and have
        // just one caret step.
        if width <= 0.0 || marked == 0 || !expected || stops != want || (rules.in_box && !in_box) {
            failed.push(name);
        }
    }
    // The text selector: the heart as a text font draws it, in the text's
    // color (black here), where one has it. Reported only.
    let text_heart = "\u{2764}\u{FE0E}";
    line(&format!(
        "text heart (U+FE0E): {:.1} wide, {} colored pixels",
        font.measure(&format!("a{text_heart}"), SIZE).width - letter,
        ink(&draw(font, text_heart, SIZE * 3.0)).1
    ));
    if one < SIZE * 0.5 {
        return Err(format!("the plain emoji is only {one:.1} wide"));
    }
    if !failed.is_empty() {
        return Err(format!("appearance or caret check failed: {failed:?}"));
    }
    Ok(())
}
