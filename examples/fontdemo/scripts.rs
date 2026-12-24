//! `--scripts`: text in two dozen scripts drawn through the system's fonts,
//! as an app gets them from `Font::system_default()`, off screen; and the
//! widths, positions and line breaks CJK, Thai, Lao and Arabic text needs
//! (issues #108, #109 and #110).
//!
//! - Each script's greeting: every character must be a real glyph, not the
//!   missing-glyph box, the line inked, and no dotted circle (U+25CC) in it,
//!   the placeholder a font draws for a mark it found no letter to sit on
//!   (found by matching the drawing family's own dotted circle against the
//!   line). The line printed for it names the family each letter came from:
//!   the letter is drawn alone through the default font and through each
//!   candidate (the default font's own family, its fallbacks, the system's
//!   family for the script), and the one that draws it alike pixel for pixel
//!   is named.
//! - CJK, in the `cjk` family and through the default font: full-width
//!   punctuation (`。` `、` `「` `」` `：` `（` `）`) measures one em; `す。`
//!   is wider than `す` by about an em (Hiragino Sans kerns す before 。 by a
//!   tenth of one, as HarfBuzz does too); each character of
//!   `の「常時」と、V。シ：9` moves the caret on by about an em (the Latin
//!   ones by something) and is inked inside its own advance, so it isn't
//!   drawn over its neighbor (its ink is what drawing the text up to it adds
//!   to the text before it). `接続しました。接続しました。` wraps at 60 px
//!   into lines that fit, none starting with `。`; U+200B takes no width.
//! - Thai and Lao, through the default font: the vowels and tone marks of
//!   `ที่ น้ำ เข้า ชื่อ ผู้` and `ດີ ນ້ຳ ເຂົ້າ ບໍ່` take no advance and are inked
//!   over their consonant, a tone mark over an upper vowel above it; Thai
//!   breaks a line at U+200B.
//! - Arabic, through the default font: `مرحبا` joins, so it is narrower than
//!   its letters measured alone (their isolated forms) side by side.
//!
//! Which scripts must pass is `--scripts-require all`, `none` or a list of
//! the names in [`SCRIPTS`] (`arabic,hebrew,...`). Without it: all of them on
//! Windows and macOS, which ship a font for each; none elsewhere. A script
//! that isn't required is skipped when no font has it, and otherwise checked
//! and reported, a failure printed without failing the run. The CJK checks
//! go with `japanese`, the Thai, Lao and Arabic ones with their script; the
//! default font's U+200B always. `--scripts-png PATH` saves a picture of it
//! all.
//!
//! Not checked: whether an Indic, Khmer or Myanmar cluster is shaped as a
//! reference shaper would (its parts in the right order, a conjunct formed);
//! the picture shows them.

use stipple::prelude::*;
use stipple::render::{Scene, SoftwareRenderer, TextDirection, TextPaint};

/// Text size things are measured at, as the issues did.
const SIZE: f64 = 16.0;
/// Text size glyphs are drawn at to find where their ink is.
const DRAW: f64 = 40.0;

/// A script: the name `--scripts-require` takes, the generic families its
/// letters fall back to (as `Font::from_family` takes them), and a greeting.
struct Script {
    name: &'static str,
    families: &'static [&'static str],
    text: &'static str,
}

const fn script(
    name: &'static str,
    families: &'static [&'static str],
    text: &'static str,
) -> Script {
    Script {
        name,
        families,
        text,
    }
}

const SCRIPTS: &[Script] = &[
    script("arabic", &["arabic"], "مرحبا بالعالم"),
    script("hebrew", &["hebrew"], "שלום עולם"),
    script("greek", &["sans-serif"], "Γειά σου κόσμε"),
    script("cyrillic", &["sans-serif"], "Привет, мир"),
    script("armenian", &["armenian"], "Բարեւ աշխարհ"),
    script("georgian", &["georgian"], "გამარჯობა"),
    script("ethiopic", &["ethiopic"], "ሰላም ዓለም"),
    script("devanagari", &["devanagari"], "नमस्ते दुनिया"),
    script("bengali", &["bengali"], "নমস্কার"),
    script("gurmukhi", &["gurmukhi"], "ਸਤਿ ਸ੍ਰੀ ਅਕਾਲ"),
    script("gujarati", &["gujarati"], "નમસ્તે"),
    script("tamil", &["tamil"], "வணக்கம்"),
    script("telugu", &["telugu"], "నమస్కారం"),
    script("kannada", &["kannada"], "ನಮಸ್ಕಾರ"),
    script("malayalam", &["malayalam"], "നമസ്കാരം"),
    script("sinhala", &["sinhala"], "ආයුබෝවන්"),
    script("thai", &["thai"], "สวัสดีชาวโลก"),
    script("lao", &["lao"], "ສະບາຍດີ"),
    script("khmer", &["khmer"], "សួស្តី"),
    script("myanmar", &["myanmar"], "မင်္ဂလာပါ"),
    script("japanese", &["cjk"], "こんにちは世界"),
    script("chinese", &["cjk"], "你好世界"),
    script("korean", &["cjk", "korean"], "안녕하세요 세계"),
];

