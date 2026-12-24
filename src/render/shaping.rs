//! Shaping with the OpenType features other toolkits turn on by default, and
//! no others.
//!
//! `oxideav-scribe`'s `FaceChain::shape` forms ligatures from every ligature
//! lookup in the font, whatever feature it belongs to, so Roboto's
//! discretionary `dlig` "st" and the historical `hlig` forms showed up in
//! running text. Here the chain still picks each character's face (and does
//! its Arabic joining and Indic reordering), but each face's run then gets
//! `ccmp`, the ligature lookups of the default-on features alone (`liga`,
//! `clig`, `rlig`, `ccmp`, and the substitution features complex scripts
//! require) and `calt`.
//!
//! `ccmp`, `calt` and positioning go through `oxideav-ttf`'s lookup engine
//! (`Font::shape_glyphs`), a run of one script at a time, with that script's
//! features: the default-on positioning ones ([`POSITION_FEATURES`]) and no
//! others. Scribe's own passes did neither. Its positioning applied every
//! single and pair adjustment in the font, whatever feature listed it: a CJK
//! font's half-width, proportional and vertical alternates (`halt`, `palt`,
//! `vhal`, `vpal`) all landed on its full-width punctuation at once and left
//! it no advance. It placed a mark one base's advance to the right in
//! left-to-right text. And it looked for `ccmp` and `calt` under the Latin,
//! Cyrillic, Greek and default scripts only, so a Thai font's choice of tone
//! mark (lower over a consonant alone, narrower beside a tall one) was never
//! made.
//!
//! Emoji sequences (skin tones, flags, keycaps, ZWJ sequences) are shaped
//! each on its own, whole, in the color font that has them, so that font's
//! ligature forms (see [`emoji_seq`]). A face with Apple's `morx` table and
//! no `GSUB` (Apple Color Emoji) is shaped through its `morx`
//! ([`super::morx`]).

use super::emoji_seq;
use intl::unicode::script::Script;
use oxideav_scribe::bidi::{BidiClass, bidi_class};
use oxideav_scribe::script::{ot_script_tags, script_runs};
use oxideav_scribe::{Face, FaceChain, PositionedGlyph};
use oxideav_ttf::{Direction, RunGlyph, ShapeOptions, SharedFont};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// Features whose ligature lookups are applied: the default-on Latin ones
/// and the substitutions complex scripts need (Indic, Khmer, Myanmar,
/// Hangul jamo, Arabic's required ligatures). Never `dlig`, `hlig`, `salt`,
/// `swsh`, stylistic sets or the like, which are for an app to ask for.
const DEFAULT_FEATURES: &[[u8; 4]] = &[
    *b"ccmp", *b"locl", *b"rlig", *b"liga", *b"clig", // Latin and general
    *b"nukt", *b"akhn", *b"rphf", *b"rkrf", *b"pref", *b"blwf", *b"abvf", *b"half", *b"pstf",
    *b"vatu", *b"cjct", *b"cfar", *b"pres", *b"abvs", *b"blws", *b"psts", *b"haln", // Indic
    *b"ljmo", *b"vjmo", *b"tjmo", // Hangul
    *b"mset", // Arabic mark placement
];

/// The script tags whose default language systems are searched for those
/// features.
const SCRIPTS: &[[u8; 4]] = &[
    *b"DFLT", *b"latn", *b"cyrl", *b"grek", *b"arab", *b"hebr", *b"syrc", *b"thaa", *b"nko ",
    *b"thai", *b"lao ", *b"deva", *b"dev2", *b"beng", *b"bng2", *b"taml", *b"tml2", *b"gujr",
    *b"gjr2", *b"guru", *b"gur2", *b"knda", *b"knd2", *b"mlym", *b"mlm2", *b"orya", *b"ory2",
    *b"telu", *b"tel2", *b"sinh", *b"khmr", *b"mymr", *b"mym2", *b"tibt", *b"hang", *b"hani",
    *b"kana", *b"armn", *b"geor", *b"ethi",
];

/// GSUB LookupType 4, ligature substitution.
const LIGATURE: u16 = 4;

