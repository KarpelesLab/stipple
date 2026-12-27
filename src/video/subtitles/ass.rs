//! ASS and SSA (Advanced SubStation Alpha, and SubStation Alpha v4 before
//! it) read as plain cues. oxideav's script reader (`oxideav-ass`) splits
//! the file into its sections, styles and events (each line's columns as
//! its `Format` line orders them); the events' text is read here: its
//! style's and its override tags' bold, italic, underline, strikeout and
//! primary color as spans, its style's alignment or its first `\an` as a
//! placement, its drawings left out, and whether it's typeset onto the
//! picture (placed, turned or scrolled), which a cue can't be.

use super::parse::{Body, Look, an_placement};
use super::{AssOptions, Cue, SubtitleError};
use crate::render::Color;
use oxideav_ass::{AssScript, EventEffect, EventKind, Section, StyleDef, WrapStyle};
use std::time::Duration;

/// What a script's header gives its events: its styles, and what `\n`
/// means.
#[derive(Debug, Default)]
pub(super) struct Header {
    styles: Vec<Style>,
    /// `\n` breaks the line (`WrapStyle: 2`), rather than being a space.
    hard_n: bool,
}

/// A style, as far as a cue shows it.
#[derive(Debug)]
struct Style {
    name: String,
    pen: Pen,
    /// Its `Alignment`, as a numeric keypad's keys sit (see
    /// [`an_placement`]).
    align: u8,
    /// Its `Angle` turns its text.
    turned: bool,
}

/// The style of an event naming none the script has, in a script without
/// a `Default`: upright, white, at the bottom in the middle.
static PLAIN: Style = Style {
    name: String::new(),
    pen: Pen {
        bold: false,
        italic: false,
        underline: false,
        strike: false,
        color: Color::WHITE,
    },
    align: 2,
    turned: false,
};

/// How the text is drawn at a point of a line, from its style and the
/// override tags before it.
#[derive(Clone, Debug, PartialEq)]
struct Pen {
    bold: bool,
    italic: bool,
    underline: bool,
    strike: bool,
    /// The primary color (`\c`).
    color: Color,
}

impl Pen {
    /// As a cue's span; opaque white, every script's usual color, is left
    /// to the [`SubtitleLook`](super::SubtitleLook)'s.
    fn look(&self) -> Look {
        Look {
            bold: self.bold,
            italic: self.italic,
            underline: self.underline,
            strike: self.strike,
            color: (self.color != Color::WHITE).then_some(self.color),
            background: None,
        }
    }
}

impl Header {
    fn of(script: &AssScript) -> Self {
        let mut styles = Vec::new();
        for section in &script.sections {
            if let Section::Styles(table) = section {
                styles.extend(table.styles.iter().map(|s| style(s, !table.ass)));
            }
        }
        let hard_n = script
            .script_info()
            .is_some_and(|info| info.wrap_style() == WrapStyle::NoWrap);
        Self { styles, hard_n }
    }

    /// The header of a Matroska `S_TEXT/ASS` or `S_TEXT/SSA` track: its
    /// `CodecPrivate`, the script up to its events.
    #[cfg_attr(
        not(all(feature = "video", not(target_arch = "wasm32"))),
        allow(dead_code)
    )]
    pub(super) fn parse(private: &[u8]) -> Self {
        Self::of(&oxideav_ass::parse_script(decode(private).as_bytes()))
    }

    /// The style named `name` (a `*` before it ignored, `Default` in any
    /// case), the last of the name where there are several; `None` if
    /// there's none.
    fn named(&self, name: &str) -> Option<&Style> {
        let name = name.trim().trim_start_matches('*');
        let default = name.eq_ignore_ascii_case("Default");
        self.styles
            .iter()
            .rev()
            .find(|s| s.name == name || (default && s.name.eq_ignore_ascii_case(name)))
    }

    /// The style an event names, else the script's `Default`, else
    /// [`PLAIN`].
    fn style(&self, name: &str) -> &Style {
        self.named(name)
            .or_else(|| self.named("Default"))
            .unwrap_or(&PLAIN)
    }

    /// The cue of the event `line` from `start` to `end`: none if its text
    /// is empty (or a drawing alone), or if it's typeset onto the picture
    /// and `options` don't keep those.
    fn cue(
        &self,
        line: Line<'_>,
        start: Duration,
        end: Duration,
        options: AssOptions,
    ) -> Option<Cue> {
        if end <= start {
            return None;
        }
        let style = self.style(line.style);
        let scrolls = matches!(
            oxideav_ass::parse_effect_field(line.effect),
            EventEffect::Banner { .. }
                | EventEffect::ScrollUp { .. }
                | EventEffect::ScrollDown { .. }
        );
        let mut walk = Walk {
            header: self,
            style,
            base: style,
            pen: style.pen.clone(),
            body: Body::default(),
            drawing: false,
            align: None,
            typeset: style.turned || scrolls,
        };
        walk.text(line.text);
        if walk.typeset && !options.keep_typeset {
            return None;
        }
        let align = walk.align.unwrap_or(style.align);
        walk.body.into_cue(start, end, Some(an_placement(align)))
    }
}

