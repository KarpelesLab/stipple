//! ASS typeset over the picture: a script read (its events, styles and
//! times, what isn't one refused), its events drawn where `\pos` and
//! `\move` put them and scaled from `PlayRes` to the picture, a fade's
//! opacity at its start, middle and end, a border, a shadow and a turn,
//! lines moved apart, an event drawn again only while it changes, the
//! fonts looked for in order, the text given to screen readers; and, with
//! a video, a view drawing the script over its picture and the two kinds of
//! subtitles replacing each other.
//!
//! The text is drawn in a font built here: 'X' a square from a tenth to
//! seven tenths of its size across, and from the baseline up to seven
//! tenths, 0.8 of its size wide, with an ascent of 0.8 and a descent of
//! 0.2 of its size (which ASS sizes a font by: a style's size 100 is an em
//! of 100). So `{\an7\pos(100,50)}X` at size 100 fills 110..170 across
//! and 60..130 down.

use super::render::{Cache, Target, overlay};
use super::*;
use crate::geometry::PhysicalSize;
use crate::render::Pixmap;
use crate::render::font::cff_tests::ttf_with;
use std::sync::atomic::{AtomicUsize, Ordering};

const WHITE: [u8; 4] = [255, 255, 255, 255];
const RED: [u8; 4] = [255, 0, 0, 255];
const BLUE: [u8; 4] = [0, 0, 255, 255];

/// The test font, named `family`: a file of its own each call (faces are
/// cached by their size and first bytes, so it has a table of a length no
/// other test's font has).
fn font_file(family: &str) -> Vec<u8> {
    static N: AtomicUsize = AtomicUsize::new(1);
    let n = N.fetch_add(1, Ordering::Relaxed);
    ttf_with(family, ['X', 'Y'], vec![(b"tyst", vec![0; 3000 + n])])
}

/// A script `w`×`h` (`PlayRes`), its style `Default` in the font "Typeset
/// Test" at size 100, white (`\3c` red, `\4c` blue), no border or shadow,
/// at the top left (`\an7`) with no margins, and `events` (`Dialogue`
/// lines' fields after the layer: start, end, then the text).
fn script(w: u32, h: u32, events: &[(&str, &str, &str)]) -> AssSubtitles {
    let mut s = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: {w}\nPlayResY: {h}\n\
         ScaledBorderAndShadow: yes\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
         BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, \
         BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Typeset Test,100,&H00FFFFFF,&H000000FF,&H000000FF,&H00FF0000,\
         0,0,0,0,100,100,0,0,1,0,0,7,0,0,0,1\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
    );
    for (start, end, text) in events {
        s.push_str(&format!(
            "Dialogue: 0,{start},{end},Default,,0,0,0,,{text}\n"
        ));
    }
    AssSubtitles::parse(s.as_bytes())
        .unwrap()
        .font(font_file("Typeset Test"))
}

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// The events showing at `at` ms drawn for a `w`×`h` picture, laid on a
/// clear one.
fn picture(subs: &AssSubtitles, cache: &mut Cache, at: u64, w: u32, h: u32) -> Pixmap {
    let target = Target {
        size: PhysicalSize::new(w, h),
        video: None,
    };
    let images = overlay(&subs.script, &subs.fonts, ms(at), target, cache);
    let mut out = Pixmap::new(PhysicalSize::new(w, h));
    for image in &images {
        let (x0, y0) = (image.rect.min_x() as i64, image.rect.min_y() as i64);
        let size = image.pixmap.size();
        assert_eq!(
            (f64::from(size.width), f64::from(size.height)),
            (image.rect.width(), image.rect.height()),
            "an image is drawn pixel for pixel"
        );
        for y in 0..size.height {
            for x in 0..size.width {
                let (px, py) = (x0 + i64::from(x), y0 + i64::from(y));
                if px < 0 || py < 0 || px >= i64::from(w) || py >= i64::from(h) {
                    continue;
                }
                let s = image.pixmap.pixel(x, y).unwrap();
                let at = (py as usize * w as usize + px as usize) * 4;
                let d: [u8; 4] = out.as_bytes()[at..at + 4].try_into().unwrap();
                out.as_bytes_mut()[at..at + 4].copy_from_slice(&over(d, s));
            }
        }
    }
    out
}

