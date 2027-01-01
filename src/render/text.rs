//! Text: font loading and shaping, bridged to the scene graph via
//! `oxideav-scribe`.
//!
//! A [`Font`] wraps a scribe `FaceChain`. [`Scene::fill_text`](crate::render::Scene)
//! shapes a string into positioned glyph outlines and emits them as
//! `oxideav-core` nodes, so text composites through the same CPU rasterizer as
//! every other primitive — no separate text pipeline.
//!
//! Apps provide font bytes via [`Font::from_bytes`]; [`Font::system_default`]
//! is a convenience that probes common OS font locations (handy for examples
//! and tests, not meant for shipping apps).

use crate::geometry::{Point, Rect, ScaleFactor, Size};
use crate::layout::LayoutDirection;
use crate::render::bidi::{
    ParagraphLevels, TextDirection, VisualChar, boundary_carets, caret_boundary, has_strong,
    visual_order,
};
use crate::render::color_glyph::ColorGlyph;
use crate::render::font::{Chain, FaceSource, Family, FontStyle, FontWeight, Synthesis, Variant};
use crate::render::scene::Scene;
use crate::render::shaping::PositionedGlyph;
use crate::render::software::SoftwareRenderer;
use crate::render::{Color, ImageSource};
use core::fmt;
use core::ops::Range;
use oxideav_core::{Group, LineJoin, Node, Paint, Stroke, Transform2D};
use oxideav_scribe::{Face, Shaper};
use std::sync::{Arc, OnceLock};

/// A shapeable font: a family (its regular, bold, italic … faces) drawn in
/// one [`FontStyle`], with the fonts it falls back to for characters it
/// lacks.
///
/// Cloning is cheap (a handle): give every element or glyph run its own
/// copy. Two fonts are equal when they draw the same faces in the same style.
/// See [`Font::from_family`] for system fonts by name, [`Font::styled`] for
/// other weights and slants, and [`Font::with_fallback`] for fallbacks.
#[derive(Clone)]
pub struct Font {
    pub(crate) family: Arc<Family>,
    pub(crate) style: FontStyle,
    pub(crate) variant: Arc<Variant>,
}

impl PartialEq for Font {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.variant, &other.variant)
    }
}

impl Eq for Font {}

impl core::hash::Hash for Font {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.variant.id.hash(state);
    }
}

/// Shaped glyph runs keyed by text and size (in 1/64 px), one cache per font
/// variant (so per family, style and fallback chain). Cleared wholesale when
/// it grows past [`ShapeCache::MAX`], which a UI's working set of strings
/// stays well under.
///
/// Views rebuild every frame and measure the same strings many times per
/// layout (and again for the window's size limits), so a hit is made cheap:
/// looked up by `&str` without building a key, hashed with
/// [`FastHash`](super::glyph_mask::FastHash) rather than SipHash, and handed
/// out as a shared [`Shaped`] (its width summed once) rather than a copy of
/// its glyphs.
#[derive(Default)]
pub(crate) struct ShapeCache(std::sync::Mutex<ShapeMap>);

/// Runs by size (in 1/64 px), then by text, and how many there are.
#[derive(Default)]
pub(crate) struct ShapeMap {
    by_size: std::collections::HashMap<
        u32,
        std::collections::HashMap<Box<str>, Arc<Shaped>, super::glyph_mask::FastHash>,
        super::glyph_mask::FastHash,
    >,
    len: usize,
}

/// A run shaped once, as the cache keeps it.
pub(crate) struct Shaped {
    pub(crate) glyphs: Vec<PositionedGlyph>,
    /// The sum of the glyphs' advances.
    pub(crate) width: f64,
    /// Whether a glyph is missing from every face (a system fallback may
    /// have it).
    pub(crate) missing: bool,
    /// Whether an emoji sequence failed to join in any color face.
    pub(crate) missing_emoji: bool,
}

impl ShapeCache {
    const MAX: usize = 4096;

    /// Forget every run (the chain they were shaped with changed).
    pub(crate) fn clear(&self) {
        if let Ok(mut map) = self.0.lock() {
            *map = ShapeMap::default();
        }
    }

    /// `text` at `size_px`, shaped through `chain` (asked for only when
    /// the cache doesn't have it).
    pub(crate) fn shape<C: core::ops::Deref<Target = Chain>>(
        &self,
        chain: impl FnOnce() -> C,
        text: &str,
        size_px: f64,
    ) -> Arc<Shaped> {
        let size = (size_px * 64.0).round() as u32;
        if let Ok(map) = self.0.lock()
            && let Some(hit) = map.by_size.get(&size).and_then(|m| m.get(text))
        {
            return hit.clone();
        }
        let (glyphs, missing_emoji) = super::shaping::shape(&chain(), text, size_px as f32);
        let shaped = Arc::new(Shaped {
            width: glyphs.iter().map(|g| g.x_advance).sum::<f32>() as f64,
            missing: glyphs.iter().any(|g| g.glyph_id == 0),
            missing_emoji,
            glyphs,
        });
        if let Ok(mut map) = self.0.lock() {
            if map.len >= Self::MAX {
                *map = ShapeMap::default();
            }
            let runs = map.by_size.entry(size).or_default();
            if runs.insert(text.into(), shaped.clone()).is_none() {
                map.len += 1;
            }
        }
        shaped
    }
}

impl fmt::Debug for Font {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Font")
            .field("family", &self.family_name())
            .field("style", &self.style)
            .field("faces", &self.chain().len())
            .finish()
    }
}

/// Error loading a [`Font`].
#[derive(Debug)]
pub struct FontError(String);

impl FontError {
    pub(crate) fn new(msg: impl Into<String>) -> Self {
        Self(msg.into())
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "font load error: {}", self.0)
    }
}

impl std::error::Error for FontError {}

impl Font {
    /// Load a font from `sfnt` bytes: TrueType or OpenType, with `glyf`,
    /// `CFF ` or `CFF2` outlines, or a collection of them (whose faces all
    /// join the family, the first drawing by default).
    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self, FontError> {
        let faces = FaceSource::from_bytes(bytes)?;
        let first = faces[0].info.clone();
        let style = FontStyle {
            weight: FontWeight(first.weight),
            italic: first.italic,
        };
        let name = Some(first.family).filter(|n| !n.is_empty());
        Font::from_sources(name, faces, style)
    }

    /// Probe common operating-system font locations and load the first
    /// usable sans-serif face, with a symbol fallback and the system's
    /// fallbacks for CJK and emoji (see
    /// [`with_system_fallbacks`](Self::with_system_fallbacks): each is loaded
    /// when text first needs it). Returns `None` if none is found.
    ///
    /// This is what an [`App`](crate::App) draws with when it sets no font of
    /// its own. To choose, use [`Font::from_family`] (a family the user
    /// picked, or a generic one such as `"sans-serif"`), or bundle fonts and
    /// use [`Font::from_bytes`].
    ///
    /// On the web, where there are no system fonts, it's the font the page
    /// handed the app (`stipple.js`'s `font` option), if any.
    pub fn system_default() -> Option<Self> {
        #[cfg(target_arch = "wasm32")]
        {
            crate::platform::backend::web::page_font()
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            Self::probe_system_default()
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn probe_system_default() -> Option<Self> {
        const CANDIDATES: &[&str] = &[
            // Linux (Liberation / DejaVu / Noto are near-ubiquitous).
            "/usr/share/fonts/liberation-fonts/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/noto/NotoSans-Regular.ttf",
            // macOS.
            "/System/Library/Fonts/SFNS.ttf",
            "/System/Library/Fonts/Helvetica.ttc",
            "/Library/Fonts/Arial.ttf",
            // Windows.
            "C:\\Windows\\Fonts\\segoeui.ttf",
            "C:\\Windows\\Fonts\\arial.ttf",
            // Android.
            "/system/fonts/Roboto-Regular.ttf",
            "/system/fonts/NotoSans-Regular.ttf",
            "/system/fonts/DroidSans.ttf",
        ];
        // Faces consulted for glyphs the main font lacks, such as the checkbox's
        // check mark, which Liberation Sans doesn't have.
        const FALLBACKS: &[&str] = &[
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/System/Library/Fonts/Apple Symbols.ttf",
            "C:\\Windows\\Fonts\\seguisym.ttf",
            "/system/fonts/NotoSansSymbols-Regular-Subsetted.ttf",
        ];
        // macOS and iOS: the files Core Text draws the interface and symbols
        // with. iOS keeps them elsewhere than the Mac (`Core/SFUI.ttf`), and
        // the simulator's are under its runtime root, the paths above being
        // the Mac's there.
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if let Some(font) = crate::platform::font_match::system_font_file()
            .and_then(|path| Font::from_file(path).ok())
        {
            let symbols = crate::platform::font_match::family_files("Apple Symbols");
            let fallbacks: Vec<Font> = symbols
                .first()
                .and_then(|path| Font::from_file(path).ok())
                .into_iter()
                .collect();
            return Some(font.refamily(&fallbacks, true));
        }
        let font = CANDIDATES
            .iter()
            .find_map(|path| Font::from_file(path).ok())?;
        let fallbacks: Vec<Font> = FALLBACKS
            .iter()
            .filter_map(|path| Font::from_file(path).ok())
            .collect();
        Some(font.refamily(&fallbacks, true))
    }

    /// Distance from the top of the text box to the baseline, in logical
    /// pixels, at `size_px`.
    pub fn ascent(&self, size_px: f64) -> f64 {
        self.chain().primary().ascent_px(size_px as f32) as f64
    }

    /// Distance from the top of a line to its baseline at `size_px`, placing
    /// capital letters at the line's vertical center.
    ///
    /// Fonts disagree about what "ascent" means and where line spacing goes, so a
    /// box's metrics alone leave text visibly high or low in a button. Measuring
    /// the capitals centers text the same way under any font.
    pub fn baseline(&self, size_px: f64) -> f64 {
        (self.line_height(size_px) + self.cap_height_em() * size_px) / 2.0
    }

    /// The measured height of a capital "H", per em.
    pub(crate) fn cap_height_em(&self) -> f64 {
        *self
            .variant
            .cap_height
            .get_or_init(|| self.measure_ink_height("H"))
    }

    /// The measured height of an "x", per em.
    pub(crate) fn x_height_em(&self) -> f64 {
        *self
            .variant
            .x_height
            .get_or_init(|| self.measure_ink_height("x"))
    }

    /// Rasterize `text` at a large size and measure its inked height, per em.
    fn measure_ink_height(&self, text: &str) -> f64 {
        const EM: f64 = 128.0;
        let side = (EM * 2.0) as u32;
        let mut scene = Scene::new(Size::new(side as f64, side as f64));
        let glyphs = Shaper::shape_to_paths(&self.chain(), text, EM as f32);
        let run = glyphs
            .into_iter()
            .map(|(_, node, transform)| {
                let glyph = Group::new()
                    .with_transform(transform)
                    .with_child(recolor(node, Color::WHITE));
                Node::Group(glyph)
            })
            .collect();
        let placed = Group::new()
            .with_transform(Transform2D::translate(8.0, EM as f32 * 1.5))
            .with_children(run);
        scene.push_node(Node::Group(placed));
        let pixmap = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        let inked = |y: u32| (0..side).any(|x| pixmap.pixel(x, y).is_some_and(|p| p[3] > 127));
        let top = (0..side).find(|y| inked(*y));
        let bottom = (0..side).rev().find(|y| inked(*y));
        match (top, bottom) {
            (Some(top), Some(bottom)) => (bottom - top + 1) as f64 / EM,
            // A font without the letter: its ascent is the closest thing it
            // reports.
            _ => self.ascent(1.0),
        }
    }

    /// Full line height (ascent + descent + line gap) at `size_px`.
    pub fn line_height(&self, size_px: f64) -> f64 {
        self.chain().primary().line_height_px(size_px as f32) as f64
    }

    /// Summed advance width of a single line (no newlines) at `size_px`.
    fn line_width(&self, line: &str, size_px: f64) -> f64 {
        self.shaped_run(line, size_px).width
    }

    /// Measure the rendered size of `text` at `size_px`: the widest line's
    /// advance width × the number of newline-separated lines times line height.
    /// A trailing newline counts as an extra (empty) line.
    pub fn measure(&self, text: &str, size_px: f64) -> Size {
        let mut max_w: f64 = 0.0;
        let mut lines = 0usize;
        for line in text.split('\n') {
            lines += 1;
            max_w = max_w.max(self.line_width(line, size_px));
        }
        Size::new(max_w, self.line_height(size_px) * lines as f64)
    }

    /// Greedily wrap `text` to lines no wider than `max_width` logical pixels at
    /// `size_px`, breaking where the Unicode Line Breaking Algorithm (UAX #14)
    /// allows: after spaces and hyphens; between the characters of Japanese
    /// and Chinese, though not before closing punctuation or a small kana,
    /// nor after an opening bracket; at U+200B ZERO WIDTH SPACE (the way to
    /// mark where Thai, Lao or Khmer may break); never at a no-break space
    /// (U+00A0) or a word joiner (U+2060). The space a line breaks at is on
    /// neither line. Existing `\n` are hard breaks. A word wider than
    /// `max_width` by itself is cut between two of its characters, wherever
    /// it stops fitting. Returns at least one line.
    ///
    /// A word also breaks at a soft hyphen (U+00AD), which otherwise draws
    /// nothing and takes no room. The line that breaks at one is returned
    /// with a hyphen after it (U+2010, or U+002D in a font without it) and
    /// fits `max_width` with it: the one character of the lines that isn't
    /// in `text`. `"Donau\u{AD}dampf\u{AD}schiff"`, with room for
    /// "Donaudampf‐" and no more, comes back as
    /// `["Donau\u{AD}dampf\u{AD}\u{2010}", "schiff"]`.
    pub fn wrap(&self, text: &str, size_px: f64, max_width: f64) -> Vec<String> {
        let styling = Styling::plain(self, size_px);
        let mut out = Vec::new();
        let mut start = 0;
        for hard in text.split('\n') {
            let para = start..start + hard.len();
            for line in styling.wrap_ranges(text, para, max_width) {
                let mut shown = hard[line.range].to_string();
                if line.hyphen {
                    shown.push_str(self.hyphen(size_px).0);
                }
                out.push(shown);
            }
            start += hard.len() + 1;
        }
        out
    }

    /// Lay out `text` at `size_px` for drawing, caret placement and
    /// hit-testing, running the Unicode Bidirectional Algorithm over each
    /// paragraph (`\n` separates paragraphs).
    ///
    /// `direction` sets each paragraph's base direction, or detects it from the
    /// paragraph's first strong character. With `max_width`, paragraphs
    /// word-wrap to that width as [`wrap`](Self::wrap) does. Right-to-left
    /// paragraphs are aligned to the right edge of the layout's
    /// [alignment width](TextLayout::align_width).
    pub fn layout<'a>(
        &self,
        text: &'a str,
        size_px: f64,
        direction: TextDirection,
        max_width: Option<f64>,
    ) -> TextLayout<'a> {
        self.layout_with(text, size_px, direction, max_width, LayoutDirection::Ltr)
    }

    /// [`layout`](Self::layout) with [`TextDirection::Auto`], for text inside
    /// a UI laid out in `ui` direction, as the widgets lay theirs out. Left to
    /// right it is the same as `layout`. Right to left, a paragraph with no
    /// strong character (an empty field, a number) runs right to left instead
    /// of left to right, and every line lines up against the right edge of
    /// the alignment width, whatever its own direction. (With an explicit
    /// `Ltr` or `Rtl` direction the UI's makes no difference: use `layout`.)
    pub fn layout_in<'a>(
        &self,
        text: &'a str,
        size_px: f64,
        max_width: Option<f64>,
        ui: LayoutDirection,
    ) -> TextLayout<'a> {
        self.layout_with(text, size_px, TextDirection::Auto, max_width, ui)
    }

    /// [`layout`](Self::layout) into the region `flow` describes, around its
    /// objects: floats, shapes placed anywhere, images whose transparent
    /// pixels text may run over. See
    /// [`TextFlow`](crate::render::TextFlow).
    pub fn layout_flow<'a>(
        &self,
        text: &'a str,
        size_px: f64,
        flow: &crate::render::TextFlow,
    ) -> TextLayout<'a> {
        Styling::plain(self, size_px).layout_flow(
            text,
            flow.direction,
            Some(flow.width),
            LayoutDirection::Ltr,
            Some(flow),
        )
    }

    /// [`layout`](Self::layout) in direction `direction` inside a UI laid out
    /// in `ui` direction: [`layout_in`](Self::layout_in) when `direction` is
    /// `Auto`, `layout` otherwise.
    pub(crate) fn layout_with<'a>(
        &self,
        text: &'a str,
        size_px: f64,
        direction: TextDirection,
        max_width: Option<f64>,
        ui: LayoutDirection,
    ) -> TextLayout<'a> {
        Styling::plain(self, size_px).layout(text, direction, max_width, ui)
    }
}

/// The side of the square handles at the corners of a selected image's
/// frame, in logical pixels.
pub(crate) const SELECTION_HANDLE: f64 = 8.0;

/// One look a stretch of a [`TextLayout`] is drawn in: a font at a size, a
/// color and decoration of its own (else the ones the layout is drawn with),
/// or an inline image in place of its one character.
#[derive(Clone, Debug)]
pub(crate) struct SpanFace {
    pub font: Font,
    pub size: f64,
    pub color: Option<Color>,
    pub decoration: Option<crate::render::Decoration>,
    /// Filled behind the stretch, as tall as its line.
    pub background: Option<Color>,
    pub icon: Option<(ImageSource, Size)>,
    /// A floating image anchored at this span's one character (which then
    /// takes no room in the line): text flows around it.
    pub float: Option<Arc<crate::render::flow::FloatImage>>,
    /// An inline image's width relative to the text's, resolved at layout.
    pub icon_width: Option<crate::render::RelativeWidth>,
    /// An inline image's selection frame.
    pub frame: Option<Color>,
}

impl SpanFace {
    /// Text in `font` at `size`, in the layout's color and decoration.
    pub(crate) fn plain(font: &Font, size: f64) -> Self {
        Self {
            font: font.clone(),
            size,
            color: None,
            decoration: None,
            background: None,
            icon: None,
            float: None,
            icon_width: None,
            frame: None,
        }
    }