/// Full-width punctuation, each one em wide in a CJK font (#108).
const PUNCTUATION: &str = "。、「」：（）";
/// The line #108 saw drawn over itself.
const CJK_LINE: &str = "の「常時」と、V。シ：9";
/// The text #109 saw never wrap, and the width it wraps to.
const CJK_WRAP: (&str, f64) = ("接続しました。接続しました。", 60.0);
/// The word whose letters must join.
const ARABIC_WORD: &str = "مرحبا";

/// A script written with vowels and tone marks over and under its
/// consonants (#110), and words that have them.
struct Marks {
    script: &'static str,
    words: &'static [&'static str],
    /// A vowel or tone mark drawn on its consonant (taking no advance).
    mark: fn(char) -> bool,
    /// A tone mark.
    tone: fn(char) -> bool,
    /// A vowel over the consonant, which a tone mark goes above.
    upper: fn(char) -> bool,
}

const THAI: Marks = Marks {
    script: "thai",
    words: &["ที่", "น้ำ", "เข้า", "ชื่อ", "ผู้"],
    mark: |c| matches!(c as u32, 0x0E31 | 0x0E34..=0x0E3A | 0x0E47..=0x0E4E),
    tone: |c| matches!(c as u32, 0x0E48..=0x0E4B),
    upper: |c| matches!(c as u32, 0x0E31 | 0x0E34..=0x0E37 | 0x0E47 | 0x0E4D),
};

const LAO: Marks = Marks {
    script: "lao",
    words: &["ດີ", "ນ້ຳ", "ເຂົ້າ", "ບໍ່"],
    mark: |c| matches!(c as u32, 0x0EB1 | 0x0EB4..=0x0EBC | 0x0EC8..=0x0ECD),
    tone: |c| matches!(c as u32, 0x0EC8..=0x0ECB),
    upper: |c| matches!(c as u32, 0x0EB1 | 0x0EB4..=0x0EB7 | 0x0EBB | 0x0ECD),
};

/// Which scripts must pass.
enum Required {
    All,
    Listed(Vec<String>),
}

impl Required {
    /// `--scripts-require`'s value, or this system's default.
    fn parse(arg: Option<&str>) -> Result<Required, String> {
        let Some(arg) = arg else {
            return Ok(if cfg!(any(windows, target_os = "macos")) {
                Required::All
            } else {
                Required::Listed(Vec::new())
            });
        };
        match arg {
            "all" => return Ok(Required::All),
            "none" | "" => return Ok(Required::Listed(Vec::new())),
            _ => {}
        }
        let names: Vec<String> = arg.split(',').map(|s| s.trim().to_string()).collect();
        if let Some(bad) = names
            .iter()
            .find(|n| !SCRIPTS.iter().any(|s| s.name == n.as_str()))
        {
            return Err(format!("--scripts-require: no script named {bad:?}"));
        }
        Ok(Required::Listed(names))
    }

    fn has(&self, name: &str) -> bool {
        match self {
            Required::All => true,
            Required::Listed(names) => names.iter().any(|n| n == name),
        }
    }

    fn describe(&self) -> String {
        match self {
            Required::All => format!("all {} scripts", SCRIPTS.len()),
            Required::Listed(n) if n.is_empty() => {
                "none (a script with a font is checked and reported)".into()
            }
            Required::Listed(n) => format!(
                "{} (any other with a font is checked and reported)",
                n.join(", ")
            ),
        }
    }
}

/// The checks' outcome: what failed that had to pass.
#[derive(Default)]
struct Report {
    failed: Vec<String>,
}

impl Report {
    /// Print a check's line, and keep it as failed if it had to pass.
    fn check(&mut self, what: &str, required: bool, ok: bool, detail: impl AsRef<str>) {
        let verdict = match (ok, required) {
            (true, _) => "ok",
            (false, true) => "FAILED",
            (false, false) => "failed (not required here)",
        };
        println!("fontdemo: {what}: {verdict}: {}", detail.as_ref());
        if !ok && required {
            self.failed.push(what.to_string());
        }
    }
}

