//! The fonts a script's styles and `\fn` tags name, found in this order:
//! the font files given ([`AssSubtitles::font`](super::AssSubtitles::font);
//! for a video file's track, those attached to the file, then the app's),
//! matched by any of their names (family, full or PostScript name, in any
//! language the file has them in, case aside); then the system's family of
//! that name ([`Font::from_family`]); then the default font. Each found
//! once, in each weight and slant asked for, and kept.

use crate::render::{Font, FontStyle, FontWeight};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// A font file the app gave, and the names its faces go by (lower case).
#[derive(Clone)]
pub(crate) struct Given {
    pub names: Vec<String>,
    pub bytes: Arc<[u8]>,
}

impl Given {
    /// `bytes`, if it's a font file (TrueType or OpenType, or a collection
    /// of them) with names.
    pub(crate) fn new(bytes: Vec<u8>) -> Option<Self> {
        let names = names(&bytes);
        (!names.is_empty()).then(|| Self {
            names,
            bytes: bytes.into(),
        })
    }
}

/// The MIME types of the font files attached to a video's file (a
/// Matroska attachment): those of TrueType, OpenType and their
/// collections, as muxers and players write them.
const FONT_TYPES: [&str; 8] = [
    "application/x-truetype-font",
    "application/x-font-ttf",
    "application/vnd.ms-opentype",
    "application/font-sfnt",
    "font/ttf",
    "font/otf",
    "font/sfnt",
    "font/collection",
];

/// Whether a file attached to a video's file (a Matroska attachment) is a
/// font, by its MIME type (`mime`; case and parameters aside) or else its
/// name's extension (`.ttf`, `.otf`, `.ttc`, case aside): muxers write
/// fonts' types in several ways, some as `application/octet-stream`.
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
pub(crate) fn attached_font(mime: &str, name: &str) -> bool {
    let mime = mime.split(';').next().unwrap_or("").trim();
    if FONT_TYPES.iter().any(|t| mime.eq_ignore_ascii_case(t)) {
        return true;
    }
    name.trim().rsplit_once('.').is_some_and(|(_, ext)| {
        ["ttf", "otf", "ttc"]
            .iter()
            .any(|e| ext.eq_ignore_ascii_case(e))
    })
}

/// The fonts of a script: those given, and those found so far.
#[derive(Default)]
pub(crate) struct Fonts {
    given: Vec<Given>,
    found: Mutex<HashMap<(String, u16, bool), Option<Font>>>,
}

impl Fonts {
    pub(crate) fn new(given: Vec<Given>) -> Self {
        Self {
            given,
            found: Mutex::default(),
        }
    }

    pub(crate) fn given(&self) -> &[Given] {
        &self.given
    }

    /// The font for `family` at `weight`, slanted or not (`None` only when
    /// the system has no font at all).
    pub(crate) fn font(&self, family: &str, weight: u16, italic: bool) -> Option<Font> {
        let family = family.trim();
        // A vertical font (`@` and the name) is drawn horizontally.
        let family = family.strip_prefix('@').unwrap_or(family);
        let key = (family.to_lowercase(), weight, italic);
        let mut found = self.found.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(font) = found.get(&key) {
            return font.clone();
        }
        let style = FontStyle::NORMAL.weight(FontWeight(weight)).italic(italic);
        let font = resolve(
            family,
            style,
            &self.given,
            |name, style| Font::from_family(name, style).ok(),
            crate::system_font(),
        );
        found.insert(key, font.clone());
        font
    }
}

/// The font for `family` in `style`: from the files `given` that go by
/// that name, else `system`'s family, else `fallback`.
pub(crate) fn resolve(
    family: &str,
    style: FontStyle,
    given: &[Given],
    system: impl Fn(&str, FontStyle) -> Option<Font>,
    fallback: Option<&Font>,
) -> Option<Font> {
    let want = family.to_lowercase();
    let mut files = given.iter().filter(|g| g.names.contains(&want));
    if let Some(first) = files.next()
        && let Ok(mut font) = Font::from_bytes(first.bytes.to_vec())
    {
        // The family's other cuts (its bold, its italic) given as files of
        // their own.
        for more in files {
            if let Ok(f) = font.with_face(more.bytes.to_vec()) {
                font = f;
            }
        }
        return Some(font.styled(style).with_system_fallbacks());
    }
    if !family.is_empty()
        && let Some(font) = system(family, style)
    {
        return Some(font.with_system_fallbacks());
    }
    fallback.map(|f| f.styled(style))
}

/// The names (family, full, PostScript and typographic family: name IDs
/// 1, 4, 6 and 16) of each face of a font file, in lower case, each once.
pub(crate) fn names(bytes: &[u8]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for face in faces(bytes) {
        for name in face_names(bytes, face) {
            let name = name.trim().to_lowercase();
            if !name.is_empty() && !out.contains(&name) {
                out.push(name);
            }
        }
    }
    out
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// Where each face's table directory starts: one for a font, each of a
/// collection's (`ttcf`).
fn faces(bytes: &[u8]) -> Vec<usize> {
    if bytes.get(0..4) == Some(b"ttcf") {
        let count = u32_at(bytes, 8).unwrap_or(0).min(256) as usize;
        (0..count)
            .filter_map(|i| u32_at(bytes, 12 + 4 * i).map(|o| o as usize))
            .collect()
    } else {
        match bytes.get(0..4) {
            Some([0, 1, 0, 0]) | Some(b"OTTO") | Some(b"true") => vec![0],
            _ => Vec::new(),
        }
    }
}

/// The names of the face whose table directory is at `face`.
fn face_names(bytes: &[u8], face: usize) -> Vec<String> {
    let mut out = Vec::new();
    let Some(tables) = u16_at(bytes, face + 4) else {
        return out;
    };
    let name_table = (0..tables as usize).find_map(|i| {
        let rec = face + 12 + 16 * i;
        (bytes.get(rec..rec + 4)? == b"name").then_some(())?;
        let off = u32_at(bytes, rec + 8)? as usize;
        let len = u32_at(bytes, rec + 12)? as usize;
        bytes.get(off..off.checked_add(len)?)
    });
    let Some(table) = name_table else {
        return out;
    };
    let (Some(count), Some(storage)) = (u16_at(table, 2), u16_at(table, 4)) else {
        return out;
    };
    for i in 0..count as usize {
        let rec = 6 + 12 * i;
        let (Some(platform), Some(encoding), Some(id), Some(len), Some(off)) = (
            u16_at(table, rec),
            u16_at(table, rec + 2),
            u16_at(table, rec + 6),
            u16_at(table, rec + 8),
            u16_at(table, rec + 10),
        ) else {
            break;
        };
        if !matches!(id, 1 | 4 | 6 | 16) {
            continue;
        }
        let start = storage as usize + off as usize;
        let Some(raw) = table.get(start..start + len as usize) else {
            continue;
        };
        let text = match (platform, encoding) {
            // Unicode, and Windows' Unicode encodings: UTF-16, big-endian.
            (0, _) | (3, 0 | 1 | 10) => {
                let units = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|c| u16::from_be_bytes(*c));
                char::decode_utf16(units)
                    .map(|c| c.unwrap_or('\u{FFFD}'))
                    .collect()
            }
            // Mac Roman: its ASCII half is what a name needs.
            (1, 0) => raw.iter().map(|&b| b as char).collect(),
            _ => continue,
        };
        out.push(text);
    }
    out
}