/// `s` over `d`, straight alpha.
fn over(d: [u8; 4], s: [u8; 4]) -> [u8; 4] {
    let (sa, da) = (f64::from(s[3]) / 255.0, f64::from(d[3]) / 255.0);
    let oa = sa + da * (1.0 - sa);
    if oa <= 0.0 {
        return [0; 4];
    }
    let mut out = [0u8; 4];
    for c in 0..3 {
        out[c] = ((f64::from(s[c]) * sa + f64::from(d[c]) * da * (1.0 - sa)) / oa).round() as u8;
    }
    out[3] = (oa * 255.0).round() as u8;
    out
}

fn px(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
    p.pixel(x, y).unwrap()
}

/// Whether `\an7\pos(100,50)` at size 100 (or the same scaled) drew
/// there: inside the square, and clear around it.
fn drawn_at_100_50(p: &Pixmap) {
    assert_eq!(px(p, 140, 95), WHITE, "the square's middle");
    assert_eq!(px(p, 112, 62), WHITE, "near its top left corner, inside");
    assert_eq!(
        px(p, 167, 127),
        WHITE,
        "near its bottom right corner, inside"
    );
    assert_eq!(px(p, 105, 95)[3], 0, "left of it");
    assert_eq!(px(p, 175, 95)[3], 0, "right of it");
    assert_eq!(px(p, 140, 55)[3], 0, "above it");
    assert_eq!(px(p, 140, 135)[3], 0, "below the baseline");
}

#[test]
fn a_script_is_read_and_what_isnt_one_refused() {
    let subs = script(
        400,
        300,
        &[
            ("0:00:01.00", "0:00:02.50", "One"),
            ("0:00:00.00", "0:00:01.00", "Zero"),
            // Never shows.
            ("0:00:03.00", "0:00:03.00", "Empty"),
        ],
    );
    assert_eq!(subs.len(), 2);
    assert!(!subs.is_empty());
    let s = &subs.script;
    assert_eq!(s.header.play_res, (400.0, 300.0));
    // In order of their start.
    assert_eq!(s.events[0].text, "Zero");
    assert_eq!(s.events[1].start, ms(1000));
    assert_eq!(s.events[1].end, ms(2500));
    assert_eq!(s.active(ms(999)), [0]);
    assert_eq!(s.active(ms(1000)), [1], "an end isn't shown");
    assert!(s.active(ms(2500)).is_empty());

    // A comment, and a script giving no resolution: VSFilter's 384×288.
    let bare = "[Script Info]\nTitle: x\n\n[Events]\n\
                Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
                Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,note\n\
                Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,line\n";
    let subs = AssSubtitles::parse(bare.as_bytes()).unwrap();
    assert_eq!(subs.len(), 1);
    assert_eq!(subs.script.header.play_res, (384.0, 288.0));
    // The same in UTF-16 with a byte order mark.
    let utf16: Vec<u8> = [0xFF, 0xFE]
        .into_iter()
        .chain(bare.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    assert_eq!(AssSubtitles::parse(&utf16).unwrap().len(), 1);

    let srt = "1\n00:00:01,000 --> 00:00:02,000\nHi\n";
    assert!(matches!(
        AssSubtitles::parse(srt.as_bytes()),
        Err(SubtitleError::Invalid(_))
    ));
}

#[test]
fn times_read_as_ass_writes_them() {
    use super::script::time;
    assert_eq!(time("0:00:01.50"), Some(ms(1500)));
    assert_eq!(time("1:02:03.04"), Some(ms(3_723_040)));
    assert_eq!(time("0:00:01.5"), Some(ms(1500)));
    assert_eq!(time("0:00:01"), Some(ms(1000)));
    assert_eq!(time("0:00:01.x"), None);
    assert_eq!(time(""), None);
}

#[test]
fn an_event_is_drawn_where_pos_puts_it() {
    let subs = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\pos(100,50)}X")],
    );
    let p = picture(&subs, &mut Cache::default(), 1000, 400, 300);
    drawn_at_100_50(&p);
}