/// The columns of an event a cue is made of.
#[derive(Clone, Copy)]
struct Line<'a> {
    style: &'a str,
    effect: &'a str,
    text: &'a str,
}

/// `def` as a cue shows it; `ssa` for a `[V4 Styles]` table's (SSA's
/// alignment numbers).
fn style(def: &StyleDef, ssa: bool) -> Style {
    let number = |s: &str| s.trim().parse::<i64>().ok();
    let flag = |s: &str| number(s).is_some_and(|n| n != 0);
    Style {
        name: def.name.clone(),
        pen: Pen {
            // `-1` (as SSA writes true), `1`, or a weight.
            bold: number(&def.bold).is_some_and(|n| n == -1 || n == 1 || n >= 600),
            italic: flag(&def.italic),
            underline: flag(&def.underline),
            strike: flag(&def.strikeout),
            color: style_color(&def.primary_colour).unwrap_or(Color::WHITE),
        },
        align: number(&def.alignment)
            .and_then(|n| if ssa { legacy_align(n) } else { numpad(n) })
            .unwrap_or(2),
        turned: def
            .angle
            .trim()
            .parse::<f64>()
            .is_ok_and(|a| a.is_finite() && a != 0.0),
    }
}

/// A position as a numeric keypad's keys sit, if `n` is one (1 to 9).
fn numpad(n: i64) -> Option<u8> {
    u8::try_from(n).ok().filter(|n| (1..=9).contains(n))
}

/// SSA's alignment numbers (its styles' and `\a`) as a numeric keypad's:
/// 1, 2 and 3 the left, middle and right at the bottom, 4 more at the
/// top, 8 more in the middle.
fn legacy_align(n: i64) -> Option<u8> {
    let column = n & 3;
    let row = match n - column {
        0 => 0,
        4 => 6,
        8 => 3,
        _ => return None,
    };
    numpad(row + column).filter(|_| column != 0)
}

/// A style's color: `&HAABBGGRR` in hexadecimal (`&HBBGGRR`: opaque), or
/// the same number in decimal, as SSA writes it. ASS's alpha is a
/// transparency: 00 is opaque.
fn style_color(s: &str) -> Option<Color> {
    let s = s.trim();
    let hex = ["&H", "&h", "0x", "0X"]
        .iter()
        .find_map(|p| s.strip_prefix(p));
    let v = match hex {
        Some(hex) => u32::from_str_radix(hex.trim_end_matches('&'), 16).ok()?,
        // A long, which SSA files sometimes write negative.
        None => s.parse::<i64>().ok()? as u32,
    };
    let [r, g, b, a] = v.to_le_bytes();
    Some(Color::rgba(r, g, b, 255 - a))
}

/// An override's color, `&HBBGGRR&`: its red, green and blue.
fn tag_color(arg: &str) -> Option<(u8, u8, u8)> {
    let hex = arg.trim().trim_start_matches(['&', 'H', 'h']);
    let digits = hex
        .find(|c: char| !c.is_ascii_hexdigit())
        .unwrap_or(hex.len());
    let v = u64::from_str_radix(hex.get(..digits.min(16))?, 16).ok()?;
    let [r, g, b, ..] = v.to_le_bytes();
    Some((r, g, b))
}

/// A rotation tag's angle (`frz30`, `frx-10`, `fr5`), if `tag` is one.
fn turn(tag: &str) -> Option<f64> {
    let arg = ["frx", "fry", "frz", "fr"]
        .iter()
        .find_map(|p| tag.strip_prefix(p))?;
    Some(arg.trim().parse::<f64>().unwrap_or(0.0))
}

/// The override tags of a `{...}` block, in order: each one's name with its
/// argument where it's not in parentheses (`b1`, `c&H0000FF&`, `rSign`),
/// and what's in its parentheses where it has them (`pos`, `320,50`). What
/// comes before the first `\` is a comment.
fn tags(block: &str) -> Vec<(&str, Option<&str>)> {
    let mut out = Vec::new();
    let mut rest = block;
    while let Some(at) = rest.find('\\') {
        rest = &rest[at + 1..];
        let end = rest.find(['\\', '(']).unwrap_or(rest.len());
        let tag = rest[..end].trim();
        if rest[end..].starts_with('(') {
            // To the matching `)`: `\t(...)` holds tags with their own.
            let args = &rest[end + 1..];
            let mut depth = 1;
            let mut close = args.len();
            for (i, b) in args.bytes().enumerate() {
                match b {
                    b'(' => depth += 1,
                    b')' => {
                        depth -= 1;
                        if depth == 0 {
                            close = i;
                            break;
                        }
                    }
                    _ => {}
                }
            }
            out.push((tag, Some(&args[..close])));
            rest = args.get(close + 1..).unwrap_or("");
        } else {
            out.push((tag, None));
            rest = &rest[end..];
        }
    }
    out
}