    /// The height of the middle of the capitals above the baseline: where an
    /// inline image is centered.
    pub(super) fn cap_middle(&self) -> f64 {
        self.font.cap_height_em() * self.size / 2.0
    }

    /// How far it reaches above the baseline.
    pub(super) fn ascent(&self) -> f64 {
        match &self.icon {
            Some((_, s)) => self.cap_middle() + s.height / 2.0,
            None => self.font.baseline(self.size),
        }
    }

    /// How far it reaches below the baseline.
    pub(super) fn descent(&self) -> f64 {
        match &self.icon {
            Some((_, s)) => (s.height / 2.0 - self.cap_middle()).max(0.0),
            None => self.font.line_height(self.size) - self.font.baseline(self.size),
        }
    }

    /// The advance of `piece` (no newlines) in this look.
    fn width(&self, piece: &str) -> f64 {
        match &self.icon {
            Some((_, s)) => s.width * piece.chars().count() as f64,
            None => self.font.line_width(piece, self.size),
        }
    }

    /// The hyphen that ends a line breaking at a soft hyphen in this look
    /// (see [`Font::hyphen`]): none in place of an inline image.
    fn hyphen(&self) -> Option<(&'static str, Arc<Shaped>)> {
        (self.icon.is_none() && self.size > 0.0).then(|| self.font.hyphen(self.size))
    }
}

/// A display line of a wrapped paragraph.
#[derive(Clone, Debug, PartialEq)]
struct Wrapped {
    /// Its bytes, relative to the paragraph.
    range: Range<usize>,
    /// Whether it breaks at a soft hyphen (U+00AD): it then ends with a
    /// hyphen that isn't in the text.
    hyphen: bool,
}

/// The looks of a layout's text: [`SpanFace`]s, and from which byte on each
/// is used. The first span starts at 0.
#[derive(Clone, Debug)]
pub(crate) struct Styling {
    pub(super) faces: Vec<SpanFace>,
    /// `(start byte, face index)`, by start.
    pub(super) spans: Vec<(usize, usize)>,
}

impl Styling {
    /// All of the text in `font` at `size`.
    pub(crate) fn plain(font: &Font, size: f64) -> Self {
        Self {
            faces: vec![SpanFace::plain(font, size)],
            spans: vec![(0, 0)],
        }
    }

    /// `faces`, used from each span's start byte on; `base` where no span
    /// starts at 0 (and for empty text).
    pub(crate) fn new(base: SpanFace, faces: Vec<SpanFace>, spans: Vec<(usize, usize)>) -> Self {
        let mut all = vec![base];
        all.extend(faces);
        let mut out: Vec<(usize, usize)> = spans.into_iter().map(|(s, f)| (s, f + 1)).collect();
        if out.first().is_none_or(|s| s.0 > 0) {
            out.insert(0, (0, 0));
        }
        Self {
            faces: all,
            spans: out,
        }
    }

    /// The span holding byte `b`.
    pub(super) fn span_at(&self, b: usize) -> usize {
        self.spans.partition_point(|s| s.0 <= b).saturating_sub(1)
    }

    /// Where span `k` ends.
    pub(super) fn span_end(&self, k: usize) -> usize {
        self.spans.get(k + 1).map_or(usize::MAX, |s| s.0)
    }

    /// Size the inline images whose width is relative to the text's for a
    /// text `width` wide (`None`: unbounded).
    pub(crate) fn resolve_icons(&mut self, width: Option<f64>) {
        for f in &mut self.faces {
            if let (Some(rel), Some((source, size))) = (f.icon_width, f.icon.as_mut()) {
                let natural = source.size();
                let w = rel.resolve(width, size.width);
                let h = if natural.width > 0.0 {
                    w * natural.height / natural.width
                } else {
                    w
                };
                *size = Size::new(w, h);
            }
        }
    }

    /// The look of byte `b`.
    pub(super) fn face_at(&self, b: usize) -> &SpanFace {
        &self.faces[self.spans[self.span_at(b)].1]
    }

    /// The advance of `text[r]` (no newlines), each span in its look.
    pub(super) fn width(&self, text: &str, r: Range<usize>) -> f64 {
        let mut w = 0.0;
        let mut s = r.start;
        while s < r.end {
            let k = self.span_at(s);
            let e = self.span_end(k).min(r.end);
            w += self.faces[self.spans[k].1].width(&text[s..e]);
            s = e;
        }
        w
    }

    /// The advance of `text[r]` (no newlines) up to each of its characters,
    /// from shaping it once: `out[k]` up to the character at byte
    /// `r.start + k`, and `out[r.len()]` all of it. `None` when its glyphs
    /// aren't one per character (a ligature, an emoji sequence, an inline
    /// image), where a part's advance isn't a sum of glyphs'.
    fn prefix_widths(&self, text: &str, r: Range<usize>) -> Option<Vec<f64>> {
        let mut out = vec![0.0; r.len() + 1];
        let mut w = 0.0;
        let mut s = r.start;
        while s < r.end {
            let k = self.span_at(s);
            let e = self.span_end(k).min(r.end);
            let face = &self.faces[self.spans[k].1];
            if face.icon.is_some() {
                return None;
            }
            let piece = &text[s..e];
            let shaped = face.font.shaped_run(piece, face.size);
            if shaped.glyphs.len() != piece.chars().count() {
                return None;
            }
            for ((i, c), g) in piece.char_indices().zip(&shaped.glyphs) {
                out[s - r.start + i] = w;
                w += g.x_advance as f64;
                // Inside a character: as at its end.
                for b in 1..c.len_utf8() {
                    out[s - r.start + i + b] = w;
                }
            }
            s = e;
        }
        out[r.len()] = w;
        Some(out)
    }

    /// The width of the hyphen that ends a line breaking at the soft hyphen
    /// which ends at byte `end` of the text: in that soft hyphen's look.
    pub(super) fn hyphen_width(&self, end: usize) -> f64 {
        self.face_at(end.saturating_sub(1))
            .hyphen()
            .map_or(0.0, |(_, shaped)| shaped.width)
    }

    /// The lines the paragraph `text[para]` (no `\n`) wraps into, their
    /// byte ranges relative to the paragraph: broken where
    /// [`linebreak`](super::linebreak) allows, and a piece wider than a line
    /// by itself between any two of its characters. The space a line breaks
    /// at belongs to neither line. A line that breaks at a soft hyphen ends
    /// with a hyphen, counted in what fits: with no room for it, the line
    /// breaks earlier. Returns at least one (possibly empty) line.
    fn wrap_ranges(&self, text: &str, para: Range<usize>, max_width: f64) -> Vec<Wrapped> {
        // Measure each piece once and accumulate widths (with the space
        // between two of them), rather than re-measuring the growing line.
        let p = &text[para.clone()];
        let w = |r: Range<usize>| self.width(text, para.start + r.start..para.start + r.end);
        let breaks = super::linebreak::breaks(p);
        let piece_end = |i: usize| breaks.get(i).map_or(p.len(), |b| b.end);
        // Pieces with no space between them (a line of Japanese is one
        // piece a character) are measured together: the stretch shaped
        // once, from its `.0`, rather than each piece on its own.
        type Stretch = Option<(usize, Vec<f64>)>;
        // The width of a piece of the stretch, or of one on its own.
        let piece = |stretch: &Stretch, from: usize, to: usize| match stretch {
            Some((start, widths)) => widths[to - start] - widths[from - start],
            None => w(from..to),
        };
        // Whether a line `width` wide up to the soft hyphen at break `i`,
        // which it fits up to, can end there with its hyphen, or go on to a
        // break it can end at: a soft hyphen the line doesn't break at
        // takes no room. (Text with no soft hyphen never gets here, which
        // is why this takes what it reads rather than borrow it for every
        // piece.)
        let ends_soft = |stretch: &Stretch, mut i: usize, mut width: f64| loop {
            let b = breaks[i];
            if width + self.hyphen_width(para.start + b.end) <= max_width {
                break true;
            }
            i += 1;
            width += piece(stretch, b.next, piece_end(i));
            if width > max_width {
                break false;
            }
            if !breaks.get(i).is_some_and(|b| b.hyphen) {
                break true;
            }
        };
        let mut out = Vec::new();
        let mut line: Option<Range<usize>> = None;
        let mut width = 0.0;
        // The piece being placed starts at `ts`, after `gap` bytes of space
        // or (`soft`) a soft hyphen: the line that ends before it then
        // shows a hyphen.
        let (mut ts, mut gap, mut soft) = (0usize, 0usize, false);
        let mut stretch: Stretch = None;
        for i in 0..=breaks.len() {
            // The break after the piece (none after the last), and whether
            // a line that ends there shows a hyphen.
            let after = breaks.get(i);
            let te = after.map_or(p.len(), |b| b.end);
            let hyphen = after.is_some_and(|b| b.hyphen);
            if i == 0 || gap > 0 {
                let mut j = i;
                while breaks.get(j).is_some_and(|b| b.gap() == 0) {
                    j += 1;
                }
                let end = piece_end(j);
                stretch = (j > i)
                    .then(|| self.prefix_widths(text, para.start + ts..para.start + end))
                    .flatten()
                    .map(|widths| (ts, widths));
            }
            let tw = piece(&stretch, ts, te);
            let space = if gap > 0 { w(ts - gap..ts) } else { 0.0 };
            let longer = width + (space + tw);
            // Whether the piece starts its line, which takes it whatever
            // its width.
            let starts = match &mut line {
                // A line that so far is empty: a run of spaces keeps
                // joining it.
                Some(l) if l.start == l.end => {
                    l.end = te;
                    width = longer;
                    true
                }
                // One with room for the piece: it can end after it, or
                // further on.
                Some(l) if longer <= max_width && (!hyphen || ends_soft(&stretch, i, longer)) => {
                    l.end = te;
                    width = longer;
                    false
                }
                Some(l) => {
                    out.push(Wrapped {
                        range: l.clone(),
                        hyphen: soft,
                    });
                    line = Some(ts..te);
                    width = tw;
                    true
                }
                None => {
                    line = Some(ts..te);
                    width = tw;
                    true
                }
            };
            // A piece too wide for a line of its own, or with no room for
            // its hyphen: cut where it stops fitting, and go on with what
            // is left of it.
            if starts
                && !(width <= max_width && (!hyphen || ends_soft(&stretch, i, width)))
                && let Some(l) = &mut line
            {
                let reserve = if hyphen {
                    self.hyphen_width(para.start + te)
                } else {
                    0.0
                };
                let (cuts, rest) = self.cut_to_fit(text, para.start, l.clone(), max_width, reserve);
                if !cuts.is_empty() {
                    width = rest;
                }
                for cut in cuts {
                    out.push(Wrapped {
                        range: l.start..cut,
                        hyphen: false,
                    });
                    l.start = cut;
                }
            }
            if let Some(b) = after {
                ts = b.next;
                gap = b.gap();
                soft = b.hyphen;
            }
        }
        out.push(Wrapped {
            range: line.unwrap_or(0..0),
            hyphen: false,
        });
        out
    }

    /// Where to cut `r` (bytes of the paragraph that starts at `para_start`
    /// in `text`), which no line of `max_width` holds, so that each part
    /// fits: between clusters, at least one to a part. The last part also
    /// leaves `reserve` of room (the hyphen it ends with, when `r` ends at
    /// a soft hyphen), giving up its last cluster for it if it has to.
    /// Also the width of the last part. Nothing to cut when `r` is one
    /// cluster.
    pub(super) fn cut_to_fit(
        &self,
        text: &str,
        para_start: usize,
        r: Range<usize>,
        max_width: f64,
        reserve: f64,
    ) -> (Vec<usize>, f64) {
        let at = para_start + r.start;
        let piece = &text[at..para_start + r.end];
        let widths = self.prefix_widths(text, at..at + piece.len());
        let mut cuts = Vec::new();
        let mut width = 0.0;
        let mut from = 0;
        // Where the last cluster that takes room starts, and how wide its
        // part was before it.
        let mut last: Option<(usize, f64)> = None;
        for end in crate::render::grapheme::boundaries(piece)
            .into_iter()
            .skip(1)
        {
            let cw = match &widths {
                Some(widths) => widths[end] - widths[from],
                None => self.width(text, at + from..at + end),
            };
            // The part has a cluster already and no room for this one
            // (one that takes no room, a zero-width space, stays with it).
            if width > 0.0 && cw > 0.0 && width + cw > max_width {
                cuts.push(r.start + from);
                width = 0.0;
            }
            if cw > 0.0 {
                last = Some((from, width));
            }
            width += cw;
            from = end;
        }
        // No room for the hyphen after the last part: its last cluster
        // goes on alone, the hyphen after it.
        if reserve > 0.0
            && width + reserve > max_width
            && let Some((start, before)) = last
            && before > 0.0
        {
            cuts.push(r.start + start);
            width -= before;
        }
        (cuts, width)
    }

    /// Lay `text` out in these looks; see [`Font::layout_with`].
    pub(crate) fn layout(
        mut self,
        text: &str,
        direction: TextDirection,
        max_width: Option<f64>,
        ui: LayoutDirection,
    ) -> TextLayout<'_> {
        // Floating images take text around them: the flow engine lays it out.
        if self.faces.iter().any(|f| f.float.is_some()) {
            return self.layout_flow(text, direction, max_width, ui, None);
        }
        self.resolve_icons(max_width.filter(|w| w.is_finite()));
        let start_right = ui.is_rtl() && direction == TextDirection::Auto;
        let mut lines = Vec::new();
        let mut start = 0usize;
        let mut top = 0.0;
        for para in text.split('\n') {
            let para_dir = if start_right && !has_strong(para) {
                TextDirection::Rtl
            } else {
                direction
            };
            let bidi = ParagraphLevels::resolve(para, para_dir).map(|levels| {
                let offsets: Vec<usize> = para
                    .char_indices()
                    .map(|(i, _)| i)
                    .chain(std::iter::once(para.len()))
                    .collect();
                (levels, offsets)
            });
            let rtl = bidi.as_ref().is_some_and(|(levels, _)| levels.base == 1);
            let wrapped = match max_width {
                Some(w) if w.is_finite() => self.wrap_ranges(text, start..start + para.len(), w),
                _ => vec![Wrapped {
                    range: 0..para.len(),
                    hyphen: false,
                }],
            };
            for Wrapped { range, hyphen } in wrapped {
                let runs = if let Some((levels, offsets)) = &bidi {
                    let char_at = |b: usize| offsets.partition_point(|&o| o < b);
                    let chars = char_at(range.start)..char_at(range.end);
                    let line_levels = levels.line_levels(chars.clone());
                    let mut runs =
                        self.shape_line(para, start, offsets, chars, &line_levels, hyphen);
                    for run in &mut runs {
                        run.range = start + run.range.start..start + run.range.end;
                    }
                    runs
                } else {
                    self.shape_ltr(text, start + range.start..start + range.end, hyphen)
                };
                let (ascent, descent) = if runs.is_empty() {
                    let f = self.face_at(start + range.start);
                    (f.ascent(), f.descent())
                } else {
                    runs.iter().fold((0.0_f64, 0.0_f64), |(a, d), r| {
                        let f = &self.faces[r.face];
                        (a.max(f.ascent()), d.max(f.descent()))
                    })
                };
                lines.push(LayoutLine {
                    hits: OnceLock::new(),
                    range: start + range.start..start + range.end,
                    rtl,
                    width: runs.iter().map(|r| r.width).sum(),
                    runs,
                    top,
                    ascent,
                    height: ascent + descent,
                    left: 0.0,
                    slot: None,
                });
                top += ascent + descent;
            }
            start += para.len() + 1;
        }
        let width = lines.iter().map(|l| l.width).fold(0.0, f64::max);
        TextLayout {
            text,
            styling: self,
            lines,
            width,
            align_width: width,
            start_right,
            flow: None,
        }
    }

    /// A paragraph with no direction changes needs neither character
    /// offsets nor a reordering pass. Its runs are the spans it covers.
    fn shape_ltr(&self, text: &str, range: Range<usize>, hyphen: bool) -> Vec<GlyphRun> {
        if range.is_empty() {
            return Vec::new();
        }
        let mut runs = Vec::with_capacity(1);
        let mut start = range.start;
        let mut x = 0.0;
        while start < range.end {
            let span = self.span_at(start);
            let end = text.ceil_char_boundary(self.span_end(span).min(range.end));
            let mut run = self.shape_run(text, start..end, self.spans[span].1, 0);
            run.x = x;
            x += run.width;
            runs.push(run);
            start = end;
        }
        if hyphen {
            self.hyphenate(&mut runs);
        }
        runs
    }

    fn shape_run(&self, text: &str, bytes: Range<usize>, face_idx: usize, level: u8) -> GlyphRun {
        let rtl = level & 1 == 1;
        let face = &self.faces[face_idx];
        let (glyphs, shaped, width) = if let Some((_, size)) = &face.icon {
            let piece = &text[bytes.clone()];
            (
                Vec::new(),
                piece.to_owned(),
                size.width * piece.chars().count() as f64,
            )
        } else {
            let shaped: String = if rtl {
                text[bytes.clone()]
                    .chars()
                    .map(|c| oxideav_scribe::bidi::mirrored_glyph(c).unwrap_or(c))
                    .collect()
            } else {
                text[bytes.clone()].to_string()
            };
            let mut glyphs = face.font.shape_cached(&shaped, face.size);
            if rtl {
                glyphs.reverse();
            }
            let width = glyphs.iter().map(|g| g.x_advance as f64).sum();
            (glyphs, shaped, width)
        };
        GlyphRun {
            range: bytes,
            rtl,
            level,
            x: 0.0,
            width,
            glyphs,
            shaped,
            face: face_idx,
        }
    }

    /// Shape one display line: cut it into runs of one embedding level and
    /// one look, shape each in logical order (mirroring brackets in
    /// right-to-left runs, rule L4), and place the runs left to right in
    /// visual order (rule L2). `chars` is the line's char range within
    /// `para`, which starts at byte `para_start` of the text; `levels` are
    /// the line's levels. A line that breaks at a soft hyphen (`hyphen`)
    /// gets its hyphen, a run of its own (see [`hyphenate`](Self::hyphenate)).
    pub(super) fn shape_line(
        &self,
        para: &str,
        para_start: usize,
        offsets: &[usize],
        chars: Range<usize>,
        levels: &[u8],
        hyphen: bool,
    ) -> Vec<GlyphRun> {
        let n = levels.len();
        if n == 0 {
            return Vec::new();
        }
        let order = visual_order(levels);
        let mut visual_pos = vec![0usize; n];
        for (v, &l) in order.iter().enumerate() {
            visual_pos[l] = v;
        }
        let mut runs = Vec::new();
        let mut s = 0usize;
        while s < n {
            let k = self.span_at(para_start + offsets[chars.start + s]);
            let span_end = self.span_end(k);
            let mut e = s + 1;
            while e < n
                && levels[e] == levels[s]
                && para_start + offsets[chars.start + e] < span_end
            {
                e += 1;
            }
            let bytes = offsets[chars.start + s]..offsets[chars.start + e];
            let rank = (s..e).map(|i| visual_pos[i]).min().unwrap_or(s);
            runs.push((
                rank,
                self.shape_run(para, bytes, self.spans[k].1, levels[s]),
            ));
            s = e;
        }
        runs.sort_by_key(|(rank, _)| *rank);
        let mut x = 0.0;
        let mut runs: Vec<GlyphRun> = runs
            .into_iter()
            .map(|(_, mut run)| {
                run.x = x;
                x += run.width;
                run
            })
            .collect();
        if hyphen {
            self.hyphenate(&mut runs);
        }
        runs
    }

    /// Give a line that breaks at a soft hyphen its hyphen: a run that
    /// holds no text (so the caret never stops in it, and no selection
    /// covers it), in the look of the line's last character and next to it
    /// on the side the text goes on from, the runs past it moved over. That
    /// is the end of the line; in a line whose last run reads against its
    /// paragraph (Hebrew ending a line of English), the far end of that
    /// run. `runs` are placed, left to right.
    fn hyphenate(&self, runs: &mut Vec<GlyphRun>) {
        let Some(k) = (0..runs.len()).max_by_key(|&k| runs[k].range.end) else {
            return;
        };
        let last = &runs[k];
        let Some((hyphen, shaped)) = self.faces[last.face].hyphen() else {
            return;
        };
        let (at, x) = if last.rtl {
            (k, last.x)
        } else {
            (k + 1, last.x + last.width)
        };
        let run = GlyphRun {
            range: last.range.end..last.range.end,
            rtl: last.rtl,
            level: last.level,
            x,
            width: shaped.width,
            glyphs: shaped.glyphs.clone(),
            shaped: hyphen.to_string(),
            face: last.face,
        };
        for moved in &mut runs[at..] {
            moved.x += run.width;
        }
        runs.insert(at, run);
    }
}

