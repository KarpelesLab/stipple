//! ASS and SSA read as plain cues: styles (bold, italic, underline,
//! strikeout, color, alignment), each override tag read, `\r`, `\an` and
//! `\a`, drawings and `Comment` lines left out, time order, an unusual
//! `Format` line, UTF-16, typeset lines left out (and kept), SSA v4 with its
//! decimal colors and alignment numbers, and Matroska's blocks in the
//! styles of their track's header.

use super::*;
use crate::render::{Decoration, UnderlineStyle};

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

const STYLE_FORMAT: &str = "Format: Name, Fontname, Fontsize, PrimaryColour, \
    SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, \
    ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, \
    MarginL, MarginR, MarginV, Encoding";

const EVENT_FORMAT: &str =
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text";

/// A `[V4+ Styles]` row: `name` in `primary`, its bold, italic, underline
/// and strikeout (`-1` or `0`), its `Angle` and `Alignment`.
fn style(name: &str, primary: &str, flags: [i32; 4], angle: i32, alignment: i32) -> String {
    let [b, i, u, s] = flags;
    format!(
        "Style: {name},Arial,20,{primary},&H000000FF,&H00000000,&H80000000,\
         {b},{i},{u},{s},100,100,0,{angle},1,2,1,{alignment},10,10,10,1"
    )
}

/// White, upright, at the bottom in the middle.
fn plain(name: &str) -> String {
    style(name, "&H00FFFFFF", [0; 4], 0, 2)
}

/// The script header with `styles`, up to the `[Events]` `Format` line (a
/// Matroska track's `CodecPrivate`).
fn header(styles: &[String]) -> String {
    let mut out = String::from(
        "[Script Info]\n; A comment\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
         [V4+ Styles]\n",
    );
    for line in std::iter::once(STYLE_FORMAT).chain(styles.iter().map(String::as_str)) {
        out.push_str(line);
        out.push('\n');
    }
    out.push_str("\n[Events]\n");
    out.push_str(EVENT_FORMAT);
    out.push('\n');
    out
}

