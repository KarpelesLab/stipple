//! Drawing cues over a picture, through Stipple's text stack (shaping,
//! bidi, fallbacks): each cue's text wrapped within its box, each line
//! lined up in it as the cue says, a box behind each line, the cues
//! placed where they ask or stacked up from the bottom.

use super::{Cue, CueAlign, CueLine, SubtitleLook};
use crate::geometry::{Point, Rect};
use crate::render::{Font, RichText, Scene, TextDirection, TextLayout, TextOutline, TextPaint};
use std::ops::Range;

/// The smallest text drawn, in logical pixels.
const MIN_SIZE: f64 = 10.0;

/// A cue's lines (a range of the laid-out lines) and its box across.
struct Block<'a> {
    cue: &'a Cue,
    lines: Range<usize>,
    left: f64,
    width: f64,
}

/// Draw `cues` (in order of their start: the first at the bottom) over the
/// picture `area` of `scene`, as `look` says.
pub(crate) fn draw(scene: &mut Scene, area: Rect, cues: &[&Cue], look: &SubtitleLook) {
    let (w, h) = (area.width(), area.height());
    if cues.is_empty() || !(w > 0.0 && h > 0.0) {
        return;
    }
    let font: &Font = match &look.font {
        Some(font) => font,
        None => match crate::system_font() {
            Some(font) => font,
            None => return,
        },
    };
    let size = (h * look.size).max(MIN_SIZE);
    let pad = size * 0.3;
    let margin = h * look.margin.max(0.0);
    let line_height = font.line_height(size);
    let mut paint = TextPaint::new(font, size, look.color);
    if let Some(color) = look.outline {
        paint = paint.outline(TextOutline::new((size / 12.0).max(1.0), color));
    }

    // Each cue's display lines: its text wrapped within its box, then each
    // line on its own, to be lined up by itself.
    let mut texts: Vec<RichText> = Vec::new();
    let mut blocks = Vec::with_capacity(cues.len());
    for &cue in cues {
        let (left, width) = across(cue, area, look, margin);
        let whole = rich(cue, 0..cue.text.len());
        let wrapped = whole.layout(
            font,
            size,
            TextDirection::Auto,
            Some((width - 2.0 * pad).max(size)),
        );
        let first = texts.len();
        for i in 0..wrapped.line_count() {
            if let Some(range) = wrapped.line_range(i) {
                texts.push(rich(cue, range));
            }
        }
        blocks.push(Block {
            cue,
            lines: first..texts.len(),
            left,
            width,
        });
    }
    let layouts: Vec<TextLayout<'_>> = texts
        .iter()
        .map(|t| t.layout(font, size, TextDirection::Auto, None))
        .collect();
    let height = |l: &TextLayout<'_>| {
        if l.line_count() == 0 {
            line_height
        } else {
            l.size().height
        }
    };

    let mut bottom = area.max_y() - margin;
    for block in &blocks {
        let lines = &layouts[block.lines.clone()];
        let total: f64 = lines.iter().map(height).sum();
        let top = match block.cue.placement.line {
            None => {
                bottom -= total;
                bottom
            }
            Some(CueLine::Percent(p)) => area.min_y() + h * f64::from(p) / 100.0,
            Some(CueLine::Number(n)) if n >= 0 => {
                area.min_y() + margin + f64::from(n) * line_height
            }
            Some(CueLine::Number(n)) => {
                area.max_y() - margin - (-f64::from(n) - 1.0) * line_height - total
            }
        };
        let mut y = top.min(area.max_y() - total).max(area.min_y());
        for layout in lines {
            let lh = height(layout);
            let lw = layout.size().width;
            if lw > 0.0 {
                let x = line_x(block, layout, lw, pad);
                if let Some(bg) = look.background {
                    scene.fill_round_rect(
                        Rect::from_xywh(x - pad, y, lw + 2.0 * pad, lh),
                        size * 0.12,
                        bg,
                    );
                }
                scene.paint_layout(layout, Point::new(x, y), &paint);
            }
            y += lh;
        }
    }
}

/// Where a line `lw` wide starts in its cue's box.
fn line_x(block: &Block<'_>, layout: &TextLayout<'_>, lw: f64, pad: f64) -> f64 {
    let (left, right) = (block.left + pad, block.left + block.width - pad - lw);
    let rtl = layout.line_is_rtl(0);
    match block.cue.placement.align {
        CueAlign::Center => block.left + (block.width - lw) / 2.0,
        CueAlign::Left => left,
        CueAlign::Right => right,
        CueAlign::Start if rtl => right,
        CueAlign::Start => left,
        CueAlign::End if rtl => left,
        CueAlign::End => right,
    }
}

/// A cue's box across `area`: its left edge and width.
fn across(cue: &Cue, area: Rect, look: &SubtitleLook, margin: f64) -> (f64, f64) {
    let w = area.width();
    let p = &cue.placement;
    let edge = margin.min(w / 10.0);
    let room = (w - 2.0 * edge).max(1.0);
    let fraction = match p.size {
        Some(s) if s.is_finite() => f64::from(s) / 100.0,
        _ if look.width.is_finite() => look.width,
        _ => 0.8,
    };
    let width = (w * fraction.clamp(0.0, 1.0)).clamp(1.0, room);
    let (start_side, end_side) = (
        matches!(p.align, CueAlign::Start | CueAlign::Left),
        matches!(p.align, CueAlign::End | CueAlign::Right),
    );
    let anchor = match p.position {
        Some(x) if x.is_finite() => f64::from(x) / 100.0,
        _ if start_side => 0.0,
        _ if end_side => 1.0,
        _ => 0.5,
    };
    let x = area.min_x() + w * anchor.clamp(0.0, 1.0);
    let left = if start_side {
        x
    } else if end_side {
        x - width
    } else {
        x - width / 2.0
    };
    let lo = area.min_x() + edge;
    (left.min(area.max_x() - edge - width).max(lo), width)
}

/// The bytes `range` of a cue's text, styled as its spans say.
fn rich(cue: &Cue, range: Range<usize>) -> RichText {
    let text = cue.text.as_str();
    let end = range.end.min(text.len());
    let mut at = range.start.min(end);
    let mut out = RichText::new();
    if !text.is_char_boundary(at) || !text.is_char_boundary(end) {
        return out;
    }
    let mut spans: Vec<_> = cue
        .spans
        .iter()
        .filter(|(r, _)| r.start < end && r.end > at)
        .collect();
    spans.sort_by_key(|(r, _)| r.start);
    for (r, style) in spans {
        let (s, e) = (r.start.max(at), r.end.min(end));
        // Overlapped by a span before it, or not on characters.
        if s >= e || !text.is_char_boundary(s) || !text.is_char_boundary(e) {
            continue;
        }
        if at < s {
            out = out.push(&text[at..s]);
        }
        out = out.styled(&text[s..e], style.clone());
        at = e;
    }
    if at < end {
        out = out.push(&text[at..end]);
    }
    out
}
