//! Typesetting a script's events at a moment, each into an image of its
//! own at the picture's device pixels: where the script puts it, in its
//! fonts, sizes, colors, borders and shadows, turned, sheared, faded,
//! clipped and blurred as its tags say.
//!
//! An event is laid out in the script's pixels (`PlayResX` × `PlayResY`),
//! its text shaped at the size it's drawn at on the screen, and drawn by
//! Stipple's text stack (shaping, bidi, fallbacks) into a scene mapped onto
//! the picture, then rasterized in software. Each image is kept (by the
//! `Cache`) while what the event shows doesn't change: an event without
//! animation is drawn once while it shows; one with a fade, a move, a `\t`
//! or karaoke again when its tags sampled at the frame differ from the last
//! time.
//!
//! What's approximated: `\frx` and `\fry` foreshorten the text (no
//! perspective); `\blur` and `\be` soften the whole event (the strongest
//! of its runs'); overlapping lines are moved apart by the events showing
//! together at the frame (libass also remembers where earlier frames put
//! them). Not done: `Effect` (banners and scrolling), vertical fonts (`@`
//! names are drawn horizontally), `\fe` (encodings).

use super::fonts::Fonts;
use super::script::{Brk, Event, Kara, Karaoke, Script, Style};
use crate::geometry::{Affine, PhysicalSize, Point, Rect, ScaleFactor, Size, Vec2};
use crate::render::{
    Color, Decoration, Font, Pixmap, Scene, SoftwareRenderer, TextDirection, TextLayout,
    TextOutline, UnderlineStyle,
};
use crate::video::overlay::OverlayImage;
use oxideav_ass::RenderState;
use oxideav_core::{
    LineCap, LineJoin, Node, Paint, Path, PathCommand, PathNode, Rgba as CoreRgba, Stroke,
};
use std::ops::Range;
use std::sync::Arc;
use std::time::Duration;

/// How many paints an image not drawn is kept for (a second view of the
/// video at another size paints in between).
const KEEP_PAINTS: u64 = 8;

/// What the events are drawn for: the picture's size in device pixels,
/// and the video's own (for borders and shadows a script measures in the
/// video's pixels).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Target {
    pub size: PhysicalSize,
    pub video: Option<PhysicalSize>,
}

/// The events' images drawn so far, kept while they're still what the
/// events show.
#[derive(Default)]
pub(crate) struct Cache {
    entries: Vec<Entry>,
    paints: u64,
    /// Events typeset and drawn since the cache was made (for the tests).
    pub(crate) drawn: u64,
}

struct Entry {
    /// The event, as the script shares it: a script made from another
    /// with more events finds its images here still.
    event: Arc<Event>,
    target: Target,
    sample: Sample,
    layout: Layout,
    /// The image, and how far collisions moved the event when it was
    /// drawn (`None` until it's drawn).
    image: Option<(f64, Option<OverlayImage>)>,
    used: u64,
}

/// An event's tags sampled at a moment: what it looks like then.
#[derive(Clone, PartialEq)]
struct Sample {
    /// The whole line's (position, origin, alignment, wrapping, fade,
    /// clip).
    line: RenderState,
    /// Each run's.
    runs: Vec<RenderState>,
    /// How far each run's karaoke syllable is sung, in thousandths.
    sung: Vec<u16>,
}

fn sample(ev: &Event, at: Duration) -> Sample {
    let ms = |d: Duration| d.as_millis().min(i32::MAX as u128) as i32;
    let t = ms(at.saturating_sub(ev.start));
    let dur = ms(ev.end.saturating_sub(ev.start));
    Sample {
        line: ev.line.evaluate_at(t, dur),
        runs: ev.runs.iter().map(|r| r.tags.evaluate_at(t, dur)).collect(),
        sung: ev.runs.iter().map(|r| sung(r.karaoke, t)).collect(),
    }
}

/// How far a run in karaoke syllable `k` is sung `t` ms into its event, in
/// thousandths (all of it outside karaoke).
fn sung(k: Option<Karaoke>, t: i32) -> u16 {
    let Some(k) = k else {
        return 1000;
    };
    let t = t.max(0) as u32;
    match k.kind {
        Kara::Sweep if k.end > k.start => {
            if t <= k.start {
                0
            } else if t >= k.end {
                1000
            } else {
                (u64::from(t - k.start) * 1000 / u64::from(k.end - k.start)) as u16
            }
        }
        _ if t >= k.start => 1000,
        _ => 0,
    }
}

/// The images of the events showing at `at`, in the order they're drawn
/// (by layer, then the file's order), each in the target's device pixels:
/// those that still show what they did taken from `cache`, the others
/// typeset and drawn.
pub(crate) fn overlay(
    script: &Script,
    fonts: &Fonts,
    at: Duration,
    target: Target,
    cache: &mut Cache,
) -> Vec<OverlayImage> {
    cache.paints += 1;
    let paints = cache.paints;
    let size = target.size;
    if size.width == 0 || size.height == 0 {
        return Vec::new();
    }
    let k = f64::from(size.height) / script.header.play_res.1;

    // Each event showing, sampled (unless it never changes) and laid out
    // again if it looks otherwise than when it was.
    let mut showing = Vec::new();
    for i in script.active(at) {
        let ev = &script.events[i];
        let found = cache
            .entries
            .iter()
            .position(|e| Arc::ptr_eq(&e.event, ev) && e.target == target);
        let at_entry = match found {
            Some(n) if !ev.animated => n,
            Some(n) => {
                let s = sample(ev, at);
                let e = &mut cache.entries[n];
                if e.sample != s {
                    e.layout = layout(script, fonts, ev, &s, k);
                    e.sample = s;
                    e.image = None;
                }
                n
            }
            None => {
                let s = sample(ev, at);
                let layout = layout(script, fonts, ev, &s, k);
                cache.entries.push(Entry {
                    event: ev.clone(),
                    target,
                    sample: s,
                    layout,
                    image: None,
                    used: paints,
                });
                cache.entries.len() - 1
            }
        };
        cache.entries[at_entry].used = paints;
        showing.push(at_entry);
    }

    // Lines left where they'd cover each other moved apart.
    let placed: Vec<(i32, &Layout)> = showing
        .iter()
        .map(|&n| {
            let e = &cache.entries[n];
            (e.event.layer, &e.layout)
        })
        .collect();
    let shifts = collisions(&placed);

    let mut order: Vec<usize> = (0..showing.len()).collect();
    order.sort_by_key(|&j| {
        let ev = &cache.entries[showing[j]].event;
        (ev.layer, ev.order)
    });
    let mut out = Vec::new();
    for j in order {
        let n = showing[j];
        let shift = shifts[j];
        let e = &mut cache.entries[n];
        let fresh = matches!(&e.image, Some((s, _)) if *s == shift);
        if !fresh {
            let image = draw(script, &e.sample, &e.layout, shift, target);
            cache.drawn += 1;
            e.image = Some((shift, image));
        }
        if let Some((_, Some(image))) = &e.image {
            out.push(image.clone());
        }
    }
    cache
        .entries
        .retain(|e| paints.saturating_sub(e.used) < KEEP_PAINTS);
    out
}