#[test]
fn the_script_is_scaled_from_play_res_to_the_picture() {
    // Half the resolution on a picture twice as large: the same pixels as
    // `\pos(100,50)` at size 100 on a picture of the script's size.
    let subs = script(
        200,
        150,
        &[("0:00:00.00", "0:00:02.00", r"{\pos(50,25)\fs50}X")],
    );
    let p = picture(&subs, &mut Cache::default(), 1000, 400, 300);
    drawn_at_100_50(&p);
}

#[test]
fn a_move_goes_from_its_start_to_its_end() {
    let subs = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\move(0,0,200,100)}X")],
    );
    let mut cache = Cache::default();
    // Halfway: at (100, 50).
    drawn_at_100_50(&picture(&subs, &mut cache, 1000, 400, 300));
    // At its start, at (0, 0): the square 10..70 across, 10..80 down.
    let start = picture(&subs, &mut cache, 0, 400, 300);
    assert_eq!(px(&start, 40, 45), WHITE);
    assert_eq!(px(&start, 140, 95)[3], 0);
}

#[test]
fn a_fade_comes_in_and_goes_out() {
    let subs = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\fad(500,500)\pos(100,50)}X")],
    );
    let mut cache = Cache::default();
    let alpha = |at| {
        px(
            &picture(&subs, &mut Cache::default(), at, 400, 300),
            140,
            95,
        )
    };
    assert_eq!(alpha(0)[3], 0, "clear at its start");
    let half_in = alpha(250);
    assert!((120..=136).contains(&half_in[3]), "{half_in:?}");
    assert_eq!(half_in[..3], [255, 255, 255], "its color kept");
    assert_eq!(alpha(1000), WHITE, "whole in its middle");
    let half_out = alpha(1750);
    assert!((120..=136).contains(&half_out[3]), "{half_out:?}");
    // From one cache: the middle drawn once.
    picture(&subs, &mut cache, 900, 400, 300);
    let drawn = cache.drawn;
    picture(&subs, &mut cache, 1000, 400, 300);
    assert_eq!(
        cache.drawn, drawn,
        "nothing changes between 500 and 1500 ms"
    );
}

#[test]
fn borders_and_shadows_are_drawn_in_their_colors() {
    // The square 110..170 × 60..130; its border 4 around it (red), its
    // shadow 8 right and down (blue), under both.
    let subs = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\pos(100,50)\bord4\shad8}X")],
    );
    let p = picture(&subs, &mut Cache::default(), 1000, 400, 300);
    assert_eq!(px(&p, 140, 95), WHITE);
    assert_eq!(px(&p, 107, 95), RED, "the border, left of the square");
    assert_eq!(px(&p, 140, 57), RED, "and above it");
    assert_eq!(px(&p, 177, 136), BLUE, "the shadow, past the border");
    assert_eq!(px(&p, 100, 95)[3], 0, "past the border");
}

#[test]
fn frz_turns_counterclockwise_about_the_alignment_point() {
    // Centred on (200, 150): the square 170..230 × 110..180, turned a
    // quarter counterclockwise about (200, 150), is 160..230 × 120..180.
    let subs = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\an5\pos(200,150)\frz90}X")],
    );
    let p = picture(&subs, &mut Cache::default(), 1000, 400, 300);
    assert_eq!(px(&p, 165, 150), WHITE, "left of where it stood");
    assert_eq!(px(&p, 200, 115)[3], 0, "its top before the turn");
    // Clockwise, it would be 170..240 × 120..180.
    assert_eq!(px(&p, 235, 150)[3], 0);

    let upright = script(
        400,
        300,
        &[("0:00:00.00", "0:00:02.00", r"{\an5\pos(200,150)}X")],
    );
    let p = picture(&upright, &mut Cache::default(), 1000, 400, 300);
    assert_eq!(px(&p, 200, 115), WHITE);
    assert_eq!(px(&p, 165, 150)[3], 0);
}

