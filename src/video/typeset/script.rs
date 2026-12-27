//! An ASS or SSA script read into what the typesetter draws from: its
//! resolution and wrapping, its styles, and its dialogue events, each split
//! into runs of text with the override tags in force over each.
//!
//! The file is read by oxideav-ass's structured model (`parse_script`) and
//! each override block by its tag reader (`parse_overrides`); the tags are
//! sampled at a moment by its animation model (`CueAnimation`). A run's
//! tags start with its style's values written as tags (the "prelude"), so
//! a `\t` ramps from the style's color, size or border rather than jumping,
//! and a `\r` is followed by the prelude of the style it resets to.

use super::super::SubtitleError;
use oxideav_ass::{
    AnimatedTag, CueAnimation, KaraokeKind, Section, StyleDef, parse_layer_field,
    parse_margin_field, parse_overrides,
};
use std::sync::Arc;
use std::time::Duration;

/// The resolution a script that gives none is in (VSFilter's and libass's).
const DEFAULT_RES: (f64, f64) = (384.0, 288.0);

/// A script, read: its header, and its events.
pub(crate) struct Script {
    pub header: Arc<Header>,
    /// Its dialogue events, in order of their start (those starting
    /// together in the order they were read). Each is shared by the
    /// scripts made from this one with more events
    /// ([`with_events`](Self::with_events)), and is what the views' images
    /// are kept by.
    pub events: Vec<Arc<Event>>,
    /// The latest end of the events up to each one: where looking back for
    /// those still showing can stop.
    ends: Vec<Duration>,
}

/// What a script's events are read and drawn in: its `[Script Info]` and
/// its styles (a whole script's, or a Matroska track's `CodecPrivate`).
pub(crate) struct Header {
    /// `PlayResX` × `PlayResY`: the space positions, sizes and margins
    /// are in, laid over the picture.
    pub play_res: (f64, f64),
    /// `WrapStyle`: 0 smart (the top line wider), 1 at the end of the
    /// line, 2 not at all, 3 smart (the bottom line wider).
    pub wrap_style: u8,
    /// `ScaledBorderAndShadow`: borders and shadows in the script's pixels
    /// (else in the video's).
    pub scaled_border: bool,
    /// Its styles; never empty (a default one when it has none).
    pub styles: Vec<Style>,
    /// Each style's values as override tags (`Style::prelude`).
    preludes: Vec<Vec<AnimatedTag>>,
}

/// A dialogue line's columns, as a script's `Dialogue` line or a Matroska
/// block gives them.
struct Line<'a> {
    layer: &'a str,
    style: &'a str,
    /// `MarginL`, `MarginR` and `MarginV`.
    margins: [&'a str; 3],
    text: &'a str,
}

/// A color and its opacity (255 opaque), as a style gives it.
pub(crate) type Rgba = (u8, u8, u8, u8);

/// A style (`Style:` line).
#[derive(Clone, Debug)]
pub(crate) struct Style {
    pub name: String,
    /// The font's family name.
    pub font: String,
    /// The font's size: its ascent and descent together, in script pixels.
    pub size: f32,
    pub primary: Rgba,
    pub secondary: Rgba,
    pub outline: Rgba,
    pub back: Rgba,
    /// 400 regular, 700 bold, or the weight given.
    pub weight: u16,
    pub italic: bool,
    pub underline: bool,
    pub strike: bool,
    /// Percent.
    pub scale_x: f32,
    pub scale_y: f32,
    /// Extra space after each character, in script pixels.
    pub spacing: f32,
    /// Degrees, counterclockwise.
    pub angle: f32,
    /// `BorderStyle` 3: a box behind each line in the outline color.
    pub opaque_box: bool,
    /// The border's width and the shadow's distance.
    pub border: f32,
    pub shadow: f32,
    /// 1 to 9, as a numeric keypad (2: bottom centre).
    pub alignment: u8,
    /// Left, right and vertical margins.
    pub margins: [f64; 3],
}