/// `text` drawn black at `size`, `x` from the left of a white picture
/// `width` wide, its baseline 1.2 `size` down wherever the font's line puts
/// it (so that two fonts draw the same glyph alike).
fn draw_at(font: &Font, text: &str, size: f64, width: f64, x: f64) -> Pixmap {
    let area = Size::new(width.ceil(), (size * 2.0).ceil());
    let mut scene = Scene::new(area);
    scene.fill_rect(
        Rect::from_xywh(0.0, 0.0, area.width, area.height),
        Color::WHITE,
    );
    scene.fill_text(
        text,
        Point::new(x, size * 1.2 - font.baseline(size)),
        &TextPaint::new(font, size, Color::BLACK),
    );
    SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY)
}

/// [`draw_at`] `size` from the left.
fn draw(font: &Font, text: &str, size: f64, width: f64) -> Pixmap {
    draw_at(font, text, size, width, size)
}

/// The box (left, top, right, bottom, all included) of the pixels where two
/// pictures of the same size differ: the ink a glyph drawn into one of them
/// added.
fn changed(a: &Pixmap, b: &Pixmap) -> Option<(u32, u32, u32, u32)> {
    let size = a.size();
    let mut found: Option<(u32, u32, u32, u32)> = None;
    for y in 0..size.height {
        for x in 0..size.width {
            let p = a.pixel(x, y).unwrap_or([255; 4]);
            let q = b.pixel(x, y).unwrap_or(p);
            if (0..3).any(|i| p[i].abs_diff(q[i]) > 40) {
                found = Some(match found {
                    None => (x, y, x, y),
                    Some((l, t, r, bo)) => (l.min(x), t.min(y), r.max(x), bo.max(y)),
                });
            }
        }
    }
    found
}

/// Dark pixels in `pm`.
fn dark(pm: &Pixmap) -> usize {
    let size = pm.size();
    (0..size.height)
        .flat_map(|y| (0..size.width).map(move |x| (x, y)))
        .filter(|&(x, y)| pm.pixel(x, y).is_some_and(|p| p[0] < 128))
        .count()
}

/// A picture's ink, 0 (white) to 1 (black), row by row.
struct Gray {
    width: usize,
    height: usize,
    ink: Vec<f64>,
}

impl Gray {
    fn of(pm: &Pixmap) -> Gray {
        let size = pm.size();
        let ink = (0..size.height)
            .flat_map(|y| (0..size.width).map(move |x| (x, y)))
            .map(|(x, y)| 1.0 - pm.pixel(x, y).map_or(255, |p| p[0]) as f64 / 255.0)
            .collect();
        Gray {
            width: size.width as usize,
            height: size.height as usize,
            ink,
        }
    }

    fn at(&self, x: usize, y: usize) -> f64 {
        self.ink[y * self.width + x]
    }

    /// The part of the picture inked, and where it is: (left, top).
    fn cropped(&self) -> Option<(Gray, usize, usize)> {
        let inked = |x: usize, y: usize| self.at(x, y) > 0.05;
        let rows: Vec<usize> = (0..self.height)
            .filter(|&y| (0..self.width).any(|x| inked(x, y)))
            .collect();
        let cols: Vec<usize> = (0..self.width)
            .filter(|&x| (0..self.height).any(|y| inked(x, y)))
            .collect();
        let (&top, &bottom, &left, &right) =
            (rows.first()?, rows.last()?, cols.first()?, cols.last()?);
        let (width, height) = (right - left + 1, bottom - top + 1);
        let ink = (top..=bottom)
            .flat_map(|y| (left..=right).map(move |x| (x, y)))
            .map(|(x, y)| self.at(x, y))
            .collect();
        Some((Gray { width, height, ink }, left, top))
    }

    /// How alike `self`'s window at (`x`, `y`) and `pattern` are: their
    /// normalized cross-correlation, 1 for the same picture.
    fn likeness(&self, pattern: &Gray, x: usize, y: usize) -> f64 {
        let n = (pattern.width * pattern.height) as f64;
        let (mut sw, mut sp, mut sww, mut spp, mut swp) = (0.0, 0.0, 0.0, 0.0, 0.0);
        for j in 0..pattern.height {
            for i in 0..pattern.width {
                let (w, p) = (self.at(x + i, y + j), pattern.at(i, j));
                sw += w;
                sp += p;
                sww += w * w;
                spp += p * p;
                swp += w * p;
            }
        }
        let cov = swp - sw * sp / n;
        let var = (sww - sw * sw / n) * (spp - sp * sp / n);
        if var <= 1e-9 { 0.0 } else { cov / var.sqrt() }
    }
}