/// A run's look, its tags resolved against its style.
#[derive(Clone)]
struct Look {
    /// `None` when the system has no font at all.
    font: Option<Font>,
    /// The font's size (its ascent and descent together), in script
    /// pixels.
    size: f64,
    /// `\fscx` and `\fscy`, as fractions.
    scale: (f64, f64),
    /// Extra space after each character, in script pixels.
    spacing: f64,
    primary: Color,
    secondary: Color,
    outline: Color,
    shadow: Color,
    /// The border's width and the shadow's distance across and down, in
    /// the units the script measures them in.
    border: f64,
    offset: (f64, f64),
    underline: bool,
    strike: bool,
}

fn look(rs: &RenderState, style: &Style, fonts: &Fonts) -> Look {
    let color = |rgb: Option<(u8, u8, u8)>, alpha: Option<u8>, of: super::script::Rgba| {
        let (r, g, b) = rgb.unwrap_or((of.0, of.1, of.2));
        let a = alpha.map_or(of.3, |a| 255 - a);
        Color::rgba(r, g, b, a)
    };
    let weight = match rs.bold_weight {
        None => style.weight,
        Some(0) => 400,
        Some(1..=99) => 700,
        Some(w) => w.min(1000),
    };
    let italic = rs.italic.unwrap_or(style.italic);
    let family = rs.font_name.as_deref().unwrap_or(&style.font);
    let size = f64::from(rs.font_size.unwrap_or(style.size));
    let size = if size > 0.0 {
        size
    } else {
        f64::from(style.size)
    };
    let (bx, by) = rs.border.unwrap_or((style.border, style.border));
    Look {
        font: fonts.font(family, weight, italic),
        size,
        scale: (
            f64::from(rs.scale.0).max(0.0),
            f64::from(rs.scale.1).max(0.0),
        ),
        spacing: f64::from(rs.letter_spacing.unwrap_or(style.spacing)),
        primary: color(rs.primary_color, rs.primary_alpha, style.primary),
        secondary: color(rs.secondary_color, rs.secondary_alpha, style.secondary),
        outline: color(rs.outline_color, rs.outline_alpha, style.outline),
        shadow: color(rs.shadow_color, rs.shadow_alpha, style.back),
        border: f64::from(bx.max(by)).max(0.0),
        offset: rs.shadow.map_or(
            (f64::from(style.shadow), f64::from(style.shadow)),
            |(x, y)| (f64::from(x), f64::from(y)),
        ),
        underline: rs.underline.unwrap_or(style.underline),
        strike: rs.strikeout.unwrap_or(style.strike),
    }
}

/// An event laid out in the script's pixels, before collisions move it.
#[derive(Clone, Default)]
struct Layout {
    lines: Vec<Line>,
    /// The text's box: its lines stacked, as wide as the widest.
    block: Rect,
    /// The alignment point: the corner, edge middle or centre of the box
    /// the alignment names (where `\pos` puts it).
    anchor: Point,
    /// `\org`, where it's given.
    origin: Option<Point>,
    /// Whether the box sits at the bottom, the middle or the top (`\an`'s
    /// row: 0, 1 or 2).
    row: u8,
    /// Whether collisions move it: not when it's placed (`\pos`, `\move`).
    collides: bool,
    looks: Vec<Look>,
    /// Each run's karaoke kind, where it's in a syllable.
    kara: Vec<Option<Kara>>,
    opaque_box: bool,
}

/// A line of an event.
#[derive(Clone)]
struct Line {
    /// Its left edge and top, from the box's.
    x: f64,
    top: f64,
    width: f64,
    ascent: f64,
    descent: f64,
    frags: Vec<Frag>,
    /// The run its box (an opaque box style) takes its look from.
    run: usize,
}

/// A stretch of a line in one run's look.
#[derive(Clone)]
struct Frag {
    run: usize,
    /// From the line's left edge, and how wide, in script pixels.
    x: f64,
    width: f64,
    ascent: f64,
    descent: f64,
    /// What it draws, from where its baseline starts, in script pixels
    /// (glyphs may reach past it a little).
    ink: Rect,
    what: What,
}

#[derive(Clone)]
enum What {
    /// Nothing (no font to draw with, or no room).
    Nothing,
    /// Text: its pieces (a character each with letter spacing, else the
    /// whole) and where each starts from the fragment's left edge.
    Text {
        font: Font,
        parts: Vec<(String, f64)>,
        /// The size it's shaped at (the screen's pixels, about).
        size: f64,
        /// Shaped units to script pixels, across and down.
        to_script: (f64, f64),
    },
    /// A drawing, in its own coordinates (`\p`'s scale applied), scaled
    /// by `\fscx` and `\fscy`, its top `\pbo` below the line's top.
    Drawing {
        path: Path,
        scale: (f64, f64),
        down: f64,
    },
}