impl Default for Style {
    fn default() -> Self {
        Self {
            name: "Default".into(),
            font: "Arial".into(),
            size: 18.0,
            primary: (255, 255, 255, 255),
            secondary: (255, 0, 0, 255),
            outline: (0, 0, 0, 255),
            back: (0, 0, 0, 255),
            weight: 400,
            italic: false,
            underline: false,
            strike: false,
            scale_x: 100.0,
            scale_y: 100.0,
            spacing: 0.0,
            angle: 0.0,
            opaque_box: false,
            border: 2.0,
            shadow: 2.0,
            alignment: 2,
            margins: [20.0, 20.0, 20.0],
        }
    }
}

impl Style {
    fn from_def(def: &StyleDef, ssa: bool) -> Self {
        let base = Style::default();
        let num = |raw: &str, or: f32| {
            raw.trim()
                .parse::<f32>()
                .ok()
                .filter(|v| v.is_finite())
                .unwrap_or(or)
        };
        let margin = |raw: &str| f64::from(raw.trim().parse::<u32>().unwrap_or(0));
        let transform = def.transform_typed();
        let weight = match def.bold.trim().parse::<i32>().unwrap_or(0) {
            0 => 400,
            w if (100..=1000).contains(&w) => w as u16,
            _ => 700,
        };
        Style {
            name: def.name.clone(),
            font: def.fontname.trim().to_string(),
            size: num(&def.fontsize, base.size).max(0.0),
            primary: def.primary_colour_typed().unwrap_or(base.primary),
            secondary: def.secondary_colour_typed().unwrap_or(base.secondary),
            outline: def.outline_colour_typed().unwrap_or(base.outline),
            back: def.back_colour_typed().unwrap_or(base.back),
            weight,
            italic: def.italic_typed(),
            underline: def.underline_typed(),
            strike: def.strikeout_typed(),
            scale_x: transform.scale_x as f32,
            scale_y: transform.scale_y as f32,
            spacing: transform.spacing as f32,
            angle: transform.angle as f32,
            opaque_box: def.border_style_typed().is_opaque_box(),
            border: num(&def.outline, 0.0).max(0.0),
            shadow: num(&def.shadow, 0.0).max(0.0),
            alignment: def.alignment_typed(ssa).as_numpad(),
            margins: [
                margin(&def.margin_l),
                margin(&def.margin_r),
                margin(&def.margin_v),
            ],
        }
    }

    /// The style's values as override tags: what a run's tags start from.
    fn prelude(&self) -> Vec<AnimatedTag> {
        let rgb = |c: Rgba| (c.0, c.1, c.2);
        // ASS writes transparency: 0 opaque, 255 clear.
        let alpha = |c: Rgba| 255 - c.3;
        let mut tags = Vec::with_capacity(20);
        if !self.font.is_empty() {
            tags.push(AnimatedTag::Fn(self.font.clone()));
        }
        tags.extend([
            AnimatedTag::Fs(self.size),
            AnimatedTag::B(self.weight),
            AnimatedTag::I(self.italic),
            AnimatedTag::U(self.underline),
            AnimatedTag::S(self.strike),
            AnimatedTag::Color1(rgb(self.primary)),
            AnimatedTag::Alpha1(alpha(self.primary)),
            AnimatedTag::Color2(rgb(self.secondary)),
            AnimatedTag::Alpha2(alpha(self.secondary)),
            AnimatedTag::Color3(rgb(self.outline)),
            AnimatedTag::Alpha3(alpha(self.outline)),
            AnimatedTag::Color4(rgb(self.back)),
            AnimatedTag::Alpha4(alpha(self.back)),
            AnimatedTag::Fscx(self.scale_x),
            AnimatedTag::Fscy(self.scale_y),
            AnimatedTag::Fsp(self.spacing),
            AnimatedTag::Frz(self.angle),
            AnimatedTag::Bord(self.border),
            AnimatedTag::Shad(self.shadow),
        ]);
        tags
    }
}

