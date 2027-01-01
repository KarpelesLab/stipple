//! Text in every script the system has a font for: the samples the
//! *Scripts* page shows, and the self-test the demo runs over them at start
//! (`androiddemo: scripts self-test ...`, which CI requires).
//!
//! Only the public API: where a glyph goes shows in the pixels a string
//! draws, so a mark is checked to land over its base by drawing the base
//! alone and with the mark. The expectations are those of Android's Noto
//! fonts, which position as HarfBuzz does: the same checks pass through
//! those fonts on any system (Roboto with them as fallbacks). The emoji
//! sequences are `fontdemo --emoji`'s (`examples/fontdemo/emoji_sequences.rs`),
//! a line each in the log (`androiddemo: emoji ...`).

use stipple::prelude::*;
use stipple::render::{Scene, SoftwareRenderer};

// The emoji sequences `fontdemo --emoji` checks on desktops, and the check.
#[path = "../fontdemo/emoji_sequences.rs"]
mod emoji_sequences;

/// Each sample: the generic family its letters fall back to, and the text.
pub const SAMPLES: &[(&str, &str)] = &[
    // Vowels above and below and tone marks on their consonant, a tone mark
    // over an upper vowel (ที่ ชื่อ ผู้), SARA AM (น้ำ).
    ("thai", "เข้าสู่ระบบ ชื่อผู้ใช้ ที่นี่ น้ำ"),
    ("arabic", "مرحبا بالعالم"),
    ("hebrew", "שלום עולם"),
    ("devanagari", "नमस्ते दुनिया"),
    ("bengali", "নমস্কার বিশ্ব"),
    ("tamil", "வணக்கம் உலகம்"),
    // Full-width punctuation between kana and kanji.
    ("cjk", "の「常時」と、V。シ：9"),
    ("emoji", "🇯🇵 👍🏽"),
];

/// A right-to-left line with a Latin word and a number inside.
pub const MIXED: &str = "مرحبا Stipple 2025 بالعالم";

/// Japanese with no space, wrapped in a narrow box: it breaks between
/// characters, never before `。` or `、`.
pub const PARAGRAPH: &str = "接続しました。サーバーに接続しています、しばらくお待ちください。";

/// The narrow box's width.
pub const PARAGRAPH_WIDTH: f64 = 150.0;

/// The size the pixels are drawn at, and the canvas they're drawn on.
const SIZE: f64 = 48.0;
const W: u32 = 200;
const H: u32 = 130;
/// Where each string's text box starts on the canvas: room on the left
/// for what is drawn before its pen, and above for stacked marks.
const PEN: f64 = 40.0;
const TOP: f64 = 30.0;