impl Font {
    /// The shaping chain: the primary face of this style, then fallbacks.
    /// It can grow (a system fallback loaded for text that needs it), never
    /// shrink: a glyph's face index stays valid in later chains.
    pub(crate) fn chain(&self) -> Arc<Chain> {
        self.variant.chain()
    }

    /// `text` shaped as one left-to-right run at `size_px`, through the
    /// shaping cache (for [glyph runs](crate::render::GlyphRun)).
    pub(crate) fn shaped(&self, text: &str, size_px: f64) -> Vec<PositionedGlyph> {
        self.shape_cached(text, size_px)
    }

    /// For `examples/shapecheck` (CI), which compares stipple's shaping with
    /// HarfBuzz's: `text` shaped as layout shapes it, at one pixel per font
    /// unit of the primary face, each glyph as (its face's index in the
    /// chain, glyph id, advance, x offset, y offset), the offsets in font
    /// units with y up. In the text's order; the glyphs of right-to-left
    /// letters are positioned for being drawn last to first. Public for that
    /// example alone: glyph ids aren't an API.
    #[doc(hidden)]
    pub fn shaped_in_font_units(&self, text: &str) -> Vec<(u16, u16, f32, f32, f32)> {
        let upem = self.chain().primary().units_per_em().max(1) as f64;
        self.shaped(text, upem)
            .iter()
            .map(|g| (g.face_idx, g.glyph_id, g.x_advance, g.x_offset, -g.y_offset))
            .collect()
    }

    /// The hyphen drawn at the end of a line that breaks at a soft hyphen
    /// (U+00AD), shaped at `size_px`: U+2010 HYPHEN where the font's own
    /// face has it, else U+002D HYPHEN-MINUS. A fallback's U+2010 would sit
    /// oddly beside this font's letters, and no system font is loaded for
    /// the lack of one.
    pub(crate) fn hyphen(&self, size_px: f64) -> (&'static str, Arc<Shaped>) {
        const HYPHEN: &str = "\u{2010}";
        let own = self.variant.shapes.shape(|| self.chain(), HYPHEN, size_px);
        match own.glyphs.as_slice() {
            [g] if g.face_idx == 0 && g.glyph_id != 0 => (HYPHEN, own),
            _ => ("-", self.shaped_run("-", size_px)),
        }
    }

    /// What is synthesized for face `face_idx` of the shaping chain.
    pub(crate) fn synthesis(&self, face_idx: u16) -> crate::render::font::Synthesis {
        self.chain()
            .synth
            .get(face_idx as usize)
            .copied()
            .unwrap_or_default()
    }
}

/// Recolor an outline glyph to `color`, recursing into groups (the shaper
/// wraps each glyph's path in a cache-keyed `Group`). Non-outline leaves (e.g.
/// color-bitmap emoji `Node::Image`) are left untouched.
pub(crate) fn recolor(node: Node, color: Color) -> Node {
    embolden(node, color, 0.0)
}

/// [`recolor`], and with `stroke` > 0 also outline each glyph path that wide
/// in the same color: synthetic bold.
pub(crate) fn embolden(node: Node, color: Color, stroke: f32) -> Node {
    match node {
        Node::Path(mut path) => {
            let paint = Paint::Solid(color.to_oxideav());
            if stroke > 0.0 {
                path.stroke = Some(Stroke::new(stroke, paint.clone()).with_join(LineJoin::Round));
            }
            path.fill = Some(paint);
            Node::Path(path)
        }
        Node::Group(mut group) => {
            group.children = group
                .children
                .into_iter()
                .map(|c| embolden(c, color, stroke))
                .collect();
            Node::Group(group)
        }
        other => other,
    }
}

/// The horizontal shear of a synthesized oblique: about 12 degrees, as
/// renderers conventionally slant a face that has no italic.
pub(crate) const OBLIQUE_SHEAR: f32 = 0.2126;

/// How wide synthetic bold strokes a glyph's outline at `size_px`: each side
/// grows by half of it.
pub(crate) fn bold_stroke(size_px: f64) -> f32 {
    (size_px / 30.0).max(0.5) as f32
}

/// A key for the rasterizer's glyph bitmap cache: one face, glyph, size and
/// synthesis.
///
/// The keys last worked out are kept (per thread, a fixed number of them):
/// text draws the same glyphs frame after frame, and the key is a SipHash
/// over five fields, several hundred instructions a glyph.
pub(crate) fn glyph_cache_key(face: &Face, glyph_id: u16, size_px: f64, synth: Synthesis) -> u64 {
    use std::cell::RefCell;
    /// A key and what it was made from; `face` is [`Face::id`].
    #[derive(Clone, Copy, PartialEq)]
    struct From {
        face: u64,
        size: u32,
        glyph: u16,
        synth: Synthesis,
    }
    const SLOTS: usize = 1024;
    thread_local! {
        static KEYS: RefCell<Vec<Option<(From, u64)>>> = const { RefCell::new(Vec::new()) };
    }
    let from = From {
        face: face.id(),
        size: (size_px * 256.0).round() as u32,
        glyph: glyph_id,
        synth,
    };
    // Glyphs of one face at one size sit side by side; another face or
    // size starts elsewhere.
    let slot = (from.glyph as usize)
        .wrapping_add((from.face as usize).wrapping_mul(131))
        .wrapping_add((from.size as usize).wrapping_mul(31))
        .wrapping_add(usize::from(synth.bold) * 7 + usize::from(synth.oblique) * 13)
        % SLOTS;
    KEYS.with(|keys| {
        let mut keys = keys.borrow_mut();
        if keys.is_empty() {
            keys.resize(SLOTS, None);
        }
        match keys[slot] {
            Some((f, key)) if f == from => key,
            _ => {
                let key = hashed_glyph_key(face, glyph_id, size_px, synth);
                keys[slot] = Some((from, key));
                key
            }
        }
    })
}

/// [`glyph_cache_key`], worked out.
fn hashed_glyph_key(face: &Face, glyph_id: u16, size_px: f64, synth: Synthesis) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    b"stipple.glyph.v2".hash(&mut h);
    crate::render::font::stable_id(face).hash(&mut h);
    glyph_id.hash(&mut h);
    ((size_px * 256.0).round() as u32).hash(&mut h);
    synth.hash(&mut h);
    h.finish()
}

/// Text laid out for drawing and editing: paragraphs cut into display lines,
/// each line's bidirectional runs shaped and placed in visual order.
///
/// Made by [`Font::layout`] or [`RichText::layout`](crate::render::RichText::layout).
/// Positions are in logical pixels relative to the top-left of the text box.
/// Byte indices are into the text the layout was made from; caret positions
/// are logical (the order the text is stored in), and the layout maps them to
/// and from visual x positions.
#[derive(Debug)]
pub struct TextLayout<'a> {
    pub(super) text: &'a str,
    pub(super) styling: Styling,
    pub(super) lines: Vec<LayoutLine>,
    pub(super) width: f64,
    pub(super) align_width: f64,
    /// Line every line up against the right edge (text in a right-to-left UI).
    pub(super) start_right: bool,
    /// Where the objects the text flowed around went, when it was laid out
    /// by the flow engine ([`crate::render::flow`]).
    pub(super) flow: Option<Box<crate::render::flow::FlowGeometry>>,
}

/// One display line of a [`TextLayout`]: in flowed text, one segment of a
/// line band, beside or between the shapes it flows around.
#[derive(Clone, Debug)]
pub(super) struct LayoutLine {
    /// Draw-only layouts pay no allocation per line for hit testing.
    pub(super) hits: OnceLock<Box<LineHits>>,
    /// Byte range in the layout's text, without the `\n` or the space the
    /// line wrapped at.
    pub(super) range: Range<usize>,
    /// Whether the line's paragraph runs right to left.
    pub(super) rtl: bool,
    pub(super) width: f64,
    /// The line's runs, left to right. A line that breaks at a soft hyphen
    /// has one more for its hyphen, which holds no text.
    pub(super) runs: Vec<GlyphRun>,
    /// The line's top, below the previous lines.
    pub(super) top: f64,
    /// From the top to the baseline: the most any of its runs reaches above
    /// it.
    pub(super) ascent: f64,
    pub(super) height: f64,
    /// The left edge of the room the line was placed in (flowed text).
    pub(super) left: f64,
    /// The width of that room, when the flow engine placed the line in one:
    /// the line sits at its start (its right edge, right to left) instead of
    /// against the layout's alignment width.
    pub(super) slot: Option<f64>,
}

impl LayoutLine {
    /// Whether the line breaks at a soft hyphen (its range then ends with
    /// one) and shows a hyphen for it.
    pub(super) fn hyphenated(&self) -> bool {
        self.runs.iter().any(|r| r.range.is_empty())
    }
}

/// A run of one embedding level and one look, shaped.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct GlyphRun {
    /// Byte range in the layout's text (logical order). Empty for the
    /// hyphen of a line that breaks at a soft hyphen: glyphs for no text.
    pub(super) range: Range<usize>,
    pub(super) rtl: bool,
    /// Resolved embedding level.
    pub(super) level: u8,
    /// Left edge within the line.
    pub(super) x: f64,
    pub(super) width: f64,
    /// Shaped glyphs in visual (left-to-right) order (none for an image).
    pub(super) glyphs: Vec<PositionedGlyph>,
    /// The text that was shaped: the run's text, with brackets mirrored in a
    /// right-to-left run.
    pub(super) shaped: String,
    /// The index of its [`SpanFace`] in the layout's styling.
    pub(super) face: usize,
}

/// The box of one cluster (a character with its marks, an emoji sequence:
/// see [`grapheme`](crate::render::grapheme)) on a line: what the caret
/// steps over and a selection covers whole.
#[derive(Clone, Copy, Debug)]
struct CharBox {
    /// Byte range of the cluster in the layout's text.
    start: usize,
    end: usize,
    left: f64,
    right: f64,
    /// Resolved embedding level (odd: right to left).
    level: u8,
}

/// Cluster positions are relative to the line, so aligning an already
/// queried layout to a new width needs no invalidation.
#[derive(Clone, Debug)]
pub(super) struct LineHits {
    boxes: Vec<CharBox>,
    ordered: bool,
    stops: OnceLock<CaretStops>,
}

#[derive(Clone, Debug)]
struct CaretStops {
    visual: Vec<VisualChar>,
    indices: Vec<usize>,
    increasing: bool,
}

impl LineHits {
    fn at(&self, x: f64, origin: f64) -> Option<usize> {
        if self.ordered {
            let i = self.boxes.partition_point(|c| origin + c.right <= x);
            let c = self.boxes.get(i)?;
            return (x >= origin + c.left && x < origin + c.right).then_some(i);
        }
        self.boxes
            .iter()
            .position(|c| x >= origin + c.left && x < origin + c.right)
    }

    fn stops(&self, start: usize) -> &CaretStops {
        self.stops.get_or_init(|| {
            let visual: Vec<_> = self
                .boxes
                .iter()
                .map(|c| VisualChar {
                    start: c.start,
                    end: c.end,
                    level: c.level,
                })
                .collect();
            let indices = boundary_carets(&visual, start);
            let increasing =
                self.boxes.iter().enumerate().all(|(i, c)| {
                    indices[i] == c.start && indices[i + 1] == c.end && c.start < c.end
                });
            CaretStops {
                visual,
                indices,
                increasing,
            }
        })
    }
}

/// A continuous piece of selected text on one display line, in one
/// writing direction. See [`TextLayout::selection_fragments`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct SelectionFragment {
    /// The byte range in the original string, in logical order.
    pub range: Range<usize>,
    /// The highlight within the text box, in logical pixels.
    pub rect: Rect,
    /// Whether the start of this fragment is on its right edge.
    pub rtl: bool,
}