/// How a karaoke syllable shows before and while it's sung.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Kara {
    /// `\k`: in the secondary color until it starts, then the primary.
    Fill,
    /// `\kf`, `\K`: the primary color sweeping across it, left to right,
    /// over its duration.
    Sweep,
    /// `\ko`: as `\k`, its border hidden until it starts.
    Outline,
}

/// A karaoke syllable's kind and its time, in milliseconds from the
/// event's start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Karaoke {
    pub kind: Kara,
    pub start: u32,
    pub end: u32,
}

/// What ends a run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Brk {
    /// Nothing: an override block, or the end of the text.
    None,
    /// `\N`: a new line.
    Hard,
    /// `\n`: a new line where the line doesn't wrap (`\q2`), else a
    /// space.
    Soft,
}

/// A stretch of an event's text with one set of tags over it.
pub(crate) struct Run {
    /// Its text (`\h` a no-break space), or a drawing's commands.
    pub text: String,
    /// The style's prelude and the tags before the run.
    pub tags: CueAnimation,
    /// The karaoke syllable it's in.
    pub karaoke: Option<Karaoke>,
    /// `\p`'s scale when it's a drawing (1 for its coordinates as
    /// written, 2 for halves...).
    pub drawing: Option<u32>,
    /// What follows it.
    pub then: Brk,
}

/// A dialogue event (`Dialogue:` line).
pub(crate) struct Event {
    pub start: Duration,
    pub end: Duration,
    pub layer: i32,
    /// Its place in the file: events of a layer are drawn in that order.
    pub order: usize,
    /// Its style, an index into the script's.
    pub style: usize,
    /// Left, right and vertical margins (its own, or its style's).
    pub margins: [f64; 3],
    /// The style's prelude and every tag of the event but `\r`: what holds
    /// for the whole line (its position, origin, alignment, wrapping, fade,
    /// clip).
    pub line: CueAnimation,
    pub runs: Vec<Run>,
    /// Whether it looks different over its time (a fade, a move, a `\t`,
    /// karaoke): it's sampled again at each frame.
    pub animated: bool,
    /// Its text for a screen reader: its runs' text (not its drawings),
    /// `\N` a line break.
    pub text: String,
}

impl Script {
    /// Read `bytes`: UTF-8 with or without a byte order mark, or UTF-16
    /// with one.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, SubtitleError> {
        let utf16 = decode_utf16(bytes);
        let doc = oxideav_ass::parse_script(utf16.as_deref().map_or(bytes, str::as_bytes));
        if doc.script_info().is_none() && doc.event_table().is_none() {
            return Err(SubtitleError::Invalid(
                "not an ASS or SSA script: no [Script Info] or [Events] section".into(),
            ));
        }
        let header = Header::of(&doc);
        let mut events = Vec::new();
        for (order, ev) in doc.events().into_iter().enumerate() {
            if ev.kind != oxideav_ass::EventKind::Dialogue {
                continue;
            }
            let (Some(start), Some(end)) = (time(&ev.start), time(&ev.end)) else {
                continue;
            };
            let line = Line {
                layer: &ev.layer,
                style: &ev.style,
                margins: [ev.margin_l.as_str(), &ev.margin_r, &ev.margin_v],
                text: &ev.text,
            };
            events.extend(header.event(line, start, end, order).map(Arc::new));
        }
        events.sort_by_key(|e| e.start);
        Ok(Self::of(Arc::new(header), events))
    }

    /// A script of `header` and no events yet: a Matroska track's, its
    /// events added as its blocks are read.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn empty(header: Arc<Header>) -> Self {
        Self::of(header, Vec::new())
    }

    /// This script with `events` too, each after those starting before or
    /// with it: a script of its own, which shares this one's header and
    /// events.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn with_events(&self, events: impl IntoIterator<Item = Event>) -> Self {
        let mut all = self.events.clone();
        for ev in events {
            // At the end, for events read in order of their start.
            let at = all.partition_point(|e| e.start <= ev.start);
            all.insert(at, Arc::new(ev));
        }
        Self::of(self.header.clone(), all)
    }

    /// `events` (in order of their start) in `header`'s styles.
    fn of(header: Arc<Header>, events: Vec<Arc<Event>>) -> Self {
        let mut latest = Duration::ZERO;
        let ends = events
            .iter()
            .map(|e| {
                latest = latest.max(e.end);
                latest
            })
            .collect();
        Self {
            header,
            events,
            ends,
        }
    }

    /// The indices of the events showing at `at` (from their start, until
    /// their end), in order of their start.
    pub(crate) fn active(&self, at: Duration) -> Vec<usize> {
        let started = self.events.partition_point(|e| e.start <= at);
        let mut out = Vec::new();
        for i in (0..started).rev() {
            if self.ends[i] <= at {
                break;
            }
            if self.events[i].end > at {
                out.push(i);
            }
        }
        out.reverse();
        out
    }
}