/// Lay `ev` out as `s` says, shaping text at `k` device pixels per script
/// pixel.
fn layout(script: &Script, fonts: &Fonts, ev: &Event, s: &Sample, k: f64) -> Layout {
    if ev.runs.is_empty() {
        return Layout::default();
    }
    let style = &script.header.styles[ev.style];
    let looks: Vec<Look> = s.runs.iter().map(|rs| look(rs, style, fonts)).collect();
    let align = s
        .line
        .alignment
        .filter(|a| (1..=9).contains(a))
        .unwrap_or(style.alignment);
    let (col, row) = ((align - 1) % 3, (align - 1) / 3);
    let wrap = s.line.wrap_style.unwrap_or(script.header.wrap_style);
    let [ml, mr, mv] = ev.margins;
    let (play_w, play_h) = script.header.play_res;
    let max_w = play_w - ml - mr;

    // The logical lines (`\N`, and `\n` where lines don't wrap), each its
    // runs.
    let mut logical: Vec<Vec<usize>> = vec![Vec::new()];
    for (i, run) in ev.runs.iter().enumerate() {
        logical.last_mut().unwrap().push(i);
        if run.then == Brk::Hard || (run.then == Brk::Soft && wrap == 2) {
            logical.push(Vec::new());
        }
    }

    let mut lines = Vec::new();
    let mut last_run = 0;
    for runs in &logical {
        // The paragraph: the runs' text, a drawing an object character.
        let mut para = String::new();
        let mut spans: Vec<(usize, Range<usize>)> = Vec::new();
        for &r in runs {
            last_run = r;
            let run = &ev.runs[r];
            let a = para.len();
            if run.drawing.is_some() {
                para.push('\u{FFFC}');
            } else {
                para.push_str(&run.text);
                if run.then == Brk::Soft {
                    para.push(' ');
                }
            }
            if para.len() > a {
                spans.push((r, a..para.len()));
            }
        }
        let frag_of = |r: usize, range: Range<usize>| -> Frag {
            let run = &ev.runs[r];
            match run.drawing {
                Some(scale) => drawing_frag(r, &run.text, scale, &looks[r], &s.runs[r]),
                None => text_frag(r, &para[range], &looks[r], k),
            }
        };
        let width_of = |range: Range<usize>| -> f64 {
            spans
                .iter()
                .filter_map(|(r, span)| {
                    let a = span.start.max(range.start);
                    let b = span.end.min(range.end);
                    (a < b).then(|| frag_of(*r, a..b).width)
                })
                .sum()
        };

        // Where the paragraph may break, as pieces and the gaps between.
        let mut starts = vec![0];
        let mut ends = Vec::new();
        if wrap != 2 && max_w > 0.0 && !para.is_empty() {
            // (Not at its end: a space there stays on its last row.)
            for b in crate::render::linebreak::breaks(&para).iter() {
                if b.next < para.len() {
                    ends.push(b.end);
                    starts.push(b.next);
                }
            }
        }
        ends.push(para.len());
        let pieces: Vec<f64> = starts
            .iter()
            .zip(&ends)
            .map(|(&a, &b)| width_of(a..b))
            .collect();
        let gaps: Vec<f64> = ends
            .iter()
            .zip(starts.iter().skip(1))
            .map(|(&a, &b)| width_of(a..b))
            .collect();
        let rows = wrap_rows(&pieces, &gaps, max_w, wrap);

        for (first, last) in rows {
            let range = starts[first]..ends[last];
            let mut frags = Vec::new();
            let mut x = 0.0;
            for (r, span) in &spans {
                let a = span.start.max(range.start);
                let b = span.end.min(range.end);
                if a < b {
                    let mut f = frag_of(*r, a..b);
                    f.x = x;
                    x += f.width;
                    frags.push(f);
                }
            }
            let run = frags.first().map_or(last_run, |f| f.run);
            let (ascent, descent) = if frags.is_empty() {
                metrics(&looks[last_run])
            } else {
                frags.iter().fold((0.0f64, 0.0f64), |(a, d), f| {
                    (a.max(f.ascent), d.max(f.descent))
                })
            };
            lines.push(Line {
                x: 0.0,
                top: 0.0,
                width: x,
                ascent,
                descent,
                frags,
                run,
            });
        }
    }

    // The box, its lines lined up in it.
    let width = lines.iter().fold(0.0f64, |w, l| w.max(l.width));
    let mut top = 0.0;
    for line in &mut lines {
        line.top = top;
        top += line.ascent + line.descent;
        line.x = match col {
            0 => 0.0,
            1 => (width - line.width) / 2.0,
            _ => width - line.width,
        };
    }
    let height = top;
    let (fx, fy) = (f64::from(col) / 2.0, 1.0 - f64::from(row) / 2.0);
    let (anchor, collides) = match s.line.translate {
        Some((x, y)) => (Point::new(f64::from(x), f64::from(y)), false),
        None => {
            let x = match col {
                0 => ml,
                1 => ml + (play_w - ml - mr) / 2.0,
                _ => play_w - mr,
            };
            let y = match row {
                0 => play_h - mv,
                1 => play_h / 2.0,
                _ => mv,
            };
            (Point::new(x, y), true)
        }
    };
    let block = Rect::from_xywh(anchor.x - fx * width, anchor.y - fy * height, width, height);
    Layout {
        lines,
        block,
        anchor,
        origin: s
            .line
            .pivot
            .map(|(x, y)| Point::new(f64::from(x), f64::from(y))),
        row,
        collides,
        opaque_box: style.opaque_box,
        looks,
        kara: ev.runs.iter().map(|r| r.karaoke.map(|k| k.kind)).collect(),
    }
}

/// A run's ascent and descent, in script pixels.
fn metrics(look: &Look) -> (f64, f64) {
    match &look.font {
        Some(font) => {
            let m = font.metrics(1.0);
            let cell = (m.ascent + m.descent).max(1e-6);
            let em = look.size * look.scale.1 / cell;
            (m.ascent * em, m.descent * em)
        }
        None => (
            look.size * look.scale.1 * 0.8,
            look.size * look.scale.1 * 0.2,
        ),
    }
}