/// A tag's name and its argument: `b1` is `b` and `1`, `1c&HFF&` is `1c`
/// and `&HFF&`.
fn split_tag(tag: &str) -> (&str, &str) {
    let skip = usize::from(tag.starts_with(|c: char| c.is_ascii_digit()));
    let end = tag[skip..]
        .find(|c: char| !c.is_ascii_alphabetic())
        .map_or(tag.len(), |i| i + skip);
    tag.split_at(end)
}

/// One event's text as it's read.
struct Walk<'a> {
    header: &'a Header,
    /// The event's style.
    style: &'a Style,
    /// The style the last `\r` went back to (the event's before one).
    base: &'a Style,
    pen: Pen,
    body: Body,
    /// Inside a drawing (`\p1` up to `\p0`): its commands aren't text.
    drawing: bool,
    /// Where the first `\an` (or `\a`) put the line, as a keypad's keys sit.
    align: Option<u8>,
    /// Placed, turned or moved on the picture.
    typeset: bool,
}

impl Walk<'_> {
    /// Read `text`: its override blocks, its `\N`, `\n` and `\h`, and the
    /// rest as it's written.
    fn text(&mut self, text: &str) {
        let mut run = String::new();
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if c == '{'
                && let Some(close) = rest.find('}')
            {
                self.flush(&mut run);
                for (tag, args) in tags(&rest[1..close]) {
                    self.tag(tag, args);
                }
                rest = &rest[close + 1..];
                continue;
            }
            if c == '\\' {
                match rest[1..].chars().next() {
                    Some('N') => {
                        self.flush(&mut run);
                        self.body.line_break();
                    }
                    Some('n') if self.header.hard_n => {
                        self.flush(&mut run);
                        self.body.line_break();
                    }
                    Some('n') => run.push(' '),
                    Some('h') => run.push('\u{a0}'),
                    _ => {
                        run.push('\\');
                        rest = &rest[1..];
                        continue;
                    }
                }
                rest = &rest[2..];
                continue;
            }
            run.push(c);
            rest = &rest[c.len_utf8()..];
        }
        self.flush(&mut run);
    }

    /// Add the text read since the last tag or break (a line's leading
    /// spaces left out), in the pen it was written in.
    fn flush(&mut self, run: &mut String) {
        if !self.drawing {
            let text = if self.body.at_line_start() {
                run.trim_start_matches(' ')
            } else {
                run.as_str()
            };
            self.body.append(text, &self.pen.look());
        }
        run.clear();
    }

    /// One override tag: `args` what's in its parentheses, if it has them.
    fn tag(&mut self, tag: &str, args: Option<&str>) {
        if let Some(args) = args {
            match tag {
                "pos" | "move" => self.typeset = true,
                // `\t(t1,t2,accel,tags)`: a turn over time.
                "t" => {
                    if let Some(at) = args.find('\\')
                        && tags(&args[at..])
                            .iter()
                            .any(|(t, _)| turn(t).is_some_and(|a| a != 0.0))
                    {
                        self.typeset = true;
                    }
                }
                // `\org`, `\clip`, `\fad` and the rest don't change a cue.
                _ => {}
            }
            return;
        }
        if let Some(name) = tag.strip_prefix('r') {
            self.reset(name);
            return;
        }
        if let Some(angle) = turn(tag) {
            if angle != 0.0 {
                self.typeset = true;
            }
            return;
        }
        // `\fn`'s argument is a font name, letters like a tag's name.
        if tag.starts_with("fn") {
            return;
        }
        let (name, arg) = split_tag(tag);
        let arg = arg.trim();
        let number = arg.parse::<i64>().ok();
        let base: &Style = self.base;
        // `\b1` and `\b0`, or a weight; `\i1`, `\i0` and the like. An empty
        // or wrong one goes back to the style's.
        match name {
            "b" => {
                self.pen.bold = match number {
                    Some(0) => false,
                    Some(1) => true,
                    Some(w @ 100..=900) => w >= 600,
                    _ => base.pen.bold,
                }
            }
            "i" => self.pen.italic = toggle(number, base.pen.italic),
            "u" => self.pen.underline = toggle(number, base.pen.underline),
            "s" => self.pen.strike = toggle(number, base.pen.strike),
            "c" | "1c" => {
                let (r, g, b) = if arg.is_empty() {
                    let c = base.pen.color;
                    (c.r, c.g, c.b)
                } else if let Some(rgb) = tag_color(arg) {
                    rgb
                } else {
                    return;
                };
                self.pen.color = Color::rgba(r, g, b, self.pen.color.a);
            }
            "p" => self.drawing = number.is_some_and(|n| n > 0),
            // The first of the line places it; an unknown position is the
            // style's.
            "an" if self.align.is_none() => {
                self.align = Some(number.and_then(numpad).unwrap_or(base.align));
            }
            "a" if self.align.is_none() => {
                self.align = Some(number.and_then(legacy_align).unwrap_or(base.align));
            }
            _ => {}
        }
    }

    /// `\r`: back to the event's style, or `\rName` to the style `Name`
    /// (the event's if there's none of that name).
    fn reset(&mut self, name: &str) {
        let name = name.trim();
        self.base = if name.is_empty() {
            self.style
        } else {
            self.header.named(name).unwrap_or(self.style)
        };
        self.pen = self.base.pen.clone();
    }
}