impl Header {
    /// The header of a Matroska track's script, its `CodecPrivate`
    /// (`[Script Info]` and the styles; UTF-8 with or without a byte order
    /// mark, or UTF-16 with one): the defaults for what it doesn't give.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn parse(bytes: &[u8]) -> Self {
        let utf16 = decode_utf16(bytes);
        Self::of(&oxideav_ass::parse_script(
            utf16.as_deref().map_or(bytes, str::as_bytes),
        ))
    }

    fn of(doc: &oxideav_ass::AssScript) -> Self {
        let info = doc.script_info();
        let play_res = play_res(
            info.and_then(|i| i.play_res_x()),
            info.and_then(|i| i.play_res_y()),
        );
        let wrap_style = info.map_or(0, |i| i.wrap_style().as_code());
        let scaled_border = info
            .and_then(|i| i.get("ScaledBorderAndShadow"))
            .is_none_or(|v| !v.trim().eq_ignore_ascii_case("no"));
        let mut styles = Vec::new();
        for section in &doc.sections {
            if let Section::Styles(table) = section {
                styles.extend(table.styles.iter().map(|d| Style::from_def(d, !table.ass)));
            }
        }
        if styles.is_empty() {
            styles.push(Style::default());
        }
        let preludes = styles.iter().map(Style::prelude).collect();
        Self {
            play_res,
            wrap_style,
            scaled_border,
            styles,
            preludes,
        }
    }

    /// The event of a Matroska block of an `S_TEXT/ASS` or `S_TEXT/SSA`
    /// track (`ReadOrder, Layer, Style, Name, MarginL, MarginR, MarginV,
    /// Effect, Text`; SSA's `Marked` for its `Layer`) from `start` to
    /// `end`, drawn in the order of its `ReadOrder` (`or_order` where it
    /// has none). `None` for a block with fewer fields, or ending at or
    /// before its start.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(crate) fn block(
        &self,
        block: &str,
        start: Duration,
        end: Duration,
        or_order: usize,
    ) -> Option<Event> {
        let fields: Vec<&str> = block.splitn(9, ',').collect();
        let &[read_order, layer, style, _name, ml, mr, mv, _effect, text] = fields.as_slice()
        else {
            return None;
        };
        let order = read_order.trim().parse().unwrap_or(or_order);
        let line = Line {
            layer,
            style,
            margins: [ml, mr, mv],
            text,
        };
        self.event(line, start, end, order)
    }

    /// The event of `line` from `start` to `end`, the `order`th of its
    /// script; `None` when it ends at or before its start.
    fn event(&self, line: Line<'_>, start: Duration, end: Duration, order: usize) -> Option<Event> {
        if end <= start {
            return None;
        }
        let style = style_index(&self.styles, line.style);
        let s = &self.styles[style];
        let margin =
            |field: &str, of: f64| parse_margin_field(field).as_pixels().map_or(of, f64::from);
        let margins = [
            margin(line.margins[0], s.margins[0]),
            margin(line.margins[1], s.margins[1]),
            margin(line.margins[2], s.margins[2]),
        ];
        let (tags, runs) = split(line.text, &self.styles, &self.preludes, style);
        let animated = tags.tags.iter().any(animates);
        let text = spoken(&runs);
        Some(Event {
            start,
            end,
            layer: parse_layer_field(line.layer).resolve(),
            order,
            style,
            margins,
            line: tags,
            runs,
            animated,
            text,
        })
    }
}