/// `text` in run `run`'s look, shaped at `k` device pixels per script
/// pixel.
fn text_frag(run: usize, text: &str, look: &Look, k: f64) -> Frag {
    let (ascent, descent) = metrics(look);
    let (sx, sy) = look.scale;
    let empty = Frag {
        run,
        x: 0.0,
        width: 0.0,
        ascent,
        descent,
        ink: Rect::from_xywh(0.0, -ascent, 0.0, ascent + descent),
        what: What::Nothing,
    };
    let Some(font) = look.font.clone() else {
        return empty;
    };
    if !(sx > 0.0 && sy > 0.0 && k > 0.0) || text.is_empty() {
        return empty;
    }
    let m = font.metrics(1.0);
    let cell = (m.ascent + m.descent).max(1e-6);
    // ASS sizes a font by its ascent and descent together.
    let em = look.size * sy / cell;
    let size = em * k;
    if !size.is_finite() || size <= 0.0 {
        return empty;
    }
    let to_script = (sx / (sy * k), 1.0 / k);
    let measure =
        |t: &str| font.layout(t, size, TextDirection::Auto, None).size().width * to_script.0;
    let spacing = look.spacing * sx;
    let mut parts = Vec::new();
    let width = if spacing == 0.0 {
        parts.push((text.to_string(), 0.0));
        measure(text)
    } else {
        let mut x = 0.0;
        let bounds = crate::render::grapheme::boundaries(text);
        for w in bounds.windows(2) {
            let cluster = &text[w[0]..w[1]];
            parts.push((cluster.to_string(), x));
            x += measure(cluster) + spacing;
        }
        x
    };
    Frag {
        run,
        x: 0.0,
        width,
        ascent,
        descent,
        ink: Rect::from_xywh(0.0, -ascent, width, ascent + descent),
        what: What::Text {
            font,
            parts,
            size,
            to_script,
        },
    }
}

/// A drawing (`\p`) of `commands` at `scale`, in run `run`'s look.
fn drawing_frag(run: usize, commands: &str, scale: u32, look: &Look, rs: &RenderState) -> Frag {
    let path = closed(&oxideav_ass::parse_drawing(commands, scale));
    let (sx, sy) = look.scale;
    let (mut lo, mut hi) = ((f64::MAX, f64::MAX), (0.0f64, 0.0f64));
    for p in points(&path) {
        let (x, y) = (f64::from(p.x), f64::from(p.y));
        lo = (lo.0.min(x), lo.1.min(y));
        hi = (hi.0.max(x), hi.1.max(y));
    }
    let down = f64::from(rs.drawing_baseline_offset.unwrap_or(0));
    // Its coordinates from its top left, sitting on the baseline: as tall
    // as it reaches down, as wide as it reaches right.
    let ascent = hi.1 * sy;
    let ink = if lo.0 <= hi.0 {
        Rect::from_points(
            Point::new(lo.0 * sx, lo.1 * sy - ascent + down),
            Point::new(hi.0 * sx, hi.1 * sy - ascent + down),
        )
    } else {
        Rect::from_xywh(0.0, 0.0, 0.0, 0.0)
    };
    Frag {
        run,
        x: 0.0,
        width: hi.0 * sx,
        ascent,
        descent: 0.0,
        ink,
        what: What::Drawing {
            path,
            scale: (sx, sy),
            down,
        },
    }
}

/// `path` with each of its shapes closed, as a drawing fills them.
fn closed(path: &Path) -> Path {
    let mut out = Path::new();
    let mut open = false;
    for c in &path.commands {
        match c {
            PathCommand::MoveTo(_) => {
                if open {
                    out.close();
                }
                open = true;
            }
            PathCommand::Close => open = false,
            _ => {}
        }
        out.commands.push(*c);
    }
    if open {
        out.close();
    }
    out
}

/// Every point of `path` (its control points too: a box around them holds
/// it).
fn points(path: &Path) -> Vec<oxideav_core::Point> {
    let mut out = Vec::new();
    for c in &path.commands {
        match *c {
            PathCommand::MoveTo(p) | PathCommand::LineTo(p) => out.push(p),
            PathCommand::QuadCurveTo { control, end } => out.extend([control, end]),
            PathCommand::CubicCurveTo { c1, c2, end } => out.extend([c1, c2, end]),
            PathCommand::ArcTo { rx, ry, end, .. } => {
                let r = rx.abs().max(ry.abs());
                out.extend([
                    end,
                    oxideav_core::Point::new(end.x - 2.0 * r, end.y - 2.0 * r),
                    oxideav_core::Point::new(end.x + 2.0 * r, end.y + 2.0 * r),
                ]);
            }
            _ => {}
        }
    }
    out
}

