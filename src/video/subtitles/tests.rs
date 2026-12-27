//! Subtitles: SRT and WebVTT read (tags, line breaks, settings, overlapping
//! cues, a byte order mark, CRLF, UTF-16), the cues active at a time, the
//! cue bodies a video file's tracks carry, and a `video_view` drawing the
//! cue showing (in software) and naming it for screen readers. ASS and SSA
//! are checked in `ass_tests.rs`.

use super::*;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The starts of the cues showing at `t` ms.
fn starts_at(subs: &Subtitles, t: u64) -> Vec<Duration> {
    subs.active_at(ms(t)).iter().map(|c| c.start).collect()
}

#[test]
fn the_cues_showing_are_found_in_order_of_their_start() {
    // Given out of order; one long cue over two short ones.
    let subs = Subtitles::from_cues([
        Cue::new(ms(3000), ms(4000), "c"),
        Cue::new(ms(0), ms(10_000), "a"),
        Cue::new(ms(1000), ms(2000), "b"),
    ]);
    let texts: Vec<&str> = subs.cues().iter().map(|c| c.text.as_str()).collect();
    assert_eq!(texts, ["a", "b", "c"]);
    assert_eq!(starts_at(&subs, 0), [ms(0)]);
    assert_eq!(starts_at(&subs, 1500), [ms(0), ms(1000)]);
    // An end isn't shown.
    assert_eq!(starts_at(&subs, 2000), [ms(0)]);
    assert_eq!(starts_at(&subs, 3500), [ms(0), ms(3000)]);
    assert_eq!(starts_at(&subs, 5000), [ms(0)]);
    assert!(subs.active_at(ms(10_000)).is_empty());
    assert!(Subtitles::default().active_at(ms(0)).is_empty());
}

#[test]
fn a_cue_is_active_from_its_start_until_its_end() {
    let cue = Cue::new(ms(1000), ms(2000), "x");
    assert!(!cue.is_active_at(ms(999)));
    assert!(cue.is_active_at(ms(1000)));
    assert!(cue.is_active_at(ms(1999)));
    assert!(!cue.is_active_at(ms(2000)));
}

#[cfg(not(feature = "subtitles"))]
#[test]
fn without_the_feature_parsing_says_so() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nHi\n";
    assert!(matches!(
        Subtitles::parse(srt.as_bytes()),
        Err(SubtitleError::Unsupported(_))
    ));
}

#[cfg(feature = "subtitles")]
mod parsing {
    use super::*;
    use crate::render::{Decoration, UnderlineStyle};

    /// A byte order mark, CRLF, tags, a line break, a cue overlapping the
    /// first, and an ASS position tag.
    const SRT: &str = "\u{feff}1\r\n\
        00:00:01,000 --> 00:00:04,000\r\n\
        <i>Hello</i> <b>there</b>,\r\n\
        second line\r\n\
        \r\n\
        2\r\n\
        00:00:03,000 --> 00:00:05,500\r\n\
        {\\an8}<font color=\"#ff0000\">Red</font> on <u>top</u>\r\n\
        \r\n";

    const VTT: &str = "WEBVTT - with a header\n\
        \n\
        NOTE a comment, not a cue\n\
        \n\
        intro\n\
        00:00:00.500 --> 00:00:02.000 line:10% position:5% align:start\n\
        <v Alice>Hi <c.yellow>you</c></v> &amp; me\n\
        \n\
        00:01.000 --> 00:03.000\n\
        Overlapping <u>one</u>\n\
        and a second line\n\
        \n\
        00:00:02.500 --> 00:00:04.000 line:-2 size:50% align:end\n\
        <i>Last</i>\n";

    #[test]
    fn srt_reads_tags_line_breaks_a_bom_and_crlf() {
        let subs = Subtitles::parse(SRT.as_bytes()).unwrap();
        assert_eq!(subs, Subtitles::parse_srt(SRT.as_bytes()).unwrap());
        assert_eq!(subs.len(), 2);

        let c = &subs.cues()[0];
        assert_eq!((c.start, c.end), (ms(1000), ms(4000)));
        assert_eq!(c.text, "Hello there,\nsecond line");
        assert_eq!(
            c.spans,
            [
                (0..5, SpanStyle::new().italic()),
                (6..11, SpanStyle::new().bold()),
            ]
        );
        assert_eq!(c.placement, CuePlacement::default());

        let c = &subs.cues()[1];
        assert_eq!((c.start, c.end), (ms(3000), ms(5500)));
        assert_eq!(c.text, "Red on top");
        assert_eq!(
            c.spans,
            [
                (0..3, SpanStyle::new().color(Color::rgb(255, 0, 0))),
                (
                    7..10,
                    SpanStyle::new().decorate(Decoration::NONE.underline(UnderlineStyle::Single))
                ),
            ]
        );
        // `{\an8}`: the top line, centred.
        assert_eq!(c.placement.line, Some(CueLine::Number(0)));
        assert_eq!(c.placement.align, CueAlign::Center);

        // They overlap from 3 to 4 s.
        assert_eq!(starts_at(&subs, 3500), [ms(1000), ms(3000)]);
        assert_eq!(starts_at(&subs, 4000), [ms(3000)]);
    }