/// What shaping needs to know of a face, read once per face.
#[derive(Default)]
struct FaceShaping {
    /// The ligature lookups to apply, in lookup order.
    ligatures: Vec<u16>,
    /// Its `morx` table, for a font that has no `GSUB` substitutions
    /// (Apple Color Emoji and other AAT-only fonts).
    morx: Option<Vec<u8>>,
    /// Whether its glyphs draw in color (`COLR`, `sbix` or `CBDT`).
    color: bool,
    /// Its [layout tables](LAYOUT_TABLES), kept parsed (see
    /// [`layout_font`]); `None` for a face they can't be had from, which is
    /// shaped from its own bytes instead.
    font: Option<SharedFont>,
}

impl FaceShaping {
    /// `f` with `face`'s font: the kept one, which has what shaping reads
    /// and remembers what it worked out for the run before.
    fn with_font<R>(&self, face: &Face, f: impl FnOnce(&oxideav_ttf::Font<'_>) -> R) -> Option<R> {
        match &self.font {
            Some(kept) => Some(f(kept.font())),
            None => face.with_font(f).ok(),
        }
    }
}

/// The tables shaping reads, and the ones `oxideav-ttf` opens no font
/// without, in the order a font lists them. Not the outlines, bitmaps and
/// color tables, which are most of a font's bytes.
const LAYOUT_TABLES: [&[u8; 4]; 10] = [
    b"GDEF", b"GPOS", b"GSUB", b"cmap", b"head", b"hhea", b"hmtx", b"kern", b"maxp", b"name",
];

/// A font of `face`'s [layout tables](LAYOUT_TABLES) alone, parsed once
/// and kept.
///
/// A scribe face parses its font anew for each call, so `oxideav-ttf`'s
/// lookup engine would work out again for every word which lookups a
/// script's features come to and what glyphs each covers: 103 ms for a
/// paragraph of 1200 Japanese characters in Noto Sans CJK JP, against 5 ms
/// with the font kept. Keeping one takes a copy of its bytes, which is why
/// it is these tables and not the whole font: 0.75 MB of Noto Sans CJK JP's
/// 16, 0.07 MB of Noto Color Emoji's 10.7.
///
/// Its `GPOS` has [mark-to-mark lookups that stop at a
/// base](mark_to_mark_stops_at_bases).
///
/// `None` for a face with variation coordinates set, whose advances the
/// tables left out would change (no face has any today).
fn layout_font(face: &Face) -> Option<SharedFont> {
    if !face.variation_coords().is_empty() {
        return None;
    }
    let bytes = face.raw_bytes();
    let header = super::morx::face_header(bytes, face.subfont_index());
    let tables: Vec<(&[u8; 4], &[u8])> = LAYOUT_TABLES
        .iter()
        .filter_map(|&tag| Some((tag, super::morx::find_table(bytes, header, tag)?)))
        .collect();
    let mut out = Vec::new();
    out.extend_from_slice(bytes.get(header..header + 4)?); // the kind of font
    out.extend_from_slice(&(tables.len() as u16).to_be_bytes());
    out.extend_from_slice(&[0; 6]); // binary search hints, which nothing reads
    let mut at = 12 + 16 * tables.len();
    for (tag, table) in &tables {
        out.extend_from_slice(*tag);
        out.extend_from_slice(&[0; 4]); // checksum, which nothing checks
        out.extend_from_slice(&u32::try_from(at).ok()?.to_be_bytes());
        out.extend_from_slice(&u32::try_from(table.len()).ok()?.to_be_bytes());
        at += table.len().next_multiple_of(4);
    }
    for (tag, table) in &tables {
        let start = out.len();
        out.extend_from_slice(table);
        if *tag == b"GPOS" {
            mark_to_mark_stops_at_bases(&mut out[start..]);
        }
        out.resize(out.len().next_multiple_of(4), 0);
    }
    SharedFont::from_bytes(out).ok()
}

/// Clear `IgnoreBaseGlyphs` and `IgnoreLigatures` from the flags of each
/// mark-to-mark lookup in `gpos` (LookupType 6, or an extension of one),
/// so that the mark a mark stacks on is looked for among the marks after
/// its own base only.
///
/// `oxideav-ttf` (0.1.11) looks back from the mark for the one to stack it
/// on with the lookup's own flags, and stacks it on the first mark that
/// covers. Where those flags skip bases, as Noto Sans Thai's do (`0x0206`),
/// that steps over the mark's base to the marks of the one before: in
/// ที่นี่ the vowel and tone mark of นี่ were drawn over the ท, above the ท's
/// own. HarfBuzz looks back with the lookup's ignore flags off and stacks
/// a mark only on a mark it finds that way (`MarkMarkPosFormat1::apply`):
/// the base ends the search. Here it ends it too, a base being in no
/// lookup's coverage of the marks to stack on. The two flags do nothing
/// else in such a lookup, whose glyphs are marks. (`IgnoreMarks`, which
/// HarfBuzz also clears for the search, is left: a lookup with it never
/// acts on a mark.)
fn mark_to_mark_stops_at_bases(gpos: &mut [u8]) {
    /// LookupFlag's `IgnoreBaseGlyphs | IgnoreLigatures`, in its low byte.
    const IGNORE_BASES_AND_LIGATURES: u8 = 0x06;
    let word = |gpos: &[u8], at: usize| {
        let b = gpos.get(at..at.checked_add(2)?)?;
        Some(usize::from(u16::from_be_bytes([b[0], b[1]])))
    };
    let Some(list) = word(gpos, 8).filter(|&at| at > 0) else {
        return;
    };
    for k in 0..word(gpos, list).unwrap_or(0) {
        let Some(lookup) = word(gpos, list + 2 + 2 * k).map(|at| list + at) else {
            return;
        };
        let kind = match word(gpos, lookup) {
            // An extension lookup: the type of the subtable it points to.
            Some(9) => word(gpos, lookup + 4)
                .filter(|&subtables| subtables > 0)
                .and_then(|_| word(gpos, lookup + 6))
                .and_then(|sub| word(gpos, lookup + sub + 2)),
            kind => kind,
        };
        if kind == Some(6)
            && let Some(flag) = gpos.get_mut(lookup + 3)
        {
            *flag &= !IGNORE_BASES_AND_LIGATURES;
        }
    }
}

/// The positioning features applied: the ones the OpenType feature registry
/// has on by default for horizontal text, which is what HarfBuzz, DirectWrite
/// and CoreText apply. Not `palt`, `halt`, `vhal`, `vpal`, `vkrn`, `cpsp` or
/// the like, which are for an app (or a vertical layout) to ask for.
const POSITION_FEATURES: &[[u8; 4]] = &[
    *b"kern", *b"mark", *b"mkmk", *b"curs", *b"dist", *b"abvm", *b"blwm",
];

/// What a run of one script is positioned as.
#[derive(Clone, Copy)]
struct RunKind {
    /// The OpenType tags its script goes by, newest first.
    tags: &'static [[u8; 4]],
    /// Whether it is drawn right to left: the caller reverses the glyphs
    /// of such a run (see [`shape`]), so its marks are placed for that
    /// order.
    rtl: bool,
    /// Whether the script's marks can take room (the spacing vowel signs
    /// of the Indic scripts, Khmer and Hangul jamo, which some fonts class
    /// as marks): elsewhere a mark has no advance, whatever the font's
    /// metrics say.
    spacing_marks: bool,
}

impl RunKind {
    /// Latin, or text of no script (digits, punctuation, symbols).
    const LATIN: RunKind = RunKind {
        tags: &[*b"latn"],
        rtl: false,
        spacing_marks: false,
    };