/// How many dotted circles (U+25CC) are in `text` drawn through `font`:
/// the placeholder a font draws for a mark it finds no letter to sit on.
/// The circle as `family` draws it alone, at four sub-pixel offsets, is
/// looked for along the line at its own height, and counted where it
/// matches (a likeness of 0.9 or more).
fn dotted_circles(font: &Font, family: &Font, text: &str) -> usize {
    const CIRCLE: &str = "\u{25CC}";
    let width = font.measure(text, DRAW).width + DRAW * 3.0;
    let line = Gray::of(&draw(font, text, DRAW, width));
    let patterns: Vec<(Gray, usize)> = [0.0, 0.25, 0.5, 0.75]
        .iter()
        .filter_map(|dx| {
            let alone = draw_at(family, CIRCLE, DRAW, DRAW * 3.0, DRAW + dx);
            Gray::of(&alone).cropped().map(|(g, _, top)| (g, top))
        })
        .collect();
    let mut found: Vec<usize> = Vec::new();
    for (pattern, top) in &patterns {
        let rows = top.saturating_sub(2)..=(top + 2).min(line.height - pattern.height);
        for x in 0..line.width.saturating_sub(pattern.width) {
            let alike = rows.clone().any(|y| line.likeness(pattern, x, y) >= 0.9);
            if alike && !found.iter().any(|&f| f.abs_diff(x) < pattern.width / 2) {
                found.push(x);
            }
        }
    }
    found.len()
}

/// Which of `candidates` draws each of `text`'s letters through `font`, by
/// index, with how many letters each: each letter drawn alone through
/// `font` and through each candidate, and given to the first that draws it
/// alike pixel for pixel (`None` when none does).
fn sources(font: &Font, text: &str, candidates: &[Font]) -> Vec<(Option<usize>, usize)> {
    let mut out: Vec<(Option<usize>, usize)> = Vec::new();
    let size = 24.0;
    for c in text.chars().filter(|c| !c.is_whitespace()) {
        let s = c.to_string();
        let width = font.measure(&s, size).width + size * 3.0;
        let drawn = draw(font, &s, size, width);
        let found = candidates
            .iter()
            .position(|f| draw(f, &s, size, width) == drawn);
        match out.iter_mut().find(|(i, _)| *i == found) {
            Some((_, k)) => *k += 1,
            None => out.push((found, 1)),
        }
    }
    out
}

/// The fonts a letter of `script` can come from through `font`, in the
/// order its chain has them: its own family, its fallbacks, then the
/// system's families for the script (as they resolved for the text drawn).
fn candidates(font: &Font, script: &Script) -> Vec<Font> {
    let normal = FontStyle::NORMAL;
    let mut out: Vec<Font> = Vec::new();
    let own = font
        .family_name()
        .and_then(|n| Font::from_family(n, normal).ok());
    let system = script
        .families
        .iter()
        .chain(&["sans-serif", "symbol"])
        .filter_map(|f| Font::from_family(f, normal).ok());
    for f in own
        .into_iter()
        .chain(font.fallbacks().iter().cloned())
        .chain(system)
    {
        if !out.iter().any(|o| o.family_name() == f.family_name()) {
            out.push(f);
        }
    }
    out
}

/// A script as the picture shows it: its greeting, and the families that
/// drew it.
struct Row {
    name: &'static str,
    text: &'static str,
    families: String,
}