/// The rows a paragraph of `pieces` (each `pieces[i]` wide, `gaps[i]`
/// between it and the next) wraps into within `max` (none for `wrap` 2),
/// as the first and last piece of each: filled to the edge for `wrap` 1,
/// else as even as the breaks allow, the top rows wider for 0 and the
/// bottom ones for 3.
fn wrap_rows(pieces: &[f64], gaps: &[f64], max: f64, wrap: u8) -> Vec<(usize, usize)> {
    let n = pieces.len();
    if n <= 1 || wrap == 2 || max <= 0.0 {
        return vec![(0, n.saturating_sub(1))];
    }
    let greedy = fill(pieces, gaps, max, false);
    if wrap == 1 || greedy.len() <= 1 {
        return greedy;
    }
    // The narrowest width that keeps as few rows.
    let rows = greedy.len();
    let mut lo = pieces.iter().fold(0.0f64, |w, &p| w.max(p));
    let mut hi = max.max(lo);
    for _ in 0..24 {
        let mid = (lo + hi) / 2.0;
        if fill(pieces, gaps, mid, false).len() <= rows {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    fill(pieces, gaps, hi, wrap == 3)
}

/// Pieces filled into rows `max` wide, from the first (or, `backwards`,
/// from the last).
fn fill(pieces: &[f64], gaps: &[f64], max: f64, backwards: bool) -> Vec<(usize, usize)> {
    let n = pieces.len();
    let mut rows = Vec::new();
    if backwards {
        let mut j = n;
        while j > 0 {
            let last = j - 1;
            let mut first = last;
            let mut w = pieces[last];
            while first > 0 && w + gaps[first - 1] + pieces[first - 1] <= max + 1e-6 {
                w += gaps[first - 1] + pieces[first - 1];
                first -= 1;
            }
            rows.push((first, last));
            j = first;
        }
        rows.reverse();
    } else {
        let mut i = 0;
        while i < n {
            let mut last = i;
            let mut w = pieces[i];
            while last + 1 < n && w + gaps[last] + pieces[last + 1] <= max + 1e-6 {
                w += gaps[last] + pieces[last + 1];
                last += 1;
            }
            rows.push((i, last));
            i = last + 1;
        }
    }
    rows
}

/// How far (down) each event is moved so lines that aren't placed don't
/// cover each other: in order of their start, each one sharing a layer
/// with one already there and crossing it goes up past it (down, at the
/// top of the picture).
fn collisions(events: &[(i32, &Layout)]) -> Vec<f64> {
    let mut shifts = vec![0.0; events.len()];
    let mut taken: Vec<(i32, Rect)> = Vec::new();
    for (i, &(layer, lay)) in events.iter().enumerate() {
        if !lay.collides || lay.block.height() <= 0.0 || lay.block.width() <= 0.0 {
            continue;
        }
        let mut rect = lay.block;
        for _ in 0..=taken.len() {
            let crossing: Vec<Rect> = taken
                .iter()
                .filter(|(l, r)| {
                    *l == layer
                        && r.min_x() < rect.max_x()
                        && rect.min_x() < r.max_x()
                        && r.min_y() < rect.max_y()
                        && rect.min_y() < r.max_y()
                })
                .map(|(_, r)| *r)
                .collect();
            if crossing.is_empty() {
                break;
            }
            let y = if lay.row == 2 {
                crossing.iter().fold(f64::MIN, |y, r| y.max(r.max_y()))
            } else {
                crossing.iter().fold(f64::MAX, |y, r| y.min(r.min_y())) - rect.height()
            };
            rect = Rect::from_xywh(rect.min_x(), y, rect.width(), rect.height());
        }
        shifts[i] = rect.min_y() - lay.block.min_y();
        taken.push((layer, rect));
    }
    shifts
}

/// The transform of a run's text about the event's points: `\fax` and
/// `\fay` shear it about the alignment point, then `\frx` and `\fry`
/// foreshorten and `\frz` turns it (counterclockwise) about the origin.
fn turn(rs: &RenderState, origin: Point, anchor: Point) -> Affine {
    let about = |p: Point, m: Affine| {
        Affine::translate(Vec2::new(-p.x, -p.y))
            .then(m)
            .then(Affine::translate(Vec2::new(p.x, p.y)))
    };
    let (fax, fay) = (f64::from(rs.shear.0), f64::from(rs.shear.1));
    let shear = Affine::new(1.0, fay, fax, 1.0, 0.0, 0.0);
    let squash = |r: f32| {
        let c = f64::from(r).cos();
        if c.abs() < 1e-3 {
            1e-3f64.copysign(c)
        } else {
            c
        }
    };
    let rotate = Affine::scale(squash(rs.rotate_y_radians), squash(rs.rotate_x_radians))
        .then(Affine::rotate(-f64::from(rs.rotate_radians)));
    about(anchor, shear).then(about(origin, rotate))
}

/// What a pass of an event draws.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pass {
    Shadow,
    Border,
    Fill,
}

/// The device pixels an event is drawn into, and the script's pixels mapped
/// onto them.
struct Canvas {
    /// The script's pixels to the region's.
    map: Affine,
    /// Script pixels per unit of the script's borders and shadows.
    unit: f64,
    /// The box's move by collisions.
    shift: f64,
    /// Device pixels per script pixel, down.
    k: f64,
}

/// Draw an event (laid out as `lay`, sampled as `s`, moved down `shift`
/// script pixels) into an image of the target's device pixels, as small as what
/// it draws: `None` when it draws nothing.
fn draw(
    script: &Script,
    s: &Sample,
    lay: &Layout,
    shift: f64,
    target: Target,
) -> Option<OverlayImage> {
    let (w, h) = (f64::from(target.size.width), f64::from(target.size.height));
    let (play_w, play_h) = script.header.play_res;
    let (sx, sy) = (w / play_w, h / play_h);
    if !(sx > 0.0 && sy > 0.0) || lay.lines.iter().all(|l| l.frags.is_empty()) {
        return None;
    }
    let alpha = f64::from(s.line.alpha_mul).clamp(0.0, 1.0);
    if alpha <= 0.0 {
        return None;
    }
    let unit = match target.video {
        Some(v) if !script.header.scaled_border && v.height > 0 => play_h / f64::from(v.height),
        _ => 1.0,
    };
    let to_device = Affine::scale(sx, sy);
    let anchor = Point::new(lay.anchor.x, lay.anchor.y + shift);
    let origin = lay.origin.unwrap_or(anchor);

    // How far the blurs reach, in device pixels.
    let blur = s
        .runs
        .iter()
        .chain(std::iter::once(&s.line))
        .fold(0.0f64, |b, rs| b.max(f64::from(rs.blur_sigma)))
        * sy;
    let be = s
        .runs
        .iter()
        .chain(std::iter::once(&s.line))
        .fold(0u8, |b, rs| b.max(rs.be_strength));
    let reach = (3.0 * blur).ceil() + f64::from(be) + 1.0;

    // What it covers: each fragment's box (with room for its border,
    // shadow and what glyphs reach past their advance), placed.
    let mut covered: Option<Rect> = None;
    for line in &lay.lines {
        for f in &line.frags {
            let look = &lay.looks[f.run];
            let rs = &s.runs[f.run];
            let pad = look.border * unit
                + match f.what {
                    // Room for what glyphs reach past their box.
                    What::Text { .. } => 0.5 * (f.ascent + f.descent),
                    _ => 0.0,
                }
                + 1.0;
            let local = Rect::from_points(
                Point::new(f.ink.min_x() - pad, f.ink.min_y() - pad),
                Point::new(f.ink.max_x() + pad, f.ink.max_y() + pad),
            );
            let place = frag_place(lay, line, f, shift).then(turn(rs, origin, anchor));
            let (dx, dy) = (look.offset.0 * unit, look.offset.1 * unit);
            for m in [
                place.then(to_device),
                place
                    .then(Affine::translate(Vec2::new(dx, dy)))
                    .then(to_device),
            ] {
                let r = m.map_rect(local);
                covered = Some(covered.map_or(r, |c| c.union(r)));
            }
        }
    }
    let mut region = covered?;
    region = Rect::from_points(
        Point::new(region.min_x() - reach, region.min_y() - reach),
        Point::new(region.max_x() + reach, region.max_y() + reach),
    );
    let clip = clip_of(&s.line);
    if let Some(Clip::Rect(r, false)) = &clip {
        let r = to_device.map_rect(*r);
        let near = Rect::from_points(
            Point::new(r.min_x() - reach, r.min_y() - reach),
            Point::new(r.max_x() + reach, r.max_y() + reach),
        );
        region = region.intersection(near)?;
    }
    region = region.intersection(Rect::from_xywh(0.0, 0.0, w, h))?;
    let (x0, y0) = (region.min_x().floor(), region.min_y().floor());
    let (x1, y1) = (region.max_x().ceil(), region.max_y().ceil());
    let (rw, rh) = ((x1 - x0) as u32, (y1 - y0) as u32);
    if rw == 0 || rh == 0 {
        return None;
    }
    let canvas = Canvas {
        map: to_device.then(Affine::translate(Vec2::new(-x0, -y0))),
        unit,
        shift,
        k: sy,
    };

    let soft = blur > 0.0 || be > 0;
    let bordered = lay.opaque_box
        || lay
            .lines
            .iter()
            .flat_map(|l| &l.frags)
            .any(|f| lay.looks[f.run].border > 0.0);
    let paint = |passes: &[Pass]| {
        let mut scene = Scene::new(Size::new(f64::from(rw), f64::from(rh)));
        for &pass in passes {
            draw_pass(&mut scene, lay, s, &canvas, origin, anchor, pass);
        }
        SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY)
    };
    let mut image = if soft && bordered {
        // A blur softens the border and the shadow, the text staying
        // sharp over them.
        let mut back = paint(&[Pass::Shadow, Pass::Border]);
        soften(&mut back, blur, be);
        let front = paint(&[Pass::Fill]);
        over(&mut back, &front);
        back
    } else {
        let mut all = paint(&[Pass::Shadow, Pass::Border, Pass::Fill]);
        if soft {
            soften(&mut all, blur, be);
        }
        all
    };
    if let Some(clip) = clip {
        apply_clip(&mut image, &clip, &canvas.map);
    }
    if alpha < 1.0 {
        for px in image.as_bytes_mut().as_chunks_mut::<4>().0 {
            px[3] = (f64::from(px[3]) * alpha).round() as u8;
        }
    }
    if image
        .as_bytes()
        .as_chunks::<4>()
        .0
        .iter()
        .all(|p| p[3] == 0)
    {
        return None;
    }
    Some(OverlayImage {
        rect: Rect::from_xywh(x0, y0, f64::from(rw), f64::from(rh)),
        pixmap: Arc::new(image),
    })
}

