//! Each script's system fallback, on the fonts this machine has: a script
//! it has no font for is skipped quietly, as the CJK tests do.
//!
//! Set `STIPPLE_DUMP=dir` to write the drawn lines there as a PNG.

use crate::geometry::{Point, Rect, ScaleFactor, Size};
use crate::render::{Color, Font, FontStyle, Scene, SoftwareRenderer, TextPaint};

/// A script's generic family name and a greeting written in it.
const GREETINGS: &[(&str, &str)] = &[
    ("arabic", "مرحبا بالعالم"),
    ("hebrew", "שלום עולם"),
    ("thai", "สวัสดีชาวโลก"),
    ("devanagari", "नमस्ते दुनिया"),
    ("bengali", "নমস্কার"),
    ("tamil", "வணக்கம்"),
    ("georgian", "გამარჯობა"),
    ("armenian", "Բարեւ"),
    ("ethiopic", "ሰላም"),
    ("khmer", "សួស្តី"),
];

/// The scripts of [`GREETINGS`] this system has a family for, one that has
/// the greeting's first letter.
fn installed() -> Vec<(&'static str, &'static str, Font)> {
    GREETINGS
        .iter()
        .filter_map(|&(key, text)| {
            let own = Font::from_family(key, FontStyle::NORMAL).ok()?;
            own.has_glyph(text.chars().next()?)
                .then_some((key, text, own))
        })
        .collect()
}

#[test]
fn text_in_a_script_draws_from_the_systems_family_for_it() {
    let Some(font) = Font::system_default() else {
        eprintln!("skipping: no system font found");
        return;
    };
    let scripts = installed();
    if scripts.is_empty() {
        eprintln!("skipping: no font for any of the scripts");
        return;
    }
    let size = Size::new(420.0, 44.0 * scripts.len() as f64 + 8.0);
    let mut scene = Scene::new(size);
    scene.fill_rect(
        Rect::from_xywh(0.0, 0.0, size.width, size.height),
        Color::WHITE,
    );
    for (row, (key, text, _)) in scripts.iter().enumerate() {
        // The default font finds the family by itself, the first time the
        // text needs it: every letter is a glyph, none the missing box.
        let glyphs = font.shaped(text, 28.0);
        assert!(!glyphs.is_empty(), "{key}");
        assert!(glyphs.iter().all(|g| g.glyph_id != 0), "{key}: {glyphs:?}");
        assert!(text.chars().all(|c| font.has_glyph(c)), "{key}");
        let y = 8.0 + 44.0 * row as f64;
        scene.fill_text(
            key,
            Point::new(8.0, y + 8.0),
            &TextPaint::new(&font, 14.0, Color::rgb(90, 90, 90)),
        );
        scene.fill_text(
            text,
            Point::new(120.0, y),
            &TextPaint::new(&font, 28.0, Color::BLACK),
        );
    }
    let pm = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    if let Ok(dir) = std::env::var("STIPPLE_DUMP") {
        pm.save_png(format!("{dir}/font_scripts.png"))
            .expect("write");
    }
    // Ink on every line, right of its label.
    for (row, (key, _, _)) in scripts.iter().enumerate() {
        let top = 8 + 44 * row as u32;
        let mut dark = 0;
        for y in top..top + 44 {
            for x in 120..size.width as u32 {
                if let Some([r, _, _, _]) = pm.pixel(x, y)
                    && r < 128
                {
                    dark += 1;
                }
            }
        }
        assert!(dark > 100, "{key}: {dark} dark pixels");
    }
}

/// A script's family joins the chain when text first needs it, and only
/// then: Latin text loads nothing.
#[test]
fn a_scripts_family_is_loaded_when_text_needs_it() {
    let Some(font) = Font::system_default() else {
        eprintln!("skipping: no system font found");
        return;
    };
    let before = font.chain().len();
    font.shaped("Hello, world", 16.0);
    assert_eq!(font.chain().len(), before);
    assert!(font.chain().system.is_empty());
    for (key, text, _) in installed() {
        let first = text.chars().next().unwrap();
        // Already drawn by the font or its own fallbacks (DejaVu Sans has
        // Arabic and Hebrew): nothing to load.
        let chain = font.chain();
        let had = (0..chain.len()).any(|i| {
            chain
                .face(i as u16)
                .with_font(|f| f.glyph_index(first))
                .ok()
                .flatten()
                .is_some_and(|g| g != 0)
        });
        let faces = chain.len();
        font.shaped(text, 16.0);
        let chain = font.chain();
        if had {
            assert!(!chain.system.contains(&key), "{key}");
            continue;
        }
        assert!(chain.system.contains(&key), "{key}: {:?}", chain.system);
        assert_eq!(chain.len(), faces + 1, "{key}");
        // Once: text in the script again finds the family there.
        font.shaped(&text.chars().rev().collect::<String>(), 16.0);
        assert_eq!(font.chain().len(), faces + 1, "{key}");
    }
}