fn check_scripts(font: &Font, required: &Required, report: &mut Report) -> Vec<Row> {
    let mut rows = Vec::new();
    for script in SCRIPTS {
        let must = required.has(script.name);
        let letters: Vec<char> = script.text.chars().filter(|c| !c.is_whitespace()).collect();
        let missing: String = letters.iter().filter(|c| !font.has_glyph(**c)).collect();
        let what = format!("script {}", script.name);
        if !must && missing.chars().count() == letters.len() {
            println!(
                "fontdemo: {what}: skipped: no font here has {}",
                script.text
            );
            continue;
        }
        let width = font.measure(script.text, DRAW).width + DRAW * 2.0;
        let ink = dark(&draw(font, script.text, DRAW, width));
        // Who drew it: one family ("Thonburi"), or several with how many
        // letters each ("Kohinoor Bangla (6), Apple Symbols (1)").
        let fonts = candidates(font, script);
        let drew = sources(font, script.text, &fonts);
        let name = |i: Option<usize>| {
            i.and_then(|i| fonts[i].family_name())
                .unwrap_or("?")
                .to_string()
        };
        let families = match drew.as_slice() {
            [(i, _)] => name(*i),
            _ => drew
                .iter()
                .map(|&(i, k)| format!("{} ({k})", name(i)))
                .collect::<Vec<_>>()
                .join(", "),
        };
        // The dotted circles of the family that drew the most letters.
        let main = drew
            .iter()
            .max_by_key(|d| d.1)
            .and_then(|d| d.0)
            .map(|i| &fonts[i])
            .filter(|f| f.has_glyph('\u{25CC}'));
        let circles = main.map_or(0, |f| dotted_circles(font, f, script.text));
        let mut problems = Vec::new();
        if !missing.is_empty() {
            problems.push(format!(
                "no glyph for {} of {} letters ({missing})",
                missing.chars().count(),
                letters.len()
            ));
        }
        if ink <= 20 * letters.len() {
            problems.push(format!("only {ink} dark pixels"));
        }
        if circles > 0 {
            problems.push(format!(
                "dotted circles drawn: {circles} (marks the font found no letter for)"
            ));
        }
        let detail = format!("drawn from {families}: {}", script.text);
        let detail = if problems.is_empty() {
            detail
        } else {
            format!("{}; {detail}", problems.join("; "))
        };
        report.check(&what, must, problems.is_empty(), detail);
        rows.push(Row {
            name: script.name,
            text: script.text,
            families,
        });
    }
    rows
}

/// Near `want`, within `tolerance` em at `size`.
fn about(width: f64, want: f64, tolerance: f64, size: f64) -> bool {
    (width - want).abs() <= tolerance * size
}

/// Each character of `text` with where its advance starts and ends at
/// `size`: the caret positions around it in the line laid out left to right.
fn advances(font: &Font, text: &str, size: f64) -> Vec<(char, f64, f64)> {
    let layout = font.layout(text, size, TextDirection::Ltr, None);
    text.char_indices()
        .map(|(i, c)| {
            let x0 = layout.caret_position(i).x;
            let x1 = layout.caret_position(i + c.len_utf8()).x;
            (c, x0, x1)
        })
        .collect()
}

fn is_full_width(c: char) -> bool {
    matches!(c as u32, 0x3000..=0x9FFF | 0xFF00..=0xFF60)
}

/// `lines` for the log, U+200B shown.
fn show(lines: &[String]) -> String {
    lines
        .iter()
        .map(|l| l.replace('\u{200B}', "<ZWSP>"))
        .collect::<Vec<_>>()
        .join(" | ")
}