/// A script with `styles` and `events` (whole `Dialogue:` or `Comment:`
/// lines).
fn script(styles: &[String], events: &[&str]) -> String {
    let mut out = header(styles);
    for line in events {
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// What `Subtitles::parse` reads of `text`.
fn cues(text: &str) -> Vec<Cue> {
    Subtitles::parse(text.as_bytes()).unwrap().cues().to_vec()
}

fn texts(cues: &[Cue]) -> Vec<&str> {
    cues.iter().map(|c| c.text.as_str()).collect()
}

fn red() -> Color {
    Color::rgb(255, 0, 0)
}

fn blue() -> Color {
    Color::rgb(0, 0, 255)
}

#[test]
fn a_line_takes_its_styles_italics_bold_color_and_alignment() {
    let styles = [
        plain("Default"),
        style("Italic", "&H00FFFFFF", [0, -1, 0, 0], 0, 2),
        // `&HBBGGRR`: yellow.
        style("Loud", "&H0000FFFF", [-1, 0, -1, -1], 0, 2),
        style("Top", "&H00FFFFFF", [0; 4], 0, 8),
        style("TopRight", "&H00FFFFFF", [0; 4], 0, 9),
        style("Middle", "&H00FFFFFF", [0; 4], 0, 5),
        style("MiddleLeft", "&H00FFFFFF", [0; 4], 0, 4),
        style("BottomLeft", "&H00FFFFFF", [0; 4], 0, 1),
        // Blue, half transparent: ASS's alpha 80.
        style("Faint", "&H80FF0000", [0; 4], 0, 2),
    ];
    let subs = cues(&script(
        &styles,
        &[
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Plain",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Italic,,0,0,0,,Leaning",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Loud,,0,0,0,,Shout",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Top,,0,0,0,,Up here",
            "Dialogue: 0,0:00:01.00,0:00:02.00,TopRight,,0,0,0,,Corner",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Middle,,0,0,0,,Centre",
            "Dialogue: 0,0:00:01.00,0:00:02.00,MiddleLeft,,0,0,0,,Side",
            "Dialogue: 0,0:00:01.00,0:00:02.00,BottomLeft,,0,0,0,,Low",
            "Dialogue: 0,0:00:01.00,0:00:02.00,Faint,,0,0,0,,Ghost",
            // A style the script doesn't have: its `Default`.
            "Dialogue: 0,0:00:01.00,0:00:02.00,Nowhere,,0,0,0,,Fallback",
        ],
    ));
    assert_eq!(
        texts(&subs),
        [
            "Plain", "Leaning", "Shout", "Up here", "Corner", "Centre", "Side", "Low", "Ghost",
            "Fallback"
        ]
    );
    for c in &subs {
        assert_eq!((c.start, c.end), (ms(1000), ms(2000)), "{}", c.text);
    }

    assert!(subs[0].spans.is_empty(), "white and upright: the look's");
    assert_eq!(subs[0].placement, CuePlacement::default());
    assert_eq!(subs[1].spans, [(0..7, SpanStyle::new().italic())]);
    let loud = SpanStyle::new()
        .bold()
        .decorate(
            Decoration::NONE
                .underline(UnderlineStyle::Single)
                .strikethrough(),
        )
        .color(Color::rgb(255, 255, 0));
    assert_eq!(subs[2].spans, [(0..5, loud)]);
    assert_eq!(
        subs[3].placement,
        CuePlacement::new().line(CueLine::Number(0))
    );
    assert_eq!(
        subs[4].placement,
        CuePlacement::new()
            .line(CueLine::Number(0))
            .align(CueAlign::Right)
    );
    assert_eq!(
        subs[5].placement,
        CuePlacement::new().line(CueLine::Percent(45.0))
    );
    assert_eq!(
        subs[6].placement,
        CuePlacement::new()
            .line(CueLine::Percent(45.0))
            .align(CueAlign::Left)
    );
    assert_eq!(subs[7].placement, CuePlacement::new().align(CueAlign::Left));
    assert_eq!(
        subs[8].spans,
        [(0..5, SpanStyle::new().color(Color::rgba(0, 0, 255, 127)))]
    );
    assert!(subs[9].spans.is_empty());
    assert_eq!(subs[9].placement, CuePlacement::default());
}

#[test]
fn override_tags_restyle_what_follows() {
    let styles = [
        plain("Default"),
        // Italic and red.
        style("Alt", "&H000000FF", [0, -1, 0, 0], 0, 2),
    ];
    let subs = cues(&script(
        &styles,
        &[
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}Ital{\\i0}ic",
            "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,\
             {\\b1}Bold{\\b0} {\\b700}heavy{\\b400} light",
            "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\u1}under{\\u0} {\\s1}struck",
            "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,\
             {\\c&H0000FF&}red {\\1c&HFF0000&}blue{\\c} white",
            "Dialogue: 0,0:00:05.00,0:00:06.00,Alt,,0,0,0,,\
             Red {\\i0\\c&HFF0000&}blue {\\r}back {\\rDefault}plain {\\i1\\rAlt}alt",
            "Dialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,,{\\i1}x{\\rNope}y",
            // Empty: back to the style's.
            "Dialogue: 0,0:00:07.00,0:00:08.00,Alt,,0,0,0,,{\\i0}up{\\i}right",
            // Tags that start like `\s`, `\b` and `\i` but aren't them,
            // and a font name.
            "Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,\
             {\\shad3\\bord2\\blur1\\be1\\fs30\\fnArial Black\\iclip(0,0,9,9)}plain",
            // A comment in braces, a hard space, a soft break, spaces
            // around a line break.
            "Dialogue: 0,0:00:09.00,0:00:10.00,Default,,0,0,0,,\
             {a note}One\\htwo\\nthree \\N  four",
        ],
    ));
    let italic = SpanStyle::new().italic();
    let bold = SpanStyle::new().bold();
    let red_italic = SpanStyle::new().italic().color(red());
    assert_eq!(subs.len(), 9);

    assert_eq!(subs[0].text, "Italic");
    assert_eq!(subs[0].spans, [(0..4, italic.clone())]);

    assert_eq!(subs[1].text, "Bold heavy light");
    assert_eq!(subs[1].spans, [(0..4, bold.clone()), (5..10, bold.clone())]);

    assert_eq!(subs[2].text, "under struck");
    assert_eq!(
        subs[2].spans,
        [
            (
                0..5,
                SpanStyle::new().decorate(Decoration::NONE.underline(UnderlineStyle::Single))
            ),
            (
                6..12,
                SpanStyle::new().decorate(Decoration::NONE.strikethrough())
            ),
        ]
    );

    assert_eq!(subs[3].text, "red blue white");
    assert_eq!(
        subs[3].spans,
        [
            (0..4, SpanStyle::new().color(red())),
            (4..8, SpanStyle::new().color(blue())),
        ]
    );

    // `\r` back to the line's style, `\rDefault` to another, and a tag
    // before a `\r` undone by it.
    assert_eq!(subs[4].text, "Red blue back plain alt");
    assert_eq!(
        subs[4].spans,
        [
            (0..4, red_italic.clone()),
            (4..9, SpanStyle::new().color(blue())),
            (9..14, red_italic.clone()),
            (20..23, red_italic.clone()),
        ]
    );

    // A style the script doesn't have: the line's.
    assert_eq!(subs[5].text, "xy");
    assert_eq!(subs[5].spans, [(0..1, italic.clone())]);

    assert_eq!(subs[6].text, "upright");
    assert_eq!(
        subs[6].spans,
        [
            (0..2, SpanStyle::new().color(red())),
            (2..7, red_italic.clone()),
        ]
    );

    assert_eq!(subs[7].text, "plain");
    assert!(subs[7].spans.is_empty());
    assert_eq!(subs[7].placement, CuePlacement::default());

    assert_eq!(subs[8].text, "One\u{a0}two three\nfour");
}

#[test]
fn an_and_a_place_a_line_the_first_one_winning() {
    let styles = [plain("Default"), style("Top", "&H00FFFFFF", [0; 4], 0, 8)];
    let subs = cues(&script(
        &styles,
        &[
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\an8}Top",
            "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\an7}First{\\an3} wins",
            "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\a6}Legacy top",
            "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\a10}Legacy middle",
            "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\a1}Legacy left",
            // An override wins over the style's alignment.
            "Dialogue: 0,0:00:06.00,0:00:07.00,Top,,0,0,0,,{\\an2}Down",
            // One that isn't a position: the style's.
            "Dialogue: 0,0:00:07.00,0:00:08.00,Top,,0,0,0,,{\\an0}Still up",
        ],
    ));
    let top = CuePlacement::new().line(CueLine::Number(0));
    let placements: Vec<CuePlacement> = subs.iter().map(|c| c.placement).collect();
    assert_eq!(
        placements,
        [
            top,
            top.align(CueAlign::Left),
            top,
            CuePlacement::new().line(CueLine::Percent(45.0)),
            CuePlacement::new().align(CueAlign::Left),
            CuePlacement::default(),
            top,
        ]
    );
    assert_eq!(subs[1].text, "First wins");
}