/// `PlayResX` and `PlayResY`, either derived from the other when one is
/// missing, as VSFilter and libass do.
fn play_res(x: Option<u32>, y: Option<u32>) -> (f64, f64) {
    let (x, y) = match (x, y) {
        (None, None) => return DEFAULT_RES,
        (Some(x), Some(y)) => (x, y),
        (Some(1280), None) => (1280, 1024),
        (Some(x), None) => (x, (u64::from(x) * 3 / 4).max(1) as u32),
        (None, Some(1024)) => (1280, 1024),
        (None, Some(y)) => (
            (u64::from(y) * 4 / 3).clamp(1, u64::from(u32::MAX)) as u32,
            y,
        ),
    };
    (f64::from(x), f64::from(y))
}

/// The text of UTF-16 bytes with a byte order mark; `None` for others.
fn decode_utf16(bytes: &[u8]) -> Option<String> {
    let (rest, be) = match bytes {
        [0xFF, 0xFE, rest @ ..] => (rest, false),
        [0xFE, 0xFF, rest @ ..] => (rest, true),
        _ => return None,
    };
    let units = rest.as_chunks::<2>().0.iter().map(|&c| {
        if be {
            u16::from_be_bytes(c)
        } else {
            u16::from_le_bytes(c)
        }
    });
    Some(
        char::decode_utf16(units)
            .map(|c| c.unwrap_or('\u{FFFD}'))
            .collect(),
    )
}

/// An ASS time, `H:MM:SS.cc` (fewer fields, and other digits after the
/// point, read too).
pub(crate) fn time(s: &str) -> Option<Duration> {
    let s = s.trim();
    let (hms, frac) = s.split_once('.').unwrap_or((s, ""));
    let mut secs: u64 = 0;
    let mut fields = 0;
    for part in hms.split(':') {
        let v: u64 = part.trim().parse().ok()?;
        secs = secs.checked_mul(60)?.checked_add(v)?;
        fields += 1;
    }
    if fields > 3 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // The digits after the point as a fraction of a second, to the
    // millisecond.
    let mut ms = 0u64;
    for (i, b) in frac.bytes().take(3).enumerate() {
        ms += u64::from(b - b'0') * [100, 10, 1][i];
    }
    Duration::from_secs(secs).checked_add(Duration::from_millis(ms))
}

/// The style an event names: by its name (a leading `*` left out), else
/// in another case, else `Default`, else the first.
fn style_index(styles: &[Style], name: &str) -> usize {
    let name = name.trim();
    let name = name.strip_prefix('*').unwrap_or(name);
    styles
        .iter()
        .position(|s| s.name == name)
        .or_else(|| {
            styles
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case(name))
        })
        .or_else(|| {
            styles
                .iter()
                .position(|s| s.name.eq_ignore_ascii_case("Default"))
        })
        .unwrap_or(0)
}