/// The CJK checks of `font` (the `cjk` family, or the default font that
/// falls back to it), `label` saying which.
fn check_cjk(font: &Font, label: &str, must: bool, report: &mut Report) {
    // Each full-width punctuation mark measures one em.
    let widths: Vec<(char, f64)> = PUNCTUATION
        .chars()
        .map(|c| (c, font.advance_of(c, SIZE)))
        .collect();
    let ok = widths.iter().all(|&(_, w)| about(w, SIZE, 0.05, SIZE));
    let detail = widths
        .iter()
        .map(|(c, w)| format!("{c} {w:.2}"))
        .collect::<Vec<_>>()
        .join("  ");
    report.check(
        &format!("cjk {label}: full-width punctuation is {SIZE} px at {SIZE} px"),
        must,
        ok,
        detail,
    );
    // A full stop after a kana adds about its em: a font may kern the pair
    // a little (Hiragino Sans by a tenth of an em).
    let (one, two) = (
        font.measure("す", SIZE).width,
        font.measure("す。", SIZE).width,
    );
    report.check(
        &format!("cjk {label}: \"す。\" is about an em wider than \"す\""),
        must,
        two - one >= SIZE * 0.85 && two - one <= SIZE * 1.05,
        format!("す {one:.2}, す。 {two:.2} (+{:.2})", two - one),
    );
    // Each character of the line moves the caret on: a full-width one by
    // about an em, a Latin one by something.
    let adv = advances(font, CJK_LINE, SIZE);
    let ok = adv.iter().all(|&(c, x0, x1)| {
        if is_full_width(c) {
            x1 - x0 >= SIZE * 0.85 && x1 - x0 <= SIZE * 1.05
        } else {
            x1 - x0 > SIZE * 0.2
        }
    });
    let detail = adv
        .iter()
        .map(|(c, x0, x1)| format!("{c} {:.1}", x1 - x0))
        .collect::<Vec<_>>()
        .join("  ");
    report.check(
        &format!("cjk {label}: advances along {CJK_LINE}"),
        must,
        ok,
        detail,
    );
    // Each character is inked inside its own advance (a tenth of an em to
    // spare), so it isn't drawn over the one before or after it: its ink is
    // what drawing the text up to it adds to the text before it.
    let adv = advances(font, CJK_LINE, DRAW);
    let width = font.measure(CJK_LINE, DRAW).width + DRAW * 3.0;
    let spare = DRAW * 0.1;
    let mut before = draw(font, "", DRAW, width);
    let mut outside = Vec::new();
    for (i, &(c, x0, x1)) in adv.iter().enumerate() {
        let end = CJK_LINE
            .char_indices()
            .nth(i + 1)
            .map_or(CJK_LINE.len(), |(j, _)| j);
        let after = draw(font, &CJK_LINE[..end], DRAW, width);
        if let Some((l, _, r, _)) = changed(&before, &after) {
            let (l, r) = (l as f64 - DRAW, r as f64 + 1.0 - DRAW);
            if l < x0 - spare || r > x1 + spare {
                outside.push(format!(
                    "{c} inked {l:.0}..{r:.0}, its advance {x0:.0}..{x1:.0}"
                ));
            }
        }
        before = after;
    }
    report.check(
        &format!("cjk {label}: each character inked within its advance at {DRAW} px"),
        must,
        outside.is_empty(),
        if outside.is_empty() {
            format!("{} characters", adv.len())
        } else {
            outside.join("; ")
        },
    );
    // Wrapping: lines that fit, none starting with a full stop, nothing lost.
    let (text, max) = CJK_WRAP;
    let lines = font.wrap(text, SIZE, max);
    let widest = lines
        .iter()
        .map(|l| font.measure(l, SIZE).width)
        .fold(0.0, f64::max);
    let ok = lines.len() >= 2
        && widest <= max + 0.01
        && !lines.iter().any(|l| l.starts_with('。'))
        && lines.concat() == text;
    report.check(
        &format!("cjk {label}: wrap({text}, {SIZE}, {max})"),
        must,
        ok,
        format!(
            "{} lines, widest {widest:.2}: {}",
            lines.len(),
            show(&lines)
        ),
    );
    check_zwsp(font, &format!("cjk {label}"), must, report);
}

/// U+200B takes no width.
fn check_zwsp(font: &Font, label: &str, must: bool, report: &mut Report) {
    let (ab, zw) = (
        font.measure("ab", SIZE).width,
        font.measure("a\u{200B}b", SIZE).width,
    );
    report.check(
        &format!("{label}: U+200B takes no width"),
        must,
        (ab - zw).abs() < 0.01,
        format!("\"ab\" {ab:.2}, \"a<ZWSP>b\" {zw:.2}"),
    );
}