    #[test]
    fn srt_in_utf16_reads_the_same() {
        let mut bytes = vec![0xFF, 0xFE];
        for unit in SRT.trim_start_matches('\u{feff}').encode_utf16() {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        let subs = Subtitles::parse(&bytes).unwrap();
        assert_eq!(subs.cues()[0].text, "Hello there,\nsecond line");
        assert_eq!(subs.cues()[1].text, "Red on top");
    }

    #[test]
    fn webvtt_reads_voices_classes_entities_and_cue_settings() {
        let subs = Subtitles::parse(VTT.as_bytes()).unwrap();
        assert_eq!(subs, Subtitles::parse_webvtt(VTT.as_bytes()).unwrap());
        assert_eq!(subs.len(), 3, "the note isn't a cue");

        let c = &subs.cues()[0];
        assert_eq!((c.start, c.end), (ms(500), ms(2000)));
        assert_eq!(c.text, "Hi you & me");
        assert_eq!(
            c.spans,
            [(3..6, SpanStyle::new().color(Color::rgb(255, 255, 0)))]
        );
        assert_eq!(
            c.placement,
            CuePlacement::new()
                .line(CueLine::Percent(10.0))
                .position(5.0)
                .align(CueAlign::Start)
        );

        let c = &subs.cues()[1];
        assert_eq!((c.start, c.end), (ms(1000), ms(3000)));
        assert_eq!(c.text, "Overlapping one\nand a second line");
        assert_eq!(
            c.spans,
            [(12..15, SpanStyle::new().underline(UnderlineStyle::Single))]
        );
        assert_eq!(c.placement, CuePlacement::default(), "no settings");

        let c = &subs.cues()[2];
        assert_eq!(c.text, "Last");
        assert_eq!(c.spans, [(0..4, SpanStyle::new().italic())]);
        assert_eq!(
            c.placement,
            CuePlacement::new()
                .line(CueLine::Number(-2))
                .size(50.0)
                .align(CueAlign::End)
        );

        assert!(subs.active_at(ms(0)).is_empty());
        assert_eq!(starts_at(&subs, 1500), [ms(500), ms(1000)]);
        assert_eq!(starts_at(&subs, 2000), [ms(1000)]);
        assert_eq!(starts_at(&subs, 2700), [ms(1000), ms(2500)]);
        assert_eq!(starts_at(&subs, 3000), [ms(2500)]);
        assert!(subs.active_at(ms(4000)).is_empty());
    }

    #[test]
    fn webvtt_with_crlf_and_a_bom_reads_the_same() {
        let crlf = format!("\u{feff}{}", VTT.replace('\n', "\r\n"));
        let a = Subtitles::parse(crlf.as_bytes()).unwrap();
        let b = Subtitles::parse(VTT.as_bytes()).unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn a_cue_line_left_without_align_is_centred() {
        let vtt = "WEBVTT\n\n00:01.000 --> 00:02.000 line:0\nTop\n";
        let subs = Subtitles::parse(vtt.as_bytes()).unwrap();
        let p = subs.cues()[0].placement;
        assert_eq!(p.line, Some(CueLine::Number(0)));
        assert_eq!(p.align, CueAlign::Center);
    }

    #[test]
    fn what_isnt_subtitles_is_refused_and_nothing_is_none() {
        assert!(matches!(
            Subtitles::parse(b"\x00\x01binary, not a cue in sight"),
            Err(SubtitleError::Invalid(_))
        ));
        assert!(matches!(
            Subtitles::parse_webvtt(b"1\n00:00:01,000 --> 00:00:02,000\nSRT\n"),
            Err(SubtitleError::Invalid(_))
        ));
        assert!(Subtitles::parse(b"").unwrap().is_empty());
        assert!(Subtitles::parse(b"WEBVTT\n").unwrap().is_empty());
    }

    #[test]
    fn the_bodies_a_video_file_carries_read_as_cues() {
        let (a, b) = (ms(1000), ms(2000));
        // Matroska SRT: the text with its tags, no timing.
        let c = parse::srt_cue("<i>Hi</i>\r\nthere", a, b).unwrap();
        assert_eq!((c.start, c.end), (a, b));
        assert_eq!(c.text, "Hi\nthere");
        assert_eq!(c.spans, [(0..2, SpanStyle::new().italic())]);
        // WebVTT's, with settings.
        let c = parse::webvtt_cue("<b>Bold</b>", "line:0 align:left", a, b).unwrap();
        assert_eq!(c.text, "Bold");
        assert_eq!(c.spans, [(0..4, SpanStyle::new().bold())]);
        assert_eq!(c.placement.line, Some(CueLine::Number(0)));
        assert_eq!(c.placement.align, CueAlign::Left);
    }
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod in_files {
    use super::*;
    use crate::App;
    use crate::core::{Cx, Role};
    use crate::geometry::Size;
    use crate::render::{Pixmap, UnderlineStyle};
    use crate::video::{VideoOptions, VideoStatus, VideoView};
    use std::time::Instant;

    const MPEG2: &[u8] = include_bytes!("../testdata/bars-mpeg2.mkv");

    /// A `tx3g` sample: the text's length, the text, a `styl` box.
    fn tx3g_sample(text: &str, styles: &[(u16, u16, u8)]) -> Vec<u8> {
        let mut out = (text.len() as u16).to_be_bytes().to_vec();
        out.extend_from_slice(text.as_bytes());
        let mut styl = (styles.len() as u16).to_be_bytes().to_vec();
        for &(first, last, face) in styles {
            styl.extend_from_slice(&first.to_be_bytes());
            styl.extend_from_slice(&last.to_be_bytes());
            styl.extend_from_slice(&1u16.to_be_bytes()); // font
            styl.push(face);
            styl.push(18); // size
            styl.extend_from_slice(&[255, 255, 255, 255]);
        }
        out.extend_from_slice(&(8 + styl.len() as u32).to_be_bytes());
        out.extend_from_slice(b"styl");
        out.extend_from_slice(&styl);
        out
    }

    #[test]
    fn a_timed_text_sample_reads_with_its_styles() {
        // Style records count characters: "é" is two bytes.
        let sample = tx3g_sample("Hé\r\nthere", &[(0, 2, 1), (4, 9, 2 | 4)]);
        let c = file::tx3g(&sample, ms(0), ms(1000)).unwrap();
        assert_eq!(c.text, "Hé\nthere");
        assert_eq!(
            c.spans,
            [
                (0..3, SpanStyle::new().bold()),
                (
                    4..9,
                    SpanStyle::new().italic().underline(UnderlineStyle::Single)
                ),
            ]
        );
        // An empty sample is a gap.
        assert!(file::tx3g(&[0, 0], ms(0), ms(1000)).is_none());
    }

    /// Wait (up to two minutes) for `video`'s first frame.
    fn first_frame(video: &Video) {
        let start = Instant::now();
        while video.frame().is_none() {
            if let VideoStatus::Failed(e) = video.status() {
                panic!("the clip failed: {e}");
            }
            assert!(start.elapsed() < Duration::from_secs(120), "no frame");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    struct Player {
        video: Video,
        look: SubtitleLook,
    }

    /// The view of `video` at 320×240, drawn in software, and its tree's
    /// alerts.
    fn render(video: &Video, look: &SubtitleLook) -> (Pixmap, Vec<String>) {
        let state = Player {
            video: video.clone(),
            look: look.clone(),
        };
        let mut app = App::new(state, |s: &Player, cx: &mut Cx<Player>| {
            VideoView::new(&s.video)
                .subtitle_look(s.look.clone())
                .view(cx)
        })
        .no_font()
        .logical_size(Size::new(320.0, 240.0));
        let (pixmap, _) = app.render_frame();
        let alerts = app
            .accessibility_tree()
            .expect("a tree")
            .descendants()
            .into_iter()
            .filter(|n| n.role == Role::Alert)
            .map(|n| n.name.clone())
            .collect();
        (pixmap, alerts)
    }

    /// Pixels differing between `a` and `b` in rows `rows`.
    fn differing(a: &Pixmap, b: &Pixmap, rows: std::ops::Range<u32>) -> usize {
        let width = a.size().width;
        rows.flat_map(|y| (0..width).map(move |x| (x, y)))
            .filter(|&(x, y)| a.pixel(x, y) != b.pixel(x, y))
            .count()
    }

    #[test]
    fn a_video_view_draws_the_cue_showing_and_names_it_for_screen_readers() {
        let Some(font) = Font::system_default() else {
            eprintln!("skipping: no system font found");
            return;
        };
        let look = SubtitleLook::new().font(font);
        let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
        first_frame(&video);
        assert_eq!(video.position(), Duration::ZERO);

        let (bare, alerts) = render(&video, &look);
        assert!(alerts.is_empty(), "no subtitles, no alert: {alerts:?}");

        let subs = Subtitles::from_cues([
            Cue::new(ms(0), ms(1000), "Hello, subtitles"),
            Cue::new(ms(5000), ms(6000), "Later"),
        ]);
        video.set_subtitles(Some(subs.clone()));
        assert_eq!(video.subtitles(), Some(subs));
        assert_eq!(video.active_cues().len(), 1);
        let (shown, alerts) = render(&video, &look);
        let size = shown.size();
        assert_eq!(size, bare.size());
        let lower = size.height * 2 / 3..size.height;
        assert!(
            differing(&bare, &shown, lower) > 50,
            "the cue is drawn in the lower part"
        );
        assert_eq!(
            differing(&bare, &shown, 0..size.height / 2),
            0,
            "and nothing above"
        );
        assert_eq!(alerts, ["Hello, subtitles"]);

        // An outline and no box draws otherwise, in the same place.
        let outlined = look.clone().background(None).outline(Some(Color::BLACK));
        let (other, _) = render(&video, &outlined);
        assert!(differing(&shown, &other, size.height * 2 / 3..size.height) > 0);

        // Turned off: the picture alone again.
        video.set_subtitles(None);
        assert!(video.active_cues().is_empty());
        let (hidden, alerts) = render(&video, &look);
        assert_eq!(differing(&bare, &hidden, 0..size.height), 0);
        assert!(alerts.is_empty());
    }

    #[test]
    fn the_paint_asks_for_a_rebuild_once_when_the_cues_change() {
        let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
        let shared = video.shared();
        assert_eq!(for_tree(shared, ms(0)), "");
        assert!(!for_paint(shared, ms(0)).1);

        video.set_subtitles(Some(Subtitles::from_cues([
            Cue::new(ms(0), ms(1000), "One\ntwo"),
            Cue::new(ms(500), ms(1500), "Three"),
        ])));
        let (showing, stale) = for_paint(shared, ms(0));
        assert_eq!(showing.map(|(_, cues)| cues), Some(vec![0]));
        assert!(stale, "the tree has no cue yet");
        assert!(!for_paint(shared, ms(0)).1, "asked once");
        assert_eq!(for_tree(shared, ms(0)), "One two");
        assert!(!for_paint(shared, ms(10)).1, "the same cue");
        assert!(for_paint(shared, ms(600)).1, "another one came");
        assert_eq!(for_tree(shared, ms(600)), "One two\nThree");
        assert!(for_paint(shared, ms(2000)).1, "they went");
    }

    /// `bars-mpeg2-ass.mkv`: the MPEG-2 clip with an ASS track of two
    /// signs placed with `\pos` and a line of dialogue, "Hello", from 0 to
    /// 1 s (see `video::typeset`'s tests, which typeset it).
    const SIGNS: &[u8] = include_bytes!("../testdata/bars-mpeg2-ass.mkv");

    #[test]
    fn a_matroska_files_ass_track_reads_as_cues() {
        let video = Video::open(SIGNS, VideoOptions::new()).unwrap();
        let tracks = video.subtitle_tracks();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].codec, "ass");
        assert_eq!(tracks[0].typeset, cfg!(feature = "ass"));
        // Typeset by default with the `ass` feature: read as cues here.
        #[cfg(feature = "ass")]
        video.set_typeset_tracks(false);
        video.set_subtitle_track(Some(0)).unwrap();
        assert_eq!(video.subtitle_track(), Some(0));
        // Read on a thread of its own.
        let start = Instant::now();
        let subs = loop {
            if let Some(subs) = video.subtitles().filter(|s| !s.is_empty()) {
                break subs;
            }
            assert!(start.elapsed() < Duration::from_secs(120), "no cue");
            std::thread::sleep(Duration::from_millis(5));
        };
        // The signs, placed on the picture, left out.
        let texts: Vec<&str> = subs.cues().iter().map(|c| c.text.as_str()).collect();
        assert_eq!(texts, ["Hello"]);
        assert_eq!(
            (subs.cues()[0].start, subs.cues()[0].end),
            (ms(0), ms(1000))
        );
        video.set_subtitle_track(None).unwrap();
        assert_eq!(video.subtitle_track(), None);
        assert_eq!(video.subtitles(), None);
    }

    #[test]
    fn a_file_without_subtitle_tracks_lists_none() {
        let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
        assert!(video.subtitle_tracks().is_empty());
        assert!(matches!(
            video.set_subtitle_track(Some(0)),
            Err(VideoError::Unsupported(_))
        ));
        assert_eq!(video.subtitle_track(), None);
        video.set_subtitle_track(None).unwrap();
        assert_eq!(video.subtitles(), None);
    }
}