#[test]
fn drawings_comments_and_empty_lines_give_no_cue_and_the_rest_come_in_time_order() {
    let subs = cues(&script(
        &[plain("Default")],
        &[
            "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Third",
            "Comment: 0,0:00:01.00,0:00:09.00,Default,,0,0,0,,A comment, not a cue",
            "Dialogue: 0,0:00:01.50,0:00:02.00,Default,,0,0,0,,First",
            // A drawing alone.
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,\
             {\\p1}m 0 0 l 100 0 100 100 0 100{\\p0}",
            "Dialogue: 0,0:00:03.25,0:00:04.00,Default,,0,0,0,,\
             Second {\\p2}m 0 0 l 10 10{\\p0}line",
            "Dialogue: 0,0:00:07.00,0:00:08.00,Default,,0,0,0,,{\\i1}",
            // Ends before it starts.
            "Dialogue: 0,0:00:09.00,0:00:08.00,Default,,0,0,0,,Never",
            "Dialogue: 0,1:02:03.04,1:02:04.00,Default,,0,0,0,,Fourth",
        ],
    ));
    assert_eq!(texts(&subs), ["First", "Second line", "Third", "Fourth"]);
    assert_eq!((subs[0].start, subs[0].end), (ms(1500), ms(2000)));
    assert_eq!((subs[1].start, subs[1].end), (ms(3250), ms(4000)));
    assert_eq!((subs[2].start, subs[2].end), (ms(5000), ms(6000)));
    assert_eq!((subs[3].start, subs[3].end), (ms(3_723_040), ms(3_724_000)));
}