/// The vowels and tone marks of `marks.words`: each takes no advance, is
/// inked over its consonant (an eighth of an em to spare on either side),
/// and a tone mark over an upper vowel is inked above the vowel (its lowest
/// row at most a twentieth of an em into the vowel's). A mark's ink is what
/// drawing the word up to it adds to the word before it.
fn check_marks(font: &Font, marks: &Marks, must: bool, report: &mut Report) {
    let spare = DRAW * 0.125;
    let (mut gains, mut placed, mut stacked) = (Vec::new(), Vec::new(), Vec::new());
    let (mut adv_ok, mut place_ok, mut stack_ok) = (true, true, true);
    for word in marks.words {
        let width = font.measure(word, DRAW).width + DRAW * 3.0;
        let chars: Vec<(usize, char)> = word.char_indices().collect();
        let prefix = |k: usize| &word[..chars.get(k).map_or(word.len(), |c| c.0)];
        let inks: Vec<Option<(u32, u32, u32, u32)>> = (0..chars.len())
            .map(|k| {
                let a = draw(font, prefix(k), DRAW, width);
                changed(&a, &draw(font, prefix(k + 1), DRAW, width))
            })
            .collect();
        let (mut base, mut vowel): (Option<usize>, Option<usize>) = (None, None);
        let mut word_gains = Vec::new();
        for (k, &(_, c)) in chars.iter().enumerate() {
            if !(marks.mark)(c) {
                (base, vowel) = (Some(k), None);
                continue;
            }
            let gain =
                font.measure(prefix(k + 1), SIZE).width - font.measure(prefix(k), SIZE).width;
            word_gains.push(format!("{gain:+.2}"));
            adv_ok &= gain.abs() < SIZE * 0.02;
            let (Some(b), Some(ink)) = (base.and_then(|b| inks[b]), inks[k]) else {
                place_ok = false;
                placed.push(format!(
                    "{word}: U+{:04X} or its consonant not inked",
                    c as u32
                ));
                continue;
            };
            let inside = ink.0 as f64 >= b.0 as f64 - spare && ink.2 as f64 <= b.2 as f64 + spare;
            place_ok &= inside;
            if !inside {
                placed.push(format!(
                    "{word}: U+{:04X} inked at x {}..{}, its consonant {}..{}",
                    c as u32, ink.0, ink.2, b.0, b.2
                ));
            }
            if (marks.tone)(c)
                && let Some(v) = vowel.and_then(|v| inks[v])
            {
                let above = ink.3 as f64 <= v.1 as f64 + DRAW * 0.05;
                stack_ok &= above;
                stacked.push(format!(
                    "{word}: tone mark at y {}..{}, vowel {}..{}",
                    ink.1, ink.3, v.1, v.3
                ));
            }
            if (marks.upper)(c) {
                vowel = Some(k);
            }
        }
        gains.push(format!("{word} {}", word_gains.join(" ")));
    }
    let name = marks.script;
    report.check(
        &format!("{name}: vowels and tone marks take no advance"),
        must,
        adv_ok,
        gains.join(", "),
    );
    report.check(
        &format!("{name}: vowels and tone marks are inked over their consonant"),
        must,
        place_ok,
        if placed.is_empty() {
            marks.words.join(" ")
        } else {
            placed.join("; ")
        },
    );
    report.check(
        &format!("{name}: a tone mark over an upper vowel is drawn above it"),
        must,
        stack_ok,
        stacked.join("; "),
    );
}

/// A Thai line breaks at U+200B, which an app puts between Thai words.
fn check_thai_break(font: &Font, must: bool, report: &mut Report) {
    let (first, second) = ("สวัสดี", "ชาวโลก");
    let text = format!("{first}\u{200B}{second}");
    let max = font
        .measure(first, SIZE)
        .width
        .max(font.measure(second, SIZE).width)
        + 2.0;
    let lines = font.wrap(&text, SIZE, max);
    let ok = lines.len() == 2
        && lines[0].trim_end_matches('\u{200B}') == first
        && lines[1].trim_start_matches('\u{200B}') == second;
    report.check(
        &format!("thai: wrap({first}<ZWSP>{second}, {SIZE}, {max:.1}) breaks at U+200B"),
        must,
        ok,
        show(&lines),
    );
}

fn check_arabic(font: &Font, must: bool, report: &mut Report) {
    let word = font.measure(ARABIC_WORD, SIZE).width;
    let alone: Vec<f64> = ARABIC_WORD
        .chars()
        .map(|c| font.advance_of(c, SIZE))
        .collect();
    let sum: f64 = alone.iter().sum();
    report.check(
        &format!("arabic: {ARABIC_WORD} joins"),
        must,
        word < sum * 0.9,
        format!(
            "the word {word:.2} px wide, its letters alone {sum:.2} ({})",
            alone
                .iter()
                .map(|w| format!("{w:.2}"))
                .collect::<Vec<_>>()
                .join(" + ")
        ),
    );
}