impl TextLayout<'_> {
    /// Set the width right-to-left lines are aligned against (normally the
    /// width of the box the text is drawn in). Defaults to the widest line.
    pub fn align_width(mut self, width: f64) -> Self {
        self.align_width = width;
        self
    }

    /// The size of the laid-out text: the widest line by the lines' heights
    /// (each line as tall as the tallest text or image in it).
    pub fn size(&self) -> Size {
        if let Some(flow) = &self.flow {
            return flow.size;
        }
        let height = self.lines.last().map_or(0.0, |l| l.top + l.height);
        Size::new(self.width, height)
    }

    /// The number of display lines.
    pub fn line_count(&self) -> usize {
        self.lines.len()
    }

    /// How wide display line `line` is.
    pub fn line_width(&self, line: usize) -> f64 {
        self.lines.get(line).map_or(0.0, |l| l.width)
    }

    /// Where each image of a rich text was drawn, inline ones and floating
    /// ones, in text order: the byte of its U+FFFC and its box, relative to
    /// the text box. What an editor hit-tests to select, resize or move one.
    pub fn object_rects(&self) -> Vec<(usize, Rect)> {
        let mut out = Vec::new();
        for line in &self.lines {
            let lx = self.line_x(line);
            let baseline = line.top + line.ascent;
            for run in &line.runs {
                let face = &self.styling.faces[run.face];
                let Some((_, size)) = &face.icon else {
                    continue;
                };
                if size.width <= 0.0 {
                    continue;
                }
                let y = baseline - face.cap_middle() - size.height / 2.0;
                for (k, (i, _)) in self.text[run.range.clone()].char_indices().enumerate() {
                    let x = lx + run.x + k as f64 * size.width;
                    out.push((
                        run.range.start + i,
                        Rect::from_xywh(x, y, size.width, size.height),
                    ));
                }
            }
        }
        if let Some(flow) = &self.flow {
            out.extend(flow.images.iter().map(|p| (p.anchor, p.rect)));
        }
        out.sort_by_key(|(i, _)| *i);
        out
    }

    /// The byte range of display line `line`, or `None` past the last line.
    pub fn line_range(&self, line: usize) -> Option<Range<usize>> {
        self.lines.get(line).map(|l| l.range.clone())
    }

    /// Whether display line `line` belongs to a right-to-left paragraph.
    pub fn line_is_rtl(&self, line: usize) -> bool {
        self.lines.get(line).is_some_and(|l| l.rtl)
    }

    /// The left edge of a line within the box: right-to-left lines sit against
    /// the right edge of the alignment width.
    pub(super) fn line_x(&self, line: &LayoutLine) -> f64 {
        if let Some(slot) = line.slot {
            return if line.rtl || self.start_right {
                line.left + slot - line.width
            } else {
                line.left
            };
        }
        if line.rtl || self.start_right {
            self.align_width - line.width
        } else {
            0.0
        }
    }

    /// The boxes in visual order, relative to the start of the line.
    fn hits<'a>(&self, line: &'a LayoutLine) -> &'a LineHits {
        line.hits.get_or_init(|| {
            let boxes = self.char_boxes(line);
            let ordered = boxes.iter().all(|c| c.left <= c.right)
                && boxes.windows(2).all(|w| w[0].right <= w[1].left);
            Box::new(LineHits {
                boxes,
                ordered,
                stops: OnceLock::new(),
            })
        })
    }

    fn char_boxes(&self, line: &LayoutLine) -> Vec<CharBox> {
        let mut out = Vec::new();
        for run in &line.runs {
            let text = &self.text[run.range.clone()];
            let mut pen = 0.0;
            let mut start = 0;
            let first = out.len();
            for (end, adv) in self.run_advances(run, text) {
                let (left, right) = if run.rtl {
                    let right = run.x + run.width - pen;
                    (right - adv, right)
                } else {
                    (run.x + pen, run.x + pen + adv)
                };
                pen += adv;
                out.push(CharBox {
                    start: run.range.start + start,
                    end: run.range.start + end,
                    left,
                    right,
                    level: run.level,
                });
                start = end;
            }
            // A right-to-left run's clusters read right to left.
            if run.rtl {
                out[first..].reverse();
            }
        }
        out
    }

    /// Each cluster of a run, in logical order: where it ends in `text`
    /// (the run's) and its advance.
    ///
    /// When the shaper made one glyph per character, glyph `i` is character
    /// `i`, and a cluster's advance is the sum of its characters'. Otherwise
    /// (a ligature, an emoji sequence, an Indic cluster) the shaper doesn't
    /// say which glyphs came from which characters, so each cluster's
    /// advance is measured as the growth of the shaped prefix ending with it.
    fn run_advances(&self, run: &GlyphRun, text: &str) -> Vec<(usize, f64)> {
        let bounds = crate::render::grapheme::boundaries(text);
        let ends = &bounds[1..];
        let face = &self.styling.faces[run.face];
        if face.icon.is_some() {
            let each = run.width / ends.len().max(1) as f64;
            return ends.iter().map(|&e| (e, each)).collect();
        }
        let mut out: Vec<(usize, f64)> = Vec::with_capacity(ends.len());
        if run.glyphs.len() == text.chars().count() {
            let mut k = 0;
            let mut width = 0.0;
            for (pos, (i, c)) in text.char_indices().enumerate() {
                let g = if run.rtl {
                    run.glyphs.len() - 1 - pos
                } else {
                    pos
                };
                width += f64::from(run.glyphs[g].x_advance);
                if i + c.len_utf8() == ends[k] {
                    out.push((ends[k], width));
                    width = 0.0;
                    k += 1;
                }
            }
            return out;
        }
        // The shaped text has the run's characters (some mirrored), so the
        // same count but not always the same bytes.
        let mut prev = 0.0;
        for ((i, c), (si, sc)) in text.char_indices().zip(run.shaped.char_indices()) {
            let end = i + c.len_utf8();
            if end != ends[out.len()] {
                continue;
            }
            let w = face
                .font
                .line_width(&run.shaped[..si + sc.len_utf8()], face.size)
                .max(prev);
            out.push((end, w - prev));
            prev = w;
        }
        out
    }

    /// Of the lines sharing line `li`'s band (flowed text puts several
    /// segments side by side, around a shape), the one under `x` or nearest
    /// it.
    fn segment_near(&self, li: usize, x: f64) -> usize {
        let top = self.lines[li].top;
        let same = |l: &LayoutLine| l.slot.is_some() && (l.top - top).abs() < 1e-6;
        if !same(&self.lines[li]) {
            return li;
        }
        let mut first = li;
        while first > 0 && same(&self.lines[first - 1]) {
            first -= 1;
        }
        let dist = |l: &LayoutLine| {
            let (a, b) = (l.left, l.left + l.slot.unwrap_or(l.width));
            if x < a {
                a - x
            } else if x > b {
                x - b
            } else {
                0.0
            }
        };
        (first..=li)
            .min_by(|&a, &b| dist(&self.lines[a]).total_cmp(&dist(&self.lines[b])))
            .unwrap_or(li)
    }

    /// The display line holding caret position `index`. Where a line breaks
    /// with no space to break at (Japanese, a word cut to fit), the end of
    /// the line and the start of the next are one position: the caret is
    /// drawn at the start of the next.
    pub fn line_of(&self, index: usize) -> usize {
        let li = self
            .lines
            .partition_point(|l| l.range.end < index)
            .min(self.lines.len().saturating_sub(1));
        match self.lines.get(li + 1) {
            Some(next) if next.range.start == index && next.range.end > index => li + 1,
            _ => li,
        }
    }

    /// The bounds of the text on a display line, including its alignment
    /// and the position of its segment in flowed text. An empty line has
    /// zero width and its normal line height.
    pub fn line_bounds(&self, line: usize) -> Option<Rect> {
        self.lines
            .get(line)
            .map(|l| Rect::from_xywh(self.line_x(l), l.top, l.width, l.height))
    }

    /// The display line at a point inside the layout, choosing the
    /// nearest segment horizontally for text flowed around an object.
    /// Returns `None` above, below or in a vertical gap between lines.
    pub fn line_at(&self, point: Point) -> Option<usize> {
        let li = self
            .lines
            .partition_point(|l| l.top <= point.y)
            .checked_sub(1)?;
        let li = self.segment_near(li, point.x);
        let line = &self.lines[li];
        (point.y < line.top + line.height).then_some(li)
    }

    /// The height of display line `line` (0 past the last).
    pub fn line_height(&self, line: usize) -> f64 {
        self.lines.get(line).map_or(0.0, |l| l.height)
    }

    /// How far display line `line`'s baseline is below its top: the most
    /// any of its runs (a fallback font's included) reaches above it (0
    /// past the last).
    pub fn line_ascent(&self, line: usize) -> f64 {
        self.lines.get(line).map_or(0.0, |l| l.ascent)
    }

    /// Where the caret for byte `index` is drawn: the top of its line and its x
    /// position, relative to the text box.
    ///
    /// Where runs of different directions meet, the boundary between them
    /// belongs to the more deeply embedded run: in "abc אבג" the caret after
    /// the space is drawn at the right end of the Hebrew (before א), and the
    /// caret at the end of the text between the space and ג. Each logical
    /// position then has one place on screen, matching what
    /// [`index_at`](Self::index_at) returns for a click there.
    pub fn caret_position(&self, index: usize) -> Point {
        let li = self.line_of(index);
        let Some(line) = self.lines.get(li) else {
            return Point::new(0.0, 0.0);
        };
        let hits = self.hits(line);
        let boxes = &hits.boxes;
        let stops = hits.stops(line.range.start);
        // A byte inside a cluster belongs at its end. For a contiguous
        // left-to-right line, one lower bound handles both cases.
        let v = if stops.increasing
            && (line.range.start..=line.range.end).contains(&index)
            && stops.indices.last() == Some(&line.range.end)
        {
            stops.indices.partition_point(|&i| i < index)
        } else {
            let index = boxes
                .iter()
                .find(|b| b.start < index && index < b.end)
                .map_or(index, |b| b.end);
            caret_boundary(&stops.visual, &stops.indices, index)
        };
        let x = match (boxes.get(v), boxes.last()) {
            (Some(b), _) => b.left,
            (None, Some(b)) => b.right,
            (None, None) => 0.0,
        };
        Point::new(self.line_x(line) + x, line.top)
    }

    /// The caret position (a byte index) nearest `point`, relative to the text
    /// box: `y` picks the line, `x` the nearer edge of the character under it.
    /// Clicking the left half of a right-to-left character puts the caret after
    /// it in the text.
    pub fn index_at(&self, point: Point) -> usize {
        if self.lines.is_empty() {
            return 0;
        }
        let li = self
            .lines
            .partition_point(|l| l.top <= point.y)
            .saturating_sub(1);
        let li = self.segment_near(li, point.x);
        let line = &self.lines[li];
        let hits = self.hits(line);
        let boxes = &hits.boxes;
        let carets = &hits.stops(line.range.start).indices;
        let x = point.x;
        let origin = self.line_x(line);
        let n = boxes.len();
        let v = match (boxes.first(), boxes.last()) {
            (Some(first), _) if x < origin + first.left => 0,
            (_, Some(last)) if x >= origin + last.right => n,
            (Some(_), Some(_)) => {
                // The box under the pointer, or in a gap between boxes that
                // don't quite touch, the nearest one.
                let k = hits.at(x, origin).unwrap_or_else(|| {
                    let dist = |c: &CharBox| {
                        (origin + c.left - x)
                            .abs()
                            .min((origin + c.right - x).abs())
                    };
                    (0..n)
                        .min_by(|&a, &b| dist(&boxes[a]).total_cmp(&dist(&boxes[b])))
                        .unwrap_or(0)
                });
                let c = &boxes[k];
                if x < ((origin + c.left) + (origin + c.right)) / 2.0 {
                    k
                } else {
                    k + 1
                }
            }
            _ => 0,
        };
        // At the end of a line that breaks at a soft hyphen (on its hyphen,
        // or past it): before the soft hyphen, where the caret is drawn at
        // the end of this line. After it, it is at the start of the next.
        if carets[v] == line.range.end && line.hyphenated() {
            return carets[v] - super::linebreak::SOFT_HYPHEN.len_utf8();
        }
        carets[v]
    }

    /// The byte range of the grapheme cluster under `point`, relative to
    /// the text box. Returns `None` outside the laid-out glyph advances.
    /// For the nearest insertion point, use [`index_at`](Self::index_at).
    pub fn character_range_at(&self, point: Point) -> Option<Range<usize>> {
        let line = &self.lines[self.line_at(point)?];
        let hits = self.hits(line);
        let c = &hits.boxes[hits.at(point.x, self.line_x(line))?];
        Some(c.start..c.end)
    }

    /// The selected byte range split at line breaks and changes of
    /// writing direction. Fragments are in visual order within each
    /// line, followed by any selected line break. Use the logical ranges
    /// to locate the selection handles.
    pub fn selection_fragments(&self, start: usize, end: usize) -> Vec<SelectionFragment> {
        let mut out = Vec::new();
        self.visit_selection(start, end, true, |fragment| out.push(fragment));
        out
    }

    /// The rectangles that highlight the selected byte range `[start, end)`,
    /// relative to the text box: one or more per line, since in mixed-direction
    /// text a logical range can be visually discontiguous. A selection that
    /// runs past the end of a line adds a narrow mark for the line break at
    /// the line's visual end.
    pub fn selection_rects(&self, start: usize, end: usize) -> Vec<Rect> {
        let mut out = Vec::new();
        self.visit_selection(start, end, false, |fragment| out.push(fragment.rect));
        out
    }

    fn visit_selection(
        &self,
        start: usize,
        end: usize,
        directional: bool,
        mut emit: impl FnMut(SelectionFragment),
    ) {
        if end <= start {
            return;
        }
        let first = self.lines.partition_point(|line| line.range.end < start);
        for line in &self.lines[first..] {
            if line.range.start >= end {
                break;
            }
            // char_boxes is already in visual order. Merge directly into
            // one pending span instead of sorting and allocating two more
            // vectors per line. A plain highlight can join touching runs
            // across a direction change.
            let mut span: Option<SelectionFragment> = None;
            let origin = self.line_x(line);
            for mut c in self.hits(line).boxes.iter().copied() {
                if c.start < start || c.end > end {
                    continue;
                }
                c.left += origin;
                c.right += origin;
                let rtl = c.level % 2 == 1;
                if let Some(last) = &mut span
                    && c.left <= last.rect.max_x() + 0.5
                    && (!directional
                        || (last.rtl == rtl
                            && if rtl {
                                c.end == last.range.start
                            } else {
                                c.start == last.range.end
                            }))
                {
                    last.range = last.range.start.min(c.start)..last.range.end.max(c.end);
                    let x = last.rect.min_x().min(c.left);
                    last.rect = Rect::from_xywh(
                        x,
                        line.top,
                        last.rect.max_x().max(c.right) - x,
                        line.height,
                    );
                    continue;
                }
                if let Some(last) = span.take() {
                    emit(last);
                }
                span = Some(SelectionFragment {
                    range: c.start..c.end,
                    rect: Rect::from_xywh(c.left, line.top, c.right - c.left, line.height),
                    rtl,
                });
            }
            if let Some(last) = span {
                emit(last);
            }
            // Hint a selected line break with a narrow mark at the line's end.
            let at = line.range.end;
            if self.text.as_bytes().get(at) == Some(&b'\n') && end > at {
                let x = self.line_x(line) + if line.rtl { -6.0 } else { line.width };
                emit(SelectionFragment {
                    range: at..at + 1,
                    rect: Rect::from_xywh(x, line.top, 6.0, line.height),
                    rtl: line.rtl,
                });
            }
        }
    }
}

/// How [`Scene::fill_text`] and [`Scene::draw_decoration`] draw text: in
/// which font, at what size, in what color, with which
/// [`Decoration`](crate::render::Decoration) (none unless set), and with an
/// outline or a shadow (none unless set).
#[derive(Clone, Debug)]
pub struct TextPaint {
    pub(crate) font: Font,
    pub(crate) size: f64,
    pub(crate) color: Color,
    pub(crate) decoration: crate::render::Decoration,
    pub(crate) outline: Option<TextOutline>,
    pub(crate) shadow: Option<TextShadow>,
}

impl TextPaint {
    /// Text in `font` (a cheap handle, cloned) at `size` logical pixels, in
    /// `color`, undecorated.
    pub fn new(font: &Font, size: f64, color: Color) -> Self {
        Self {
            font: font.clone(),
            size,
            color,
            decoration: crate::render::Decoration::NONE,
            outline: None,
            shadow: None,
        }
    }

    /// Draw the text with `decoration`'s lines.
    pub fn decoration(mut self, decoration: crate::render::Decoration) -> Self {
        self.decoration = decoration;
        self
    }

    /// Draw an outline around the glyphs, behind them.
    pub fn outline(mut self, outline: TextOutline) -> Self {
        self.outline = Some(outline);
        self
    }

    /// Draw a shadow under the glyphs (and their outline).
    pub fn shadow(mut self, shadow: TextShadow) -> Self {
        self.shadow = Some(shadow);
        self
    }

    /// The font.
    pub fn font(&self) -> &Font {
        &self.font
    }

    /// The size, in logical pixels.
    pub fn size(&self) -> f64 {
        self.size
    }

    /// The color.
    pub fn color(&self) -> Color {
        self.color
    }
}

/// Where text too long for its box (or for its
/// [`max_lines`](crate::core::Element::max_lines)) is cut and an ellipsis
/// (…) put in its place: see [`Element::ellipsis`](crate::core::Element::ellipsis).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Ellipsis {
    /// Keep the start: `A long file na…`. For names and sentences.
    End,
    /// Keep the start and the end: `/home/me/…/report.pdf`. For paths,
    /// URLs and file names, whose end matters as much as their start.
    Middle,
}

/// A stroke around text's glyphs, drawn behind them so the letters keep
/// their shape: what makes a name readable over artwork. `width` is how far
/// it reaches beyond the glyphs' edges, in logical pixels.
///
/// ```
/// use stipple::render::{Color, TextOutline};
/// let outline = TextOutline::new(2.0, Color::BLACK);
/// assert_eq!(outline.width, 2.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextOutline {
    /// How far the outline reaches beyond the glyphs, in logical pixels.
    pub width: f64,
    /// Its color.
    pub color: Color,
}

impl TextOutline {
    /// An outline `width` logical pixels wide in `color`.
    pub fn new(width: f64, color: Color) -> Self {
        Self { width, color }
    }
}

/// A shadow under text: the glyphs (and their outline) again, `offset` away,
/// in `color`, softened by `blur`.
///
/// A blur is approximated by three stroked layers of the glyphs, each wider
/// and fainter than the last, rather than a true Gaussian: cheap, cached as
/// glyphs are, and close enough at the few pixels text shadows use.
///
/// ```
/// use stipple::geometry::Vec2;
/// use stipple::render::{Color, TextShadow};
/// let drop = TextShadow::new(Vec2::new(1.0, 2.0), Color::rgba(0, 0, 0, 160)).blur(2.0);
/// assert_eq!(drop.blur, 2.0);
/// ```
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
pub struct TextShadow {
    /// How far the shadow is moved from the text (x right, y down).
    pub offset: crate::geometry::Vec2,
    /// How far its edges soften, in logical pixels (0: a hard shadow).
    pub blur: f64,
    /// Its color (its alpha is the shadow's opacity).
    pub color: Color,
}

impl TextShadow {
    /// A hard shadow `offset` away in `color`.
    pub fn new(offset: crate::geometry::Vec2, color: Color) -> Self {
        Self {
            offset,
            blur: 0.0,
            color,
        }
    }

    /// Soften the shadow's edges by `blur` logical pixels.
    pub fn blur(mut self, blur: f64) -> Self {
        self.blur = blur.max(0.0);
        self
    }

    /// How far beyond the text's box the shadow can reach, given an outline
    /// `outline` wide: its offset, plus its blur and the outline around it.
    pub(crate) fn reach(&self, outline: f64) -> crate::geometry::Insets {
        let spread = self.blur + outline + 1.0;
        let (dx, dy) = (self.offset.dx, self.offset.dy);
        crate::geometry::Insets {
            top: (spread - dy).max(0.0),
            right: (spread + dx).max(0.0),
            bottom: (spread + dy).max(0.0),
            left: (spread - dx).max(0.0),
        }
    }
}

/// A pass drawing every glyph of a layout in one solid color: an outline or
/// a shadow layer.
#[derive(Clone, Copy)]
struct Solid {
    /// The extra stroke width around each glyph (both sides together).
    stroke: f32,
    /// Mixed into the glyphs' cache keys, so the pass's bitmaps don't stand
    /// in for the fill's.
    salt: u64,
    /// The pass's opacity (its color is drawn opaque, the pass composited
    /// at this).
    opacity: f32,
}

impl Solid {
    fn new(stroke: f64, color: Color, opacity: f32) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        b"stipple.text.solid".hash(&mut h);
        (stroke as f32).to_bits().hash(&mut h);
        (color.r, color.g, color.b).hash(&mut h);
        Self {
            stroke: stroke as f32,
            salt: h.finish(),
            opacity,
        }
    }
}

/// `key` made distinct for a pass salted `salt`.
fn salted(key: u64, salt: u64) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut h);
    salt.hash(&mut h);
    h.finish()
}

impl Scene {
    /// Draw `decoration`'s lines under, through or over every line of
    /// `layout`, placed as [`fill_layout`](Self::fill_layout) draws them at
    /// `origin`, using the layout's font metrics. `text_color` colors lines
    /// the decoration gives no color of its own. A stretch of rich text with a
    /// decoration (or color) of its own draws that instead.
    pub fn decorate_layout(
        &mut self,
        layout: &TextLayout<'_>,
        origin: Point,
        decoration: &crate::render::Decoration,
        text_color: Color,
    ) {
        if decoration.is_none()
            && layout
                .styling
                .faces
                .iter()
                .all(|f| f.decoration.is_none_or(|d| d.is_none()))
        {
            return;
        }
        for line in &layout.lines {
            if line.runs.is_empty() {
                continue;
            }
            let x = origin.x + layout.line_x(line);
            let y = origin.y + line.top + line.ascent;
            // Neighboring runs in one look draw one stretch of lines.
            let mut i = 0;
            while i < line.runs.len() {
                let fi = line.runs[i].face;
                let mut j = i + 1;
                while j < line.runs.len() && line.runs[j].face == fi {
                    j += 1;
                }
                let face = &layout.styling.faces[fi];
                let deco = face.decoration.unwrap_or(*decoration);
                if face.icon.is_none() && !deco.is_none() && face.size > 0.0 {
                    let x0 = line.runs[i].x;
                    let last = &line.runs[j - 1];
                    let metrics = face.font.metrics(face.size);
                    self.decoration_lines(
                        &metrics,
                        Point::new(x + x0, y),
                        last.x + last.width - x0,
                        &deco,
                        face.color.unwrap_or(text_color),
                    );
                }
                i = j;
            }
        }
    }