#[test]
fn lines_showing_together_are_moved_apart() {
    // Bottom centre (`\an2`), no margins: the first at the bottom (its
    // square 170..230 × 210..280), the second, starting later, above it
    // (110..180 down).
    let subs = script(
        400,
        300,
        &[
            ("0:00:00.00", "0:00:02.00", r"{\an2}X"),
            ("0:00:01.00", "0:00:03.00", r"{\an2}X"),
        ],
    );
    let mut cache = Cache::default();
    let one = picture(&subs, &mut cache, 500, 400, 300);
    assert_eq!(px(&one, 200, 245), WHITE);
    assert_eq!(px(&one, 200, 145)[3], 0);
    let both = picture(&subs, &mut cache, 1500, 400, 300);
    assert_eq!(px(&both, 200, 245), WHITE);
    assert_eq!(px(&both, 200, 145), WHITE);
    // The first gone, the second goes down to the bottom.
    let last = picture(&subs, &mut cache, 2500, 400, 300);
    assert_eq!(px(&last, 200, 245), WHITE);
    assert_eq!(px(&last, 200, 145)[3], 0);
}

#[test]
fn an_event_is_drawn_again_only_while_it_changes() {
    let subs = script(
        400,
        300,
        &[
            ("0:00:00.00", "0:00:02.00", r"{\pos(100,50)}X"),
            ("0:00:00.00", "0:00:02.00", r"{\move(0,200,200,200)}Y"),
            ("0:00:00.00", "0:00:02.00", r"{\fad(100,100)\pos(300,50)}X"),
        ],
    );
    let mut cache = Cache::default();
    let target = Target {
        size: PhysicalSize::new(400, 300),
        video: None,
    };
    let first = overlay(&subs.script, &subs.fonts, ms(500), target, &mut cache);
    assert_eq!(first.len(), 3);
    assert_eq!(cache.drawn, 3);
    // The same frame painted again (another area of the view): nothing.
    overlay(&subs.script, &subs.fonts, ms(500), target, &mut cache);
    assert_eq!(cache.drawn, 3);
    // Later: the move again, the others as they were.
    let later = overlay(&subs.script, &subs.fonts, ms(600), target, &mut cache);
    assert_eq!(cache.drawn, 4);
    assert!(Arc::ptr_eq(&first[0].pixmap, &later[0].pixmap), "static");
    assert!(!Arc::ptr_eq(&first[1].pixmap, &later[1].pixmap), "moving");
    assert!(
        Arc::ptr_eq(&first[2].pixmap, &later[2].pixmap),
        "between its fades"
    );
    // A picture of another size: drawn for it.
    let target = Target {
        size: PhysicalSize::new(800, 600),
        video: None,
    };
    overlay(&subs.script, &subs.fonts, ms(600), target, &mut cache);
    assert_eq!(cache.drawn, 7);
}

#[test]
fn fonts_are_those_given_then_the_systems_then_the_default() {
    use super::fonts::{Given, names, resolve};
    use crate::render::{Font, FontStyle};

    let given_file = font_file("Typeset Given");
    assert_eq!(names(&given_file), ["typeset given"]);
    assert!(names(b"not a font").is_empty());
    let given = vec![Given::new(given_file).unwrap()];
    let from_system = Font::from_bytes(font_file("Typeset System")).unwrap();
    let fallback = Font::from_bytes(font_file("Typeset Fallback")).unwrap();
    // The system has both names; the default is the fallback.
    let system = |name: &str, _: FontStyle| {
        matches!(name, "Typeset Given" | "Typeset Other").then(|| from_system.clone())
    };
    let family = |name: &str| {
        resolve(name, FontStyle::NORMAL, &given, system, Some(&fallback))
            .and_then(|f| f.family_name().map(str::to_string))
    };
    assert_eq!(family("Typeset Given").as_deref(), Some("Typeset Given"));
    assert_eq!(
        family("typeset GIVEN").as_deref(),
        Some("Typeset Given"),
        "case aside"
    );
    assert_eq!(family("Typeset Other").as_deref(), Some("Typeset System"));
    assert_eq!(family("Nowhere").as_deref(), Some("Typeset Fallback"));
    assert!(resolve("Nowhere", FontStyle::NORMAL, &[], system, None).is_none());
}