/// The picture of it all, for a person to look at.
fn picture(font: &Font, cjk: Option<&Font>, rows: &[Row]) -> Pixmap {
    let gray = Color::rgb(100, 100, 100);
    let red = Color::rgb(220, 40, 40);
    let line = 44.0;
    let (wrap, max) = CJK_WRAP;
    let wrapped = cjk.map(|f| (f.wrap(wrap, SIZE, max), f.line_height(SIZE)));
    let wrapped_height = wrapped
        .as_ref()
        .map_or(0.0, |(l, h)| (h * l.len() as f64).max(line) + 8.0 + line);
    let height = 16.0 + line * (rows.len() + 3) as f64 + wrapped_height;
    let size = Size::new(900.0, height.ceil());
    let mut scene = Scene::new(size);
    scene.fill_rect(
        Rect::from_xywh(0.0, 0.0, size.width, size.height),
        Color::WHITE,
    );
    let label = TextPaint::new(font, 13.0, gray);
    let text = TextPaint::new(font, 26.0, Color::BLACK);
    let mut y = 8.0;
    let caption = |scene: &mut Scene, y: f64, first: &str, second: &str| {
        scene.fill_text(first, Point::new(8.0, y + 4.0), &label);
        scene.fill_text(second, Point::new(8.0, y + 22.0), &label);
    };
    for row in rows {
        caption(&mut scene, y, row.name, &row.families);
        scene.fill_text(row.text, Point::new(300.0, y), &text);
        y += line;
    }
    let x = 300.0;
    if let (Some(cjk), Some((lines, h))) = (cjk, &wrapped) {
        // The line of #108, a red tick where each character's advance
        // starts and where the last ends.
        caption(
            &mut scene,
            y,
            "cjk family",
            cjk.family_name().unwrap_or("?"),
        );
        let paint = TextPaint::new(cjk, 26.0, Color::BLACK);
        scene.fill_text(CJK_LINE, Point::new(x, y), &paint);
        let ticks = advances(cjk, CJK_LINE, 26.0);
        for x0 in ticks.iter().map(|t| t.1).chain(ticks.last().map(|t| t.2)) {
            scene.fill_rect(Rect::from_xywh(x + x0, y + 34.0, 1.0, 6.0), red);
        }
        y += line;
        // The text of #109 wrapped, in a box as wide as it wraps to.
        caption(&mut scene, y, &format!("wrapped to {max} px"), "");
        let high = h * lines.len() as f64;
        let boxed = Rect::from_xywh(x - 1.0, y - 1.0, max + 2.0, high + 2.0);
        scene.stroke_rect(boxed, red, 1.0);
        let paint = TextPaint::new(cjk, SIZE, Color::BLACK);
        for (i, l) in lines.iter().enumerate() {
            scene.fill_text(l, Point::new(x, y + h * i as f64), &paint);
        }
        y += high.max(line) + 8.0;
    }
    for marks in [&THAI, &LAO] {
        caption(&mut scene, y, &format!("{} marks", marks.script), "");
        scene.fill_text(&marks.words.join("  "), Point::new(x, y), &text);
        y += line;
    }
    caption(&mut scene, y, "arabic joined,", "then its letters alone");
    let alone: Vec<String> = ARABIC_WORD.chars().map(String::from).collect();
    scene.fill_text(
        &format!("{ARABIC_WORD}   {}", alone.join(" ")),
        Point::new(x, y),
        &text,
    );
    SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY)
}

/// Run the checks, printing a line for each; `out` saves the picture there.
pub fn check(out: Option<&str>, require: Option<&str>) -> Result<(), String> {
    let required = Required::parse(require)?;
    let font = Font::system_default().ok_or("no system font")?;
    let fallbacks: Vec<&str> = font
        .fallbacks()
        .iter()
        .filter_map(|f| f.family_name())
        .collect();
    println!(
        "fontdemo: scripts: default font {:?}, its fallbacks {fallbacks:?}, then the system's",
        font.family_name().unwrap_or("?")
    );
    println!("fontdemo: scripts: required here: {}", required.describe());
    let mut report = Report::default();
    let rows = check_scripts(&font, &required, &mut report);
    check_zwsp(&font, "default font", true, &mut report);

    let must = required.has("japanese");
    let cjk = Font::from_family("cjk", FontStyle::NORMAL)
        .ok()
        .filter(|f| f.has_glyph('。'));
    match &cjk {
        Some(cjk) => {
            println!(
                "fontdemo: cjk family: {:?}",
                cjk.family_name().unwrap_or("?")
            );
            check_cjk(cjk, "family", must, &mut report);
            check_cjk(&font, "through the default font", must, &mut report);
        }
        None if must => report.check("cjk", true, false, "no cjk family on this system"),
        None => println!("fontdemo: cjk: skipped: no cjk family on this system"),
    }
    for (marks, letter) in [(&THAI, 'ท'), (&LAO, 'ດ')] {
        let must = required.has(marks.script);
        if must || font.has_glyph(letter) {
            check_marks(&font, marks, must, &mut report);
        } else {
            println!("fontdemo: {}: skipped: no font here has it", marks.script);
        }
    }
    if required.has("thai") || font.has_glyph('ท') {
        check_thai_break(&font, required.has("thai"), &mut report);
    }
    if required.has("arabic") || font.has_glyph('م') {
        check_arabic(&font, required.has("arabic"), &mut report);
    } else {
        println!("fontdemo: arabic: skipped: no font here has it");
    }

    if let Some(path) = out {
        picture(&font, cjk.as_ref(), &rows)
            .save_png(path)
            .map_err(|e| format!("{path}: {e}"))?;
        println!("fontdemo: scripts: picture saved to {path}");
    }
    if report.failed.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{} required checks failed: {}",
            report.failed.len(),
            report.failed.join("; ")
        ))
    }
}