/// Split an event's text into its runs: the line's tags (the style's
/// prelude and every tag but `\r`, in order, the first of its position,
/// alignment, origin and fade) and each run with the tags before it.
fn split(
    text: &str,
    styles: &[Style],
    preludes: &[Vec<AnimatedTag>],
    style: usize,
) -> (CueAnimation, Vec<Run>) {
    let mut tags = preludes[style].clone();
    // The line's: every tag but a reset (`\r` returns the text after it to
    // a style; the line keeps its position, fade and clip).
    let mut line = tags.clone();
    // The line's position, alignment, origin and fade are its first (as
    // libass and VSFilter take them).
    let mut once: Vec<u8> = Vec::new();
    let mut runs = Vec::new();
    let mut buf = String::new();
    let mut karaoke: Option<Karaoke> = None;
    let mut sung = 0u32;
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        if c == '{'
            && let Some(close) = rest.find('}')
        {
            flush(&mut buf, &tags, karaoke, Brk::None, &mut runs);
            let mut block = Vec::new();
            parse_overrides(&rest[1..close], &mut block);
            for tag in block {
                match tag {
                    AnimatedTag::Karaoke { kind, cs } => {
                        let length = cs.saturating_mul(10);
                        karaoke = Some(Karaoke {
                            kind: match kind {
                                KaraokeKind::Sweep => Kara::Sweep,
                                KaraokeKind::Outline => Kara::Outline,
                                _ => Kara::Fill,
                            },
                            start: sung,
                            end: sung.saturating_add(length),
                        });
                        sung = sung.saturating_add(length);
                        line.push(tag.clone());
                        tags.push(tag);
                    }
                    AnimatedTag::R(ref name) => {
                        // Back to a style's values: its prelude after the
                        // reset, so what follows ramps from them.
                        let to = name.as_deref().map_or(style, |n| style_index(styles, n));
                        tags.push(tag);
                        tags.extend(preludes[to].iter().cloned());
                    }
                    _ => {
                        let kind = match tag {
                            AnimatedTag::Pos { .. } | AnimatedTag::Move { .. } => Some(0),
                            AnimatedTag::An(_) | AnimatedTag::A(_) => Some(1),
                            AnimatedTag::Org { .. } => Some(2),
                            AnimatedTag::Fad { .. } | AnimatedTag::Fade { .. } => Some(3),
                            _ => None,
                        };
                        match kind {
                            Some(k) if once.contains(&k) => {}
                            Some(k) => {
                                once.push(k);
                                line.push(tag.clone());
                            }
                            None => line.push(tag.clone()),
                        }
                        tags.push(tag);
                    }
                }
            }
            rest = &rest[close + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix('\\') {
            match after.chars().next() {
                Some('N') => {
                    flush(&mut buf, &tags, karaoke, Brk::Hard, &mut runs);
                    rest = &after[1..];
                    continue;
                }
                Some('n') => {
                    flush(&mut buf, &tags, karaoke, Brk::Soft, &mut runs);
                    rest = &after[1..];
                    continue;
                }
                Some('h') => {
                    buf.push('\u{A0}');
                    rest = &after[1..];
                    continue;
                }
                _ => {}
            }
        }
        buf.push(c);
        rest = &rest[c.len_utf8()..];
    }
    flush(&mut buf, &tags, karaoke, Brk::None, &mut runs);
    (CueAnimation::default().with_tags(line), runs)
}

/// End the run of the text in `buf` (with `then` after it), if there's
/// one, under `tags`.
fn flush(
    buf: &mut String,
    tags: &[AnimatedTag],
    karaoke: Option<Karaoke>,
    then: Brk,
    runs: &mut Vec<Run>,
) {
    if buf.is_empty() && then == Brk::None {
        return;
    }
    let tags = CueAnimation::default().with_tags(tags.to_vec());
    let drawing = match tags.evaluate_at(0, 0).drawing_scale {
        Some(n) if n >= 1 => Some(u32::from(n)),
        _ => None,
    };
    runs.push(Run {
        text: std::mem::take(buf),
        tags,
        karaoke,
        drawing,
        then,
    });
}

/// Whether `tag` makes what it's in change over time.
fn animates(tag: &AnimatedTag) -> bool {
    match tag {
        AnimatedTag::Fad { t1_ms, t2_ms } => *t1_ms > 0 || *t2_ms > 0,
        AnimatedTag::Fade { .. } | AnimatedTag::T { .. } => true,
        AnimatedTag::Move { x1, y1, x2, y2, .. } => x1 != x2 || y1 != y2,
        AnimatedTag::Karaoke { cs, .. } => *cs > 0,
        _ => false,
    }
}

/// What a screen reader is to read of `runs`: their text, not their
/// drawings, `\N` a line break and `\n` a space.
fn spoken(runs: &[Run]) -> String {
    let mut out = String::new();
    for run in runs {
        if run.drawing.is_none() {
            out.push_str(&run.text);
        }
        match run.then {
            Brk::Hard => out.push('\n'),
            Brk::Soft => out.push(' '),
            Brk::None => {}
        }
    }
    out.replace('\u{A0}', " ").trim().to_string()
}