/// Run every check with `font` (the app's, with the system's fallbacks):
/// the failures, empty when all hold.
pub fn self_test(font: &Font) -> Vec<String> {
    let mut failed = Vec::new();
    let mut check = |ok: bool, what: String| {
        if !ok {
            failed.push(what);
        }
    };

    // Every letter is a glyph, none the missing box (emoji below).
    for &(key, text) in SAMPLES.iter().filter(|(k, _)| *k != "emoji") {
        let missing: String = text
            .chars()
            .filter(|c| !c.is_whitespace() && !font.has_glyph(*c))
            .collect();
        check(
            missing.is_empty(),
            format!("{key}: no glyph for {missing:?}"),
        );
    }

    // Full-width punctuation takes its em, and what follows it doesn't
    // overlap it (#108).
    let em = 16.0;
    for p in ["。", "、", "「", "」", "：", "（", "）"] {
        let w = font.measure(p, em).width;
        check(
            (w - em).abs() < 0.05,
            format!("cjk: {p} is {w:.2} wide at {em}"),
        );
    }
    // After a letter too: Noto Sans CJK kerns す and 。 by a tenth of an
    // em (as HarfBuzz has it), and no more.
    let (su, su_maru) = (font.measure("す", em).width, font.measure("す。", em).width);
    check(
        su_maru - su > 0.85 * em,
        format!("cjk: す is {su:.2} wide and す。 {su_maru:.2}"),
    );
    // An opening bracket is drawn in its own em, not over what's before.
    if let Some(b) = Ink::of(font, "「").bounds() {
        let (left, right) = (PEN - 1.0, PEN + SIZE + 1.0);
        check(
            b.x0 as f64 >= left && b.x1 as f64 <= right,
            format!(
                "cjk: 「 is inked at x {}..{}, out of {PEN}..{}",
                b.x0,
                b.x1,
                PEN + SIZE
            ),
        );
    } else {
        check(false, "cjk: 「 draws nothing".into());
    }

    // Thai: a mark takes no room and sits over its consonant, after other
    // marked letters as alone; a tone mark over an upper vowel goes above
    // the vowel (#110).
    for (letters, marked) in [
        ("ข", "ข้"),
        ("ส", "สู่"),
        ("ช", "ชื่"),
        ("ผ", "ผู้"),
        ("ท", "ที่"),
        // A leading vowel, then the consonant the mark is on.
        ("ใช", "ใช้"),
        // The marks of the letters before take none of these.
        ("เข้าส", "เข้าสู่"),
        ("ชื่อผ", "ชื่อผู้"),
        ("ที่น", "ที่นี่"),
    ] {
        let (lw, mw) = (
            font.measure(letters, em).width,
            font.measure(marked, em).width,
        );
        check(
            (mw - lw).abs() < 0.05,
            format!("thai: {marked} is {mw:.2} wide, its letters {lw:.2}"),
        );
        let letters_ink = Ink::of(font, letters);
        let Some(on) = letters_ink.last_letter(font, letters) else {
            check(false, format!("thai: {letters} draws nothing"));
            continue;
        };
        match Ink::of(font, marked).minus(&letters_ink).bounds() {
            Some(m) => {
                let center = (m.x0 + m.x1) as f64 / 2.0;
                // (A tone mark may reach a little past a narrow consonant.)
                let over = 0.15 * SIZE;
                check(
                    center >= on.0
                        && center <= on.1
                        && m.x0 as f64 >= on.0 - over
                        && m.x1 as f64 <= on.1 + over,
                    format!(
                        "thai: {marked}'s marks are inked at x {}..{}, its consonant at {:.0}..{:.0}",
                        m.x0, m.x1, on.0, on.1
                    ),
                );
            }
            None => check(false, format!("thai: {marked}'s marks draw nothing")),
        }
    }
    // The tone mark stacks over the upper vowel...
    let (t, ti, tii) = (Ink::of(font, "ท"), Ink::of(font, "ที"), Ink::of(font, "ที่"));
    match (ti.minus(&t).bounds(), tii.minus(&ti).bounds()) {
        (Some(vowel), Some(tone)) => check(
            tone.y1 <= (vowel.y0 + vowel.y1) / 2,
            format!(
                "thai: ที่'s tone mark is inked at y {}..{}, its vowel at {}..{}",
                tone.y0, tone.y1, vowel.y0, vowel.y1
            ),
        ),
        _ => check(false, "thai: ที่ draws no vowel or no tone mark".into()),
    }
    // ... and over SARA AM's ring, higher than over the consonant alone.
    let (n, nt, nam, ntam) = (
        Ink::of(font, "น"),
        Ink::of(font, "น้"),
        Ink::of(font, "นำ"),
        Ink::of(font, "น้ำ"),
    );
    match (nt.minus(&n).bounds(), ntam.minus(&nam).bounds()) {
        (Some(alone), Some(on_ring)) => check(
            on_ring.y1 + 2 <= alone.y1,
            format!(
                "thai: น้ำ's tone mark is inked at y {}..{}, น้'s at {}..{}",
                on_ring.y0, on_ring.y1, alone.y0, alone.y1
            ),
        ),
        _ => check(false, "thai: น้ำ or น้ draws no tone mark".into()),
    }

    // Arabic joins: a letter between two others is narrower than alone...
    let (beh, behs) = (font.measure("ب", em).width, font.measure("ببب", em).width);
    check(
        behs < beh * 3.0 * 0.8,
        format!("arabic: ببب is {behs:.2} wide, ب alone {beh:.2}"),
    );
    // ... and runs right to left, the Latin inside left to right.
    let layout = font.layout(MIXED, em, TextDirection::Auto, None);
    let latin = MIXED.find("Stipple").unwrap_or(0);
    let latin_end = latin + "Stipple".len();
    let (start, end) = (
        layout.caret_position(0).x,
        layout.caret_position(MIXED.len()).x,
    );
    let (l0, l1) = (
        layout.caret_position(latin).x,
        layout.caret_position(latin_end).x,
    );
    check(
        start > l1 && l1 > l0 && l0 > end,
        format!("arabic: the mixed line's carets run {start:.0}, {l0:.0}..{l1:.0}, {end:.0}"),
    );

    // Older Noto releases predate some of the sample sequences. Keep
    // checking ink, bounds and caret stops for those even where they
    // appear as parts. Require the joined form wherever it is available.
    let api = stipple::platform::backend::android::api_level().unwrap_or(i32::MAX);
    let mut parts = Vec::new();
    for &(name, seq, _) in emoji_sequences::SEQUENCES {
        let newer = match name {
            "technologist" | "rainbow flag" | "England" => api < 26,
            "pirate flag" => api < 28,
            "people holding hands" | "firefighter" => api < 30,
            _ => false,
        };
        if newer && !font.has_emoji(seq) {
            println!("androiddemo: API {api} emoji font cannot join {name}");
            parts.push(seq);
        }
    }
    let rules = emoji_sequences::Rules {
        report_only: &parts,
        ..emoji_sequences::Rules::STRICT
    };
    if let Err(e) =
        emoji_sequences::check(font, &rules, |line| println!("androiddemo: emoji {line}"))
    {
        check(false, format!("emoji: {e}"));
    }

    // Japanese wraps between characters, never before 。 or 、 (#109).
    let lines = font.wrap(PARAGRAPH, em, PARAGRAPH_WIDTH);
    check(
        lines.len() > 1,
        format!(
            "cjk: the paragraph is {} line(s) in {PARAGRAPH_WIDTH}",
            lines.len()
        ),
    );
    for line in &lines {
        let w = font.measure(line, em).width;
        check(
            w <= PARAGRAPH_WIDTH + 0.5,
            format!("cjk: the line {line:?} is {w:.1} wide"),
        );
        check(
            !line.starts_with(['。', '、', '」']),
            format!("cjk: a line starts with closing punctuation: {line:?}"),
        );
    }
    failed
}