/// `\i1` and `\i0`; anything else is the style's.
fn toggle(number: Option<i64>, style: bool) -> bool {
    match number {
        Some(0) => false,
        Some(1) => true,
        _ => style,
    }
}

/// `bytes` as text: UTF-8 with or without a byte order mark, UTF-16 with
/// one.
fn decode(bytes: &[u8]) -> String {
    let utf16 = |rest: &[u8], unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = rest.as_chunks::<2>().0.iter().map(|&c| unit(c)).collect();
        String::from_utf16_lossy(&units)
    };
    match bytes {
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes),
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// Whether `bytes` are an ASS or SSA script: text starting `[Script Info]`.
pub(super) fn is_script(bytes: &[u8]) -> bool {
    let head = decode(&bytes[..bytes.len().min(256)]);
    head.trim_start()
        .get(..13)
        .is_some_and(|h| h.eq_ignore_ascii_case("[Script Info]"))
}

/// An event's `Start` or `End`: `H:MM:SS.cc`.
fn time(s: &str) -> Option<Duration> {
    let s = s.trim();
    let (hms, fraction) = s.split_once('.').unwrap_or((s, ""));
    let mut seconds = 0u64;
    let mut fields = 0;
    for field in hms.split(':') {
        if field.is_empty() || !field.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        seconds = seconds.checked_mul(60)?.checked_add(field.parse().ok()?)?;
        fields += 1;
    }
    if !(2..=3).contains(&fields) || !fraction.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut nanos = 0;
    let mut unit = 100_000_000;
    for b in fraction.bytes().take(9) {
        nanos += u32::from(b - b'0') * unit;
        unit /= 10;
    }
    Some(Duration::new(seconds, nanos))
}

/// The cues of an ASS or SSA file.
pub(super) fn script(bytes: &[u8], options: AssOptions) -> Result<Vec<Cue>, SubtitleError> {
    let text = decode(bytes);
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let script = oxideav_ass::parse_script(text.as_bytes());
    if script.script_info().is_none() && script.event_table().is_none() {
        return Err(SubtitleError::Invalid(
            "no [Script Info] or [Events] section in it".into(),
        ));
    }
    let header = Header::of(&script);
    Ok(script
        .events()
        .into_iter()
        .filter(|e| e.kind == EventKind::Dialogue)
        .filter_map(|e| {
            let line = Line {
                style: &e.style,
                effect: &e.effect,
                text: &e.text,
            };
            header.cue(line, time(&e.start)?, time(&e.end)?, options)
        })
        .collect())
}

/// The cue from `start` to `end` of a Matroska block of an `S_TEXT/ASS` or
/// `S_TEXT/SSA` track (`ReadOrder, Layer, Style, Name, MarginL, MarginR,
/// MarginV, Effect, Text`), in the styles of its track's `header`. Lines
/// typeset onto the picture are left out.
#[cfg_attr(
    not(all(feature = "video", not(target_arch = "wasm32"))),
    allow(dead_code)
)]
pub(super) fn block_cue(
    header: &Header,
    block: &str,
    start: Duration,
    end: Duration,
) -> Option<Cue> {
    let fields: Vec<&str> = block.splitn(9, ',').collect();
    let &[_, _, style, _, _, _, _, effect, text] = fields.as_slice() else {
        return None;
    };
    let line = Line {
        style,
        effect,
        text,
    };
    header.cue(line, start, end, AssOptions::new())
}
