//! SRT and WebVTT read by oxideav's parsers (`oxideav-subtitle`), their
//! cues made [`Cue`]s: the text without markup, its tags as spans, its cue
//! settings as a placement. The cue bodies a video file's tracks carry go
//! through the same parsers. ASS and SSA ([`super::ass`]) gather their
//! cues' text with the same [`Body`].

use super::{Cue, CueAlign, CueLine, CuePlacement, SubtitleError};
use crate::render::{Color, Decoration, SpanStyle, UnderlineStyle};
use oxideav_subtitle::ir::{CuePosition, Segment, SubtitleCue, SubtitleTrack, TextAlign};
use oxideav_subtitle::{srt as ox_srt, webvtt as ox_vtt};
use std::ops::Range;
use std::time::Duration;

/// The cues of an SRT file.
pub(super) fn srt(bytes: &[u8]) -> Result<Vec<Cue>, SubtitleError> {
    let track = ox_srt::parse(bytes).map_err(|e| SubtitleError::Invalid(e.to_string()))?;
    if track.cues.is_empty() && !blank(bytes) {
        return Err(SubtitleError::Invalid("no SRT cue in it".into()));
    }
    Ok(track.cues.iter().filter_map(|c| cue(c, None)).collect())
}

/// The cues of a WebVTT file.
pub(super) fn webvtt(bytes: &[u8]) -> Result<Vec<Cue>, SubtitleError> {
    let track = ox_vtt::parse(bytes).map_err(|e| SubtitleError::Invalid(e.to_string()))?;
    let settings = Settings::of(&track, says_align_start(bytes));
    Ok(track
        .cues
        .iter()
        .enumerate()
        .filter_map(|(i, c)| cue(c, Some(settings.at(i))))
        .collect())
}

/// A cue from `start` to `end` whose text is `body` with SRT's tags (a
/// Matroska `S_TEXT/UTF8` block).
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
pub(super) fn srt_cue(body: &str, start: Duration, end: Duration) -> Option<Cue> {
    let doc = format!("1\n00:00:00,000 --> 00:00:01,000\n{}\n", body_lines(body));
    let track = ox_srt::parse(doc.as_bytes()).ok()?;
    let c = cue(track.cues.first()?, None)?;
    Some(Cue { start, end, ..c })
}

/// A cue from `start` to `end` whose text is `body` with WebVTT's tags and
/// `settings` its cue settings (a Matroska `S_TEXT/WEBVTT` block, an MP4
/// `wvtt` sample's `payl` and `sttg`).
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
pub(super) fn webvtt_cue(
    body: &str,
    settings: &str,
    start: Duration,
    end: Duration,
) -> Option<Cue> {
    let settings = settings.replace(['\r', '\n'], " ");
    let doc = format!(
        "WEBVTT\n\n00:00.000 --> 00:01.000 {}\n{}\n",
        settings.trim(),
        body_lines(body)
    );
    let track = ox_vtt::parse(doc.as_bytes()).ok()?;
    let at = Settings::of(&track, says_align_start(settings.as_bytes())).at(0);
    let c = cue(track.cues.first()?, Some(at))?;
    Some(Cue { start, end, ..c })
}