#[test]
fn the_format_line_orders_an_events_columns() {
    let mut text = header(&[plain("Default"), style("Top", "&H00FFFFFF", [0; 4], 0, 8)]).replace(
        EVENT_FORMAT,
        "Format: Start, Style, End, Effect, Name, Layer, Text",
    );
    text.push_str("Dialogue: 0:00:01.00,Top,0:00:02.00,,Someone,0,Hello, there\n");
    let subs = cues(&text);
    assert_eq!(texts(&subs), ["Hello, there"]);
    assert_eq!((subs[0].start, subs[0].end), (ms(1000), ms(2000)));
    assert_eq!(subs[0].placement.line, Some(CueLine::Number(0)));
}

#[test]
fn utf16_and_a_byte_order_mark_read_the_same() {
    let text = script(
        &[style("Default", "&H000000FF", [0, -1, 0, 0], 0, 2)],
        &["Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Café {\\i0}日本"],
    );
    let utf8 = Subtitles::parse(text.as_bytes()).unwrap();
    assert_eq!(utf8.cues()[0].text, "Café 日本");
    assert_eq!(
        utf8.cues()[0].spans,
        [
            (0..6, SpanStyle::new().italic().color(red())),
            (6..12, SpanStyle::new().color(red())),
        ]
    );

    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend_from_slice(text.as_bytes());
    let mut le = vec![0xFF, 0xFE];
    let mut be = vec![0xFE, 0xFF];
    for unit in text.encode_utf16() {
        le.extend_from_slice(&unit.to_le_bytes());
        be.extend_from_slice(&unit.to_be_bytes());
    }
    for bytes in [bom, le, be] {
        assert_eq!(Subtitles::parse(&bytes).unwrap(), utf8);
        assert_eq!(Subtitles::parse_ass(&bytes).unwrap(), utf8);
    }
    // CRLF too.
    let crlf = text.replace('\n', "\r\n");
    assert_eq!(Subtitles::parse(crlf.as_bytes()).unwrap(), utf8);
}

#[test]
fn lines_typeset_onto_the_picture_are_left_out_unless_kept() {
    let styles = [
        plain("Default"),
        style("Turned", "&H00FFFFFF", [0; 4], 10, 2),
    ];
    let text = script(
        &styles,
        &[
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\pos(320,50)}Sign",
            "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,{\\move(0,0,100,100)}Moving",
            "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\frz15}Tilted",
            "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\t(0,500,\\frx30)}Turning",
            // No turn: `\frz0`, and `\org` alone.
            "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,{\\frz0\\org(10,10)}Level",
            "Dialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,Banner;10,Scrolling",
            "Dialogue: 0,0:00:07.00,0:00:08.00,Turned,,0,0,0,,Turned style",
            "Dialogue: 0,0:00:08.00,0:00:09.00,Default,,0,0,0,,{\\an8}Spoken",
        ],
    );
    let subs = Subtitles::parse_ass(text.as_bytes()).unwrap();
    assert_eq!(texts(subs.cues()), ["Level", "Spoken"]);
    assert_eq!(subs, Subtitles::parse(text.as_bytes()).unwrap());

    let kept =
        Subtitles::parse_ass_with(text.as_bytes(), AssOptions::new().keep_typeset(true)).unwrap();
    assert_eq!(
        texts(kept.cues()),
        [
            "Sign",
            "Moving",
            "Tilted",
            "Turning",
            "Level",
            "Scrolling",
            "Turned style",
            "Spoken"
        ]
    );
    // Placed as their style says.
    assert_eq!(kept.cues()[0].placement, CuePlacement::default());
    assert_eq!(kept.cues()[7].placement.line, Some(CueLine::Number(0)));
}