/// The pixels a string inks: drawn black at [`SIZE`], its text box at
/// ([`PEN`], [`TOP`]) of a [`W`]×[`H`] canvas.
struct Ink {
    on: Vec<bool>,
}

/// Inked pixels' bounds, inclusive.
#[derive(Clone, Copy, Debug)]
struct Bounds {
    x0: u32,
    x1: u32,
    y0: u32,
    y1: u32,
}

impl Ink {
    fn draw(font: &Font, text: &str) -> Pixmap {
        let mut scene = Scene::new(Size::new(W as f64, H as f64));
        scene.fill_text(
            text,
            Point::new(PEN, TOP),
            &TextPaint::new(font, SIZE, Color::BLACK),
        );
        SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY)
    }

    fn of(font: &Font, text: &str) -> Ink {
        let pm = Self::draw(font, text);
        let on = (0..H)
            .flat_map(|y| (0..W).map(move |x| (x, y)))
            .map(|(x, y)| pm.pixel(x, y).is_some_and(|p| p[3] > 127))
            .collect();
        Ink { on }
    }

    /// What this inks and `other` doesn't.
    fn minus(&self, other: &Ink) -> Ink {
        let on = self
            .on
            .iter()
            .zip(&other.on)
            .map(|(a, b)| *a && !b)
            .collect();
        Ink { on }
    }

    fn bounds(&self) -> Option<Bounds> {
        let mut b: Option<Bounds> = None;
        for (i, _) in self.on.iter().enumerate().filter(|(_, on)| **on) {
            let (x, y) = (i as u32 % W, i as u32 / W);
            let n = b.get_or_insert(Bounds {
                x0: x,
                x1: x,
                y0: y,
                y1: y,
            });
            n.x0 = n.x0.min(x);
            n.x1 = n.x1.max(x);
            n.y0 = n.y0.min(y);
            n.y1 = n.y1.max(y);
        }
        b
    }

    /// The x range the last letter of `letters` is inked over: what it
    /// adds to the letters before it.
    fn last_letter(&self, font: &Font, letters: &str) -> Option<(f64, f64)> {
        let before = &letters[..letters.char_indices().last()?.0];
        let own = if before.is_empty() {
            self.bounds()?
        } else {
            self.minus(&Ink::of(font, before)).bounds()?
        };
        Some((own.x0 as f64, own.x1 as f64))
    }
}