    /// An emoji sequence: no script.
    const EMOJI: RunKind = RunKind {
        tags: &[*b"DFLT"],
        rtl: false,
        spacing_marks: false,
    };

    /// `piece`, a run of `script`.
    fn of(script: Script, piece: &str) -> RunKind {
        RunKind {
            tags: ot_script_tags(script),
            rtl: piece
                .chars()
                .any(|c| matches!(bidi_class(c), BidiClass::R | BidiClass::AL)),
            spacing_marks: matches!(
                script,
                Script::Devanagari
                    | Script::Bengali
                    | Script::Gurmukhi
                    | Script::Gujarati
                    | Script::Oriya
                    | Script::Tamil
                    | Script::Telugu
                    | Script::Kannada
                    | Script::Malayalam
                    | Script::Sinhala
                    | Script::Khmer
                    | Script::Hangul
            ),
        }
    }
}

/// What a face's layout tables have for a run's script.
struct Tables {
    /// The script tag its substitutions go by, if `ccmp` is among them.
    ccmp: Option<[u8; 4]>,
    /// The same for `calt`.
    calt: Option<[u8; 4]>,
    /// The script tag its positioning goes by.
    gpos: [u8; 4],
}

impl Tables {
    /// A font lists its features per script: the run's own (by one of its
    /// tags), else the default script's, else Latin's (what fonts made
    /// before `DFLT` list everything under). Each table is asked on its
    /// own: a font can have a script in one and not the other.
    fn of(font: &oxideav_ttf::Font<'_>, kind: RunKind) -> Tables {
        const LAST: &[[u8; 4]] = &[*b"DFLT", *b"dflt", *b"latn"];
        let candidates = || kind.tags.iter().chain(LAST).copied();
        let gsub = candidates()
            .map(|tag| (tag, font.gsub_features_for_script(tag, None)))
            .find(|(_, features)| !features.is_empty());
        let listed = |feature: &[u8; 4]| {
            gsub.as_ref()
                .filter(|(_, features)| features.iter().any(|f| &f.tag == feature))
                .map(|&(tag, _)| tag)
        };
        Tables {
            ccmp: listed(b"ccmp"),
            calt: listed(b"calt"),
            gpos: candidates()
                .find(|&tag| !font.gpos_features_for_script(tag, None).is_empty())
                .unwrap_or(*b"DFLT"),
        }
    }
}

/// `glyphs` after the lookups of substitution `feature` under `script`,
/// through `oxideav-ttf`'s lookup engine: each lookup over the whole run
/// in the font's order, skipping what its flags say to skip (the marks
/// between a consonant and the tone mark a Thai font swaps for a smaller
/// one, say).
fn substitute(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[u16],
    script: [u8; 4],
    feature: [u8; 4],
) -> Vec<u16> {
    let run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .map(|(i, &gid)| RunGlyph::new(gid, i as u32))
        .collect();
    font.shape_glyphs(&run, &ShapeOptions::new(script).with_feature(feature))
        .iter()
        .map(|g| g.glyph_id)
        .collect()
}

/// `glyphs` (substituted already, in logical order) with their advances
/// and offsets in pixels: the font's metrics, then its [default
/// positioning features](POSITION_FEATURES) for the run's script, lookup
/// by lookup in the font's order (kerning from the `kern` table where
/// `GPOS` has none). Marks are attached to their base, and to each other,
/// against final positions.
///
/// The glyphs come back in logical order too. In a right-to-left run they
/// are positioned for being drawn in reverse, which is what the caller
/// does with them.
fn position(
    font: &oxideav_ttf::Font<'_>,
    glyphs: &[u16],
    script: [u8; 4],
    kind: RunKind,
    scale: f32,
    face_idx: u16,
) -> Vec<PositionedGlyph> {
    let mut options = ShapeOptions::new(script).with_zero_mark_advances(!kind.spacing_marks);
    if kind.rtl {
        options = options.with_direction(Direction::RightToLeft);
    }
    for &feature in POSITION_FEATURES {
        options = options.with_feature(feature);
    }
    let run: Vec<RunGlyph> = glyphs
        .iter()
        .enumerate()
        .map(|(i, &gid)| RunGlyph::new(gid, i as u32))
        .collect();
    let px = |units: i32| units as f32 * scale;
    let mut out: Vec<PositionedGlyph> = font
        .shape_glyphs(&run, &options)
        .iter()
        .map(|g| PositionedGlyph {
            glyph_id: g.glyph_id,
            x_offset: px(g.x_offset),
            // Font units go up, pixels down.
            y_offset: 0.0 - px(g.y_offset),
            x_advance: px(g.x_advance),
            face_idx,
        })
        .collect();
    if kind.rtl {
        // The engine hands a right-to-left run back in drawing order.
        out.reverse();
    }
    out
}

/// Per face, by its stable id.
static FACES: Mutex<Option<HashMap<u64, Arc<FaceShaping>>>> = Mutex::new(None);

/// The ligature lookups of `font` that belong to a default-on feature.
fn default_ligatures(font: &oxideav_ttf::Font<'_>) -> Vec<u16> {
    let ligatures: Vec<u16> = font
        .gsub_lookup_list()
        .into_iter()
        .filter(|&(_, kind, _)| kind == LIGATURE)
        .map(|(i, _, _)| i)
        .collect();
    if ligatures.is_empty() {
        return ligatures;
    }
    let mut on = std::collections::HashSet::new();
    for &script in SCRIPTS {
        for feature in font.gsub_features_for_script(script, None) {
            if DEFAULT_FEATURES.contains(&feature.tag) {
                on.extend(feature.lookup_indices);
            }
        }
    }
    ligatures.into_iter().filter(|i| on.contains(i)).collect()
}

fn face_shaping(face: &Face) -> Arc<FaceShaping> {
    let id = crate::render::font::stable_id(face);
    let mut cache = FACES.lock().unwrap_or_else(|e| e.into_inner());
    let map = cache.get_or_insert_with(HashMap::new);
    if let Some(l) = map.get(&id) {
        return l.clone();
    }
    let info = face
        .with_font(|font| {
            let gsub = !font.gsub_lookup_list().is_empty();
            let header = super::morx::face_header(face.raw_bytes(), face.subfont_index());
            FaceShaping {
                ligatures: default_ligatures(font),
                morx: if gsub {
                    None
                } else {
                    super::morx::find_table(face.raw_bytes(), header, b"morx").map(<[u8]>::to_vec)
                },
                color: font.has_color_layers() || font.has_sbix() || font.has_color_bitmaps(),
                font: layout_font(face),
            }
        })
        .unwrap_or_default();
    let info = Arc::new(info);
    map.insert(id, info.clone());
    info
}

/// `text` shaped through `chain` at `size_px`, with the default features
/// only. Also reports whether any emoji sequence still needs a fallback.
///
/// The glyphs are in the text's order. Those of right-to-left text (Arabic
/// or Hebrew letters) are placed for being drawn last to first, which is
/// what layout does with a right-to-left run: the caller reverses them.
pub(crate) fn shape(chain: &FaceChain, text: &str, size_px: f32) -> (Vec<PositionedGlyph>, bool) {
    if text.is_empty() || size_px <= 0.0 {
        return (Vec::new(), false);
    }
    let sequences = emoji_seq::sequences(text);
    if sequences.is_empty() {
        return (shape_text(chain, text, size_px), false);
    }
    // Each emoji sequence on its own, in the color face that has it; the
    // text between them as usual.
    let mut out = Vec::new();
    let mut at = 0;
    let mut missing_emoji = false;
    for seq in sequences {
        let piece = &text[seq.clone()];
        let Some(mut run) = shape_sequence(chain, piece, size_px) else {
            missing_emoji = true;
            continue; // no color face has it: shaped with the text around it
        };
        missing_emoji |= !run.joined;
        if at < seq.start {
            out.append(&mut shape_text(chain, &text[at..seq.start], size_px));
        }
        out.append(&mut run.glyphs);
        at = seq.end;
    }
    if at < text.len() {
        out.append(&mut shape_text(chain, &text[at..], size_px));
    }
    (out, missing_emoji)
}

/// The characters that only say where a line may break (U+200B ZERO WIDTH
/// SPACE, U+00AD SOFT HYPHEN) or may not (U+2060 WORD JOINER, U+FEFF ZERO
/// WIDTH NO-BREAK SPACE): they take no room and draw nothing, whatever a
/// font has for them, which is often nothing (the missing-glyph box, an em
/// wide) and for the soft hyphen often a hyphen. The hyphen of a line that
/// breaks at a soft hyphen is the layout's to draw (see
/// [`linebreak`](super::linebreak)).
fn is_break_control(c: char) -> bool {
    matches!(c, '\u{00AD}' | '\u{200B}' | '\u{2060}' | '\u{FEFF}')
}

/// `text` (no emoji sequence in it, or none a color face has) shaped
/// through `chain`: the text between its [break
/// controls](is_break_control), each of those a space's glyph with no
/// advance, so that the run still has a glyph per character.
fn shape_text(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    if !text.contains(is_break_control) {
        return shape_plain(chain, text, size_px);
    }
    let blank = chain
        .face(0)
        .with_font(|font| font.glyph_index(' '))
        .ok()
        .flatten()
        .filter(|gid| *gid != 0)
        .map(|glyph_id| PositionedGlyph {
            glyph_id,
            x_offset: 0.0,
            y_offset: 0.0,
            x_advance: 0.0,
            face_idx: 0,
        });
    let mut out = Vec::new();
    let mut at = 0;
    for (i, c) in text.char_indices().filter(|(_, c)| is_break_control(*c)) {
        if at < i {
            out.append(&mut shape_plain(chain, &text[at..i], size_px));
        }
        out.extend(blank);
        at = i + c.len_utf8();
    }
    if at < text.len() {
        out.append(&mut shape_plain(chain, &text[at..], size_px));
    }
    out
}

/// [`shape_text`] for text with no break control in it: cut into runs of
/// one script, since a font lists its features per script (punctuation,
/// digits and spaces go with the letters before them), each run mapped to
/// glyphs through the chain. Kerning stops at a run's end, as it does at
/// a change of font.
fn shape_plain(chain: &FaceChain, text: &str, size_px: f32) -> Vec<PositionedGlyph> {
    // Latin and what has no script: one run, mapped without the chain.
    if let Some(mapped) = simple_mapping(chain, text) {
        return shape_mapped(chain, &mapped, RunKind::LATIN, size_px)
            .unwrap_or_else(|| chain.shape(text, size_px).unwrap_or_default());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    let mut at = 0;
    for run in script_runs(&chars) {
        let len: usize = chars[run.start..run.end].iter().map(|c| c.len_utf8()).sum();
        let piece = &text[at..at + len];
        at += len;
        let split = matches!(run.script, Script::Thai | Script::Lao)
            .then(|| split_sara_am(piece, |am, parts| has_parts(chain, am, parts)))
            .flatten();
        let piece = split.as_deref().unwrap_or(piece);
        // The chain's own mapping, after its Arabic joining, Indic
        // reordering and keeping marks with their base. It positions the
        // glyphs too, which is thrown away: so only for text that needs it.
        let Ok(glyphs) = chain.shape_with_features(piece, size_px, &[]) else {
            continue;
        };
        let mapped: Vec<(u16, u16)> = glyphs.iter().map(|g| (g.face_idx, g.glyph_id)).collect();
        match shape_mapped(chain, &mapped, RunKind::of(run.script, piece), size_px) {
            Some(mut run) => out.append(&mut run),
            None => out.append(&mut chain.shape(piece, size_px).unwrap_or_default()),
        }
    }
    out
}

/// Thai SARA AM (U+0E33) and Lao AM (U+0EB3) as the two signs each stands
/// for, the ring (NIKHAHIT) then SARA AA, with the ring moved before the
/// marks written above the consonant ahead of it: a font can then put the
/// ring on the consonant and the tone mark over the ring, which it can't
/// with the ring drawn as part of the vowel. What HarfBuzz and Uniscribe do
/// before they look at the font.
///
/// `None` when `piece` has no such vowel. One is left whole unless
/// `has_parts` says, of the vowel and its two parts, that they can be
/// drawn.
fn split_sara_am(piece: &str, has_parts: impl Fn(char, [char; 2]) -> bool) -> Option<String> {
    const SARA_AM: [char; 2] = ['\u{0E33}', '\u{0EB3}'];
    if !piece.contains(SARA_AM) {
        return None;
    }
    // The marks drawn above a consonant (Lao's are Thai's, 0x80 further).
    let above = |c: char| {
        matches!(
            c as u32 & !0x80,
            0x0E31 | 0x0E34..=0x0E37 | 0x0E3B | 0x0E47..=0x0E4E
        )
    };
    let mut out: Vec<char> = Vec::with_capacity(piece.len());
    for c in piece.chars() {
        let parts = SARA_AM
            .contains(&c)
            .then(|| char::from_u32(c as u32 + 0x1A).zip(char::from_u32(c as u32 - 1)))
            .flatten()
            .filter(|&(ring, aa)| has_parts(c, [ring, aa]));
        let Some((ring, aa)) = parts else {
            out.push(c);
            continue;
        };
        let mut at = out.len();
        while at > 0 && above(out[at - 1]) {
            at -= 1;
        }
        out.insert(at, ring);
        out.push(aa);
    }
    Some(out.into_iter().collect())
}

/// Whether the face of `chain` that draws `whole` has both `parts` too: a
/// vowel is split only if the same font draws what it is split into.
fn has_parts(chain: &FaceChain, whole: char, parts: [char; 2]) -> bool {
    (0..chain.len() as u16)
        .map(|idx| chain.face(idx))
        .find(|face| has_glyph(face, whole))
        .is_some_and(|face| parts.iter().all(|&c| has_glyph(face, c)))
}

/// Whether `face` has a glyph for `c`.
fn has_glyph(face: &Face, c: char) -> bool {
    matches!(face.with_font(|font| font.glyph_index(c)), Ok(Some(gid)) if gid != 0)
}

/// A run of one script, given as each glyph's face and id: every stretch
/// one face draws is shaped in that face. `None` if a face can't be read.
fn shape_mapped(
    chain: &FaceChain,
    mapped: &[(u16, u16)],
    kind: RunKind,
    size_px: f32,
) -> Option<Vec<PositionedGlyph>> {
    let mut out = Vec::with_capacity(mapped.len());
    let mut start = 0;
    while start < mapped.len() {
        let face_idx = mapped[start].0;
        let mut end = start + 1;
        while end < mapped.len() && mapped[end].0 == face_idx {
            end += 1;
        }
        let gids: Vec<u16> = mapped[start..end].iter().map(|g| g.1).collect();
        let face = chain.face(face_idx);
        let info = face_shaping(face);
        let mut run = info.with_font(face, |font| {
            shape_run(font, &gids, size_px, face_idx, &info, kind)
        })?;
        out.append(&mut run);
        start = end;
    }
    Some(out)
}

/// Whether the chain maps `c` on its own, from the first face that has it:
/// Latin before the combining marks, and the punctuation, currency,
/// letterlike and arrow blocks without the joiners and direction marks.
/// No combining mark, Arabic or Indic letter is among them, which are what
/// the chain's joining, reordering and mark handling change.
fn maps_alone(c: char) -> bool {
    matches!(c,
        '\0'..='\u{02FF}'
        | '\u{2000}'..='\u{200B}'
        | '\u{2010}'..='\u{2027}'
        | '\u{202F}'..='\u{205F}'
        | '\u{20A0}'..='\u{20CF}'
        | '\u{2100}'..='\u{21FF}')
}

/// The chain's mapping of `text` when every character [maps
/// alone](maps_alone): each from the first face that has it (the
/// primary's `.notdef` if none does). That is what the chain's own mapping
/// gives such text, without the positioning pass that comes with it.
fn simple_mapping(chain: &FaceChain, text: &str) -> Option<Vec<(u16, u16)>> {
    if !text.chars().all(maps_alone) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        let mut found = (0, 0);
        for idx in 0..chain.len() as u16 {
            match chain.face(idx).with_font(|font| font.glyph_index(ch)) {
                Ok(Some(gid)) if gid != 0 => {
                    found = (idx, gid);
                    break;
                }
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        out.push(found);
    }
    Some(out)
}

/// One face's run: `ccmp`, the face's default ligatures (lookup by lookup)
/// and `calt`, then [positioning](position). A face with a `morx` table
/// and no `GSUB` goes through its `morx` instead.
///
/// `ccmp` and `calt` are the run's script's: a Thai font lists under
/// `thai` alone the `ccmp` that picks a tone mark's form over an upper
/// vowel or beside a tall consonant.
fn shape_run(
    font: &oxideav_ttf::Font<'_>,
    gids: &[u16],
    size_px: f32,
    face_idx: u16,
    info: &FaceShaping,
    kind: RunKind,
) -> Vec<PositionedGlyph> {
    let scale = size_px / font.units_per_em().max(1) as f32;
    let tables = Tables::of(font, kind);
    if let Some(morx) = &info.morx {
        let (shaped, _) = super::morx::apply(morx, font.glyph_count(), gids);
        return position(font, &shaped, tables.gpos, kind, scale, face_idx);
    }
    let mut shaped = match tables.ccmp {
        Some(script) => substitute(font, gids, script, *b"ccmp"),
        None => gids.to_vec(),
    };
    // Each lookup over the whole run in turn, as OpenType applies them: a
    // later lookup sees an earlier one's ligatures (Segoe UI Emoji forms
    // the emoji heart of U+2764 U+FE0F before the couple it is part of).
    for &lookup in info.ligatures.iter() {
        let mut out = Vec::with_capacity(shaped.len());
        let mut i = 0;
        while i < shaped.len() {
            if let Some((glyph, count)) = font.gsub_apply_lookup_type_4(lookup, &shaped[i..])
                && count >= 2
                && i + count <= shaped.len()
            {
                out.push(glyph);
                i += count;
            } else {
                out.push(shaped[i]);
                i += 1;
            }
        }
        shaped = out;
    }
    if let Some(script) = tables.calt {
        shaped = substitute(font, &shaped, script, *b"calt");
    }
    position(font, &shaped, tables.gpos, kind, scale, face_idx)
}

struct Sequence {
    glyphs: Vec<PositionedGlyph>,
    joined: bool,
}

/// The first color face that joins the whole sequence wins. Segoe UI Emoji
/// has regional indicators but no country flags: keep its letters only if
/// no later face joins them. Prefer parts to missing-glyph boxes.
fn shape_sequence(chain: &FaceChain, seq: &str, size_px: f32) -> Option<Sequence> {
    let mut parts = None;
    let mut incomplete = None;
    for face_idx in 0..chain.len() as u16 {
        let Some(run) = sequence_in_face(chain, face_idx, seq, size_px) else {
            continue;
        };
        if run.glyphs.iter().any(|g| g.glyph_id == 0) {
            incomplete.get_or_insert(Sequence {
                joined: false,
                ..run
            });
        } else if run.joined {
            return Some(run);
        } else {
            parts.get_or_insert(run);
        }
    }
    parts.or(incomplete)
}

/// Selectors and joiners the face doesn't map are left out. The sequence
/// is tried with the face's own selector glyphs and without them (fonts
/// list their sequences either way; HarfBuzz skips them when matching),
/// and the form with fewer glyphs wins. What joiners and selectors are
/// left (a ZWJ sequence the font lacks draws as its parts) are dropped.
fn sequence_in_face(chain: &FaceChain, face_idx: u16, seq: &str, size_px: f32) -> Option<Sequence> {
    let face = chain.face(face_idx);
    let info = face_shaping(face);
    if !info.color {
        return None;
    }
    info.with_font(face, |font| {
        let base = font
            .glyph_index(seq.chars().next()?)
            .filter(|&gid| gid != 0)?;
        let chars: Vec<char> = seq.chars().collect();
        // Each character with its glyph, and its glyph for the selector
        // after it (`cmap` format 14) where the font has one.
        let mut mapped: Vec<(char, u16, u16)> = Vec::with_capacity(chars.len());
        for (k, &c) in chars.iter().enumerate() {
            let gid = font.glyph_index(c).unwrap_or(0);
            let selected = match chars.get(k + 1).copied() {
                Some(vs @ (emoji_seq::VS15 | emoji_seq::VS16)) => font
                    .lookup_variation(c, vs)
                    .filter(|&g| g != 0)
                    .unwrap_or(gid),
                _ => gid,
            };
            if gid == 0 && emoji_seq::is_invisible(c) {
                continue;
            }
            mapped.push((c, gid, selected));
        }
        let invisible: Vec<u16> = mapped
            .iter()
            .filter(|(c, ..)| emoji_seq::is_invisible(*c))
            .map(|&(_, g, _)| g)
            .collect();
        let selector = |c: char| c == emoji_seq::VS15 || c == emoji_seq::VS16;
        // How many glyphs are left other than joiners and selectors (a
        // sequence drawn as one has one, or one and an empty glyph Apple
        // Color Emoji leaves after some ligatures; a keycap's combining
        // mark has no advance, yet is a glyph), then how wide the run is
        // (Segoe UI Emoji draws a couple as three layers over each other,
        // as many glyphs as its parts but one emoji wide).
        let rank = |run: &[PositionedGlyph]| {
            let left = run
                .iter()
                .filter(|g| !invisible.contains(&g.glyph_id))
                .count();
            let width: f32 = run.iter().map(|g| g.x_advance).sum();
            (left, (width * 64.0).round() as i64)
        };
        // The forms tried: the selectors' own glyphs for their characters
        // or not, and the selectors kept or left out.
        let has_selector = mapped.iter().any(|&(c, ..)| selector(c));
        let has_variant = mapped.iter().any(|&(_, g, v)| g != v);
        let mut best: Option<Vec<PositionedGlyph>> = None;
        for use_variant in [true, false] {
            if !use_variant && !has_variant {
                continue;
            }
            for keep_selectors in [true, false] {
                if !keep_selectors && !has_selector {
                    continue;
                }
                let gids: Vec<u16> = mapped
                    .iter()
                    .filter(|&&(c, ..)| keep_selectors || !selector(c))
                    .map(|&(_, g, v)| if use_variant { v } else { g })
                    .collect();
                let run = shape_run(font, &gids, size_px, face_idx, &info, RunKind::EMOJI);
                if best.as_ref().is_none_or(|b| rank(&run) < rank(b)) {
                    best = Some(run);
                }
            }
        }
        let mut best = best.unwrap_or_default();
        best.retain(|g| !invisible.contains(&g.glyph_id));
        // Segoe can draw one emoji in several overlaid layers. Only one
        // advances. Ignoring a subdivision flag's tags also leaves one
        // advance, but the unchanged black flag gives it away.
        let joined = best.iter().filter(|g| g.x_advance > 0.0).count() == 1
            && !(seq.chars().any(emoji_seq::is_tag) && best.iter().any(|g| g.glyph_id == base));
        Some(Sequence {
            glyphs: best,
            joined,
        })
    })
    .flatten()
}

#[cfg(test)]
#[path = "shaping_tests.rs"]
mod tests;