    /// Fill the backgrounds of the stretches of rich text that have one
    /// ([`SpanStyle::background`](crate::render::SpanStyle::background)), each
    /// as tall as its line, under where [`fill_layout`](Self::fill_layout)
    /// draws the glyphs at `origin`.
    fn backgrounds_layout(&mut self, layout: &TextLayout<'_>, origin: Point) {
        if layout.styling.faces.iter().all(|f| f.background.is_none()) {
            return;
        }
        for line in &layout.lines {
            let x = origin.x + layout.line_x(line);
            for run in &line.runs {
                if let Some(color) = layout.styling.faces[run.face].background {
                    let r = Rect::from_xywh(x + run.x, origin.y + line.top, run.width, line.height);
                    self.fill_rect(r, color);
                }
            }
        }
    }

    /// Shape and paint `text` at `origin` (the top-left of the text box,
    /// logical pixels) in `paint`'s font, size and color, with its
    /// decoration, outline and shadow if it has them. Newlines (`\n`) start a
    /// new line, each dropped by one `line_height` from the last.
    ///
    /// Each line goes through the Unicode Bidirectional Algorithm, with its
    /// direction taken from its first strong character; right-to-left lines
    /// are aligned to the right edge of the widest line. Use
    /// [`Font::layout`] and [`Scene::fill_layout`] to choose the direction or
    /// the alignment width.
    ///
    /// ```no_run
    /// # use stipple::geometry::{Point, Size};
    /// # use stipple::render::{Color, Font, Scene, TextPaint};
    /// # let font = Font::system_default().unwrap();
    /// let mut scene = Scene::new(Size::new(200.0, 40.0));
    /// scene.fill_text("Hello", Point::new(4.0, 4.0), &TextPaint::new(&font, 16.0, Color::BLACK));
    /// ```
    pub fn fill_text(&mut self, text: &str, origin: Point, paint: &TextPaint) {
        if text.is_empty() || paint.size <= 0.0 {
            return;
        }
        let layout = paint
            .font
            .layout(text, paint.size, TextDirection::Auto, None);
        self.paint_layout(&layout, origin, paint);
    }

    /// Draw `layout` at `origin` as `paint` says (its color, decoration,
    /// outline and shadow; the layout has its own font and size).
    pub(crate) fn paint_layout(
        &mut self,
        layout: &TextLayout<'_>,
        origin: Point,
        paint: &TextPaint,
    ) {
        let outline = paint.outline.map_or(0.0, |o| o.width.max(0.0));
        if let Some(shadow) = &paint.shadow {
            self.shadow_pass(layout, origin, shadow, outline);
        }
        self.backgrounds_layout(layout, origin);
        if let Some(o) = &paint.outline {
            self.outline_layout(layout, origin, o);
        }
        self.fill_layout(layout, origin, paint.color);
        self.decorate_layout(layout, origin, &paint.decoration, paint.color);
    }

    /// Draw `outline` around the glyphs of `layout` at `origin`, as
    /// [`fill_layout`](Self::fill_layout) would place them: call it first,
    /// so the fill covers the outline's inner half.
    pub fn outline_layout(
        &mut self,
        layout: &TextLayout<'_>,
        origin: Point,
        outline: &TextOutline,
    ) {
        if outline.width <= 0.0 || outline.color.a == 0 {
            return;
        }
        let opaque = outline.color.with_alpha(255);
        let pass = Solid::new(
            outline.width * 2.0,
            opaque,
            f32::from(outline.color.a) / 255.0,
        );
        self.glyph_pass(layout, origin, opaque, Some(pass));
    }

    /// Draw `shadow` under the glyphs of `layout` at `origin`, as
    /// [`fill_layout`](Self::fill_layout) would place them: call it first.
    pub fn shadow_layout(&mut self, layout: &TextLayout<'_>, origin: Point, shadow: &TextShadow) {
        self.shadow_pass(layout, origin, shadow, 0.0);
    }

    /// [`shadow_layout`](Self::shadow_layout) for text with an outline
    /// `outline` wide, which the shadow takes the shape of.
    fn shadow_pass(
        &mut self,
        layout: &TextLayout<'_>,
        origin: Point,
        shadow: &TextShadow,
        outline: f64,
    ) {
        if shadow.color.a == 0 {
            return;
        }
        let at = Point::new(origin.x + shadow.offset.dx, origin.y + shadow.offset.dy);
        let opaque = shadow.color.with_alpha(255);
        let alpha = f64::from(shadow.color.a) / 255.0;
        if shadow.blur <= 0.0 {
            let pass = Solid::new(outline * 2.0, opaque, alpha as f32);
            self.glyph_pass(layout, at, opaque, Some(pass));
            return;
        }
        // Layers, each wider and fainter, stacking up to the shadow's
        // opacity where they all cover.
        const LAYERS: u32 = 3;
        let each = 1.0 - (1.0 - alpha).powf(1.0 / f64::from(LAYERS));
        for i in (1..=LAYERS).rev() {
            let spread = shadow.blur * f64::from(i) / f64::from(LAYERS);
            let pass = Solid::new((outline + spread) * 2.0, opaque, each as f32);
            self.glyph_pass(layout, at, opaque, Some(pass));
        }
    }

    /// Paint a [`TextLayout`] with its top-left at `origin`, in `color` (rich
    /// text's stretches with a color of their own in that, and its images).
    ///
    /// The scene keeps shaped, positioned runs at each line's baseline.
    /// The software renderer caches coverage masks and the GPU keeps a
    /// glyph atlas. Converting the scene to a vector frame emits outlines.
    pub fn fill_layout(&mut self, layout: &TextLayout<'_>, origin: Point, color: Color) {
        self.glyph_pass(layout, origin, color, None);
    }

    /// Emit the glyphs (and, for the fill, the images) of `layout` at
    /// `origin`: the fill in each look's color (else `color`), or with
    /// `solid` every glyph in `color`, stroked as it says.
    fn glyph_pass(
        &mut self,
        layout: &TextLayout<'_>,
        origin: Point,
        color: Color,
        solid: Option<Solid>,
    ) {
        if solid.is_none()
            && let Some(flow) = &layout.flow
        {
            for p in &flow.images {
                let rect = p
                    .rect
                    .translate(crate::geometry::Vec2::new(origin.x, origin.y));
                self.draw_image_source(rect, &p.source, crate::render::ImageFit::Fill);
                if let Some(c) = p.frame {
                    self.draw_selection_frame(rect, c);
                }
            }
        }
        for line in &layout.lines {
            if line.runs.is_empty() {
                continue;
            }
            let lx = layout.line_x(line);
            let top = origin.y + line.top;
            if solid.is_none() {
                // Record a structured command for the GPU backend (the CPU
                // rasterizer uses the glyph nodes pushed below).
                self.record_text(
                    &layout.text[line.range.clone()],
                    Point::new(origin.x + lx, top),
                    layout.styling.faces[0].size,
                    color,
                );
            }
            let baseline = top + line.ascent;
            let mut glyphs = Vec::new();
            let mut images = Vec::new();
            let mut bitmaps = Vec::new();
            for run in &line.runs {
                let face = &layout.styling.faces[run.face];
                if let Some((source, size)) = &face.icon {
                    if solid.is_none() && size.width > 0.0 {
                        let y = baseline - face.cap_middle() - size.height / 2.0;
                        let n = layout.text[run.range.clone()].chars().count();
                        for k in 0..n {
                            let x = origin.x + lx + run.x + k as f64 * size.width;
                            images.push((
                                Rect::from_xywh(x, y, size.width, size.height),
                                source,
                                face.frame,
                            ));
                        }
                    }
                    continue;
                }
                let (font, size) = (&face.font, face.size);
                if size <= 0.0 {
                    continue;
                }
                let fill = match solid {
                    Some(_) => color,
                    None => face.color.unwrap_or(color),
                };
                let chain = font.chain();
                let mut pen = run.x as f32;
                let mut builder = solid
                    .is_none()
                    .then(|| super::glyphs::DrawBuilder::new(font, size, fill, run.glyphs.len()));
                for g in &run.glyphs {
                    let x = pen + g.x_offset;
                    pen += g.x_advance;
                    let gface = chain.face(g.face_idx);
                    // An emoji in its own colors: drawn as it is (an outline
                    // or shadow pass draws a vector one's silhouette, its
                    // outlines stroked, or, for layers that aren't plain
                    // outlines, where they ink, grown; and skips a bitmap).
                    if let Some(art) = super::color_glyph::color_glyph(
                        font,
                        g.face_idx,
                        g.glyph_id,
                        size,
                        self.scale(),
                        fill,
                    ) {
                        match art {
                            ColorGlyph::Vector(node) => {
                                if let Some(marker) = builder.as_mut().and_then(|b| b.take(self)) {
                                    glyphs.push(marker);
                                }
                                let mut key = salted(
                                    glyph_cache_key(gface, g.glyph_id, size, Synthesis::default()),
                                    u32::from_be_bytes([fill.r, fill.g, fill.b, fill.a]) as u64
                                        | 1 << 40,
                                );
                                let node = match solid {
                                    Some(s) => {
                                        key = salted(key, s.salt);
                                        // Composites, sweeps and clips
                                        // aren't outlines to stroke: the
                                        // alpha they ink, grown by half
                                        // the stroke, as it grows each
                                        // side.
                                        super::color_glyph::silhouette(
                                            &node,
                                            self.scale(),
                                            s.stroke / 2.0,
                                            fill,
                                            key,
                                        )
                                        .unwrap_or_else(|| embolden(node, fill, s.stroke))
                                    }
                                    None => node,
                                };
                                let cached = Group {
                                    cache_key: Some(key),
                                    children: vec![node],
                                    ..Group::default()
                                };
                                glyphs.push(Node::Group(
                                    Group::new()
                                        .with_transform(Transform2D::translate(x, g.y_offset))
                                        .with_child(Node::Group(cached)),
                                ));
                            }
                            ColorGlyph::Bitmap(pixmap, rect) if solid.is_none() => {
                                let at = rect.translate(crate::geometry::Vec2::new(
                                    origin.x + lx + x as f64,
                                    baseline + g.y_offset as f64,
                                ));
                                bitmaps.push((
                                    at,
                                    crate::render::font::stable_id(gface),
                                    g.glyph_id,
                                    pixmap,
                                ));
                            }
                            ColorGlyph::Bitmap(..) => {}
                        }
                        continue;
                    }
                    if let Some(builder) = &mut builder {
                        builder.push(gface, g.face_idx, g.glyph_id, x, g.y_offset);
                        continue;
                    }
                    // Shadow and stroke passes need their own paths.
                    let Some(node) = super::glyphs::outline(font, g.face_idx, g.glyph_id, size)
                    else {
                        continue;
                    };
                    let synth = chain
                        .synth
                        .get(g.face_idx as usize)
                        .copied()
                        .unwrap_or_default();
                    let mut stroke = if synth.bold { bold_stroke(size) } else { 0.0 };
                    let mut key = glyph_cache_key(gface, g.glyph_id, size, synth);
                    if let Some(s) = solid {
                        stroke += s.stroke;
                        key = salted(key, s.salt);
                    }
                    // Wrapped in a cache-keyed group so the rasterizer reuses
                    // the glyph's bitmap wherever it's drawn.
                    let cached = Group {
                        cache_key: Some(key),
                        children: vec![embolden(node, fill, stroke)],
                        ..Group::default()
                    };
                    // A synthesized oblique leans the glyph about its baseline
                    // point (y grows downward, so up is negative y).
                    let shear = if synth.oblique { -OBLIQUE_SHEAR } else { 0.0 };
                    let place = Transform2D {
                        a: 1.0,
                        b: 0.0,
                        c: shear,
                        d: 1.0,
                        e: x,
                        f: g.y_offset,
                    };
                    let glyph = Group::new()
                        .with_transform(place)
                        .with_child(Node::Group(cached));
                    glyphs.push(Node::Group(glyph));
                }
                if let Some(marker) = builder.as_mut().and_then(|b| b.take(self)) {
                    glyphs.push(marker);
                }
            }
            if !glyphs.is_empty() {
                let mut placed = Group::new()
                    .with_transform(Transform2D::translate(
                        (origin.x + lx) as f32,
                        baseline as f32,
                    ))
                    .with_children(glyphs);
                if let Some(s) = solid {
                    placed.opacity = s.opacity;
                }
                self.push_node(Node::Group(placed));
            }
            for (rect, source, frame) in images {
                self.draw_image_source(rect, source, crate::render::ImageFit::Fill);
                if let Some(c) = frame {
                    self.draw_selection_frame(rect, c);
                }
            }
            for (rect, face, glyph, pixmap) in bitmaps {
                self.draw_color_bitmap(rect, face, glyph, &pixmap);
            }
        }
    }

    /// Draw bitmap glyph `glyph` of face `face` into `rect`, resampled to
    /// the pixels it covers.
    pub(crate) fn draw_color_bitmap(
        &mut self,
        rect: Rect,
        face: u64,
        glyph: u16,
        pixmap: &Arc<crate::render::Pixmap>,
    ) {
        let scale = self.scale();
        let size = crate::geometry::PhysicalSize::new(
            (rect.width() * scale).round().max(1.0) as u32,
            (rect.height() * scale).round().max(1.0) as u32,
        );
        let scaled = super::color_glyph::scaled_bitmap(face, glyph, pixmap, size);
        self.draw_image(rect, scaled);
    }

    /// A selected image's frame: an outline along the inside of `rect` and
    /// a square handle in each corner, in `color` (white inside). All of it
    /// is within `rect`, so it is repainted with the text.
    fn draw_selection_frame(&mut self, rect: Rect, color: Color) {
        let s = SELECTION_HANDLE
            .min(rect.width() / 2.0)
            .min(rect.height() / 2.0);
        let w = 1.5;
        self.stroke_rect(
            Rect::from_xywh(
                rect.min_x() + w / 2.0,
                rect.min_y() + w / 2.0,
                (rect.width() - w).max(0.0),
                (rect.height() - w).max(0.0),
            ),
            color,
            w,
        );
        for (x, y) in [
            (rect.min_x(), rect.min_y()),
            (rect.max_x() - s, rect.min_y()),
            (rect.min_x(), rect.max_y() - s),
            (rect.max_x() - s, rect.max_y() - s),
        ] {
            let r = Rect::from_xywh(x, y, s, s);
            self.fill_rect(r, color);
            self.fill_rect(
                Rect::from_xywh(
                    r.min_x() + 1.5,
                    r.min_y() + 1.5,
                    (s - 3.0).max(0.0),
                    (s - 3.0).max(0.0),
                ),
                Color::WHITE,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::ScaleFactor;
    use crate::render::SoftwareRenderer;

    /// Capitals sit at the center of the line, under whichever font this host has.
    #[test]
    fn capitals_are_centered_in_the_line() {
        let Some(font) = Font::system_default() else {
            return;
        };
        for size in [14.0, 28.0] {
            let mut scene = Scene::new(Size::new(200.0, 60.0));
            let white = Color::rgb(255, 255, 255);
            scene.fill_text(
                "HEH",
                Point::new(0.0, 10.0),
                &TextPaint::new(&font, size, white),
            );
            let px = crate::render::software::SoftwareRenderer::new()
                .render(scene, crate::geometry::ScaleFactor::IDENTITY);
            let inked = |y: u32| (0..200).any(|x| px.pixel(x, y).is_some_and(|p| p[3] > 127));
            let top = (0..60).find(|y| inked(*y)).unwrap() as f64;
            let bottom = (0..60).rev().find(|y| inked(*y)).unwrap() as f64 + 1.0;
            let center = (top + bottom) / 2.0 - 10.0;
            let want = font.line_height(size) / 2.0;
            assert!(
                (center - want).abs() <= 1.0,
                "{center} vs {want} at {size}px"
            );
        }
    }

    #[test]
    fn measure_is_monotonic_in_length() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let short = font.measure("i", 16.0);
        let long = font.measure("internationalization", 16.0);
        assert!(long.width > short.width);
        assert!(short.height > 0.0);
    }

    #[test]
    fn measure_counts_newline_separated_lines() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let one = font.measure("Hello", 16.0);
        let two = font.measure("Hello\nWorld!", 16.0);
        // Two lines are about twice as tall as one (within rounding).
        assert!((two.height - 2.0 * one.height).abs() < 1.0);
        // Width is the widest line ("World!" > "Hello").
        assert!(two.width >= one.width);
        // A trailing newline adds an (empty) third line of height.
        let trailing = font.measure("Hello\nWorld!\n", 16.0);
        assert!((trailing.height - 3.0 * one.height).abs() < 1.0);
    }

    #[test]
    fn wrap_breaks_at_spaces_within_width() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let text = "the quick brown fox jumps over the lazy dog";
        let full = font.measure(text, 16.0).width;
        // Wrapping to half the natural width yields more than one line, and no
        // wrapped line exceeds that width (each individual word fits).
        let lines = font.wrap(text, 16.0, full / 2.0);
        assert!(lines.len() > 1);
        for line in &lines {
            assert!(font.measure(line, 16.0).width <= full / 2.0 + 0.5);
        }
        // Hard newlines are preserved as breaks.
        assert_eq!(font.wrap("a\nb", 16.0, 10_000.0), vec!["a", "b"]);
    }

    /// The system's CJK family, or `None` (and a note) without one.
    fn cjk() -> Option<Font> {
        let f = Font::from_family("cjk", FontStyle::NORMAL).ok();
        if f.is_none() {
            eprintln!("skipping: no system CJK font");
        }
        f
    }