/// Where fragment `f`'s baseline starts, in script pixels (before the
/// event's turn).
fn frag_place(lay: &Layout, line: &Line, f: &Frag, shift: f64) -> Affine {
    Affine::translate(Vec2::new(
        lay.block.min_x() + line.x + f.x,
        lay.block.min_y() + shift + line.top + line.ascent,
    ))
}

/// Draw one pass of an event into `scene`.
fn draw_pass(
    scene: &mut Scene,
    lay: &Layout,
    s: &Sample,
    canvas: &Canvas,
    origin: Point,
    anchor: Point,
    pass: Pass,
) {
    // A box behind each line (`BorderStyle` 3), in the outline color, its
    // shadow in the shadow's.
    if lay.opaque_box && pass != Pass::Fill {
        for line in &lay.lines {
            if line.frags.is_empty() {
                continue;
            }
            let look = &lay.looks[line.run];
            let b = look.border * canvas.unit;
            let rect = Rect::from_xywh(
                -b,
                -b,
                line.width + 2.0 * b,
                line.ascent + line.descent + 2.0 * b,
            );
            let mut place = Affine::translate(Vec2::new(
                lay.block.min_x() + line.x,
                lay.block.min_y() + canvas.shift + line.top,
            ))
            .then(turn(&s.runs[line.run], origin, anchor));
            let color = if pass == Pass::Shadow {
                let (dx, dy) = (look.offset.0 * canvas.unit, look.offset.1 * canvas.unit);
                if dx == 0.0 && dy == 0.0 {
                    continue;
                }
                place = place.then(Affine::translate(Vec2::new(dx, dy)));
                look.shadow
            } else {
                look.outline
            };
            scene.push_layer(place.then(canvas.map), 1.0);
            scene.fill_rect(rect, color);
            scene.pop_layer();
        }
    }
    for line in &lay.lines {
        for f in &line.frags {
            let look = &lay.looks[f.run];
            let rs = &s.runs[f.run];
            let sung = s.sung[f.run];
            let place = frag_place(lay, line, f, canvas.shift).then(turn(rs, origin, anchor));
            let border = look.border * canvas.unit;
            match pass {
                Pass::Shadow => {
                    let (dx, dy) = (look.offset.0 * canvas.unit, look.offset.1 * canvas.unit);
                    if (dx == 0.0 && dy == 0.0) || look.shadow.a == 0 {
                        continue;
                    }
                    let at = place
                        .then(Affine::translate(Vec2::new(dx, dy)))
                        .then(canvas.map);
                    let solid = look.shadow.with_alpha(255);
                    // The text and its border's shape, in one color, at the
                    // shadow's opacity.
                    scene.push_layer(Affine::IDENTITY, f32::from(look.shadow.a) / 255.0);
                    let edge = if lay.opaque_box { 0.0 } else { border };
                    draw_frag(
                        scene,
                        f,
                        at,
                        None,
                        |scene, layout, o| {
                            if edge > 0.0 {
                                let outline = TextOutline::new(edge * canvas.k, solid);
                                scene.outline_layout(layout, o, &outline);
                            }
                            scene.fill_layout(layout, o, solid);
                        },
                        (solid, edge),
                    );
                    scene.pop_layer();
                }
                Pass::Border => {
                    let hidden =
                        lay.opaque_box || (lay.kara[f.run] == Some(Kara::Outline) && sung < 1000);
                    if border <= 0.0 || look.outline.a == 0 || hidden {
                        continue;
                    }
                    let at = place.then(canvas.map);
                    let outline = TextOutline::new(border * canvas.k, look.outline);
                    draw_frag(
                        scene,
                        f,
                        at,
                        None,
                        |scene, layout, o| scene.outline_layout(layout, o, &outline),
                        (look.outline, border),
                    );
                }
                Pass::Fill => {
                    let at = place.then(canvas.map);
                    let decoration = {
                        let mut d = Decoration::NONE;
                        if look.underline {
                            d = d.underline(UnderlineStyle::Single);
                        }
                        if look.strike {
                            d = d.strikethrough();
                        }
                        d
                    };
                    let fill = |scene: &mut Scene, color: Color, across: Option<(f64, f64)>| {
                        draw_frag(
                            scene,
                            f,
                            at,
                            across,
                            |scene, layout, o| {
                                scene.fill_layout(layout, o, color);
                                scene.decorate_layout(layout, o, &decoration, color);
                            },
                            (color, 0.0),
                        );
                    };
                    match sung {
                        1000 => fill(scene, look.primary, None),
                        0 => fill(scene, look.secondary, None),
                        n => {
                            // A sweep part sung: the primary color up to
                            // where it's got, the secondary past it.
                            let x = f64::from(n) / 1000.0 * f.width;
                            let far = f.width + f.ascent + f.descent;
                            fill(scene, look.primary, Some((-far, x)));
                            fill(scene, look.secondary, Some((x, 2.0 * far)));
                        }
                    }
                }
            }
        }
    }
}