/// `body`'s lines that a cue's text can hold: no blank line (which would
/// end the cue) and no timing line.
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
fn body_lines(body: &str) -> String {
    body.split(['\n', '\r'])
        .filter(|l| !l.trim().is_empty() && !l.contains("-->"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `bytes` are only white space and byte order marks.
fn blank(bytes: &[u8]) -> bool {
    bytes
        .iter()
        .all(|b| b.is_ascii_whitespace() || matches!(b, 0 | 0xEF | 0xBB | 0xBF | 0xFE | 0xFF))
}

/// Whether a WebVTT file sets `align:start` anywhere: oxideav reads an
/// `align` left out as `start`, which WebVTT's default isn't (`center`),
/// so a cue's `start` is taken as said only where some cue says it.
fn says_align_start(bytes: &[u8]) -> bool {
    bytes
        .windows(11)
        .any(|w| w.eq_ignore_ascii_case(b"align:start"))
}

/// What oxideav keeps of WebVTT's cue settings beside the cue: whether a
/// cue's `line` is a percentage or a line number.
struct Settings {
    numbers: Vec<bool>,
    align_start: bool,
}

/// One cue's [`Settings`].
#[derive(Clone, Copy)]
struct CueSettings {
    line_number: bool,
    align_start: bool,
}

impl Settings {
    fn of(track: &SubtitleTrack, align_start: bool) -> Self {
        let mut numbers = vec![false; track.cues.len()];
        for (key, value) in &track.metadata {
            if let Some(i) = key
                .strip_prefix("vtt_cue_extra.")
                .and_then(|i| i.parse::<usize>().ok())
                && let Some(n) = numbers.get_mut(i)
            {
                *n = value.split_whitespace().any(|s| s == "line-pct:0");
            }
        }
        Self {
            numbers,
            align_start,
        }
    }

    fn at(&self, i: usize) -> CueSettings {
        CueSettings {
            line_number: self.numbers.get(i).copied().unwrap_or(false),
            align_start: self.align_start,
        }
    }
}

fn micros(us: i64) -> Duration {
    Duration::from_micros(us.max(0) as u64)
}

/// `c` as a [`Cue`] (none if it never shows, or shows nothing). `settings`
/// for a WebVTT cue.
fn cue(c: &SubtitleCue, settings: Option<CueSettings>) -> Option<Cue> {
    if c.end_us <= c.start_us {
        return None;
    }
    let mut body = Body::default();
    body.walk(&c.segments, &Look::default());
    let placement = match (&c.positioning, settings) {
        (Some(p), Some(s)) => Some(placement(p, s)),
        _ => None,
    };
    body.into_cue(micros(c.start_us), micros(c.end_us), placement)
}

/// WebVTT's cue settings as oxideav reads them.
fn placement(p: &CuePosition, s: CueSettings) -> CuePlacement {
    #[allow(unreachable_patterns)] // should oxideav's enum grow
    let align = match p.align {
        TextAlign::Start if s.align_start => CueAlign::Start,
        TextAlign::Start => CueAlign::Center,
        TextAlign::Center => CueAlign::Center,
        TextAlign::End => CueAlign::End,
        TextAlign::Left => CueAlign::Left,
        TextAlign::Right => CueAlign::Right,
        _ => CueAlign::Center,
    };
    CuePlacement {
        line: p.y.map(|y| {
            if s.line_number {
                CueLine::Number(y.round() as i32)
            } else {
                CueLine::Percent(y)
            }
        }),
        position: p.x,
        size: p.size,
        align,
    }
}

/// How a stretch of a cue's text looks, from the tags around it.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Look {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) underline: bool,
    pub(super) strike: bool,
    pub(super) color: Option<Color>,
    pub(super) background: Option<Color>,
}

impl Look {
    /// Its span style; `None` for plain text.
    fn style(&self) -> Option<SpanStyle> {
        if *self == Look::default() {
            return None;
        }
        let mut style = SpanStyle::new();
        if self.bold {
            style = style.bold();
        }
        if self.italic {
            style = style.italic();
        }
        if self.underline || self.strike {
            let mut d = Decoration::NONE;
            if self.underline {
                d = d.underline(UnderlineStyle::Single);
            }
            if self.strike {
                d = d.strikethrough();
            }
            style = style.decorate(d);
        }
        if let Some(c) = self.color {
            style = style.color(c);
        }
        if let Some(c) = self.background {
            style = style.background(c);
        }
        Some(style)
    }
}

/// A cue's text and spans as they're gathered.
#[derive(Default)]
pub(super) struct Body {
    text: String,
    spans: Vec<(Range<usize>, SpanStyle)>,
    /// The position an ASS-style `{\anN}` asked for (SRT files carry them).
    an: Option<u8>,
    /// Inside an ASS drawing (`{\p1}`…`{\p0}`): its commands aren't text.
    drawing: bool,
}

impl Body {
    fn walk(&mut self, segments: &[Segment], look: &Look) {
        for seg in segments {
            match seg {
                Segment::Text(t) => self.push(t, look),
                Segment::LineBreak => self.text.push('\n'),
                Segment::Bold(c) => self.walk(
                    c,
                    &Look {
                        bold: true,
                        ..look.clone()
                    },
                ),
                Segment::Italic(c) => self.walk(
                    c,
                    &Look {
                        italic: true,
                        ..look.clone()
                    },
                ),
                Segment::Underline(c) => self.walk(
                    c,
                    &Look {
                        underline: true,
                        ..look.clone()
                    },
                ),
                Segment::Strike(c) => self.walk(
                    c,
                    &Look {
                        strike: true,
                        ..look.clone()
                    },
                ),
                Segment::Color {
                    rgb: (r, g, b),
                    children,
                } => self.walk(
                    children,
                    &Look {
                        color: Some(Color::rgb(*r, *g, *b)),
                        ..look.clone()
                    },
                ),
                Segment::Class { name, children } => {
                    let (fg, bg) = ox_vtt::resolve_default_class_colors(name);
                    let mut look = look.clone();
                    if let Some((r, g, b, a)) = fg {
                        look.color = Some(Color::rgba(r, g, b, a));
                    }
                    if let Some((r, g, b, a)) = bg {
                        look.background = Some(Color::rgba(r, g, b, a));
                    }
                    self.walk(children, &look);
                }
                Segment::Font { children, .. }
                | Segment::Voice { children, .. }
                | Segment::Karaoke { children, .. } => self.walk(children, look),
                // Timestamps (karaoke's) and tags oxideav keeps verbatim
                // (WebVTT's `<ruby>`, unknown ones) draw nothing.
                _ => {}
            }
        }
    }

    /// Add `text` as `look` says, its `{\...}` override blocks read and left
    /// out.
    fn push(&mut self, text: &str, look: &Look) {
        let mut rest = text;
        loop {
            let Some(open) = rest.find("{\\") else {
                self.append(rest, look);
                return;
            };
            self.append(&rest[..open], look);
            match rest[open..].find('}') {
                Some(close) => {
                    self.read_tags(&rest[open + 1..open + close]);
                    rest = &rest[open + close + 1..];
                }
                None => {
                    self.append(&rest[open..], look);
                    return;
                }
            }
        }
    }

    /// The override tags of one `{...}` block: `\anN` and `\pN`.
    fn read_tags(&mut self, tags: &str) {
        for tag in tags.split('\\').map(str::trim) {
            let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            if let Some(n) = tag.strip_prefix("an").filter(|n| digits(n)) {
                self.an = n.parse().ok().filter(|n| (1..=9).contains(n));
            } else if let Some(n) = tag.strip_prefix('p').filter(|n| digits(n)) {
                self.drawing = n.parse::<u32>().is_ok_and(|n| n > 0);
            }
        }
    }

    /// Add `text` as `look` says (nothing inside a drawing).
    pub(super) fn append(&mut self, text: &str, look: &Look) {
        if text.is_empty() || self.drawing {
            return;
        }
        let start = self.text.len();
        self.text.push_str(text);
        let end = self.text.len();
        if let Some(style) = look.style() {
            match self.spans.last_mut() {
                Some((r, s)) if r.end == start && *s == style => r.end = end,
                _ => self.spans.push((start..end, style)),
            }
        }
    }

    /// Whether what's added next starts a line: nothing yet, or a line
    /// break last.
    pub(super) fn at_line_start(&self) -> bool {
        self.text.is_empty() || self.text.ends_with('\n')
    }

    /// End the line, its trailing spaces left out; at the start of the
    /// text, where it would make a blank line, nothing.
    pub(super) fn line_break(&mut self) {
        let len = self.text.trim_end_matches(' ').len();
        self.text.truncate(len);
        self.spans.retain_mut(|(r, _)| {
            r.end = r.end.min(len);
            r.start < r.end
        });
        if !self.text.is_empty() {
            self.text.push('\n');
        }
    }

    /// The cue (none if its text is blank), placed where `placement` says,
    /// else where an `\an` asked.
    pub(super) fn into_cue(
        mut self,
        start: Duration,
        end: Duration,
        placement: Option<CuePlacement>,
    ) -> Option<Cue> {
        let len = self.text.trim_end().len();
        self.text.truncate(len);
        if self.text.trim().is_empty() {
            return None;
        }
        self.spans.retain_mut(|(r, _)| {
            r.end = r.end.min(len);
            r.start < r.end
        });
        let placement = placement
            .or_else(|| self.an.map(an_placement))
            .unwrap_or_default();
        Some(Cue {
            start,
            end,
            text: self.text,
            spans: self.spans,
            placement,
        })
    }
}

/// Where ASS's `\anN` puts a line: as a numeric keypad's keys sit, 1 to 3
/// at the bottom, 7 to 9 at the top, the left, middle and right column.
pub(super) fn an_placement(n: u8) -> CuePlacement {
    let align = match n % 3 {
        1 => CueAlign::Left,
        0 => CueAlign::Right,
        _ => CueAlign::Center,
    };
    let line = match n {
        7..=9 => Some(CueLine::Number(0)),
        4..=6 => Some(CueLine::Percent(45.0)),
        _ => None,
    };
    CuePlacement {
        line,
        position: None,
        size: None,
        align,
    }
}