#[test]
fn ssa_v4_reads_its_decimal_colors_and_alignment_numbers() {
    let text = "[Script Info]\n\
        ScriptType: v4.00\n\
        \n\
        [V4 Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, TertiaryColour, \
        BackColour, Bold, Italic, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
        MarginV, AlphaLevel, Encoding\n\
        Style: Default,Arial,20,16777215,65535,0,0,0,0,1,2,0,2,10,10,10,0,0\n\
        Style: Yellow,Arial,20,65535,65535,0,0,-1,0,1,2,0,6,10,10,10,0,0\n\
        Style: Mid,Arial,20,255,65535,0,0,0,-1,1,2,0,9,10,10,10,0,0\n\
        \n\
        [Events]\n\
        Format: Marked, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: Marked=0,0:00:01.00,0:00:02.00,Default,,0000,0000,0000,,Plain\n\
        Dialogue: Marked=0,0:00:02.00,0:00:03.00,Yellow,,0000,0000,0000,,Top bold\n\
        Dialogue: Marked=0,0:00:03.00,0:00:04.00,Mid,,0000,0000,0000,,Middle left\n\
        Dialogue: Marked=0,0:00:04.00,0:00:05.00,Default,,0000,0000,0000,,{\\a7}Top right\n";
    let subs = cues(text);
    assert_eq!(
        texts(&subs),
        ["Plain", "Top bold", "Middle left", "Top right"]
    );
    assert!(subs[0].spans.is_empty());
    assert_eq!(subs[0].placement, CuePlacement::default());
    // 65535: `0x00FFFF`, yellow; 6 is 2 (the middle) plus 4 (the top).
    assert_eq!(
        subs[1].spans,
        [(0..8, SpanStyle::new().bold().color(Color::rgb(255, 255, 0)))]
    );
    assert_eq!(
        subs[1].placement,
        CuePlacement::new().line(CueLine::Number(0))
    );
    // 255: red; 9 is 1 (the left) plus 8 (the middle).
    assert_eq!(
        subs[2].spans,
        [(0..11, SpanStyle::new().italic().color(red()))]
    );
    assert_eq!(
        subs[2].placement,
        CuePlacement::new()
            .line(CueLine::Percent(45.0))
            .align(CueAlign::Left)
    );
    // `\a7`: 3 (the right) plus 4 (the top).
    assert_eq!(
        subs[3].placement,
        CuePlacement::new()
            .line(CueLine::Number(0))
            .align(CueAlign::Right)
    );
}

#[test]
fn what_isnt_a_script_is_refused() {
    assert!(matches!(
        Subtitles::parse_ass(b"1\n00:00:01,000 --> 00:00:02,000\nSRT\n"),
        Err(SubtitleError::Invalid(_))
    ));
    assert!(Subtitles::parse_ass(b"").unwrap().is_empty());
    // A header and no events: nothing to show.
    assert!(
        Subtitles::parse(header(&[plain("Default")]).as_bytes())
            .unwrap()
            .is_empty()
    );
}

#[test]
fn a_matroska_block_reads_in_its_tracks_styles() {
    let (a, b) = (ms(1000), ms(2000));
    let private = header(&[
        plain("Default"),
        style("Top", "&H00FFFFFF", [0, -1, 0, 0], 0, 8),
    ]);
    let head = ass::Header::parse(private.as_bytes());

    let c = ass::block_cue(&head, "12,0,Top,,0,0,0,,Hello {\\b1}there", a, b).unwrap();
    assert_eq!((c.start, c.end), (a, b));
    assert_eq!(c.text, "Hello there");
    assert_eq!(
        c.spans,
        [
            (0..6, SpanStyle::new().italic()),
            (6..11, SpanStyle::new().italic().bold()),
        ]
    );
    assert_eq!(c.placement, CuePlacement::new().line(CueLine::Number(0)));

    // The text keeps its commas; a style the header doesn't have is its
    // `Default`.
    let c = ass::block_cue(&head, "13,0,Gone,,0,0,0,,One, two", a, b).unwrap();
    assert_eq!(c.text, "One, two");
    assert!(c.spans.is_empty());
    assert_eq!(c.placement, CuePlacement::default());

    // Typeset, empty, too short, never showing: none.
    assert!(ass::block_cue(&head, "14,0,Default,,0,0,0,,{\\pos(1,2)}Sign", a, b).is_none());
    assert!(ass::block_cue(&head, "15,0,Default,,0,0,0,,", a, b).is_none());
    assert!(ass::block_cue(&head, "16,0,Default,Hi", a, b).is_none());
    assert!(ass::block_cue(&head, "17,0,Default,,0,0,0,,Hi", b, a).is_none());

    // Without a header: the text, `\N` a line break, `\an7` the top left,
    // a drawing left out.
    let none = ass::Header::parse(b"");
    let c = ass::block_cue(
        &none,
        "0,0,Default,,0,0,0,,{\\an7\\i1}Hello\\Nworld{\\p1}m 0 0 l 9 9{\\p0}!",
        a,
        b,
    )
    .unwrap();
    assert_eq!(c.text, "Hello\nworld!");
    assert_eq!(
        c.spans,
        [
            (0..5, SpanStyle::new().italic()),
            (6..12, SpanStyle::new().italic())
        ]
    );
    assert_eq!(
        c.placement,
        CuePlacement::new()
            .line(CueLine::Number(0))
            .align(CueAlign::Left)
    );
}