#[test]
fn the_events_text_is_given_to_screen_readers() {
    let subs = script(
        400,
        300,
        &[
            ("0:00:00.00", "0:00:02.00", r"Hello\Nworld"),
            // A drawing says nothing.
            ("0:00:00.00", "0:00:02.00", r"{\p1}m 0 0 l 10 0 10 10"),
            // A sign drawn in two layers is read once.
            ("0:00:01.00", "0:00:03.00", r"{\pos(10,10)\bord3}Sign\hhere"),
            ("0:00:01.00", "0:00:03.00", r"{\pos(10,10)}Sign\hhere"),
        ],
    );
    assert_eq!(subs.spoken_at(ms(500)), "Hello world");
    assert_eq!(subs.spoken_at(ms(1500)), "Hello world\nSign here");
    assert_eq!(subs.spoken_at(ms(2500)), "Sign here");
    assert_eq!(subs.spoken_at(ms(5000)), "");
}

#[cfg(all(feature = "video", not(target_arch = "wasm32")))]
mod with_a_video {
    use super::*;
    use crate::App;
    use crate::core::{Cx, Role};
    use crate::geometry::Size;
    use crate::video::{Cue, Subtitles, VideoOptions, VideoStatus, VideoView};
    use std::time::Instant;

    const MPEG2: &[u8] = include_bytes!("../testdata/bars-mpeg2.mkv");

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

    /// The view of `video` at 320×240, drawn in software, and its tree's
    /// alerts.
    fn render(video: &Video) -> (Pixmap, Vec<String>) {
        let mut app = App::new(video.clone(), |v: &Video, cx: &mut Cx<Video>| {
            VideoView::new(v).view(cx)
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

    #[test]
    fn a_video_view_draws_the_script_over_the_picture() {
        let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
        first_frame(&video);
        let (bare, alerts) = render(&video);
        assert!(alerts.is_empty());

        // The script as large as the frame: a square in its top left
        // quarter, whatever the frame's size.
        let frame = video.frame().unwrap().image.size();
        let (fw, fh) = (frame.width, frame.height);
        let size = fh / 2;
        let subs = script(
            fw,
            fh,
            &[(
                "0:00:00.00",
                "0:01:00.00",
                &format!(r"{{\pos(0,0)\fs{size}}}X"),
            )],
        );
        video.set_ass_subtitles(Some(subs));
        assert!(video.ass_subtitles().is_some());
        let (shown, alerts) = render(&video);
        assert_eq!(alerts, ["X"]);

        // Where the frame is in the view (letterboxed), in the rendering's
        // pixels, and where the square's middle is in it: 0.4 of its size
        // across, 0.45 down.
        let (vw, vh) = (
            f64::from(shown.size().width),
            f64::from(shown.size().height),
        );
        let s = (vw / f64::from(fw)).min(vh / f64::from(fh));
        let (left, top) = (
            (vw - f64::from(fw) * s) / 2.0,
            (vh - f64::from(fh) * s) / 2.0,
        );
        let (x, y) = (
            (left + 0.4 * f64::from(size) * s) as u32,
            (top + 0.45 * f64::from(size) * s) as u32,
        );
        assert_eq!(shown.pixel(x, y), Some(WHITE), "the square over the frame");
        // Near the frame's bottom right corner: past the square.
        let (x, y) = (
            (left + f64::from(fw) * s * 0.9) as u32,
            (top + f64::from(fh) * s * 0.9) as u32,
        );
        assert_eq!(shown.pixel(x, y), bare.pixel(x, y), "the picture alone");

        // Cues in its place, and the script in theirs.
        video.set_subtitles(Some(Subtitles::from_cues([Cue::new(
            ms(0),
            ms(60_000),
            "cue",
        )])));
        assert!(video.ass_subtitles().is_none());
        let (_, alerts) = render(&video);
        assert_eq!(alerts, ["cue"]);
        video.set_ass_subtitles(Some(script(fw, fh, &[])));
        assert!(video.subtitles().is_none());
        video.set_ass_subtitles(None);
        assert!(video.ass_subtitles().is_none());
        let (hidden, alerts) = render(&video);
        assert!(alerts.is_empty());
        assert_eq!(hidden.pixel(x, y), bare.pixel(x, y));
    }
}
