//! What Core Text says of the system's fonts on macOS and iOS, and that the
//! font index draws what it says: the interface font's file, the family it
//! falls back to for a script, the families it keeps outside the scanned
//! directories (PingFang on macOS 26). A font this system lacks is skipped
//! quietly, as the other system font tests do.

use super::system;
use crate::platform::font_match;
use crate::render::{Font, FontStyle};

/// Core Text names the files of a family it has, and none of one it
/// hasn't (a lookup that finds nothing is no failure).
#[test]
fn core_text_names_the_files_of_its_families() {
    let files = font_match::family_files("Helvetica Neue");
    if files.is_empty() {
        eprintln!("skipping: no Helvetica Neue");
        return;
    }
    assert!(files.iter().all(|f| f.is_file()), "{files:?}");
    assert!(font_match::family_files("No Such Family At All").is_empty());
    assert!(font_match::family_files("").is_empty());
    // The interface font is a file the index can load.
    let file = font_match::system_font_file().expect("the system font's file");
    assert!(Font::from_file(&file).is_ok(), "{}", file.display());
    // And it is what the system default draws with.
    let default = Font::system_default().expect("a system font");
    let own = Font::from_file(&file).unwrap();
    assert_eq!(default.family_name(), own.family_name());
}

/// Text in a script is drawn from the family Core Text falls back to for
/// it, found in the index (its hidden families among them: `.SF Arabic`,
/// `.ThonburiUI`), not from one the index's own search would pick.
#[test]
fn a_script_draws_from_the_family_core_text_picks() {
    let Some(font) = Font::system_default() else {
        eprintln!("skipping: no system font found");
        return;
    };
    for (key, text) in [
        ("arabic", "مرحبا"),
        ("hebrew", "שלום"),
        ("thai", "สวัสดี"),
        ("devanagari", "नमस्ते"),
        ("khmer", "សួស្តី"),
        ("georgian", "გამარჯობა"),
    ] {
        let first = text.chars().next().unwrap();
        let Some(pick) = font_match::font_for(first) else {
            eprintln!("skipping {key}: Core Text can't be asked");
            continue;
        };
        if pick.file.as_ref().is_none_or(|f| !f.is_file()) {
            eprintln!("skipping {key}: {pick:?} has no file");
            continue;
        }
        let glyphs = font.shaped(text, 16.0);
        assert!(glyphs.iter().all(|g| g.glyph_id != 0), "{key}: {glyphs:?}");
        let chain = font.chain();
        let drawn = chain.face(glyphs[0].face_idx);
        // The face's own name is read the way the index reads it.
        let index = system::index();
        let (family, faces) = index.resolve(&pick.family).expect("the pick, indexed");
        assert_eq!(family, pick.family, "{key}");
        assert!(
            faces.iter().any(|f| drawn.raw_bytes().len() as u64
                == std::fs::metadata(&f.path).map_or(0, |m| m.len())),
            "{key}: drawn from another file than {:?}'s",
            pick.family
        );
    }
}

/// The `cjk` family's choice for each language is a family this system has
/// (PingFang SC, TC and HK are in a mobile asset on macOS 26, read from the
/// file Core Text names).
#[test]
fn the_cjk_family_for_each_language_is_installed() {
    if Font::system_default().is_none() {
        eprintln!("skipping: no system font found");
        return;
    }
    for name in [
        "Hiragino Sans",
        "PingFang SC",
        "PingFang TC",
        "PingFang HK",
        "Apple SD Gothic Neo",
    ] {
        let files = font_match::family_files(name);
        // iOS 26 has PingFang in `hvgl` alone, which isn't drawn here.
        let drawable = files.iter().any(|file| {
            std::fs::read(file).is_ok_and(|bytes| {
                super::sfnt::read_faces(&mut &bytes[..])
                    .iter()
                    .any(|(_, info)| info.family == name && !info.undrawable)
            })
        });
        if !drawable {
            eprintln!("skipping {name}: Core Text has no such family drawn here");
            assert!(
                Font::from_family(name, FontStyle::NORMAL).is_err(),
                "{name}"
            );
            continue;
        }
        let font =
            Font::from_family(name, FontStyle::NORMAL).unwrap_or_else(|e| panic!("{name}: {e:?}"));
        assert_eq!(font.family_name(), Some(name));
        let han = font.shaped("骨", 16.0);
        assert!(han.len() == 1 && han[0].glyph_id != 0 && han[0].face_idx == 0);
    }
}