    /// Japanese wraps between its characters, with no space to break at:
    /// the lines touch, none is too wide, and none starts with the full stop
    /// or ends with the opening bracket.
    #[test]
    fn japanese_wraps_between_characters() {
        let Some(font) = cjk() else { return };
        let text = "接続しました。「常時」と、接続しました。";
        let em = font.measure("接", 16.0).width;
        let room = em * 4.5;
        let lines = font.wrap(text, 16.0, room);
        assert!(lines.len() >= 4, "{lines:?}");
        assert_eq!(lines.concat(), text, "nothing is left out");
        for line in &lines {
            assert!(font.measure(line, 16.0).width <= room + 0.5, "{line}");
            assert!(!line.starts_with(['。', '、', '」']), "{lines:?}");
            assert!(!line.ends_with('「'), "{lines:?}");
        }
        // Laid out, each line starts where the one before ends.
        let layout = font.layout(text, 16.0, TextDirection::Auto, Some(room));
        assert_eq!(layout.lines.len(), lines.len());
        for pair in layout.lines.windows(2) {
            assert_eq!(pair[0].range.end, pair[1].range.start);
        }
        assert!(layout.width <= room + 0.5);
    }

    /// A zero-width space is a place to break and takes no room; a word
    /// joiner takes none either, and neither it nor a no-break space
    /// breaks.
    #[test]
    fn zero_width_space_breaks_and_takes_no_room() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        let apart = w("a") + w("b");
        for mark in ['\u{200B}', '\u{2060}', '\u{FEFF}'] {
            let got = w(&format!("a{mark}b"));
            assert!((got - apart).abs() < 0.01, "{mark:?}: {got} for {apart}");
        }
        let room = w("aaaa") * 1.5;
        assert_eq!(
            font.wrap("aaaa\u{200B}bbbb", 16.0, room),
            ["aaaa\u{200B}", "bbbb"]
        );
        // Thai as an app marks it up (whatever the font draws it as).
        let room = w("สวัสดี") * 1.5;
        assert_eq!(
            font.wrap("สวัสดี\u{200B}สวัสดี\u{200B}สวัสดี", 16.0, room),
            ["สวัสดี\u{200B}", "สวัสดี\u{200B}", "สวัสดี"]
        );
        // In a word cut to fit, a mark that takes no room stays with the
        // cluster before it.
        assert_eq!(font.wrap("a\u{2060}b", 16.0, 0.0), ["a\u{2060}", "b"]);
        // What may not break: the two words go to the next line together.
        let room = w("aaaa bbbb") * 1.2;
        for glue in ['\u{A0}', '\u{2060}'] {
            let text = format!("aaaa bbbb{glue}cccc");
            let lines = font.wrap(&text, 16.0, room);
            assert_eq!(lines, ["aaaa", &text[5..]], "{glue:?}");
        }
    }

    /// A word wider than the line is cut where it stops fitting, between
    /// clusters; the words after it go on from what is left of it.
    #[test]
    fn a_word_too_wide_is_cut_to_fit() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let word = "abcdefghijklmnopqrstuvwxyz";
        let room = font.measure(word, 16.0).width / 3.5;
        let lines = font.wrap(word, 16.0, room);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert_eq!(lines.concat(), word);
        for line in &lines {
            assert!(font.measure(line, 16.0).width <= room + 0.5, "{line}");
        }
        // The rest of the word shares its line with the next one.
        let text = format!("{word} a");
        let lines = font.wrap(&text, 16.0, room);
        assert_eq!(lines.len(), 4, "{lines:?}");
        assert!(lines[3].ends_with(" a"), "{lines:?}");
        // After a word that fits, it starts a line of its own.
        let text = format!("ab {word}");
        let lines = font.wrap(&text, 16.0, room);
        assert_eq!(lines[0], "ab");
        assert_eq!(lines[1..].concat(), word);
        // No room at all: a cluster to a line, never half of one.
        assert_eq!(font.wrap("abc", 16.0, 0.0), ["a", "b", "c"]);
        let accents = "e\u{301}".repeat(3);
        assert_eq!(font.wrap(&accents, 16.0, 0.0), ["e\u{301}"; 3]);
        // One cluster stays whole, however little room there is.
        assert_eq!(font.wrap("W", 16.0, 1.0), ["W"]);
    }

    /// Where a line breaks with no space, the end of the line and the start
    /// of the next are the same position: the caret is drawn on the next
    /// line, where a click at its start puts it. At a space it stays at the
    /// end of its line.
    #[test]
    fn the_caret_at_a_spaceless_break_is_on_the_next_line() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let word = "abcdefghijklmnopqrstuvwxyz";
        let room = font.measure(word, 16.0).width / 2.5;
        let layout = font.layout(word, 16.0, TextDirection::Auto, Some(room));
        assert_eq!(layout.lines.len(), 3);
        let second = &layout.lines[1];
        let at = second.range.start;
        assert_eq!(layout.lines[0].range.end, at);
        assert_eq!(layout.line_of(at), 1);
        let caret = layout.caret_position(at);
        assert_eq!((caret.x, caret.y), (0.0, second.top));
        assert_eq!(layout.index_at(Point::new(0.0, second.top + 1.0)), at);
        // The end of the text is the end of the last line.
        assert_eq!(layout.line_of(word.len()), 2);
        assert!(layout.caret_position(word.len()).x > 0.0);
        // A selection across the break highlights both lines' characters.
        let rects = layout.selection_rects(at - 1, at + 1);
        assert_eq!(rects.len(), 2, "{rects:?}");

        let text = "aaaa bbbb";
        let room = font.measure("aaaa b", 16.0).width;
        let layout = font.layout(text, 16.0, TextDirection::Auto, Some(room));
        assert_eq!(layout.lines.len(), 2);
        assert_eq!(layout.line_of(4), 0, "before the space: the first line");
        assert_eq!(layout.line_of(5), 1, "after it: the second");
        assert!(layout.caret_position(4).x > 0.0);
    }

    /// A German compound with the soft hyphens a translation gives it.
    const COMPOUND: &str = "Donau\u{AD}dampf\u{AD}schiff\u{AD}fahrts\u{AD}gesell\u{AD}schaft";

    /// On a line, a soft hyphen draws nothing and takes no room, whatever
    /// the font has for it (Liberation Sans has a hyphen): the text
    /// measures as the letters around it, and has their ink.
    #[test]
    fn a_soft_hyphen_in_a_line_takes_no_room_and_draws_nothing() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        assert!(w("\u{AD}").abs() < 0.01);
        assert!((w("Donau\u{AD}dampf") - (w("Donau") + w("dampf"))).abs() < 0.01);
        // Still a glyph per character: the caret steps over the text's own.
        assert_eq!(font.shaped("a\u{AD}b", 16.0).len(), 3);
        // The same pixels as without it (no font kerns an "n" against an
        // "n", so the letters are where they would be).
        let (with, without) = (ink(&font, "nn\u{AD}nn", 32.0), ink(&font, "nnnn", 32.0));
        assert!(inked(&without) > 100);
        for y in 0..60 {
            for x in 0..200 {
                assert_eq!(with.pixel(x, y), without.pixel(x, y), "at {x},{y}");
            }
        }
        // Not wrapped, or wrapped with room for all of it: one line, as
        // wide as its parts, and no hyphen.
        let parts: f64 = COMPOUND.split('\u{AD}').map(w).sum();
        for room in [None, Some(parts + 0.25), Some(10_000.0)] {
            let layout = font.layout(COMPOUND, 16.0, TextDirection::Auto, room);
            assert_eq!(layout.lines.len(), 1, "{room:?}");
            assert!(!layout.lines[0].hyphenated());
            assert!((layout.size().width - parts).abs() < 0.01, "{room:?}");
        }
        assert_eq!(font.wrap(COMPOUND, 16.0, parts + 0.25), [COMPOUND]);
    }

    /// A word breaks at a soft hyphen, and the line that breaks there ends
    /// with a hyphen that counts in what fits: with no room for the hyphen,
    /// the word breaks at the soft hyphen before.
    #[test]
    fn a_word_breaks_at_a_soft_hyphen_and_shows_a_hyphen() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        let (hyphen, shaped) = font.hyphen(16.0);
        assert!(matches!(hyphen, "\u{2010}" | "-"));
        assert!(shaped.width > 1.0 && !shaped.missing);
        // Room for "Donaudampf" and its hyphen, to a quarter of a pixel.
        let fits = w("Donau") + w("dampf") + shaped.width;
        let lines = font.wrap(COMPOUND, 16.0, fits + 0.25);
        assert_eq!(lines[0], format!("Donau\u{AD}dampf\u{AD}{hyphen}"));
        assert!(lines[1].starts_with("schiff\u{AD}"), "{lines:?}");
        // "Donaudampf" still fits, its hyphen doesn't: one soft hyphen
        // earlier.
        let lines = font.wrap(COMPOUND, 16.0, fits - 0.25);
        assert_eq!(lines[0], format!("Donau\u{AD}{hyphen}"));
        assert!(lines[1].starts_with("dampf\u{AD}"), "{lines:?}");
        // No room for the first part's hyphen either: the part is cut as a
        // word too wide is, and what is left of it takes the hyphen.
        let room = w("Donau") + shaped.width / 2.0;
        let lines = font.wrap(COMPOUND, 16.0, room);
        assert_eq!(lines[0], "Dona");
        assert!(lines[1].starts_with("u\u{AD}"), "{lines:?}");

        // Whatever the room (a letter and a hyphen at least): each line
        // fits with its hyphen, a line has one where it ends with a soft
        // hyphen and the word goes on, the lines without them are the
        // word, and the layout has the same lines, as wide.
        let narrowest = w("m") + shaped.width + 1.0;
        for step in 0..48 {
            let room = narrowest + step as f64 * 6.5;
            let lines = font.wrap(COMPOUND, 16.0, room);
            let mut whole = String::new();
            for (i, line) in lines.iter().enumerate() {
                let text = line.strip_suffix(hyphen).unwrap_or(line);
                assert_eq!(
                    text.len() < line.len(),
                    text.ends_with('\u{AD}') && i + 1 < lines.len(),
                    "{room}: {lines:?}"
                );
                assert!(w(line) <= room + 0.5, "{room}: {line} of {lines:?}");
                whole.push_str(text);
            }
            assert_eq!(whole, COMPOUND, "{room}");
            let layout = font.layout(COMPOUND, 16.0, TextDirection::Auto, Some(room));
            assert_eq!(layout.lines.len(), lines.len(), "{room}");
            for (line, shown) in layout.lines.iter().zip(&lines) {
                assert_eq!(line.hyphenated(), shown.ends_with(hyphen), "{room}");
                assert!((line.width - w(shown)).abs() < 0.5, "{room}: {shown}");
            }
            assert!(layout.size().width <= room + 0.5, "{room}");
        }
    }

    /// A soft hyphen a line doesn't break at takes no room: where its
    /// hyphen wouldn't fit but the letter after it does, up to a break that
    /// shows none, the line goes on past it.
    #[test]
    fn a_line_goes_on_past_a_soft_hyphen_with_no_room_for_its_hyphen() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        let hyphen = font.hyphen(16.0).1.width;
        // A letter narrower than the hyphen (a monospace font has none).
        let letter = ["i", "l", "j", "t", "f", "r"]
            .into_iter()
            .min_by(|a, b| w(a).total_cmp(&w(b)))
            .expect("a letter");
        if w(letter) + 0.5 >= hyphen {
            return;
        }
        // Room for "Donaui", not for "Donau" and a hyphen.
        let word = format!("Donau\u{AD}{letter}");
        let room = w(&word) + 0.25;
        assert!(w("Donau") + hyphen > room);
        // Before a space, and at the end of the text.
        let text = format!("{word} und {word}");
        assert_eq!(font.wrap(&text, 16.0, room), [&word[..], "und", &word[..]]);
        let layout = font.layout(&text, 16.0, TextDirection::Auto, Some(room));
        assert_eq!(layout.line_count(), 3);
        assert!(layout.lines.iter().all(|l| !l.hyphenated()));
        assert!(layout.size().width <= room);
        // Before another soft hyphen, the line needs the room of that
        // one's hyphen: it has none here, and the word is cut for the
        // first one's.
        let text = format!("{word}\u{AD}dampf");
        let lines = font.wrap(&text, 16.0, room);
        assert!(!lines[0].contains(letter), "{lines:?}");
        for line in &lines {
            assert!(w(line) <= room + 0.01, "{line:?} of {lines:?}");
        }
    }

    /// Only the break a soft hyphen gives shows a hyphen: not the one after
    /// a real hyphen, at a zero-width space, in a word cut to fit, nor at a
    /// space that follows a soft hyphen.
    #[test]
    fn other_breaks_show_no_hyphen() {
        let Some(font) = Font::system_default() else {
            return;
        };
        for text in [
            "well-known words wrap-around here",
            "aaaa\u{200B}bbbb\u{200B}cccc\u{200B}dddd",
            "abcdefghijklmnopqrstuvwxyz",
            "ab\u{AD} cd\u{AD} ef\u{AD} gh\u{AD} ij",
            "abcd\u{AD}",
        ] {
            for room in [20.0, 34.0, 55.0, 80.0] {
                let layout = font.layout(text, 16.0, TextDirection::Auto, Some(room));
                assert!(layout.lines.iter().all(|l| !l.hyphenated()), "{text}");
                for line in font.wrap(text, 16.0, room) {
                    assert!(text.contains(&line), "{line:?} of {text:?}");
                }
            }
        }
    }

    /// The hyphen of a line is no character of the text: the line's range
    /// ends with the soft hyphen, no caret position is on the hyphen or past
    /// it, and a click on it lands before the soft hyphen, at the end of
    /// the line's text.
    #[test]
    fn the_caret_keeps_to_the_text_at_a_soft_hyphen_break() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        let hyphen = font.hyphen(16.0).1.width;
        let text_end = w("Donau") + w("dampf");
        let room = text_end + hyphen + 0.25;
        let layout = font.layout(COMPOUND, 16.0, TextDirection::Auto, Some(room));
        // Around the second soft hyphen.
        let (before, after) = (12, 14);
        assert_eq!(&COMPOUND[before..after], "\u{AD}");
        let (first, second) = (&layout.lines[0], &layout.lines[1]);
        assert_eq!(layout.line_range(0), Some(0..after));
        assert_eq!(second.range.start, after);
        assert!(first.hyphenated() && !layout.lines.last().unwrap().hyphenated());
        assert!((first.width - (text_end + hyphen)).abs() < 0.01);
        // Before the soft hyphen: at the end of the line's text, left of
        // the hyphen. After it: at the start of the next line.
        assert_eq!((layout.line_of(before), layout.line_of(after)), (0, 1));
        let caret = layout.caret_position(before);
        assert!((caret.x - text_end).abs() < 0.01 && caret.y == first.top);
        let caret = layout.caret_position(after);
        assert_eq!((caret.x, caret.y), (0.0, second.top));
        // A soft hyphen the line doesn't break at: one place on screen.
        assert_eq!(layout.caret_position(5).x, layout.caret_position(7).x);
        for i in (0..=COMPOUND.len()).filter(|&i| COMPOUND.is_char_boundary(i)) {
            let line = &layout.lines[layout.line_of(i)];
            let text_end = line.width - if line.hyphenated() { hyphen } else { 0.0 };
            let x = layout.caret_position(i).x;
            assert!(x <= text_end + 0.01, "{i}: {x} past {text_end}");
        }
        // A click on the hyphen, or right of it.
        let y = first.top + 2.0;
        for x in [text_end + hyphen / 2.0, text_end + hyphen + 40.0] {
            assert_eq!(layout.index_at(Point::new(x, y)), before, "{x}");
        }
        assert_eq!(layout.index_at(Point::new(0.0, second.top + 2.0)), after);
        // Selected across the break: the text of both lines, not the hyphen.
        let rects = layout.selection_rects(0, COMPOUND.len());
        assert_eq!(rects.len(), layout.lines.len());
        assert!((rects[0].max_x() - text_end).abs() < 0.01, "{rects:?}");
    }

    /// The hyphen is drawn: a line that breaks at a soft hyphen has the ink
    /// of its text and of a hyphen after it, where the text has none.
    #[test]
    fn the_hyphen_of_a_soft_hyphen_break_is_drawn() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 32.0).width;
        let text = "nnn\u{AD}nnn";
        let hyphen = font.hyphen(32.0).1.width;
        let draw = |room: f64| {
            let layout = font.layout(text, 32.0, TextDirection::Auto, Some(room));
            let mut scene = Scene::new(Size::new(200.0, 100.0));
            scene.fill_layout(&layout, Point::new(10.0, 5.0), Color::WHITE);
            let px = SoftwareRenderer::new()
                .background(Color::BLACK)
                .render(scene, ScaleFactor::IDENTITY);
            (layout.lines.len(), px)
        };
        let (lines, px) = draw(w("nnn") + hyphen + 0.25);
        assert_eq!(lines, 2);
        // Right of the first line's letters, within the hyphen's advance.
        let from = (10.0 + w("nnn")).ceil() as u32;
        let to = (10.0 + w("nnn") + hyphen).floor() as u32;
        let line = font.line_height(32.0) as u32;
        let ink_in = |px: &crate::render::Pixmap, ys: std::ops::Range<u32>| {
            ys.flat_map(|y| (from..to).map(move |x| (x, y)))
                .filter(|&(x, y)| px.pixel(x, y).is_some_and(|p| p[0] > 127))
                .count()
        };
        assert!(
            ink_in(&px, 5..5 + line) > 4,
            "a hyphen after the first line"
        );
        assert_eq!(ink_in(&px, 5 + line..100), 0, "none after the second");
        // On one line, nothing there but the letters that follow.
        let (lines, px) = draw(1000.0);
        assert_eq!(lines, 1);
        let letters = ink(&font, "nnnnnn", 32.0);
        assert_eq!(inked(&px), inked(&letters));
    }

    /// Right to left, the hyphen is at the left end of the line, where the
    /// word goes on from. Hebrew that ends a line of an English paragraph
    /// has it at its own left, inside the line. The runs still follow one
    /// another with nothing drawn over anything, and carets and clicks
    /// keep to the text.
    #[test]
    fn a_soft_hyphen_break_in_right_to_left_text() {
        let Some(font) = hebrew_font() else { return };
        let w = |s: &str| font.measure(s, 16.0).width;
        let hyphen = font.hyphen(16.0).1.width;
        let (head, tail) = ("אנציקלו", "פדיה");
        let word = format!("{head}\u{AD}{tail}");
        let sound = |layout: &TextLayout<'_>, text: &str| {
            for line in &layout.lines {
                let mut x = 0.0;
                for run in &line.runs {
                    assert!((run.x - x).abs() < 0.01, "{:?}", line.runs);
                    x += run.width;
                }
                assert!((x - line.width).abs() < 0.01);
                for step in 0..60 {
                    let at = Point::new(step as f64 * 3.0 - 10.0, line.top + 2.0);
                    let i = layout.index_at(at);
                    assert!(text.is_char_boundary(i));
                    assert!(line.range.start <= i && i <= line.range.end, "{at:?}: {i}");
                }
            }
            for i in (0..=text.len()).filter(|&i| text.is_char_boundary(i)) {
                let x = layout.caret_position(i).x;
                assert!((-0.01..=layout.align_width + 0.01).contains(&x), "{i}: {x}");
                layout.selection_rects(0, i);
            }
        };

        // A Hebrew paragraph: each word broken at its soft hyphen.
        let text = format!("{word} {word}");
        let room = w(head) + hyphen + 0.25;
        let layout = font
            .layout(&text, 16.0, TextDirection::Auto, Some(room))
            .align_width(room);
        assert_eq!(layout.lines.len(), 4);
        let first = &layout.lines[0];
        assert!(first.rtl && first.hyphenated());
        assert_eq!(first.range, 0..head.len() + 2);
        assert!((first.width - (w(head) + hyphen)).abs() < 0.01);
        let leftmost = &first.runs[0];
        assert!(leftmost.range.is_empty() && leftmost.x == 0.0);
        // Before the soft hyphen: left of the letters, right of the hyphen.
        let before = head.len();
        let left = room - first.width;
        let caret = layout.caret_position(before);
        assert!((caret.x - (left + hyphen)).abs() < 0.01, "{caret:?}");
        assert_eq!(layout.caret_position(before + 2).y, layout.lines[1].top);
        for x in [left + hyphen / 2.0, -20.0] {
            assert_eq!(layout.index_at(Point::new(x, first.top + 2.0)), before);
        }
        sound(&layout, &text);

        // Hebrew ending a line of English.
        let text = format!("abc {word} def");
        let room = w("abc ") + w(head) + hyphen + 0.25;
        let layout = font.layout(&text, 16.0, TextDirection::Auto, Some(room));
        let first = &layout.lines[0];
        assert!(!first.rtl && first.hyphenated());
        assert_eq!(first.range, 0..4 + head.len() + 2);
        let [latin, mark, hebrew] = first.runs.as_slice() else {
            panic!("{:?}", first.runs);
        };
        assert!(!latin.rtl && mark.range.is_empty() && hebrew.rtl);
        assert!((mark.x - w("abc ")).abs() < 0.01 && (mark.width - hyphen).abs() < 0.01);
        let before = 4 + head.len();
        let caret = layout.caret_position(before);
        assert!((caret.x - (w("abc ") + hyphen)).abs() < 0.01, "{caret:?}");
        for part in [0.25, 0.75] {
            let at = Point::new(w("abc ") + hyphen * part, first.top + 2.0);
            assert_eq!(layout.index_at(at), before, "{part}");
        }
        sound(&layout, &text);

        // A Latin word broken in a Hebrew paragraph: the hyphen right of
        // it, as it reads.
        let text = "אבג Donau\u{AD}dampf";
        let room = w("אבג ") + w("Donau") + hyphen + 0.25;
        let layout = font
            .layout(text, 16.0, TextDirection::Auto, Some(room))
            .align_width(room);
        let first = &layout.lines[0];
        assert!(first.rtl && first.hyphenated());
        let [latin, mark, _hebrew] = first.runs.as_slice() else {
            panic!("{:?}", first.runs);
        };
        assert!(!latin.rtl && mark.range.is_empty());
        assert!((mark.x - w("Donau")).abs() < 0.01);
        sound(&layout, text);
    }

    /// In rich text the hyphen has the look of its soft hyphen: its font
    /// and size, which is the room the line keeps for it.
    #[test]
    fn the_hyphen_has_the_look_of_its_soft_hyphen() {
        use crate::render::{RichText, SpanStyle};
        let Some(font) = Font::system_default() else {
            return;
        };
        let big = 28.0;
        let text = RichText::new()
            .styled("Donau\u{AD}dampf\u{AD}", SpanStyle::new().size(big).bold())
            .push("schiff");
        let bold = font.bold();
        let w = |s: &str| bold.measure(s, big).width;
        let hyphen = bold.hyphen(big).1.width;
        assert!(hyphen > font.hyphen(16.0).1.width);
        let fits = w("Donau") + w("dampf") + hyphen;
        let layout = text.layout(&font, 16.0, TextDirection::Auto, Some(fits + 0.25));
        assert_eq!(layout.lines.len(), 2);
        let first = &layout.lines[0];
        let [letters, mark] = first.runs.as_slice() else {
            panic!("{:?}", first.runs);
        };
        assert!(mark.range.is_empty() && mark.face == letters.face);
        assert!((mark.width - hyphen).abs() < 0.01);
        assert!((first.width - fits).abs() < 0.01);
        assert!((layout.size().width - fits).abs() < 0.01);
        // As tall as the big text, not taller for the hyphen.
        assert_eq!(first.height, bold.line_height(big));
        // Without the room of the big hyphen, a soft hyphen earlier.
        let layout = text.layout(&font, 16.0, TextDirection::Auto, Some(fits - 0.25));
        assert_eq!(layout.line_range(0), Some(0..7));
        assert!(layout.lines[0].hyphenated());
    }

    /// A wrapped text element is as wide as its widest line with its
    /// hyphen, and laid out in the size it measured it has the same lines.
    #[test]
    fn a_wrapped_element_measures_its_hyphens() {
        use crate::core::{Element, layout, leaf_layout, measure};
        let Some(font) = Font::system_default() else {
            return;
        };
        let w = |s: &str| font.measure(s, 16.0).width;
        let el = Element::text(COMPOUND, 16.0, Color::BLACK).wrap();
        let narrowest = w("m") + font.hyphen(16.0).1.width + 1.0;
        for step in 0..30 {
            let room = narrowest + step as f64 * 9.5;
            let lines = font.wrap(COMPOUND, 16.0, room);
            let widest = lines.iter().map(|l| w(l)).fold(0.0, f64::max);
            let size = measure(&el, Size::new(room, 1000.0), Some(&font));
            assert!((size.width - widest).abs() < 0.01, "{room}: {size:?}");
            assert_eq!(size.height, font.line_height(16.0) * lines.len() as f64);
            let node = layout(&el, Rect::new(Point::new(0.0, 0.0), size), Some(&font));
            let laid = leaf_layout(&node, Some(&font)).expect("a text leaf");
            assert_eq!(laid.line_count(), lines.len(), "{room}: {lines:?}");
            for (i, line) in lines.iter().enumerate() {
                assert!(laid.line_width(i) <= size.width + 0.01, "{room}: {line}");
            }
        }
    }

    /// Text cut to two lines with an ellipsis is cut in the text's own
    /// characters: what shows is the start of the text, soft hyphens and
    /// all, then the ellipsis, in lines that fit (the first with its
    /// hyphen where it breaks at one).
    #[test]
    fn an_ellipsis_cuts_the_text_not_its_hyphens() {
        use crate::core::{Element, layout, leaf_layout};
        let Some(font) = Font::system_default() else {
            return;
        };
        let text = format!("Die {COMPOUND} und die {COMPOUND}");
        let el = Element::text(&text, 16.0, Color::BLACK)
            .wrap()
            .max_lines(2)
            .ellipsis(Ellipsis::End);
        let mut hyphens = 0;
        for step in 0..20 {
            let width = 60.0 + step as f64 * 7.0;
            let node = layout(&el, Rect::from_xywh(0.0, 0.0, width, 400.0), Some(&font));
            let laid = leaf_layout(&node, Some(&font)).expect("a text leaf");
            let shown = laid.text;
            assert!(shown.ends_with('…'), "{width}: {shown:?}");
            assert!(text.starts_with(shown.trim_end_matches('…')), "{shown:?}");
            assert!(laid.line_count() <= 2, "{width}: {shown:?}");
            for line in &laid.lines {
                assert!(line.width <= width + 0.01, "{width}: {shown:?}");
                hyphens += usize::from(line.hyphenated());
            }
        }
        assert!(hyphens > 5, "{hyphens}");
    }

    /// Dark pixels in `pm` (glyph ink on white).
    fn dark_pixels(pm: &crate::render::Pixmap) -> usize {
        let mut n = 0;
        for y in 0..pm.size().height {
            for x in 0..pm.size().width {
                if let Some([r, _, _, _]) = pm.pixel(x, y)
                    && r < 128
                {
                    n += 1;
                }
            }
        }
        n
    }

    /// The system's CJK family (a CFF-outline collection on macOS, Android
    /// and most Linux distributions) shapes and draws Japanese, alone and as
    /// a fallback.
    #[test]
    fn system_cjk_font_draws_japanese() {
        let Ok(cjk) = Font::from_family("cjk", FontStyle::NORMAL) else {
            eprintln!("skipping: no system CJK font");
            return;
        };
        eprintln!("cjk family: {:?}", cjk.family_name());
        // Without a CJK font installed the lookup can land on a general
        // face (DejaVu Sans on a bare Linux): nothing to test then.
        if !cjk.has_glyph('日') {
            eprintln!("skipping: the system's CJK family has no CJK glyphs");
            return;
        }
        let text = "日本語";
        let shaped = cjk.shaped(text, 32.0);
        assert_eq!(shaped.len(), 3, "{shaped:?}");
        assert!(shaped.iter().all(|g| g.glyph_id != 0), "{shaped:?}");
        assert!(cjk.measure(text, 32.0).width > 60.0);
        let draw = |font: &Font| {
            let mut scene = Scene::new(Size::new(160.0, 50.0));
            scene.fill_rect(Rect::from_xywh(0.0, 0.0, 160.0, 50.0), Color::WHITE);
            scene.fill_text(
                text,
                Point::new(4.0, 4.0),
                &TextPaint::new(font, 32.0, Color::BLACK),
            );
            dark_pixels(&SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY))
        };
        let alone = draw(&cjk);
        assert!(alone > 150, "expected CJK glyph ink, got {alone}");
        // As a fallback of a Latin font, the same characters come from it.
        if let Some(latin) = Font::system_default() {
            let chained = draw(&latin.with_fallback(&cjk));
            assert!(chained > 150, "expected fallback ink, got {chained}");
            // The default font loads the system's CJK family by itself, the
            // first time text needs it.
            let before = latin.chain().len();
            let lazily = draw(&latin);
            assert!(lazily > 150, "expected system fallback ink, got {lazily}");
            assert!(latin.chain().len() > before);
            assert!(latin.shaped(text, 32.0).iter().all(|g| g.glyph_id != 0));
        }
    }

    /// Only text a system fallback could help loads one, and each family is
    /// tried once.
    #[test]
    fn system_fallbacks_are_chosen_by_character() {
        use crate::render::font::system_fallback_for as pick;
        assert_eq!(pick('a', &[]), None);
        assert_eq!(pick('\u{200D}', &[]), None);
        assert_eq!(pick('\u{3000}', &[]), None, "ideographic space");
        assert_eq!(pick('日', &[]), Some("cjk"));
        assert_eq!(pick('カ', &[]), Some("cjk"));
        assert_eq!(pick('日', &["cjk"]), None);
        assert_eq!(pick('한', &[]), Some("cjk"));
        assert_eq!(pick('한', &["cjk"]), Some("korean"));
        assert_eq!(pick('😀', &[]), Some("emoji"));
        assert_eq!(pick('✓', &["emoji"]), Some("symbol"));
        assert_eq!(pick('→', &[]), Some("symbol"));
        assert_eq!(pick('→', &["symbol"]), None);
    }

    #[test]
    fn text_paints_visible_pixels() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let mut scene = Scene::new(Size::new(200.0, 50.0));
        // White background so black text stands out.
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 200.0, 50.0), Color::WHITE);
        scene.fill_text(
            "Hello",
            Point::new(8.0, 8.0),
            &TextPaint::new(&font, 28.0, Color::BLACK),
        );

        let pm = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        // Some pixel must be darkened by a glyph (not pure white).
        let mut darkened = 0;
        for y in 0..pm.size().height {
            for x in 0..pm.size().width {
                if let Some([r, _, _, _]) = pm.pixel(x, y)
                    && r < 128
                {
                    darkened += 1;
                }
            }
        }
        assert!(
            darkened > 20,
            "expected glyph coverage, got {darkened} dark pixels"
        );
    }

    #[test]
    fn text_uses_requested_color() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let mut scene = Scene::new(Size::new(160.0, 50.0));
        scene.fill_rect(Rect::from_xywh(0.0, 0.0, 160.0, 50.0), Color::WHITE);
        // Pure red text: glyph interiors must be red, not the default black.
        scene.fill_text(
            "RED",
            Point::new(8.0, 8.0),
            &TextPaint::new(&font, 32.0, Color::rgb(255, 0, 0)),
        );

        let pm = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
        let mut reddish = 0;
        for y in 0..pm.size().height {
            for x in 0..pm.size().width {
                if let Some([r, g, b, _]) = pm.pixel(x, y)
                    && r > 180
                    && g < 80
                    && b < 80
                {
                    reddish += 1;
                }
            }
        }
        assert!(
            reddish > 20,
            "expected red glyph coverage, got {reddish} red pixels"
        );
    }

    /// Byte index of char `c` in `s`.
    fn byte(s: &str, c: usize) -> usize {
        s.char_indices().nth(c).map(|(i, _)| i).unwrap_or(s.len())
    }

    /// The system font, if it (or a fallback) has Hebrew letters.
    fn hebrew_font() -> Option<Font> {
        let font = Font::system_default()?;
        let glyphs = font.chain().shape("א", 16.0).ok()?;
        (glyphs.first()?.glyph_id != 0).then_some(font)
    }

    const MIXED: &str = "abc אבג 123 def";

    #[test]
    fn mixed_line_is_laid_out_in_visual_order() {
        let Some(font) = hebrew_font() else { return };
        let layout = font.layout(MIXED, 16.0, TextDirection::Auto, None);
        let x = |c: usize| layout.caret_position(byte(MIXED, c)).x;
        // Visually: "abc 123 גבא def". The left-to-right parts advance left to
        // right; the Hebrew runs right to left.
        assert_eq!(x(0), 0.0);
        assert!(x(0) < x(1) && x(1) < x(2) && x(2) < x(3));
        assert!(
            x(8) < x(9) && x(9) < x(10),
            "the number reads left to right"
        );
        assert!(x(6) < x(5) && x(5) < x(4), "the Hebrew reads right to left");
        // The number sits right after "abc ", left of the Hebrew.
        assert!(x(3) < x(8) && x(10) < x(6));
        // Before א is its right edge, where the trailing space starts. After
        // "123" (logically just before that space) the caret stays with the
        // more deeply embedded number, right after its "3".
        assert!(x(5) < x(4) && x(4) < x(12));
        assert!(x(10) < x(11) && x(11) < x(6));
        assert!(x(12) < x(13) && x(14) < x(15));
        assert!(!layout.line_is_rtl(0));
        let runs = &layout.lines[0].runs;
        assert_eq!(runs.len(), 4, "{runs:?}");
        assert!(!runs[0].rtl && !runs[1].rtl && runs[2].rtl && !runs[3].rtl);
    }

    #[test]
    fn clicks_map_to_logical_positions() {
        let Some(font) = hebrew_font() else { return };
        let layout = font.layout(MIXED, 16.0, TextDirection::Auto, None);
        let x = |c: usize| layout.caret_position(byte(MIXED, c)).x;
        let at = |px: f64| layout.index_at(Point::new(px, 5.0));
        // א spans x(5)..x(4): its left half puts the caret after it, its right
        // half before it.
        assert_eq!(at(x(5) + 1.0), byte(MIXED, 5));
        assert_eq!(at(x(4) - 1.0), byte(MIXED, 4));
        // Left of everything is the start; right of everything the end.
        assert_eq!(at(-10.0), 0);
        assert_eq!(at(10_000.0), MIXED.len());
        // Every position whose place is unambiguous round-trips.
        for c in [1, 2, 9, 13] {
            assert_eq!(at(x(c)), byte(MIXED, c), "char {c}");
        }
    }

    #[test]
    fn selection_across_a_direction_change_is_split() {
        let Some(font) = hebrew_font() else { return };
        let layout = font.layout(MIXED, 16.0, TextDirection::Auto, None);
        // "c אב": "c " sits left of the number, "אב" right of it.
        let rects = layout.selection_rects(byte(MIXED, 2), byte(MIXED, 6));
        assert_eq!(rects.len(), 2, "{rects:?}");
        // A left-to-right-only range is one rectangle.
        assert_eq!(layout.selection_rects(0, 3).len(), 1);
        assert!(layout.selection_rects(3, 3).is_empty());
    }

    #[test]
    fn left_to_right_spans_shape_like_the_general_bidi_path() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let style = Styling::new(
            SpanFace::plain(&font, 13.),
            vec![SpanFace::plain(&font, 16.), SpanFace::plain(&font, 22.)],
            vec![(0, 0), (6, 1), (15, 0)],
        );
        for para in [
            "abc",
            "hello 世界 abcdefg",
            "a\u{301}bcd😊defgh ijkl",
            "한글文 キウイ 123",
            "abcde abcdefghijkl",
            "",
        ] {
            assert!(ParagraphLevels::resolve(para, TextDirection::Auto).is_none());
            let offsets: Vec<_> = para
                .char_indices()
                .map(|(i, _)| i)
                .chain([para.len()])
                .collect();
            let levels = ParagraphLevels::new(para, TextDirection::Auto);
            for start in 0..offsets.len() {
                for end in start..offsets.len() {
                    let chars = start..end;
                    let line_levels = levels.line_levels(chars.clone());
                    for hyphen in [false, true] {
                        let general = style.shape_line(
                            para,
                            0,
                            &offsets,
                            chars.clone(),
                            &line_levels,
                            hyphen,
                        );
                        let direct = style.shape_ltr(para, offsets[start]..offsets[end], hyphen);
                        assert_eq!(direct, general, "{para:?} {start}..{end}");
                    }
                }
            }
        }
    }

    #[test]
    fn hit_testing_is_lazy_and_realignment_preserves_cluster_positions() {
        let Some(font) = hebrew_font() else { return };
        let text = "שלום 123\nA\u{301}B\n";
        let layout = font
            .layout(text, 16.0, TextDirection::Auto, None)
            .align_width(200.);
        assert!(layout.lines.iter().all(|l| l.hits.get().is_none()));
        let bounds = layout.line_bounds(0).unwrap();
        let p = Point::new(bounds.max_x() - 0.5, bounds.min_y() + 1.0);
        assert_eq!(layout.line_at(p), Some(0));
        assert_eq!(layout.line_width(0), bounds.width());
        assert!(layout.line_ascent(0) > 0.0);
        assert_eq!(layout.character_range_at(p), Some(0..2));
        let first = layout.lines[0].hits.get().unwrap();
        assert!(first.stops.get().is_none());
        assert_eq!(layout.index_at(p), 0);
        assert!(first.stops.get().is_some());
        assert!(layout.lines[1].hits.get().is_none());
        let fragments = layout.selection_fragments(0, 2);
        let layout = layout.align_width(300.);
        let q = Point::new(p.x + 100., p.y);
        assert_eq!(layout.character_range_at(p), None);
        assert_eq!(layout.character_range_at(q), Some(0..2));
        assert_eq!(layout.index_at(q), 0);
        assert!((layout.caret_position(0).x - 300.).abs() < 0.01);
        assert!(
            (layout.selection_fragments(0, 2)[0].rect.min_x() - fragments[0].rect.min_x() - 100.)
                .abs()
                < 0.01
        );
        let a = text.find('A').unwrap();
        assert_eq!(layout.line_of(a), 1);
        assert_eq!(layout.caret_position(a + 1), layout.caret_position(a + 3));
        assert_eq!(layout.line_of(text.len()), 2);
        assert_eq!(layout.line_bounds(2).unwrap().width(), 0.);
        assert_eq!(layout.line_bounds(3), None);
        assert_eq!(layout.line_at(Point::new(0., -1.)), None);
        assert_eq!(layout.line_at(Point::new(0., layout.size().height)), None);
    }

    #[test]
    fn indexed_line_queries_agree_with_a_scan_including_empty_lines_and_wraps() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let text = "a\n\nThis is wrapped text with averylongword.\n".repeat(35);
        let layout = font.layout(&text, 14., TextDirection::Auto, Some(55.0));
        for index in 0..=text.len() + 1 {
            let li = layout
                .lines
                .iter()
                .position(|l| index <= l.range.end)
                .unwrap_or(layout.line_count() - 1);
            let next = layout
                .lines
                .get(li + 1)
                .is_some_and(|l| l.range.start == index && l.range.end > index);
            assert_eq!(layout.line_of(index), li + usize::from(next));
        }
        for (i, l) in layout.lines.iter().enumerate() {
            assert_eq!(
                layout.line_at(Point::new(-100., l.top + l.height * 0.5)),
                Some(i)
            );
        }
    }

    #[test]
    fn directional_fragments_and_hit_testing_agree_at_both_edges() {
        let Some(font) = hebrew_font() else { return };
        let text = "abc אבג\nA\u{301}!";
        let layout = font.layout(text, 16.0, TextDirection::Auto, None);
        let spans = layout.selection_fragments(0, text.len());
        assert_eq!(
            spans
                .iter()
                .map(|s| (&text[s.range.clone()], s.rtl))
                .collect::<Vec<_>>(),
            [
                ("abc ", false),
                ("אבג", true),
                ("\n", false),
                ("A\u{301}!", false)
            ]
        );
        for (span, first, last) in [
            (&spans[0], "a", " "),
            (&spans[1], "ג", "א"),
            (&spans[3], "A\u{301}", "!"),
        ] {
            for (x, expected) in [
                (span.rect.min_x() + 0.1, first),
                (span.rect.max_x() - 0.1, last),
            ] {
                let range = layout
                    .character_range_at(Point::new(x, span.rect.min_y() + 0.1))
                    .unwrap();
                assert_eq!(&text[range], expected);
            }
        }
        assert_eq!(layout.character_range_at(Point::new(-1.0, 0.0)), None);
        assert_eq!(layout.character_range_at(Point::new(3.0, 500.0)), None);
        assert_eq!(layout.character_range_at(Point::new(3.0, -1.0)), None);
        assert_eq!(layout.selection_rects(0, text.find('\n').unwrap()).len(), 1);
    }

    #[test]
    fn rtl_paragraphs_align_right() {
        let Some(font) = hebrew_font() else { return };
        let text = "שלום עולם";
        let layout = font
            .layout(text, 16.0, TextDirection::Auto, None)
            .align_width(300.0);
        assert!(layout.line_is_rtl(0));
        let w = layout.size().width;
        assert!((layout.caret_position(0).x - 300.0).abs() < 0.01);
        assert!((layout.caret_position(text.len()).x - (300.0 - w)).abs() < 0.01);
        // Forcing left-to-right puts the same text at the left edge, still
        // reading right to left within its run.
        let ltr = font
            .layout(text, 16.0, TextDirection::Ltr, None)
            .align_width(300.0);
        assert!(!ltr.line_is_rtl(0));
        assert!((ltr.caret_position(0).x - w).abs() < 0.01);
        assert!(ltr.caret_position(text.len()).x.abs() < 0.01);
        // An empty right-to-left field puts its caret at the right edge.
        let empty = font
            .layout("", 16.0, TextDirection::Rtl, None)
            .align_width(120.0);
        assert_eq!(empty.caret_position(0).x, 120.0);
    }

    #[test]
    fn text_in_a_mirrored_ui_starts_on_the_right() {
        let Some(font) = hebrew_font() else { return };
        let rtl_ui = LayoutDirection::Rtl;
        // No strong character: right to left in a mirrored UI, left to right
        // otherwise. The caret of an empty field sits at the right edge.
        for neutral in ["", " ", "123", "(42)"] {
            let mirrored = font
                .layout_in(neutral, 16.0, None, rtl_ui)
                .align_width(120.0);
            assert!(mirrored.line_is_rtl(0), "{neutral:?}");
            let plain = font.layout(neutral, 16.0, TextDirection::Auto, None);
            assert!(!plain.line_is_rtl(0), "{neutral:?}");
        }
        let empty = font.layout_in("", 16.0, None, rtl_ui).align_width(120.0);
        assert_eq!(empty.caret_position(0).x, 120.0);
        // Latin text keeps its left-to-right reading order but lines up right;
        // each line of a multi-line text decides its own direction.
        let text = "abc\n12";
        let layout = font.layout_in(text, 16.0, None, rtl_ui).align_width(300.0);
        assert!(!layout.line_is_rtl(0) && layout.line_is_rtl(1));
        let w = font.measure("abc", 16.0).width;
        assert!((layout.caret_position(0).x - (300.0 - w)).abs() < 0.01);
        assert!((layout.caret_position(3).x - 300.0).abs() < 0.01);
        // An explicit direction is laid out as `layout` would.
        let forced = font
            .layout_with("abc", 16.0, TextDirection::Ltr, None, rtl_ui)
            .align_width(300.0);
        assert!(forced.caret_position(0).x.abs() < 0.01);
        // Left to right, `layout_in` is `layout`.
        let a = font.layout_in("abc אבג", 16.0, None, LayoutDirection::Ltr);
        let b = font.layout("abc אבג", 16.0, TextDirection::Auto, None);
        assert_eq!(a.caret_position(5), b.caret_position(5));
    }

    #[test]
    fn rtl_paragraphs_wrap_into_right_aligned_lines() {
        let Some(font) = hebrew_font() else { return };
        let text = "אחת שתיים שלוש ארבע חמש שש שבע שמונה";
        let full = font.measure(text, 16.0).width;
        let layout = font
            .layout(text, 16.0, TextDirection::Auto, Some(full / 2.0))
            .align_width(full / 2.0);
        assert!(layout.line_count() > 1);
        for line in 0..layout.line_count() {
            assert!(layout.line_is_rtl(line));
            let start = layout.line_range(line).unwrap().start;
            // Each line starts at the right edge.
            assert!((layout.caret_position(start).x - full / 2.0).abs() < 0.01);
        }
        // The lines are the same as `wrap` makes.
        let wrapped = font.wrap(text, 16.0, full / 2.0);
        assert_eq!(wrapped.len(), layout.line_count());
    }

    #[test]
    fn arabic_letters_join() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let word = "سلام";
        let Ok(joined) = font.chain().shape(word, 16.0) else {
            return;
        };
        if joined.iter().any(|g| g.glyph_id == 0) {
            return; // no Arabic font on this host
        }
        // Shaped as a word, the letters take their joining forms, unlike the
        // same letters shaped one by one (isolated).
        let isolated: Vec<u16> = word
            .chars()
            .map(|c| font.chain().shape(&c.to_string(), 16.0).unwrap()[0].glyph_id)
            .collect();
        let ids: Vec<u16> = joined.iter().map(|g| g.glyph_id).collect();
        assert_ne!(ids, isolated);
        // And the layout draws them right to left, first letter rightmost.
        let layout = font.layout(word, 16.0, TextDirection::Auto, None);
        assert!(layout.line_is_rtl(0));
        assert!(layout.caret_position(0).x > layout.caret_position(word.len()).x);
    }

    #[test]
    fn brackets_mirror_in_rtl_runs() {
        let Some(font) = hebrew_font() else { return };
        // In "א(ב)" the brackets resolve right to left, so the shaped run holds
        // the mirrored characters.
        let layout = font.layout("א(ב)", 16.0, TextDirection::Auto, None);
        let run = &layout.lines[0].runs[0];
        assert!(run.rtl);
        assert_eq!(run.shaped, "א)ב(");
    }

    /// Render `text` white on black with `font` and return the pixmap.
    fn ink(font: &Font, text: &str, size: f64) -> crate::render::Pixmap {
        let mut scene = Scene::new(Size::new(200.0, 60.0));
        scene.fill_text(
            text,
            Point::new(10.0, 5.0),
            &TextPaint::new(font, size, Color::WHITE),
        );
        SoftwareRenderer::new()
            .background(Color::BLACK)
            .render(scene, ScaleFactor::IDENTITY)
    }

    fn inked(px: &crate::render::Pixmap) -> usize {
        let s = px.size();
        (0..s.height)
            .flat_map(|y| (0..s.width).map(move |x| (x, y)))
            .filter(|&(x, y)| px.pixel(x, y).is_some_and(|p| p[0] > 127))
            .count()
    }

    /// The first font of `families` this host has.
    fn any_family(families: &[&str]) -> Option<Font> {
        families
            .iter()
            .find_map(|f| Font::from_family(f, FontStyle::NORMAL).ok())
    }

    #[test]
    fn styled_variants_are_shared_and_distinct() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let bold = font.bold();
        assert_eq!(bold, font.bold(), "built once, then shared");
        assert_ne!(bold, font);
        assert_ne!(bold.id(), font.id());
        assert_eq!(bold.style().weight, FontWeight::BOLD);
        assert_eq!(bold.styled(font.style()), font);
        // Each variant shapes into its own cache: the same text measured in
        // both styles keeps both results.
        let (a, b) = (
            font.measure("Wide text", 20.0),
            bold.measure("Wide text", 20.0),
        );
        assert_eq!(a, font.measure("Wide text", 20.0));
        assert_eq!(b, bold.measure("Wide text", 20.0));
    }

    #[test]
    fn a_single_face_synthesizes_bold_and_oblique() {
        let Some(path) = [
            "/usr/share/fonts/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
            "/usr/share/fonts/TTF/DejaVuSans.ttf",
            "/usr/share/fonts/liberation-fonts/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
        ]
        .into_iter()
        .find(|p| std::path::Path::new(p).exists()) else {
            return;
        };
        let regular = Font::from_file(path).unwrap();
        assert_eq!(regular.style(), FontStyle::NORMAL);
        assert_eq!(regular.is_synthesized(), (false, false));
        let bold = regular.bold();
        let oblique = regular.italic();
        assert_eq!(bold.is_synthesized(), (true, false));
        assert_eq!(oblique.is_synthesized(), (false, true));
        // Emboldening adds ink; metrics (and so layout) stay the same.
        let (r, b) = (ink(&regular, "HHH", 32.0), ink(&bold, "HHH", 32.0));
        assert!(
            inked(&b) > inked(&r) * 11 / 10,
            "{} vs {}",
            inked(&b),
            inked(&r)
        );
        assert_eq!(regular.measure("HHH", 32.0), bold.measure("HHH", 32.0));
        // The oblique leans right: an "l"'s top sits right of its foot.
        let o = ink(&oblique, "l", 40.0);
        let left_at = |y: u32| (0..200).find(|&x| o.pixel(x, y).is_some_and(|p| p[0] > 127));
        let rows: Vec<u32> = (0..60).filter(|&y| left_at(y).is_some()).collect();
        let (top, foot) = (rows[0], *rows.last().unwrap());
        assert!(left_at(top).unwrap() >= left_at(foot).unwrap() + 4);
    }

    #[test]
    fn a_family_uses_its_real_bold_face() {
        let Some(font) = any_family(&["DejaVu Sans", "Liberation Sans", "Noto Sans", "Arial"])
        else {
            return;
        };
        if !font.available_styles().contains(&FontStyle::BOLD) {
            return;
        }
        assert_eq!(font.bold().is_synthesized(), (false, false));
        // A real bold face has its own (wider) advances.
        assert!(font.bold().measure("mmmm", 20.0).width > font.measure("mmmm", 20.0).width);
    }

    #[test]
    fn monospace_metrics_suit_a_terminal() {
        let Some(mono) = any_family(&["DejaVu Sans Mono", "Liberation Mono", "monospace"]) else {
            return;
        };
        let m = mono.metrics(16.0);
        assert!(m.monospace && mono.is_monospace());
        let cell = mono.advance_of('M', 16.0);
        for c in ['i', 'W', '0', ' ', '_'] {
            assert!((mono.advance_of(c, 16.0) - cell).abs() < 0.01, "{c:?}");
        }
        assert!(m.max_advance >= cell);
        assert!(m.ascent > 0.0 && m.descent > 0.0);
        assert!((m.ascent + m.descent + m.line_gap - m.line_height).abs() < 0.01);
        // Underline centred below the baseline (its top edge may touch or
        // cross it for fonts with a thick, high underline), inside the
        // descent; strikeout above it, below the x-height.
        let underline_center = m.underline_position + m.underline_thickness / 2.0;
        assert!(
            underline_center > 0.0 && m.underline_position < m.descent,
            "underline {} (thickness {}), descent {}, family {:?}",
            m.underline_position,
            m.underline_thickness,
            m.descent,
            mono.family_name()
        );
        assert!(m.underline_thickness > 0.0 && m.strikeout_thickness > 0.0);
        assert!(m.strikeout_position < 0.0 && -m.strikeout_position < m.x_height);
        assert!(m.x_height < m.cap_height && m.cap_height < m.ascent);
        // Metrics scale with the size.
        let m2 = mono.metrics(32.0);
        assert!((m2.underline_position - 2.0 * m.underline_position).abs() < 0.01);
    }

    /// The faces of `families` (that this host has) that draw `c` while
    /// `primary` doesn't.
    #[test]
    fn kept_glyph_keys_are_the_hashed_ones() {
        let Some(font) = Font::system_default() else {
            return;
        };
        let bold = font.bold();
        // More glyphs than there are slots, two faces, sizes and syntheses
        // landing on each other's slots, asked twice over: the key hashed
        // from scratch every time.
        let synths = [
            Synthesis::default(),
            Synthesis {
                bold: true,
                oblique: false,
            },
            Synthesis {
                bold: true,
                oblique: true,
            },
        ];
        for _ in 0..2 {
            for f in [&font, &bold] {
                let chain = f.chain();
                let face = chain.primary();
                for size in [9.0, 14.0, 14.004, 14.5, 96.0] {
                    for synth in synths {
                        for glyph in (0..2600u16).chain([u16::MAX]) {
                            assert_eq!(
                                glyph_cache_key(face, glyph, size, synth),
                                hashed_glyph_key(face, glyph, size, synth)
                            );
                        }
                    }
                }
            }
        }
    }

    fn fallbacks_for(primary: &Font, c: char, families: &[&str]) -> Vec<Font> {
        let has = |f: &Font| {
            f.chain()
                .shape(&c.to_string(), 16.0)
                .is_ok_and(|g| g.first().is_some_and(|g| g.glyph_id != 0))
        };
        if has(primary) {
            return Vec::new();
        }
        families
            .iter()
            .filter_map(|f| Font::from_family(f, FontStyle::NORMAL).ok())
            .filter(|f| has(f))
            .collect()
    }

    #[test]
    fn fallbacks_are_consulted_in_order() {
        let Some(primary) = any_family(&["Liberation Sans", "Arial"]) else {
            return;
        };
        let check = '\u{2713}';
        let found = fallbacks_for(
            &primary,
            check,
            &[
                "DejaVu Sans",
                "DejaVu Sans Mono",
                "DejaVu Serif",
                "FreeSerif",
                "Symbola",
            ],
        );
        let [a, b, ..] = found.as_slice() else {
            return;
        };
        let face_of = |font: &Font| {
            let g = font.chain().shape(&check.to_string(), 16.0).unwrap()[0];
            assert_ne!(g.glyph_id, 0);
            (g.face_idx, font.chain().face(g.face_idx).stable_id())
        };
        let primary_id = |f: &Font| f.chain().primary().stable_id();
        let ab = primary.with_fallback(a).with_fallback(b);
        assert_eq!(face_of(&ab), (1, primary_id(a)));
        let ba = primary.with_fallbacks(&[b.clone(), a.clone()]);
        assert_eq!(face_of(&ba), (2 - 1, primary_id(b)));
        assert_eq!(ab.fallbacks().len(), 2);
        // Latin text stays with the primary face.
        let g = ab.chain().shape("A", 16.0).unwrap()[0];
        assert_eq!(g.face_idx, 0);
        // A bold request takes each fallback's bold face, where it has one.
        let bold = ab.bold();
        let idx = bold.chain().shape(&check.to_string(), 16.0).unwrap()[0].face_idx;
        let a_has_bold = a
            .available_styles()
            .iter()
            .any(|s| s.weight.0 >= 600 && !s.italic);
        assert_eq!(bold.chain().synth[idx as usize].bold, !a_has_bold);
        if a_has_bold {
            assert_ne!(
                bold.chain().face(idx).stable_id(),
                ab.chain().face(1).stable_id(),
                "the fallback's bold face"
            );
        }
    }
}