/// Draw fragment `f`, its baseline placed by `at` (script pixels to the
/// region's), only between `across` (script pixels from its left edge)
/// where that's given: its text with `text` (given each piece's layout and
/// its top left), or its drawing filled in `drawing`'s color (stroked its
/// width in script pixels around, for a border).
fn draw_frag(
    scene: &mut Scene,
    f: &Frag,
    at: Affine,
    across: Option<(f64, f64)>,
    mut text: impl FnMut(&mut Scene, &TextLayout<'_>, Point),
    drawing: (Color, f64),
) {
    // The band `across`, in units `to_local` maps script pixels to from
    // `x`, as tall as anything the fragment draws.
    let band = |x: f64, to_local: (f64, f64), down: f64| {
        across.map(|(a, b)| {
            let tall = 4.0 * (f.ascent + f.descent + f.ink.height()) + 1.0;
            Rect::from_points(
                Point::new((a - x) / to_local.0, (-tall - down) / to_local.1),
                Point::new((b - x) / to_local.0, (tall - down) / to_local.1),
            )
        })
    };
    match &f.what {
        What::Nothing => {}
        What::Text {
            font,
            parts,
            size,
            to_script,
        } => {
            for (piece, x) in parts {
                if piece.trim().is_empty() {
                    continue;
                }
                let layout = font.layout(piece, *size, TextDirection::Auto, None);
                let place = Affine::scale(to_script.0, to_script.1)
                    .then(Affine::translate(Vec2::new(*x, 0.0)))
                    .then(at);
                scene.push_layer(place, 1.0);
                let clip = band(*x, *to_script, 0.0);
                if let Some(r) = clip {
                    scene.push_clip(r);
                }
                text(scene, &layout, Point::new(0.0, -layout.line_ascent(0)));
                if clip.is_some() {
                    scene.pop_clip();
                }
                scene.pop_layer();
            }
        }
        What::Drawing { path, scale, down } => {
            let (color, width) = drawing;
            if path.commands.is_empty() || !(scale.0 > 0.0 && scale.1 > 0.0) {
                return;
            }
            let top = -f.ascent + down;
            let place = Affine::scale(scale.0, scale.1)
                .then(Affine::translate(Vec2::new(0.0, top)))
                .then(at);
            let rgba = CoreRgba::new(color.r, color.g, color.b, color.a);
            let mut node = PathNode::new(path.clone()).with_fill(Paint::Solid(rgba));
            if width > 0.0 {
                let mut stroke =
                    Stroke::solid((2.0 * width / ((scale.0 + scale.1) / 2.0)) as f32, rgba);
                stroke.cap = LineCap::Round;
                stroke.join = LineJoin::Round;
                node = node.with_stroke(stroke);
            }
            scene.push_layer(place, 1.0);
            let clip = band(0.0, *scale, top);
            if let Some(r) = clip {
                scene.push_clip(r);
            }
            scene.push_node(Node::Path(node));
            if clip.is_some() {
                scene.pop_clip();
            }
            scene.pop_layer();
        }
    }
}

/// A clip: a rectangle or a drawing (in script pixels), and whether it's
/// inverted (`\iclip`: what's inside is hidden).
enum Clip {
    Rect(Rect, bool),
    Drawing(Path, bool),
}

/// The line's clip, the first of `\clip` drawn, `\clip` rectangle,
/// `\iclip` drawn and `\iclip` rectangle that it has.
fn clip_of(line: &RenderState) -> Option<Clip> {
    let rect = |r: &oxideav_ass::ClipRect| {
        Rect::from_points(
            Point::new(f64::from(r.x1), f64::from(r.y1)),
            Point::new(f64::from(r.x2), f64::from(r.y2)),
        )
    };
    let drawn = |s: &str| {
        let (scale, body) = clip_drawing(s);
        closed(&oxideav_ass::parse_drawing(body, scale))
    };
    if let Some(d) = &line.clip_drawing {
        Some(Clip::Drawing(drawn(d), false))
    } else if let Some(r) = &line.clip_rect {
        Some(Clip::Rect(rect(r), false))
    } else if let Some(d) = &line.iclip_drawing {
        Some(Clip::Drawing(drawn(d), true))
    } else {
        line.iclip_rect.as_ref().map(|r| Clip::Rect(rect(r), true))
    }
}

/// A `\clip` drawing's scale (`\clip(2, m …)`) and commands.
fn clip_drawing(arg: &str) -> (u32, &str) {
    let arg = arg.trim_start();
    if let Some((head, body)) = arg.split_once(',')
        && let Ok(n) = head.trim().parse::<u32>()
    {
        return (n.max(1), body.trim_start());
    }
    (1, arg)
}

/// Hide what `clip` hides of `image` (whose pixels `map` maps the script's
/// onto).
fn apply_clip(image: &mut Pixmap, clip: &Clip, map: &Affine) {
    let size = image.size();
    let (w, h) = (size.width as usize, size.height as usize);
    match clip {
        Clip::Rect(r, inverse) => {
            let r = map.map_rect(*r);
            let bytes = image.as_bytes_mut();
            for y in 0..h {
                let cy = (r.max_y().min(y as f64 + 1.0) - r.min_y().max(y as f64)).clamp(0.0, 1.0);
                for x in 0..w {
                    let cx =
                        (r.max_x().min(x as f64 + 1.0) - r.min_x().max(x as f64)).clamp(0.0, 1.0);
                    let inside = cx * cy;
                    let keep = if *inverse { 1.0 - inside } else { inside };
                    let a = &mut bytes[(y * w + x) * 4 + 3];
                    *a = (f64::from(*a) * keep).round() as u8;
                }
            }
        }
        Clip::Drawing(path, inverse) => {
            let mut scene = Scene::new(Size::new(w as f64, h as f64));
            scene.push_layer(*map, 1.0);
            let white = CoreRgba::new(255, 255, 255, 255);
            scene.push_node(Node::Path(
                PathNode::new(path.clone()).with_fill(Paint::Solid(white)),
            ));
            scene.pop_layer();
            let mask = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
            let m = mask.as_bytes();
            let bytes = image.as_bytes_mut();
            for i in 0..w * h {
                let inside = f64::from(m.get(i * 4 + 3).copied().unwrap_or(0)) / 255.0;
                let keep = if *inverse { 1.0 - inside } else { inside };
                bytes[i * 4 + 3] = (f64::from(bytes[i * 4 + 3]) * keep).round() as u8;
            }
        }
    }
}

/// Blur `image` (`\blur`'s Gaussian, `sigma` device pixels, then `be`
/// passes of `\be`'s 3×3 box), its colors weighted by their alpha.
fn soften(image: &mut Pixmap, sigma: f64, be: u8) {
    let size = image.size();
    let (w, h) = (size.width, size.height);
    if w == 0 || h == 0 {
        return;
    }
    let bytes = image.as_bytes_mut();
    premultiply(bytes);
    if sigma > 0.0 {
        let out = oxideav_raster::gaussian_blur(bytes, w, h, sigma as f32, sigma as f32);
        if out.len() == bytes.len() {
            bytes.copy_from_slice(&out);
        }
    }
    let (w, h) = (w as usize, h as usize);
    let mut scratch = vec![0u8; bytes.len()];
    for _ in 0..be {
        for y in 0..h {
            for x in 0..w {
                let (l, r) = (x.saturating_sub(1), (x + 1).min(w - 1));
                for c in 0..4 {
                    let at = |x: usize| u32::from(bytes[(y * w + x) * 4 + c]);
                    scratch[(y * w + x) * 4 + c] = ((at(l) + at(x) + at(r) + 1) / 3) as u8;
                }
            }
        }
        for y in 0..h {
            let (u, d) = (y.saturating_sub(1), (y + 1).min(h - 1));
            for x in 0..w {
                for c in 0..4 {
                    let at = |y: usize| u32::from(scratch[(y * w + x) * 4 + c]);
                    bytes[(y * w + x) * 4 + c] = ((at(u) + at(y) + at(d) + 1) / 3) as u8;
                }
            }
        }
    }
    unpremultiply(bytes);
}

fn premultiply(bytes: &mut [u8]) {
    for px in bytes.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * a + 127) / 255) as u8;
        }
    }
}

fn unpremultiply(bytes: &mut [u8]) {
    for px in bytes.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a == 0 {
            px[..3].fill(0);
            continue;
        }
        for c in &mut px[..3] {
            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

/// Composite `top` over `under` (the same size, straight alpha).
fn over(under: &mut Pixmap, top: &Pixmap) {
    let dst = under.as_bytes_mut();
    for (d, s) in dst
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(top.as_bytes().as_chunks::<4>().0)
    {
        let sa = f64::from(s[3]) / 255.0;
        if sa <= 0.0 {
            continue;
        }
        let da = f64::from(d[3]) / 255.0;
        let oa = sa + da * (1.0 - sa);
        for c in 0..3 {
            let v = (f64::from(s[c]) * sa + f64::from(d[c]) * da * (1.0 - sa)) / oa;
            d[c] = v.round().clamp(0.0, 255.0) as u8;
        }
        d[3] = (oa * 255.0).round() as u8;
    }
}
