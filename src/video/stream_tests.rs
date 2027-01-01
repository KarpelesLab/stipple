//! Streams the app feeds ([`Video::open_stream`]): the committed fragmented
//! MP4 clips cut here, as a stream's server has them, into an init segment
//! (everything before the first `moof`) and media segments (each `moof`
//! with the `mdat` after it, starting at its `tfdt`), and fed through a
//! [`VideoFeed`].
//!
//! The clips are the `bars-*` and `tones-*` ones (see `tests.rs` and
//! `sound_tests.rs`), remuxed by ffmpeg into fragmented MP4 a fragment per
//! GOP (`-movflags +frag_keyframe+empty_moov+default_base_moof`):
//! `bars-mpeg2-frag.mp4` (MPEG-2 in MP4, which decodes in software
//! everywhere; three segments from 0, 0.4 and 0.8 s, its frames shown from
//! 0.1 s, a B-frame later), `bars-mpeg2-small-frag.mp4` (the same,
//! re-encoded at 80×60: another rendition, segment for segment),
//! `tones-pcm-frag.mp4` (the PCM sound alone, from 0, 0.508 and 0.996 s)
//! and `bars-h264-frag.mp4`; `bars-av1.mp4` and `tones-aac-frag.mp4` were
//! fragmented already.
//!
//! The MPEG-TS segments are HLS's, as ffmpeg's `hls` muxer cuts them (at
//! the GOPs, from 0 and 0.5 s; their times start at 1.4 s, as ffmpeg's
//! MPEG-TS does):
//!
//! ```text
//! ffmpeg -i tones-aac.mp4 -c copy -f hls -hls_time 0.5 -hls_playlist_type vod \
//!     -hls_segment_filename 'tones-aac-%d.ts' tones.m3u8
//! ffmpeg -i bars-hevc.mp4 -c copy -f hls -hls_time 0.5 -hls_playlist_type vod \
//!     -hls_segment_filename 'bars-hevc-%d.ts' hevc.m3u8
//! ```
//!
//! `tones-aac-*.ts` carry `tones-aac.mp4`'s H.264 (its SPS and PPS before
//! each IDR picture, an access unit delimiter before each picture, as the
//! muxer writes them) and its AAC in ADTS; `bars-hevc-*.ts` the HEVC alone
//! (its VPS, SPS, PPS and the encoder's SEI before each IRAP picture).
//! `tones-aac-1-bare.ts` is `tones-aac-1.ts` with its SPS and PPS
//! overwritten in place by filler data (NAL type 12) of their length: a
//! segment that has no parameter sets of its own.
//!
//! The other codecs in MPEG-TS, cut the same way where there are
//! segments (`bars-mpeg2-*.ts` from 0, 0.4 and 0.8 s, as the fragmented
//! clip's; `tones-mp3-*.ts` from 0 and 0.5 s):
//!
//! ```text
//! ffmpeg -i bars-mpeg2.mkv -i tones-aac.mp4 -map 0:v -map 1:a -c copy -f hls \
//!     -hls_time 0.4 -hls_playlist_type vod -hls_segment_filename 'bars-mpeg2-%d.ts' big.m3u8
//! ffmpeg -i bars-mpeg2-small-frag.mp4 -i tones-aac.mp4 -map 0:v -map 1:a -c copy -f hls \
//!     -hls_time 0.4 -hls_playlist_type vod -hls_segment_filename 'bars-mpeg2-small-%d.ts' small.m3u8
//! ffmpeg -i tones-mp3.mp4 -c copy -f hls -hls_time 0.5 -hls_playlist_type vod \
//!     -hls_segment_filename 'tones-mp3-%d.ts' mp3.m3u8
//! ffmpeg -i bars-mpeg2.mkv -i tones-aac.mp4 -map 0:v -map 1:a -c:v copy \
//!     -c:a ac3 -ar 48000 -b:a 64k -f mpegts bars-mpeg2-ac3.ts
//! ffmpeg -i tones-aac.mp4 -vn -t 0.5 -c:a eac3 -ar 48000 -b:a 64k -f mpegts tones-eac3.ts
//! ```
//!
//! HLS's packed audio is built here from elementary streams, an ID3 tag
//! with the timestamp put before them ([`packed`]):
//!
//! ```text
//! ffmpeg -i tones-aac.mp4 -vn -c copy -f adts tones-aac.aac
//! ffmpeg -i tones-mp3.mp4 -vn -c copy -write_xing 0 -id3v2_version 0 -f mp3 tones-mp3.mp3
//! ffmpeg -i bars-mpeg2-ac3.ts -vn -c copy -frames:a 8 -f ac3 tones-ac3.ac3
//! ffmpeg -i tones-eac3.ts -c copy -frames:a 8 -f eac3 tones-eac3.ec3
//! ffmpeg -i tones-aac.mp4 -vn -c:a aac -aac_pce 1 -b:a 24k -f adts tones-aac-pce.aac
//! ```
//!
//! The last has its channels in a program config element, in its first
//! frame only (as ffmpeg's ADTS muxer writes one). `bars-mpeg2.mp4` is the
//! MPEG-2 clip in a whole MP4 file (`ffmpeg -i bars-mpeg2.mkv -c copy
//! bars-mpeg2.mp4`).
//!
//! Every test here is on trial (`#[ignore]`d, so the steps that run all of
//! `video::` skip them): CI's on-trial steps run them with `--ignored`
//! until they have passed on the runners.

use super::mp4box;
use super::stream::audio;
use super::stream::ts::{self, TsFeed, Want};
use super::stream::{FeedBackend, NeedFn, Timeline, covered, intersect, merge, run_end, wanted};
use super::*;
use crate::audio::Audio;
use crate::geometry::{Rect, ScaleFactor, Size};
use crate::render::{Color, Pixmap, Scene, SoftwareRenderer};
use oxideav_core::{MediaType, Packet, StreamInfo};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

const MPEG2: &[u8] = include_bytes!("testdata/bars-mpeg2-frag.mp4");
const MPEG2_SMALL: &[u8] = include_bytes!("testdata/bars-mpeg2-small-frag.mp4");
const PCM: &[u8] = include_bytes!("testdata/tones-pcm-frag.mp4");

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const LIME: [u8; 3] = [0, 255, 0];
const YELLOW: [u8; 3] = [255, 255, 0];

/// The offline mixer's rate.
const RATE: u32 = 48_000;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// A fragmented MP4 as a server has it.
struct Cut {
    init: Vec<u8>,
    /// Where each starts (its first sample's decode time), and its bytes.
    segments: Vec<(Duration, Vec<u8>)>,
}

/// Cut `file` into its init segment and its media segments, finding the
/// `moof` and `mdat` boxes.
fn cut(file: &[u8]) -> Cut {
    let boxes: Vec<_> = mp4box::boxes(file).collect();
    let first = boxes
        .iter()
        .position(|b| &b.kind == b"moof")
        .expect("a fragmented MP4");
    let init = file[..boxes[first].start].to_vec();
    let tracks = mp4box::init_tracks(&init).expect("an init segment");
    let track = &tracks[0];
    let mut segments = Vec::new();
    let mut i = first;
    while i < boxes.len() {
        if &boxes[i].kind != b"moof" {
            i += 1;
            continue;
        }
        let mdat = (i + 1..boxes.len())
            .find(|&j| &boxes[j].kind == b"mdat")
            .expect("an mdat after the moof");
        let end = boxes[mdat].body_start + boxes[mdat].body.len();
        let bytes = file[boxes[i].start..end].to_vec();
        let ticks = mp4box::decode_time(&bytes, track.id).expect("a tfdt");
        let at = Duration::from_nanos(
            (u128::from(ticks) * 1_000_000_000 / u128::from(track.timescale)) as u64,
        );
        segments.push((at, bytes));
        i = mdat + 1;
    }
    Cut { init, segments }
}

/// How long a test waits for another thread: only a test that would hang
/// runs into it.
const PATIENCE: Duration = Duration::from_secs(120);

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Wait for `ok`, saying `why()` (what the video was doing) if it doesn't
/// come.
fn wait_or(what: &str, mut ok: impl FnMut() -> bool, why: impl Fn() -> String) {
    let start = Instant::now();
    while !ok() {
        assert!(
            start.elapsed() < PATIENCE,
            "timed out waiting for {what}: {}",
            why()
        );
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// What a video is doing, and what it asked for: for a failure's message.
fn state(video: &Video, asked: &Mutex<Vec<(StreamTrack, Duration)>>) -> String {
    format!(
        "status {:?}, position {:?}, playing {}, buffered {:?}, asked {:?}",
        video.status(),
        video.position(),
        video.is_playing(),
        video.buffered_ranges(),
        asked.lock().unwrap()
    )
}

/// Wait for `ok` of a video, failing at once if the video does.
fn reached(video: &Video, what: &str, mut ok: impl FnMut() -> bool) {
    wait_until(what, || {
        if let VideoStatus::Failed(e) = video.status() {
            panic!("waiting for {what}: the video failed: {e}");
        }
        ok()
    });
}

fn on_cpu(image: &Arc<ExternalImage>) -> Pixmap {
    let size = image.size();
    let (w, h) = (size.width as f64, size.height as f64);
    let mut scene = Scene::new(Size::new(w, h));
    scene.draw_external(Rect::from_xywh(0.0, 0.0, w, h), image);
    SoftwareRenderer::new()
        .background(Color::BLACK)
        .render(scene, ScaleFactor::IDENTITY)
}

/// The left and right halves' colors are about `left` and `right`.
fn assert_halves(image: &Arc<ExternalImage>, left: [u8; 3], right: [u8; 3], what: &str) {
    let p = on_cpu(image);
    let (w, h) = (p.size().width, p.size().height);
    for (x, want) in [(w / 4, left), (w * 3 / 4, right)] {
        let px = p.pixel(x, h / 2).expect("a pixel");
        let off = (0..3).map(|i| px[i].abs_diff(want[i])).max().unwrap();
        assert!(
            off <= 40,
            "{what}: pixel ({x}, {}) is {px:?}, not about {want:?}",
            h / 2
        );
    }
}

/// The frames a video shows, as they're shown.
fn record(video: &Video) -> Arc<Mutex<Vec<VideoFrame>>> {
    let shown = Arc::new(Mutex::new(Vec::new()));
    let s = shown.clone();
    video.on_frame(move |f| s.lock().unwrap().push(f.clone()));
    shown
}

/// What `on_need` asked for.
fn asks(feed: &VideoFeed) -> Arc<Mutex<Vec<(StreamTrack, Duration)>>> {
    let asked = Arc::new(Mutex::new(Vec::new()));
    let a = asked.clone();
    feed.on_need(move |track, from| a.lock().unwrap().push((track, from)));
    asked
}

fn times(frames: &[VideoFrame]) -> Vec<u128> {
    frames.iter().map(|f| f.timestamp.as_millis()).collect()
}

/// Frames played by the clock: in order, from `first` to `last` (a frame
/// may be dropped on a loaded machine, never the first or the last).
fn assert_played(frames: &[VideoFrame], first: u128, last: u128) {
    let t = times(frames);
    assert!(t.len() >= 5, "only {t:?} shown");
    assert!(t.windows(2).all(|w| w[0] < w[1]), "out of order: {t:?}");
    assert_eq!((t[0], t[t.len() - 1]), (first, last), "{t:?}");
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn clips_cut_into_segments_where_their_fragments_start() {
    let c = cut(MPEG2);
    let at: Vec<u128> = c.segments.iter().map(|s| s.0.as_millis()).collect();
    assert_eq!(at, [0, 400, 800]);
    let c = cut(PCM);
    let at: Vec<u128> = c.segments.iter().map(|s| s.0.as_millis()).collect();
    assert_eq!(at, [0, 508, 996]);
    assert_eq!(
        cut(include_bytes!("testdata/bars-av1.mp4")).segments.len(),
        2
    );
    assert_eq!(
        cut(include_bytes!("testdata/tones-aac-frag.mp4"))
            .segments
            .len(),
        1
    );
}

/// What Media Source Extensions are told: the RFC 6381 codecs of an init
/// segment's tracks, and a segment's decode time.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn init_segments_name_their_codecs() {
    let codecs = |file: &[u8]| -> Vec<Option<String>> {
        mp4box::init_tracks(file)
            .unwrap()
            .into_iter()
            .map(|t| t.codec)
            .collect()
    };
    assert_eq!(
        codecs(include_bytes!("testdata/bars-h264-frag.mp4")),
        [Some("avc1.4D400A".to_owned())]
    );
    assert_eq!(
        codecs(include_bytes!("testdata/bars-av1.mp4")),
        [Some("av01.0.00M.08".to_owned())]
    );
    assert_eq!(
        codecs(include_bytes!("testdata/bars-hevc.mp4")),
        [Some("hvc1.1.6.L30.90".to_owned())]
    );
    assert_eq!(
        codecs(include_bytes!("testdata/tones-aac-frag.mp4")),
        [Some("mp4a.40.2".to_owned())]
    );
    // MPEG-2 and PCM have no name a browser takes.
    assert_eq!(codecs(MPEG2), [None]);
    let opus = mp4box::init_tracks(include_bytes!("testdata/tones-opus.mp4")).unwrap();
    assert_eq!(
        mp4box::mime(&opus, &[mp4box::Kind::Video, mp4box::Kind::Audio]).as_deref(),
        Some("video/mp4; codecs=\"avc1.4D400A,opus\"")
    );
    assert_eq!(
        mp4box::mime(&opus, &[mp4box::Kind::Audio]).as_deref(),
        Some("audio/mp4; codecs=\"opus\"")
    );
    let av1 = cut(include_bytes!("testdata/bars-av1.mp4"));
    assert_eq!(mp4box::decode_time(&av1.segments[1].1, 1), Some(5120));
    assert_eq!(mp4box::decode_time(&av1.segments[1].1, 2), None);
}

/// A segment cut from a file whose `tfhd`s state their offsets (in the
/// file) gets its `moof`'s new place there.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_stated_base_offset_follows_the_segment() {
    // A moof (mfhd, then a traf with a tfhd stating a base offset of
    // 5000) and an empty mdat.
    let tfhd = [
        &[0, 0, 0, 24][..],
        b"tfhd",
        &[0, 0, 0, 1],
        &[0, 0, 0, 1],
        &5000u64.to_be_bytes(),
    ]
    .concat();
    let traf = [&[0, 0, 0, 8 + tfhd.len() as u8][..], b"traf", &tfhd].concat();
    let mfhd = [&[0, 0, 0, 16][..], b"mfhd", &[0; 8]].concat();
    let moof = [
        &[0, 0, 0, (8 + mfhd.len() + traf.len()) as u8][..],
        b"moof",
        &mfhd,
        &traf,
    ]
    .concat();
    let mut segment = [&moof[..], &[0, 0, 0, 8], b"mdat"].concat();
    assert!(mp4box::rebase(&mut segment, 700));
    let at = 8 + mfhd.len() + 8 + 16;
    assert_eq!(
        u64::from_be_bytes(segment[at..at + 8].try_into().unwrap()),
        700
    );
    // Without one stated (default-base-is-moof), nothing changes.
    let mut plain = cut(MPEG2).segments[0].1.clone();
    let before = plain.clone();
    assert!(!mp4box::rebase(&mut plain, 700));
    assert_eq!(plain, before);
}

/// The spans fed, what's asked for, and where segments go.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn spans_needs_and_the_timeline() {
    let s = |a: u64, b: u64| (ms(a).as_nanos() as i64, ms(b).as_nanos() as i64);
    let t = |a: u64| ms(a).as_nanos() as i64;
    // Joined within 200 ms, and sorted.
    let spans = merge(vec![
        s(4000, 6000),
        s(0, 2000),
        s(2100, 4000),
        s(9000, 10000),
    ]);
    assert_eq!(spans, [s(0, 6000), s(9000, 10000)]);
    assert_eq!(run_end(&spans, t(100)), Some(t(6000)));
    assert_eq!(run_end(&spans, t(7000)), None);
    // (A span starting a B-frame late holds the time before it.)
    assert_eq!(run_end(&[s(100, 500)], 0), Some(t(500)));
    assert!(covered(&spans, t(1000), t(5000)));
    assert!(!covered(&spans, t(5000), t(9500)));
    assert_eq!(
        intersect(&spans, &[s(1000, 9500)]),
        [s(1000, 6000), s(9000, 9500)]
    );
    // Asked from the end of what holds the position when it's nearer than
    // `ahead`; from the position when nothing holds it; nothing at the end.
    assert_eq!(wanted(&spans, t(1000), t(10_000), None), Some(t(6000)));
    assert_eq!(wanted(&spans, t(1000), t(3000), None), None);
    assert_eq!(wanted(&spans, t(7000), t(3000), None), Some(t(7000)));
    assert_eq!(wanted(&spans, t(1000), t(10_000), Some(t(6000))), None);
    // A position not fed near the end is asked for (a seek to 0.85 s of a
    // second); none at or past the end.
    assert_eq!(
        wanted(&[s(100, 500)], t(850), t(10_000), Some(t(1000))),
        Some(t(850))
    );
    assert_eq!(
        wanted(&[s(100, 500)], t(1000), t(10_000), Some(t(1000))),
        None
    );
    // However far `ahead` is, when playback waits (`ask_now`): the end of
    // what's fed.
    assert_eq!(
        wanted(&[s(100, 500)], t(200), i64::MAX, Some(t(1000))),
        Some(t(500))
    );
    // The first segment of a discontinuity places it; the next go by their
    // own times; one 10 s off where the app says goes where it says.
    let mut tl = Timeline::default();
    assert_eq!(tl.place(0, t(0), t(36_000_000)), -t(36_000_000));
    assert_eq!(tl.place(0, t(4000), t(36_004_002)), -t(36_000_000));
    assert_eq!(tl.place(0, t(60_000), t(10)), t(59_990));
    assert_eq!(tl.place(1, t(90_000), t(0)), t(90_000));
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_fed_stream_plays_its_segments_in_order() {
    let c = cut(MPEG2);
    let (video, feed) = Video::open_stream(
        StreamOptions::new().duration(ms(1000)),
        VideoOptions::new().autoplay(true),
    )
    .unwrap();
    assert_eq!(video.status(), VideoStatus::Loading);
    let shown = record(&video);
    feed.video().init(c.init.clone()).unwrap();
    assert_eq!(video.size(), PhysicalSize::new(160, 120));
    for (at, bytes) in &c.segments {
        feed.video().segment(*at, bytes.clone()).unwrap();
    }
    feed.end();
    assert_eq!(video.buffered_ranges(), [ms(100)..ms(1100)]);
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    assert_eq!(video.decoder(), "software");
    assert_eq!(video.sound(), VideoSound::None);
    let shown = shown.lock().unwrap();
    assert_played(&shown, 100, 1000);
    assert_halves(&shown[0].image, RED, BLUE, "the first frame");
    assert_halves(
        &shown[shown.len() - 1].image,
        LIME,
        YELLOW,
        "the last frame",
    );
    assert_eq!(video.position(), ms(1000));
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_stream_waits_for_data_and_asks_for_it() {
    let c = cut(MPEG2);
    let (video, feed) = Video::open_stream(
        StreamOptions::new().duration(ms(1000)).ahead(ms(300)),
        VideoOptions::new().autoplay(true),
    )
    .unwrap();
    let shown = record(&video);
    let asked = asks(&feed);
    feed.video().init(c.init.clone()).unwrap();
    // Nothing fed: the start is asked for, and the video is loading.
    wait_until("the start asked for", || {
        asked
            .lock()
            .unwrap()
            .contains(&(StreamTrack::Video, Duration::ZERO))
    });
    assert_eq!(video.status(), VideoStatus::Loading);
    feed.video()
        .segment(c.segments[0].0, c.segments[0].1.clone())
        .unwrap();
    // It plays what's fed (up to 0.4 s at most: the decoder holds back the
    // last reference frame, and may hold a B-frame or two, until the next
    // segment's), asks for what follows (its reader is at the end of what's
    // fed, however far the position is from there), and waits there.
    reached(&video, "buffering", || {
        video.status() == VideoStatus::Buffering
    });
    assert!(video.is_playing());
    let at = video.position();
    assert!(
        at >= ms(100) && at < ms(500),
        "waiting at {at:?}; shown {:?}; {}",
        times(&shown.lock().unwrap()),
        state(&video, &asked)
    );
    assert_eq!(video.buffered(), ms(500));
    wait_or(
        "what follows asked for",
        || {
            asked
                .lock()
                .unwrap()
                .contains(&(StreamTrack::Video, ms(500)))
        },
        || state(&video, &asked),
    );
    // Fed on: it plays to the end.
    for (at, bytes) in &c.segments[1..] {
        feed.video().segment(*at, bytes.clone()).unwrap();
    }
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    assert_played(&shown.lock().unwrap(), 100, 1000);
    // Nothing past the end was asked for.
    assert!(
        asked
            .lock()
            .unwrap()
            .iter()
            .all(|(_, from)| *from < ms(1000))
    );
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_seek_where_nothing_is_fed_asks_for_it_and_lands_when_it_comes() {
    let c = cut(MPEG2);
    let (video, feed) =
        Video::open_stream(StreamOptions::new().duration(ms(1000)), VideoOptions::new()).unwrap();
    let asked = asks(&feed);
    feed.video().init(c.init.clone()).unwrap();
    feed.video()
        .segment(c.segments[0].0, c.segments[0].1.clone())
        .unwrap();
    reached(&video, "the first frame", || {
        video.frame().is_some() && video.status() == VideoStatus::Paused
    });
    assert_eq!(video.position(), ms(100));
    video.seek(ms(850));
    reached(&video, "buffering", || {
        video.status() == VideoStatus::Buffering
    });
    assert_eq!(video.position(), ms(850));
    assert!(!video.is_playing());
    // (Within 200 ms of the end, there's still a segment to ask for.)
    wait_or(
        "the seek's segment asked for",
        || {
            asked
                .lock()
                .unwrap()
                .contains(&(StreamTrack::Video, ms(850)))
        },
        || state(&video, &asked),
    );
    // The segment that holds it: the seek lands, paused.
    feed.video()
        .segment(c.segments[2].0, c.segments[2].1.clone())
        .unwrap();
    reached(&video, "the seek's frame", || {
        video.status() == VideoStatus::Paused && video.position() == ms(900)
    });
    assert_halves(
        &video.frame().unwrap().image,
        LIME,
        YELLOW,
        "after the seek",
    );
    // Back where it was fed: at once.
    video.seek(ms(200));
    reached(&video, "the seek back", || video.position() == ms(200));
    assert_halves(
        &video.frame().unwrap().image,
        RED,
        BLUE,
        "after seeking back",
    );
}

/// Another rendition from a segment on: a new decoder for it, the frames
/// in order across, at its size.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn another_rendition_switches_the_decoder_where_its_segments_begin() {
    let (big, small) = (cut(MPEG2), cut(MPEG2_SMALL));
    let (video, feed) = Video::open_stream(
        StreamOptions::new().duration(ms(1000)),
        VideoOptions::new().autoplay(true),
    )
    .unwrap();
    let shown = record(&video);
    feed.video().init(big.init.clone()).unwrap();
    feed.video()
        .segment(big.segments[0].0, big.segments[0].1.clone())
        .unwrap();
    // The smaller rendition, for the same timeline, from 0.4 s.
    feed.video().init(small.init.clone()).unwrap();
    for (at, bytes) in &small.segments[1..] {
        feed.video().segment(*at, bytes.clone()).unwrap();
    }
    feed.end();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    let shown = shown.lock().unwrap();
    assert_played(&shown, 100, 1000);
    for f in shown.iter() {
        let want = if f.timestamp < ms(500) {
            PhysicalSize::new(160, 120)
        } else {
            PhysicalSize::new(80, 60)
        };
        assert_eq!(f.image.size(), want, "the frame at {:?}", f.timestamp);
    }
    assert_halves(
        &shown[0].image,
        RED,
        BLUE,
        "the first rendition's first frame",
    );
    let last = &shown[shown.len() - 1];
    assert_halves(
        &last.image,
        LIME,
        YELLOW,
        "the second rendition's last frame",
    );
    assert_eq!(video.size(), PhysicalSize::new(80, 60));
}

/// A fed segment over others (a better rendition fed again ahead of
/// playback) takes their place.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_segment_fed_again_takes_the_place_of_the_last() {
    let (big, small) = (cut(MPEG2), cut(MPEG2_SMALL));
    let (video, feed) =
        Video::open_stream(StreamOptions::new().duration(ms(1000)), VideoOptions::new()).unwrap();
    let shown = record(&video);
    feed.video().init(small.init.clone()).unwrap();
    for (at, bytes) in &small.segments {
        feed.video().segment(*at, bytes.clone()).unwrap();
    }
    reached(&video, "the first frame", || video.frame().is_some());
    // The big one from 0.4 s, over the small one's.
    feed.video().init(big.init.clone()).unwrap();
    for (at, bytes) in &big.segments[1..] {
        feed.video().segment(*at, bytes.clone()).unwrap();
    }
    feed.end();
    assert_eq!(video.buffered_ranges(), [ms(100)..ms(1100)]);
    video.play();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    let shown = shown.lock().unwrap();
    assert_played(&shown, 100, 1000);
    assert_eq!(shown[0].image.size(), PhysicalSize::new(80, 60));
    assert_eq!(
        shown[shown.len() - 1].image.size(),
        PhysicalSize::new(160, 120)
    );
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn what_isnt_a_stream_is_refused() {
    let c = cut(MPEG2);
    let (_video, feed) = Video::open_stream(StreamOptions::new(), VideoOptions::new()).unwrap();
    assert!(matches!(
        feed.video()
            .segment(Duration::ZERO, c.segments[0].1.clone()),
        Err(VideoError::Decode(_))
    ));
    assert!(matches!(
        feed.video().init(b"not an init segment".to_vec()),
        Err(VideoError::Decode(_))
    ));
    // The sound is the video segments' own unless it's separate.
    assert!(matches!(
        feed.audio().init(cut(PCM).init),
        Err(VideoError::Unsupported(_))
    ));
    // A media segment where an init should be, and the other way round.
    assert!(feed.video().init(c.segments[0].1.clone()).is_err());
    feed.video().init(c.init.clone()).unwrap();
    assert!(
        feed.video()
            .segment(Duration::ZERO, c.init.clone())
            .is_err()
    );
    // A video init that has no video.
    let (_video, feed) = Video::open_stream(StreamOptions::new(), VideoOptions::new()).unwrap();
    assert!(matches!(
        feed.video().init(cut(PCM).init),
        Err(VideoError::Decode(_))
    ));
}

/// A media segment cut short (a fetch that failed midway) is refused, and
/// read whole when it comes again.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_segment_cut_short_is_refused() {
    let c = cut(MPEG2);
    let (video, feed) =
        Video::open_stream(StreamOptions::new().duration(ms(1000)), VideoOptions::new()).unwrap();
    feed.video().init(c.init.clone()).unwrap();
    let (at, bytes) = &c.segments[0];
    assert!(matches!(
        feed.video()
            .segment(*at, bytes[..bytes.len() - 10].to_vec()),
        Err(VideoError::Decode(_))
    ));
    assert!(video.buffered_ranges().is_empty());
    feed.video().segment(*at, bytes.clone()).unwrap();
    assert_eq!(video.buffered_ranges(), [ms(100)..ms(500)]);
}

/// A stream on an offline mixer, with what the test rendered of it (as
/// `sound_tests.rs`'s rig).
struct Rig {
    audio: Audio,
    video: Video,
    feed: VideoFeed,
    /// The latest media time the sound rendered allows, in microseconds.
    limit: Arc<AtomicU64>,
    /// Frames shown: their time, and the limit then.
    shown: Arc<Mutex<Vec<(Duration, Duration)>>>,
}

impl Rig {
    /// (The clips' picture starts at 0.1 s, where the sound starts with
    /// it: that's the limit before anything is rendered.)
    fn new(stream: StreamOptions, options: VideoOptions) -> Rig {
        let audio = Audio::offline(RATE);
        let (video, feed) = Video::open_stream_with_audio(stream, options, &audio).unwrap();
        let limit = Arc::new(AtomicU64::new(100_000));
        let shown = Arc::new(Mutex::new(Vec::new()));
        let (l, s) = (limit.clone(), shown.clone());
        video.on_frame(move |f| {
            let limit = Duration::from_micros(l.load(Ordering::SeqCst));
            s.lock().unwrap().push((f.timestamp, limit));
        });
        Rig {
            audio,
            video,
            feed,
            limit,
            shown,
        }
    }

    /// The sound starts at `at`.
    fn start(&self, at: Duration) {
        self.limit.store(at.as_micros() as u64, Ordering::SeqCst);
    }

    /// Render `time` of the mix: its left channel.
    fn render(&self, time: Duration) -> Vec<f32> {
        self.limit
            .fetch_add(time.as_micros() as u64, Ordering::SeqCst);
        let frames = (time.as_secs_f64() * f64::from(RATE)).round() as usize;
        let mut out = vec![0.0; frames * 2];
        assert!(self.audio.render(&mut out));
        out.chunks(2).map(|f| f[0]).collect()
    }

    /// No frame was shown before the sound got to it.
    fn assert_never_ahead(&self) {
        for (time, limit) in self.shown.lock().unwrap().iter() {
            assert!(
                *time <= *limit + ms(1),
                "the frame at {time:?} was shown with {limit:?} of sound rendered"
            );
        }
    }

    fn feed_all(&self, video: &Cut, sound: &Cut) {
        self.feed.video().init(video.init.clone()).unwrap();
        for (at, bytes) in &video.segments {
            self.feed.video().segment(*at, bytes.clone()).unwrap();
        }
        self.feed.audio().init(sound.init.clone()).unwrap();
        for (at, bytes) in &sound.segments {
            self.feed.audio().segment(*at, bytes.clone()).unwrap();
        }
    }
}

/// The pitch of `samples`, from its zero crossings.
fn pitch(samples: &[f32]) -> f64 {
    let crossings = samples
        .windows(2)
        .filter(|w| (w[0] < 0.0) != (w[1] < 0.0))
        .count();
    crossings as f64 / 2.0 / (samples.len() as f64 / f64::from(RATE))
}

fn assert_pitch(samples: &[f32], want: f64, what: &str) {
    let peak = samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    assert!(peak > 0.1, "{what}: silent (peak {peak})");
    let got = pitch(samples);
    assert!(
        (got - want).abs() < want * 0.06,
        "{what}: {got:.0} Hz, not about {want} Hz"
    );
}

/// `samples` from `from` to `to` seconds into a render.
fn part(samples: &[f32], from: f64, to: f64) -> &[f32] {
    let at = |t: f64| (t * f64::from(RATE)) as usize;
    &samples[at(from)..at(to).min(samples.len())]
}

/// The sound as segments of its own: it plays from the first frame, and
/// the picture follows it.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn separate_sound_plays_with_the_picture() {
    let rig = Rig::new(
        StreamOptions::new().duration(ms(1000)).separate_audio(true),
        VideoOptions::new(),
    );
    rig.feed_all(&cut(MPEG2), &cut(PCM));
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "pcm_s16le".into()
        }
    );
    // Both fed: the picture's span and the sound's.
    assert_eq!(rig.video.buffered_ranges(), [ms(100)..ms(1000)]);
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some() && rig.video.status() == VideoStatus::Paused
    });
    rig.start(ms(100));
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    // From 0.1 s: the first tone until 0.5 s.
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.3), 440.0, "the start");
    reached(&rig.video, "the frame at 0.4 s", || {
        rig.video.position() == ms(400)
    });
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.1, 0.35), 880.0, "the second half");
    reached(&rig.video, "the frame at 0.8 s", || {
        rig.video.position() == ms(800)
    });
    rig.assert_never_ahead();
}

/// The first repaint after buffering must already be able to hear
/// the sound. Reading back on the wake catches a premature Playing
/// notification even when the player thread is faster than the test.
#[test]
fn resuming_from_buffering_starts_sound_before_waking_the_view() {
    let rig = Rig::new(
        StreamOptions::new().duration(ms(1000)).separate_audio(true),
        VideoOptions::new().autoplay(true),
    );
    let pictures = cut(MPEG2);
    rig.feed.video().init(pictures.init).unwrap();
    for (at, bytes) in pictures.segments {
        rig.feed.video().segment(at, bytes).unwrap();
    }
    reached(&rig.video, "waiting for audio", || {
        rig.video.status() == VideoStatus::Buffering
    });

    let heard = Arc::new(std::sync::OnceLock::new());
    let first = heard.clone();
    let audio = rig.audio.clone();
    rig.video.set_wake(
        1,
        Box::new(move || {
            first.get_or_init(|| {
                let mut samples = [0.0; 1024];
                audio.render(&mut samples) && samples.iter().any(|s| s.abs() > 0.1)
            });
        }),
    );
    let sound = cut(PCM);
    rig.feed.audio().init(sound.init).unwrap();
    for (at, bytes) in sound.segments {
        rig.feed.audio().segment(at, bytes).unwrap();
    }
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    assert_eq!(heard.get(), Some(&true));
}

/// The sound runs out of what was fed: the picture waits with it, the app
/// is asked, and both go on once it's fed.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_separate_sound_that_runs_out_holds_the_picture() {
    // (Playback goes on once 0.3 s is fed past where it waits.)
    let rig = Rig::new(
        StreamOptions::new()
            .duration(ms(1000))
            .separate_audio(true)
            .ahead(ms(300)),
        VideoOptions::new().autoplay(true),
    );
    let asked = asks(&rig.feed);
    let (pictures, sound) = (cut(MPEG2), cut(PCM));
    rig.feed.video().init(pictures.init.clone()).unwrap();
    for (at, bytes) in &pictures.segments {
        rig.feed.video().segment(*at, bytes.clone()).unwrap();
    }
    // The picture is fed, the sound isn't: the first frame shows, then it
    // waits for the sound.
    reached(&rig.video, "buffering", || {
        rig.video.status() == VideoStatus::Buffering
    });
    assert_eq!(rig.video.position(), ms(100));
    wait_until("the sound asked for", || {
        asked
            .lock()
            .unwrap()
            .iter()
            .any(|(t, from)| *t == StreamTrack::Audio && *from <= ms(100))
    });
    rig.feed.audio().init(sound.init.clone()).unwrap();
    rig.feed
        .audio()
        .segment(sound.segments[0].0, sound.segments[0].1.clone())
        .unwrap();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    rig.start(ms(100));
    // 0.1 s to 0.508 s of sound fed: it plays, then runs out.
    let out = rig.render(ms(300));
    assert_pitch(part(&out, 0.05, 0.25), 440.0, "the start");
    let _ = rig.render(ms(300));
    reached(&rig.video, "buffering again", || {
        rig.video.status() == VideoStatus::Buffering
    });
    assert!(
        rig.video.position() <= ms(500),
        "{:?}",
        rig.video.position()
    );
    wait_or(
        "more sound asked for",
        || {
            asked
                .lock()
                .unwrap()
                .iter()
                .any(|(t, from)| *t == StreamTrack::Audio && *from >= ms(500))
        },
        || {
            format!(
                "{}; sound {:?}",
                state(&rig.video, &asked),
                rig.video.sound()
            )
        },
    );
    // (What rendered while it waited was silence: the sound carries on
    // from where it ran out.)
    rig.start(ms(508));
    for (at, bytes) in &sound.segments[1..] {
        rig.feed.audio().segment(*at, bytes.clone()).unwrap();
    }
    reached(&rig.video, "playing again", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(300));
    assert_pitch(part(&out, 0.05, 0.25), 880.0, "after the wait");
    let _ = rig.render(ms(400));
    reached(&rig.video, "the end", || {
        rig.video.status() == VideoStatus::Ended
    });
    assert_eq!(rig.video.position(), ms(1000));
}

/// The sound's init segment again between two segments (another audio
/// rendition): a new decoder takes over, the sound goes on.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn another_sound_rendition_goes_on_without_a_gap() {
    let rig = Rig::new(
        StreamOptions::new().duration(ms(1000)).separate_audio(true),
        VideoOptions::new(),
    );
    let (pictures, sound) = (cut(MPEG2), cut(PCM));
    rig.feed.video().init(pictures.init.clone()).unwrap();
    for (at, bytes) in &pictures.segments {
        rig.feed.video().segment(*at, bytes.clone()).unwrap();
    }
    for (at, bytes) in &sound.segments {
        rig.feed.audio().init(sound.init.clone()).unwrap();
        rig.feed.audio().segment(*at, bytes.clone()).unwrap();
    }
    rig.feed.end();
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some()
    });
    rig.start(ms(100));
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(800));
    // Across the switch at 0.508 s (0.408 s into the render): no silence.
    let across = part(&out, 0.3, 0.5);
    for (n, w) in across.chunks(RATE as usize / 400).enumerate() {
        let peak = w.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!(peak > 0.1, "silent around {:.3} s", 0.4 + n as f64 / 400.0);
    }
    assert_pitch(part(&out, 0.5, 0.75), 880.0, "after the switch");
    // 0.8 s from 0.1 s: the frame at 0.9 s is the last due.
    let none = Mutex::new(Vec::new());
    wait_or(
        "the frame at 0.9 s",
        || rig.video.position() == ms(900),
        || {
            let shown: Vec<_> = rig.shown.lock().unwrap().iter().map(|f| f.0).collect();
            format!("{}; shown {shown:?}", state(&rig.video, &none))
        },
    );
    rig.assert_never_ahead();
}

/// AV1 then H.264 for the same timeline: a decoder of the other codec
/// where its segments begin.
#[cfg(all(feature = "av1", feature = "h264"))]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_rendition_of_another_codec() {
    let av1 = cut(include_bytes!("testdata/bars-av1.mp4"));
    let h264 = cut(include_bytes!("testdata/bars-h264-frag.mp4"));
    let (video, feed) = Video::open_stream(
        StreamOptions::new().duration(ms(1000)),
        VideoOptions::new().hardware(false).autoplay(true),
    )
    .unwrap();
    let shown = record(&video);
    feed.video().init(av1.init.clone()).unwrap();
    feed.video()
        .segment(av1.segments[0].0, av1.segments[0].1.clone())
        .unwrap();
    feed.video().init(h264.init.clone()).unwrap();
    feed.video()
        .segment(h264.segments[1].0, h264.segments[1].1.clone())
        .unwrap();
    feed.end();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    let shown = shown.lock().unwrap();
    // AV1's frames from 0 to 0.4 s, then H.264's from its second GOP (shown
    // from 0.7 s to 1.1 s: its frames are two B-frames late, and there's no
    // edit list).
    assert_played(&shown, 0, 1100);
    assert!(times(&shown).iter().any(|&t| (500..=1000).contains(&t)));
    assert_halves(&shown[0].image, RED, BLUE, "AV1's first frame");
    assert_halves(
        &shown[shown.len() - 1].image,
        LIME,
        YELLOW,
        "H.264's last frame",
    );
}

/// AAC as the separate sound (the `audio` feature's decoder).
#[cfg(feature = "audio")]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_separate_aac_sound_plays_with_the_picture() {
    let rig = Rig::new(
        StreamOptions::new().duration(ms(1000)).separate_audio(true),
        VideoOptions::new(),
    );
    rig.feed_all(
        &cut(MPEG2),
        &cut(include_bytes!("testdata/tones-aac-frag.mp4")),
    );
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "aac".into()
        }
    );
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some()
    });
    rig.start(ms(100));
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.3), 440.0, "the start");
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.1, 0.35), 880.0, "the second half");
    reached(&rig.video, "the frame at 0.8 s", || {
        rig.video.position() == ms(800)
    });
    rig.assert_never_ahead();
}

/// Rewrite an init segment's `mdhd` language (ISO 639-2, three letters).
fn set_language(init: &mut [u8], code: [u8; 3]) {
    let at = init.windows(4).position(|w| w == b"mdhd").expect("an mdhd");
    let body = at + 4;
    let v1 = init[body] == 1;
    let lang = body + if v1 { 32 } else { 20 };
    let packed = code
        .iter()
        .fold(0u16, |p, &c| (p << 5) | u16::from(c - 0x60));
    init[lang..lang + 2].copy_from_slice(&packed.to_be_bytes());
}

/// A stream's sound is the rendition fed: its audio track is that one, as
/// its init segment describes it, and switching is feeding another.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_streams_audio_track_is_the_rendition_fed() {
    let audio = Audio::offline(RATE);
    let (video, feed) = Video::open_stream_with_audio(
        StreamOptions::new().separate_audio(true),
        VideoOptions::new(),
        &audio,
    )
    .unwrap();
    assert!(video.audio_tracks().is_empty());
    assert_eq!(video.audio_track(), None);
    let mut sound = cut(PCM);
    // Tagged German, as a playlist's rendition is.
    set_language(&mut sound.init, *b"deu");
    feed.audio().init(sound.init.clone()).unwrap();
    let tracks = video.audio_tracks();
    assert_eq!(tracks.len(), 1, "{tracks:?}");
    let t = &tracks[0];
    assert_eq!(t.language.as_deref(), Some("deu"));
    assert_eq!(t.codec.as_deref(), Some("pcm_s16le"));
    assert_eq!((t.channels, t.sample_rate), (Some(1), Some(4000)));
    assert_eq!(t.label, None, "ffmpeg's handler name is no name");
    assert!(t.playable);
    assert_eq!(video.audio_track(), Some(0));
    assert_eq!(video.set_audio_track(0), Ok(()));
    assert!(matches!(
        video.set_audio_track(1),
        Err(VideoError::Unsupported(_))
    ));
    // Another rendition (here the same, untagged): it's the track now.
    let plain = cut(PCM);
    feed.audio().init(plain.init).unwrap();
    assert_eq!(video.audio_tracks()[0].language, None);
}

// --- MPEG-TS segments ----------------------------------------------------

const TONES_AAC: &[u8] = include_bytes!("testdata/tones-aac.mp4");
const TS_H264: [&[u8]; 2] = [
    include_bytes!("testdata/tones-aac-0.ts"),
    include_bytes!("testdata/tones-aac-1.ts"),
];
const TS_H264_BARE: &[u8] = include_bytes!("testdata/tones-aac-1-bare.ts");
const TS_HEVC: [&[u8]; 2] = [
    include_bytes!("testdata/bars-hevc-0.ts"),
    include_bytes!("testdata/bars-hevc-1.ts"),
];

const BOTH: Want = Want {
    video: true,
    audio: true,
};

/// Segments remuxed in turn, each with the settings of the one before.
fn remux_all(files: &[&[u8]], want: Want) -> Vec<ts::Remuxed> {
    let (mut video, mut audio) = (None, None);
    let mut out = Vec::new();
    for (i, file) in files.iter().enumerate() {
        let r = ts::remux(
            Arc::from(*file),
            want,
            video.as_ref(),
            audio.as_ref(),
            i as u32 + 1,
        )
        .unwrap();
        video = r.video.clone();
        audio = r.audio.clone();
        out.push(r);
    }
    out
}

/// The track of `kind` of a whole MP4 file, and its packets.
fn mp4_track(file: &[u8], kind: MediaType) -> (StreamInfo, Vec<Packet>) {
    let ctx = super::player::context();
    let mut d = ctx
        .containers
        .open_demuxer(
            "mp4",
            Box::new(std::io::Cursor::new(file.to_vec())),
            &ctx.codecs,
        )
        .unwrap();
    let s = d
        .streams()
        .iter()
        .find(|s| s.params.media_type == kind)
        .unwrap()
        .clone();
    let mut packets = Vec::new();
    while let Ok(p) = d.next_packet() {
        if p.stream_index == s.index {
            packets.push(p);
        }
    }
    (s, packets)
}

/// Remuxed segments read as a fed stream's are: the init segment's
/// streams, and each stream's packets.
fn read_remuxed(r: &[ts::Remuxed]) -> (Vec<StreamInfo>, Vec<Vec<Packet>>) {
    let reader = super::fragment::open(r[0].init.clone().into()).unwrap();
    let streams = reader.streams().to_vec();
    let mut packets = vec![Vec::new(); streams.len()];
    for r in r {
        for p in reader.read(&r.segment).unwrap() {
            packets[p.stream_index as usize].push(p);
        }
    }
    (streams, packets)
}

/// A packet's time, `pts` or `dts`, in nanoseconds.
fn nanos(p: &Packet, t: Option<i64>) -> i128 {
    let tb = p.time_base.0;
    i128::from(t.unwrap()) * i128::from(tb.num) * 1_000_000_000 / i128::from(tb.den)
}

/// A remuxed picture's samples are the file's: the same units, keyframes,
/// steps between decode times and composition offsets.
fn assert_same_pictures(got: &[Packet], want: &[Packet], units: impl Fn(&[u8]) -> Vec<Vec<u8>>) {
    assert_eq!(got.len(), want.len());
    for (i, (a, b)) in got.iter().zip(want).enumerate() {
        assert_eq!(units(&a.data), units(&b.data), "sample {i}'s units");
        assert_eq!(a.flags.keyframe, b.flags.keyframe, "sample {i}'s sync");
        assert_eq!(
            nanos(a, a.pts) - nanos(a, a.dts),
            nanos(b, b.pts) - nanos(b, b.dts),
            "sample {i}'s composition offset"
        );
    }
    let steps = |p: &[Packet]| -> Vec<i128> {
        p.windows(2)
            .map(|w| nanos(&w[1], w[1].dts) - nanos(&w[0], w[0].dts))
            .collect()
    };
    assert_eq!(steps(got), steps(want));
}

/// What Annex B splits into, and what an ADTS header says.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn annex_b_units_and_adts_headers() {
    // (A unit never ends in a zero: one before a start code is its.)
    let es = [
        0, 0, 0, 1, 9, 0xf0, // a delimiter after a 4-byte start code
        0, 0, 1, 0x67, 1, 0, 0, 3, 1, // an SPS with an emulation prevention byte
        0, 0, 1, 0x65, 7, 0, 0, // an IDR slice, trailing zeros
    ];
    assert_eq!(
        ts::units(&es),
        [&[9, 0xf0][..], &[0x67, 1, 0, 0, 3, 1], &[0x65, 7]]
    );
    assert!(ts::units(&[1, 2, 3]).is_empty());
    // AAC-LC, 16 kHz (index 8), mono, a 10-byte frame with no CRC.
    let frame = [0xff, 0xf1, 0x60, 0x40, 0x01, 0x5f, 0xfc, 1, 2, 3];
    let f = audio::adts(&frame).unwrap();
    assert_eq!(f.blocks, [&[1, 2, 3][..]]);
    let config = f.config(*b"und").unwrap();
    assert_eq!(
        (config.rate(), config.channels(), config.config()),
        (16_000, 1, &[0x14, 0x08][..])
    );
    // With a CRC: two more bytes of header.
    let mut crc = frame;
    crc[1] = 0xf0;
    let f = audio::adts(&crc).unwrap();
    assert_eq!(f.blocks, [&[3][..]]);
    assert_eq!(f.config(*b"und"), Some(config));
    // Two raw data blocks with a CRC: where the second starts (from the
    // first), the header's CRC, each block with a CRC after it.
    let (b0, b1) = ([1u8, 2, 3], [4u8, 5]);
    let two = adts_with_crc(&frame, &[&b0, &b1]);
    assert_eq!(audio::adts(&two).unwrap().blocks, [&b0[..], &b1[..]]);
    // One whose length (8 bytes) ends within its CRC part: left out.
    let mut short = two.clone();
    (short[3], short[4], short[5]) = (short[3] & 0xfc, 1, short[5] & 0x1f);
    assert!(audio::adts(&short).is_none());
    // Without a CRC nothing says where the second starts: not written.
    let mut blocks = frame;
    blocks[6] |= 1;
    assert!(audio::adts(&blocks).is_none());
    // No channels said and no program config element to say them: its
    // block, but no settings of its own.
    let mut bare = frame;
    bare[3] &= 0x3f;
    assert_eq!(audio::adts(&bare).unwrap().config(*b"und"), None);
    assert!(audio::adts(&frame[..6]).is_none());
    assert!(audio::adts(&[0x47; 10]).is_none());
}

/// An ADTS frame with a CRC of `blocks` (raw data blocks), its header
/// otherwise `like`'s (its first 7 bytes): a block's CRC after each but a
/// lone one, the positions of those after the first and the header's CRC
/// before them (the CRCs zero: nothing checks them).
fn adts_with_crc(like: &[u8], blocks: &[&[u8]]) -> Vec<u8> {
    let n = blocks.len();
    let trailing = if n > 1 { 2 } else { 0 };
    let len = 7 + 2 * (n - 1) + 2 + blocks.iter().map(|b| b.len() + trailing).sum::<usize>();
    let mut f = like[..7].to_vec();
    f[1] &= 0xfe;
    f[3] = (f[3] & 0xfc) | (len >> 11) as u8;
    f[4] = (len >> 3) as u8;
    f[5] = (f[5] & 0x1f) | ((len & 7) << 5) as u8;
    f[6] = (f[6] & 0xfc) | (n - 1) as u8;
    let mut at = 0;
    for b in &blocks[..n - 1] {
        at += b.len() + 2;
        f.extend_from_slice(&(at as u16).to_be_bytes());
    }
    f.extend_from_slice(&[0, 0]);
    for b in blocks {
        f.extend_from_slice(b);
        f.extend(std::iter::repeat_n(0, trailing));
    }
    f
}

/// The ADTS frames of `es`, by the lengths their headers say.
fn adts_frames(mut es: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    while es.len() >= 7 {
        let len =
            (usize::from(es[3] & 3) << 11) | (usize::from(es[4]) << 3) | usize::from(es[5] >> 5);
        out.push(&es[..len]);
        es = &es[len..];
    }
    out
}

/// H.264 and AAC in MPEG-TS remuxed: an init segment that names them as
/// the MP4 file's does, the same for both segments, and the file's samples
/// at their times.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn ts_segments_remux_into_fragmented_mp4() {
    let r = remux_all(&TS_H264, BOTH);
    // The same settings: the init segment is fed once.
    assert_eq!(r[0].init, r[1].init);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(
        mp4box::mime(&tracks, &[mp4box::Kind::Video, mp4box::Kind::Audio]).as_deref(),
        Some("video/mp4; codecs=\"avc1.4D400A,mp4a.40.2\"")
    );
    assert_eq!((tracks[0].id, tracks[0].timescale), (1, 90_000));
    assert_eq!(
        (
            tracks[1].id,
            tracks[1].timescale,
            tracks[1].channels,
            tracks[1].sample_rate
        ),
        (2, 16_000, Some(1), Some(16_000))
    );
    assert_eq!(tracks[1].language.as_deref(), Some("und"));
    // Each segment's first picture decodes at its time on the 90 kHz clock
    // (1.4 s, then 1.9 s); its first sound at 1.536 s, at 16 kHz.
    assert_eq!(mp4box::decode_time(&r[0].segment, 1), Some(126_000));
    assert_eq!(mp4box::decode_time(&r[1].segment, 1), Some(171_000));
    assert_eq!(mp4box::decode_time(&r[0].segment, 2), Some(24_576));
    assert_eq!(mp4box::decode_time(&r[1].segment, 2), Some(30_720));

    let (streams, packets) = read_remuxed(&r);
    let (video, file_video) = mp4_track(TONES_AAC, MediaType::Video);
    // Its avcC is the file's.
    assert_eq!(streams[0].params.extradata, video.params.extradata);
    assert_eq!(
        (streams[0].params.width, streams[0].params.height),
        (Some(160), Some(120))
    );
    assert_same_pictures(&packets[0], &file_video, |d| {
        super::nal::split_units(d, 4)
            .into_iter()
            .map(<[u8]>::to_vec)
            .collect()
    });
    assert!(packets[0][0].flags.keyframe && packets[0][5].flags.keyframe);
    let (_, file_audio) = mp4_track(TONES_AAC, MediaType::Audio);
    // AAC-LC, 16 kHz, mono.
    assert_eq!(streams[1].params.extradata, [0x14, 0x08]);
    let frames = |p: &[Packet]| p.iter().map(|p| p.data.clone()).collect::<Vec<_>>();
    assert_eq!(frames(&packets[1]), frames(&file_audio));
    let at: Vec<i64> = packets[1].iter().map(|p| p.dts.unwrap()).collect();
    assert_eq!(at[0], 24_576);
    assert!(at.windows(2).all(|w| w[1] - w[0] == 1024), "{at:?}");
}

/// HEVC in MPEG-TS remuxed: an `hvcC` that says what the file's does
/// (its parameter sets; the encoder's SEI stays in the IRAP samples it came
/// with), and the file's samples.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn hevc_ts_segments_remux_into_fragmented_mp4() {
    let r = remux_all(&TS_HEVC, BOTH);
    assert_eq!(r[0].init, r[1].init);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(tracks.len(), 1, "no sound in these");
    assert_eq!(tracks[0].codec.as_deref(), Some("hvc1.1.6.L30.90"));
    let (streams, packets) = read_remuxed(&r);
    let (video, file_video) = mp4_track(include_bytes!("testdata/bars-hevc.mp4"), MediaType::Video);
    // Everything before the arrays, and the VPS, SPS and PPS.
    let (ours, theirs) = (&streams[0].params.extradata, &video.params.extradata);
    assert_eq!(ours[..22], theirs[..22]);
    assert_eq!(
        super::nal::parse_hvcc(ours).unwrap(),
        super::nal::parse_hvcc(theirs).unwrap()
    );
    assert_eq!(
        (streams[0].params.width, streams[0].params.height),
        (Some(160), Some(120))
    );
    // (The prefix SEI the TS repeats before each IRAP picture left out.)
    assert_same_pictures(&packets[0], &file_video, |d| {
        super::nal::split_units(d, 4)
            .into_iter()
            .filter(|u| u.first().map(|b| (b >> 1) & 0x3f) != Some(39))
            .map(<[u8]>::to_vec)
            .collect()
    });
}

/// A segment without parameter sets of its own is written with the last
/// segment's: the same init segment, the same samples as when it has them.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_ts_segment_without_parameter_sets_has_the_last_ones() {
    let first = ts::remux(Arc::from(TS_H264[0]), BOTH, None, None, 1).unwrap();
    let (video, audio) = (first.video.as_ref(), first.audio.as_ref());
    let whole = ts::remux(Arc::from(TS_H264[1]), BOTH, video, audio, 2).unwrap();
    let bare = ts::remux(Arc::from(TS_H264_BARE), BOTH, video, audio, 2).unwrap();
    assert_eq!(bare.init, first.init);
    assert_eq!(bare.segment, whole.segment);
    // Alone, nothing says how to read it.
    assert!(matches!(
        ts::remux(Arc::from(TS_H264_BARE), BOTH, None, None, 1),
        Err(VideoError::Decode(_))
    ));
}

/// A track takes the streams that are its own: the sound's segments their
/// sound alone, the picture's (its sound separate) their picture alone.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_tracks_ts_segments_give_it_its_own_streams() {
    let sound = Want {
        video: false,
        audio: true,
    };
    let r = remux_all(&TS_H264, sound);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!((tracks[0].kind, tracks[0].id), (mp4box::Kind::Audio, 1));
    assert_eq!(mp4box::decode_time(&r[0].segment, 1), Some(24_576));
    let (_, packets) = read_remuxed(&r);
    assert_eq!(packets[0].len(), 17);
    let picture = Want {
        video: true,
        audio: false,
    };
    let r = remux_all(&TS_H264, picture);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].kind, mp4box::Kind::Video);
    // No sound in them: nothing for the sound's track.
    assert!(matches!(
        ts::remux(Arc::from(TS_HEVC[0]), sound, None, None, 1),
        Err(VideoError::Decode(_))
    ));
}

#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn what_isnt_a_ts_segment_is_refused() {
    let (_video, feed) = Video::open_stream(StreamOptions::new(), VideoOptions::new()).unwrap();
    // A fragmented MP4 segment, and too little to be anything.
    assert!(matches!(
        feed.video()
            .ts_segment(Duration::ZERO, cut(MPEG2).segments[0].1.clone()),
        Err(VideoError::Decode(_))
    ));
    assert!(matches!(
        feed.video().ts_segment(Duration::ZERO, vec![0x47; 100]),
        Err(VideoError::Decode(_))
    ));
    // The sound is the video segments' own unless it's separate.
    assert!(matches!(
        feed.audio().ts_segment(Duration::ZERO, TS_H264[0]),
        Err(VideoError::Unsupported(_))
    ));
    // No parameter sets, and none fed before.
    assert!(matches!(
        feed.video().ts_segment(ms(500), TS_H264_BARE),
        Err(VideoError::Decode(_))
    ));
}

/// H.264 and AAC in MPEG-TS segments (an HLS playlist's without
/// `EXT-X-MAP`): the picture and its sound play together.
#[cfg(all(feature = "h264", feature = "audio"))]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn ts_segments_play_with_their_sound() {
    let rig = Rig::new(StreamOptions::new(), VideoOptions::new().hardware(false));
    // The first segment's first picture decodes at 0 on the timeline, and
    // shows two B-frames later: the picture from 0.2 s, the sound with it
    // (its tones change at 0.7 s, where the picture does).
    rig.start(ms(200));
    for (i, ts) in TS_H264.iter().enumerate() {
        rig.feed
            .video()
            .ts_segment(ms(500 * i as u64), *ts)
            .unwrap();
    }
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "aac".into()
        }
    );
    assert_eq!(rig.video.size(), PhysicalSize::new(160, 120));
    assert_eq!(rig.video.buffered_ranges(), [ms(200)..ms(1200)]);
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some() && rig.video.status() == VideoStatus::Paused
    });
    assert_eq!(rig.video.position(), ms(200));
    assert_halves(
        &rig.video.frame().unwrap().image,
        RED,
        BLUE,
        "the first frame",
    );
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.3), 440.0, "the start");
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.2, 0.35), 880.0, "the second half");
    reached(&rig.video, "the frame at 0.9 s", || {
        rig.video.position() == ms(900)
    });
    assert_halves(
        &rig.video.frame().unwrap().image,
        LIME,
        YELLOW,
        "the second half",
    );
    rig.assert_never_ahead();
}

/// HEVC in MPEG-TS segments plays, a frame per picture, in order.
#[cfg(feature = "hevc")]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn hevc_ts_segments_play() {
    let (video, feed) = Video::open_stream(
        StreamOptions::new(),
        VideoOptions::new().hardware(false).autoplay(true),
    )
    .unwrap();
    let shown = record(&video);
    for (i, ts) in TS_HEVC.iter().enumerate() {
        feed.video().ts_segment(ms(500 * i as u64), *ts).unwrap();
    }
    feed.end();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    let shown = shown.lock().unwrap();
    assert_played(&shown, 200, 1100);
    assert_halves(&shown[0].image, RED, BLUE, "the first frame");
    assert_halves(
        &shown[shown.len() - 1].image,
        LIME,
        YELLOW,
        "the last frame",
    );
}

// --- More of MPEG-TS, and packed audio ------------------------------------

const TS_MPEG2: [&[u8]; 3] = [
    include_bytes!("testdata/bars-mpeg2-0.ts"),
    include_bytes!("testdata/bars-mpeg2-1.ts"),
    include_bytes!("testdata/bars-mpeg2-2.ts"),
];
const TS_MPEG2_SMALL: [&[u8]; 3] = [
    include_bytes!("testdata/bars-mpeg2-small-0.ts"),
    include_bytes!("testdata/bars-mpeg2-small-1.ts"),
    include_bytes!("testdata/bars-mpeg2-small-2.ts"),
];
const TS_MP3: [&[u8]; 2] = [
    include_bytes!("testdata/tones-mp3-0.ts"),
    include_bytes!("testdata/tones-mp3-1.ts"),
];
const TONES_MP3: &[u8] = include_bytes!("testdata/tones-mp3.mp4");
const TS_AC3: &[u8] = include_bytes!("testdata/bars-mpeg2-ac3.ts");
const TS_EAC3: &[u8] = include_bytes!("testdata/tones-eac3.ts");
const ES_AAC: &[u8] = include_bytes!("testdata/tones-aac.aac");
const ES_AAC_PCE: &[u8] = include_bytes!("testdata/tones-aac-pce.aac");
const ES_MP3: &[u8] = include_bytes!("testdata/tones-mp3.mp3");
const ES_AC3: &[u8] = include_bytes!("testdata/tones-ac3.ac3");
const ES_EAC3: &[u8] = include_bytes!("testdata/tones-eac3.ec3");

const SOUND: Want = Want {
    video: false,
    audio: true,
};

/// HLS's packed audio: an ID3v2.4 tag whose `PRIV` frame
/// (`com.apple.streaming.transportStreamTimestamp`) says `at` (90 kHz),
/// then `es`.
fn packed(at: u64, es: &[u8]) -> Vec<u8> {
    let owner = b"com.apple.streaming.transportStreamTimestamp\0";
    let body = [&owner[..], &at.to_be_bytes()].concat();
    // (Under 128 bytes: the sizes' 7-bit groups are their bytes.)
    let frame = [
        &b"PRIV"[..],
        &(body.len() as u32).to_be_bytes(),
        &[0, 0],
        &body,
    ]
    .concat();
    [
        &b"ID3\x04\x00\x00"[..],
        &(frame.len() as u32).to_be_bytes(),
        &frame,
        es,
    ]
    .concat()
}

/// Each packet's bytes.
fn datas(p: &[Packet]) -> Vec<Vec<u8>> {
    p.iter().map(|p| p.data.clone()).collect()
}

/// Each packet's decode time.
fn dts(p: &[Packet]) -> Vec<i64> {
    p.iter().map(|p| p.dts.unwrap()).collect()
}

/// The ID3 tags of packed audio: HLS's timestamp among other frames, in
/// ID3v2.4 and v2.3, its 33 bits taken; an ID3v1 tag at the end left out.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn packed_audio_is_timed_by_its_id3_tag() {
    let tagged = packed(126_000, b"frames");
    assert_eq!(audio::packed(&tagged), (Some(126_000), &b"frames"[..]));
    // ID3v2.3 (its frames' sizes plain), a title first, bits set above
    // the 33, padding after.
    let title = [&b"TIT2"[..], &5u32.to_be_bytes(), &[0, 0, 3], b"name"].concat();
    let owner = b"com.apple.streaming.transportStreamTimestamp\0";
    let body = [&owner[..], &0xf000_0001_0000_0005u64.to_be_bytes()].concat();
    let stamp = [
        &b"PRIV"[..],
        &(body.len() as u32).to_be_bytes(),
        &[0, 0],
        &body,
    ]
    .concat();
    let frames = [title, stamp, vec![0; 4]].concat();
    let v23 = [
        &b"ID3\x03\x00\x00"[..],
        &(frames.len() as u32).to_be_bytes(),
        &frames,
        b"rest",
    ]
    .concat();
    assert_eq!(audio::packed(&v23), (Some(0x1_0000_0005), &b"rest"[..]));
    let v1 = [&tagged[..], b"TAG", &[0; 125]].concat();
    assert_eq!(audio::packed(&v1), (Some(126_000), &b"frames"[..]));
    assert_eq!(audio::packed(b"frames"), (None, &b"frames"[..]));
}

/// Packed audio of each codec remuxed as the sound of the same frames in
/// MPEG-TS is (the same init segment), timed from its ID3 tag; and what
/// isn't to be taken.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn packed_audio_remuxes_into_fragmented_mp4() {
    let ts_sound = |ts: &[u8]| ts::remux(Arc::from(ts), SOUND, None, None, 1).unwrap();
    // (Each from 1.4 s.)
    for (es, ts, codec, rate, count, step) in [
        (ES_AAC, TS_H264[0], "mp4a.40.2", 16_000, 17, 1024),
        (ES_MP3, TS_MP3[0], "mp4a.69", 16_000, 30, 576),
        (ES_AC3, TS_AC3, "ac-3", 48_000, 8, 1536),
        (ES_EAC3, TS_EAC3, "ec-3", 48_000, 8, 1536),
    ] {
        let r = ts::remux(packed(126_000, es).into(), SOUND, None, None, 1).unwrap();
        assert_eq!(r.init, ts_sound(ts).init, "{codec}");
        let tracks = mp4box::init_tracks(&r.init).unwrap();
        assert_eq!(
            (tracks[0].codec.as_deref(), tracks[0].timescale),
            (Some(codec), rate)
        );
        assert_eq!(
            mp4box::decode_time(&r.segment, 1),
            Some(126_000 * u64::from(rate) / 90_000),
            "{codec}"
        );
        let (_, packets) = read_remuxed(std::slice::from_ref(&r));
        assert_eq!(packets[0].len(), count, "{codec}");
        assert!(
            dts(&packets[0]).windows(2).all(|w| w[1] - w[0] == step),
            "{codec}: {:?}",
            dts(&packets[0])
        );
    }
    // The frames: AAC's and MP3's the MP4 files', AC-3's and E-AC-3's
    // those of the MPEG-TS segments they were cut from.
    let packed_frames = |es: &[u8]| {
        let r = ts::remux(packed(126_000, es).into(), SOUND, None, None, 1).unwrap();
        datas(&read_remuxed(&[r]).1[0])
    };
    let ts_frames = |ts: &[u8], n: usize| {
        let mut d = datas(&read_remuxed(&[ts_sound(ts)]).1[0]);
        d.truncate(n);
        d
    };
    assert_eq!(
        packed_frames(ES_AAC),
        datas(&mp4_track(TONES_AAC, MediaType::Audio).1)
    );
    assert_eq!(
        packed_frames(ES_MP3),
        datas(&mp4_track(TONES_MP3, MediaType::Audio).1)
    );
    assert_eq!(packed_frames(ES_AC3), ts_frames(TS_AC3, 8));
    assert_eq!(packed_frames(ES_EAC3), ts_frames(TS_EAC3, 8));

    // Not the picture's; nothing without its timestamp; Layer II isn't
    // taken.
    assert!(matches!(
        ts::remux(packed(126_000, ES_AAC).into(), BOTH, None, None, 1),
        Err(VideoError::Decode(_))
    ));
    assert!(matches!(
        ts::remux(Arc::from(ES_AAC), SOUND, None, None, 1),
        Err(VideoError::Decode(_))
    ));
    let layer2 = [0xff, 0xfd, 0x90, 0x00, 0, 0, 0, 0];
    assert!(matches!(
        ts::remux(packed(126_000, &layer2).into(), SOUND, None, None, 1),
        Err(VideoError::Unsupported(_))
    ));
}

/// ADTS frames of two raw data blocks each (with the CRC part that says
/// where the second starts) are split into the blocks: the same samples as
/// a block a frame.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn adts_frames_of_several_blocks_are_split() {
    let frames = adts_frames(ES_AAC);
    assert_eq!(frames.len(), 17);
    let es: Vec<u8> = frames
        .chunks(2)
        .flat_map(|pair| {
            let blocks: Vec<&[u8]> = pair.iter().map(|f| &f[7..]).collect();
            adts_with_crc(pair[0], &blocks)
        })
        .collect();
    let r = ts::remux(packed(126_000, &es).into(), SOUND, None, None, 1).unwrap();
    let (_, packets) = read_remuxed(&[r]);
    assert_eq!(
        datas(&packets[0]),
        frames.iter().map(|f| f[7..].to_vec()).collect::<Vec<_>>()
    );
    assert!(dts(&packets[0]).windows(2).all(|w| w[1] - w[0] == 1024));
}

/// ffmpeg's AudioSpecificConfig for `tones-aac-pce.aac` (`ffmpeg -i
/// tones-aac-pce.aac -c copy x.m4a`, its `esds`): AAC-LC at 16 kHz, its
/// channels a program config element's (one front channel, ffmpeg's name
/// as its comment).
const PCE_ASC: &[u8] = b"\x14\x00\x06\x04\x00\x00\x00\x0cLavc63.1.101";

/// ADTS whose channels a program config element gives: the element goes
/// into the AudioSpecificConfig (as ffmpeg's MP4 muxer has it) and out of
/// the first sample; a segment without one has the last one's settings.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn an_adts_program_config_element_goes_into_the_audio_specific_config() {
    let r = ts::remux(packed(126_000, ES_AAC_PCE).into(), SOUND, None, None, 1).unwrap();
    let config = r.audio.clone().unwrap();
    assert_eq!((config.channels(), config.config()), (1, PCE_ASC));
    let (streams, packets) = read_remuxed(std::slice::from_ref(&r));
    assert_eq!(streams[0].params.extradata, PCE_ASC);
    let frames = adts_frames(ES_AAC_PCE);
    assert_eq!(packets[0].len(), frames.len());
    // The element: its 3-bit id, 39 bits, an alignment, then its comment's
    // length and 12 bytes.
    assert_eq!(packets[0][0].data, frames[0][7 + 19..]);
    assert_eq!(packets[0][1].data, frames[1][7..]);
    // A later segment's frames have no element: the last one's settings.
    let rest = frames[8..].concat();
    let later = ts::remux(
        packed(126_000 + 8 * 5760, &rest).into(),
        SOUND,
        None,
        Some(&config),
        2,
    )
    .unwrap();
    assert_eq!(later.init, r.init);
    // Alone, nothing says their channels.
    assert!(matches!(
        ts::remux(packed(126_000, &rest).into(), SOUND, None, None, 1),
        Err(VideoError::Decode(_))
    ));
}

/// E-AC-3 sync frames of two blocks each, with a dependent substream (a
/// channel map of Lrs/Rrs) after each: an access unit of six blocks is three
/// of each, and its `dec3` says the dependent substream.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn eac3_frames_go_into_access_units_of_six_blocks() {
    // 64 bytes each: 48 kHz, two blocks, 2/0, bsid 16; the dependent one
    // with its channel map.
    let frame = |head: &[u8]| {
        let mut f = head.to_vec();
        f.resize(64, 0);
        f
    };
    let independent = frame(&[0x0b, 0x77, 0x00, 0x1f, 0x14, 0x87, 0xc0]);
    let dependent = frame(&[0x0b, 0x77, 0x40, 0x1f, 0x14, 0x87, 0xd0, 0x20, 0x00]);
    let es: Vec<u8> = (0..6)
        .flat_map(|_| [independent.clone(), dependent.clone()].concat())
        .collect();
    let r = ts::remux(packed(126_000, &es).into(), SOUND, None, None, 1).unwrap();
    let config = r.audio.clone().unwrap();
    // 96 kbit/s, one independent substream with one dependent one.
    assert_eq!(config.config(), [0x03, 0x00, 0x20, 0x04, 0x02, 0x80]);
    assert_eq!(config.channels(), 4);
    let (_, packets) = read_remuxed(&[r]);
    assert_eq!(packets[0].len(), 2);
    assert!(packets[0].iter().all(|p| p.data == es[..384]));
    assert_eq!(dts(&packets[0]), [67_200, 67_200 + 1536]);
}

/// MP3 in MPEG-TS remuxed: an `mp4a` entry of object type 0x69 (MPEG-2's
/// 16 kHz), the MP4 file's frames, 576 samples apart from the first's
/// time.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn mp3_in_ts_segments_remuxes_into_fragmented_mp4() {
    let r = remux_all(&TS_MP3, BOTH);
    assert_eq!(r[0].init, r[1].init);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(
        mp4box::mime(&tracks, &[mp4box::Kind::Video, mp4box::Kind::Audio]).as_deref(),
        Some("video/mp4; codecs=\"avc1.4D400A,mp4a.69\"")
    );
    assert_eq!(
        (
            tracks[1].timescale,
            tracks[1].channels,
            tracks[1].sample_rate
        ),
        (16_000, Some(1), Some(16_000))
    );
    let (streams, packets) = read_remuxed(&r);
    assert_eq!(streams[1].params.codec_id.as_str(), "mp3");
    assert_eq!(
        datas(&packets[1]),
        datas(&mp4_track(TONES_MP3, MediaType::Audio).1)
    );
    // From 1.530933 s (137 784 on the 90 kHz clock).
    let at = dts(&packets[1]);
    assert_eq!(at[0], 24_495);
    assert!(at.windows(2).all(|w| w[1] - w[0] == 576), "{at:?}");
}

/// AC-3 in MPEG-TS remuxed beside its MPEG-2 picture, and E-AC-3 alone:
/// `ac-3` and `ec-3` entries whose `dac3` and `dec3` are ffmpeg's for the
/// same streams (`ffmpeg -i x.ts -c copy x.mp4`: 48 kHz, one channel,
/// 64 kbit/s), each access unit (a sync frame of six blocks) a sample of
/// 1536.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn ac3_and_eac3_in_ts_segments_remux_into_fragmented_mp4() {
    let r = remux_all(&[TS_AC3], BOTH);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(tracks.len(), 2);
    // (MPEG-2 has no name a browser takes.)
    assert_eq!(tracks[0].codec, None);
    assert_eq!(tracks[1].codec.as_deref(), Some("ac-3"));
    assert_eq!(
        (
            tracks[1].timescale,
            tracks[1].channels,
            tracks[1].sample_rate
        ),
        (48_000, Some(1), Some(48_000))
    );
    let (streams, packets) = read_remuxed(&r);
    assert_eq!(streams[0].params.codec_id.as_str(), "mpeg2video");
    assert_eq!(streams[1].params.codec_id.as_str(), "ac3");
    assert_eq!(streams[1].params.extradata, [0x10, 0x08, 0x80]);
    assert_eq!(packets[1].len(), 32);
    assert!(
        packets[1]
            .iter()
            .all(|p| p.data.len() == 256 && p.data[..2] == [0x0b, 0x77])
    );
    // From 1.4947 s (134 520 on the 90 kHz clock).
    let at = dts(&packets[1]);
    assert_eq!(at[0], 71_744);
    assert!(at.windows(2).all(|w| w[1] - w[0] == 1536), "{at:?}");

    let r = remux_all(&[TS_EAC3], SOUND);
    let tracks = mp4box::init_tracks(&r[0].init).unwrap();
    assert_eq!(tracks[0].codec.as_deref(), Some("ec-3"));
    let (streams, packets) = read_remuxed(&r);
    assert_eq!(streams[0].params.codec_id.as_str(), "eac3");
    assert_eq!(streams[0].params.extradata, [0x02, 0x00, 0x20, 0x02, 0x00]);
    assert_eq!(packets[0].len(), 16);
    assert_eq!(dts(&packets[0])[0], 67_200);
    assert!(dts(&packets[0]).windows(2).all(|w| w[1] - w[0] == 1536));
}

/// MPEG-2 in MPEG-TS remuxed: an `mp4v` entry whose sequence header is
/// ffmpeg's in the fragmented clip, and that clip's samples.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn mpeg2_ts_segments_remux_into_fragmented_mp4() {
    let r = remux_all(&TS_MPEG2, BOTH);
    assert!(r.windows(2).all(|w| w[0].init == w[1].init));
    let (streams, packets) = read_remuxed(&r);
    let c = cut(MPEG2);
    let file = super::fragment::open(c.init.clone().into()).unwrap();
    let file_packets: Vec<Packet> = c
        .segments
        .iter()
        .flat_map(|(_, s)| file.read(s).unwrap())
        .collect();
    assert_eq!(streams[0].params.codec_id.as_str(), "mpeg2video");
    assert_eq!(
        streams[0].params.extradata,
        file.streams()[0].params.extradata
    );
    assert_eq!(
        (streams[0].params.width, streams[0].params.height),
        (Some(160), Some(120))
    );
    assert_same_pictures(&packets[0], &file_packets, |d| vec![d.to_vec()]);
    assert_eq!(streams[1].params.codec_id.as_str(), "aac");
}

/// MPEG-2 in MPEG-TS segments plays in software everywhere, and the small
/// rendition's segments switch the decoder where they begin.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn mpeg2_ts_segments_play_and_switch_rendition() {
    let (video, feed) = Video::open_stream(
        StreamOptions::new().duration(ms(1000)),
        VideoOptions::new().autoplay(true),
    )
    .unwrap();
    let shown = record(&video);
    feed.video().ts_segment(ms(0), TS_MPEG2[0]).unwrap();
    assert_eq!(video.size(), PhysicalSize::new(160, 120));
    for (i, ts) in TS_MPEG2_SMALL.iter().enumerate().skip(1) {
        feed.video().ts_segment(ms(400 * i as u64), *ts).unwrap();
    }
    feed.end();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    assert_eq!(video.decoder(), "software");
    let shown = shown.lock().unwrap();
    assert_played(&shown, 100, 1000);
    for f in shown.iter() {
        let want = if f.timestamp < ms(500) {
            PhysicalSize::new(160, 120)
        } else {
            PhysicalSize::new(80, 60)
        };
        assert_eq!(f.image.size(), want, "the frame at {:?}", f.timestamp);
    }
    assert_halves(&shown[0].image, RED, BLUE, "the first frame");
    assert_halves(
        &shown[shown.len() - 1].image,
        LIME,
        YELLOW,
        "the last frame",
    );
}

/// AC-3 in MPEG-TS plays natively (oxideav-ac3, with the `audio`
/// feature), the picture following it; and so does E-AC-3 as the sound's
/// own segments, beside the MPEG-2 picture's.
#[cfg(feature = "audio")]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn ac3_ts_segments_play_with_their_sound() {
    let rig = Rig::new(StreamOptions::new(), VideoOptions::new());
    rig.feed.video().ts_segment(Duration::ZERO, TS_AC3).unwrap();
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "ac3".into()
        }
    );
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some() && rig.video.status() == VideoStatus::Paused
    });
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    // From 0.1 s: the first tone, then the second from about 0.6 s.
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.3), 440.0, "the start");
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.2, 0.35), 880.0, "the second half");
    rig.assert_never_ahead();

    // E-AC-3: 0.35 s of the first tone, from 0 on the picture's timeline.
    let rig = Rig::new(
        StreamOptions::new().separate_audio(true),
        VideoOptions::new(),
    );
    for (i, ts) in TS_MPEG2.iter().enumerate() {
        rig.feed
            .video()
            .ts_segment(ms(400 * i as u64), *ts)
            .unwrap();
    }
    rig.feed
        .audio()
        .ts_segment(Duration::ZERO, TS_EAC3)
        .unwrap();
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "eac3".into()
        }
    );
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some() && rig.video.status() == VideoStatus::Paused
    });
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(200));
    assert_pitch(part(&out, 0.03, 0.2), 440.0, "E-AC-3");
    rig.assert_never_ahead();
}

/// 5.1 E-AC-3 as packed audio: the audio module's clip, half a second of a
/// sine in each channel (L R C LFE Ls Rs) at 0.1 to 0.6, the LFE's at
/// 110 Hz.
#[cfg(feature = "audio")]
const ES_EAC3_51: &[u8] = include_bytes!("../audio/testdata/sine440-5.1.ec3");

/// A stream's surround sound keeps its channels where they stand, as a
/// file's does: on a 5.1 output each plays on its own speaker, on a stereo
/// one they fold down, L + C/√2 + Ls/√2 on the left, the LFE dropped.
#[cfg(feature = "audio")]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn a_streams_surround_sound_plays_on_its_own_channels_or_folded_down() {
    use crate::audio::{Order, Speakers};
    let five_one = Speakers::new(&Order::Wave.positions(6)).unwrap();
    let h = std::f32::consts::FRAC_1_SQRT_2;
    let as_is = [0.1, 0.2, 0.3, 0.4, 0.5, 0.6];
    let folded = [0.1 + h * 0.3 + h * 0.5, 0.2 + h * 0.3 + h * 0.6];
    let pitches = [440.0, 440.0, 440.0, 110.0, 440.0, 440.0];
    let outputs = [
        (five_one, &as_is[..], &pitches[..]),
        (Speakers::STEREO, &folded[..], &[440.0; 2][..]),
    ];
    for (speakers, want, pitches) in outputs {
        let channels = speakers.len();
        let audio = Audio::offline_on(RATE, speakers);
        let (video, feed) = Video::open_stream_with_audio(
            StreamOptions::new().separate_audio(true),
            VideoOptions::new(),
            &audio,
        )
        .unwrap();
        // The picture from 0.1 s; the sound from 0 (both at 1.4 s on the
        // transport stream's clock).
        for (i, ts) in TS_MPEG2.iter().enumerate() {
            feed.video().ts_segment(ms(400 * i as u64), *ts).unwrap();
        }
        feed.audio()
            .ts_segment(Duration::ZERO, packed(126_000, ES_EAC3_51))
            .unwrap();
        feed.end();
        assert_eq!(
            video.sound(),
            VideoSound::Plays {
                codec: "eac3".into()
            }
        );
        reached(&video, "the first frame", || {
            video.frame().is_some() && video.status() == VideoStatus::Paused
        });
        video.play();
        reached(&video, "playing", || video.status() == VideoStatus::Playing);
        let mut mix = vec![0.0; channels * RATE as usize * 3 / 10];
        assert!(audio.render(&mut mix));
        let frames = mix.len() / channels;
        for (ch, (want, hz)) in want.iter().zip(pitches).enumerate() {
            let side: Vec<f32> = mix.iter().skip(ch).step_by(channels).copied().collect();
            let mid = &side[frames / 5..frames * 4 / 5];
            let peak = mid.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(
                (peak - want).abs() < 0.02,
                "on {channels} channels, channel {ch}: peak {peak}, not about {want}"
            );
            let got = pitch(mid);
            assert!(
                (got - hz).abs() < hz * 0.06,
                "on {channels} channels, channel {ch}: {got:.0} Hz, not about {hz} Hz"
            );
        }
    }
}

/// Without the `audio` feature nothing decodes AC-3 or E-AC-3: the picture
/// of a segment with AC-3 plays by itself (the sound says why it's
/// silent), and the sound's own segments of E-AC-3 are refused.
#[cfg(not(feature = "audio"))]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn ac3_is_silent_without_the_audio_feature_and_its_picture_plays() {
    let (video, feed) =
        Video::open_stream(StreamOptions::new(), VideoOptions::new().autoplay(true)).unwrap();
    let shown = record(&video);
    feed.video().ts_segment(Duration::ZERO, TS_AC3).unwrap();
    feed.end();
    match video.sound() {
        VideoSound::Silent { reason } => assert!(reason.contains("ac3"), "{reason}"),
        other => panic!("the sound: {other:?}"),
    }
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    assert_played(&shown.lock().unwrap(), 100, 1000);
    let (_video, feed) = Video::open_stream(
        StreamOptions::new().separate_audio(true),
        VideoOptions::new(),
    )
    .unwrap();
    assert!(matches!(
        feed.audio().ts_segment(Duration::ZERO, TS_EAC3),
        Err(VideoError::Unsupported(_))
    ));
}

/// A backend that refuses init segments with AC-3 in them (as a browser
/// without it does), and keeps what it takes.
#[derive(Default)]
struct NoAc3 {
    inits: Mutex<Vec<Vec<u8>>>,
    segments: Mutex<Vec<Vec<u8>>>,
}

impl FeedBackend for NoAc3 {
    fn init(&self, _: StreamTrack, bytes: Arc<[u8]>) -> Result<(), VideoError> {
        let tracks = mp4box::init_tracks(&bytes).unwrap();
        if tracks.iter().any(|t| t.codec.as_deref() == Some("ac-3")) {
            return Err(VideoError::Unsupported("ac-3".into()));
        }
        self.inits.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }

    fn segment(&self, _: StreamTrack, _: Duration, bytes: Arc<[u8]>) -> Result<(), VideoError> {
        self.segments.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }

    fn ts_segment(&self, _: StreamTrack, _: Duration, _: Arc<[u8]>) -> Result<(), VideoError> {
        unreachable!("the feed remuxes")
    }

    fn discontinuity(&self, _: StreamTrack, _: u64) {}

    fn end(&self) {}

    fn on_need(&self, _: NeedFn) {}
}

/// Where the backend refuses the picture's init segment for its sound, the
/// picture goes on without it, its init segment fed once.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn sound_the_backend_refuses_is_left_out_of_the_picture() {
    let backend = NoAc3::default();
    let feed = TsFeed::default();
    for _ in 0..2 {
        feed.feed(
            &backend,
            StreamTrack::Video,
            Duration::ZERO,
            Arc::from(TS_AC3),
            false,
        )
        .unwrap();
    }
    let inits = backend.inits.lock().unwrap();
    assert_eq!(inits.len(), 1);
    let tracks = mp4box::init_tracks(&inits[0]).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].kind, mp4box::Kind::Video);
    let segments = backend.segments.lock().unwrap();
    assert_eq!(segments.len(), 2);
    for s in segments.iter() {
        assert_eq!(mp4box::decode_time(s, 1), Some(126_000));
        assert_eq!(mp4box::decode_time(s, 2), None);
    }
}

/// MPEG-2 in a whole MP4 file (its `mp4v` entry's object type 0x61, which
/// oxideav-mp4 0.1 reads as MPEG-2) plays as the Matroska clip does: from
/// its first frame at 0 (its edit list taking the B-frame's delay off) to
/// its last.
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn mpeg2_in_an_mp4_file_plays() {
    let clip: &[u8] = include_bytes!("testdata/bars-mpeg2.mp4");
    let video = Video::open(clip, VideoOptions::new()).unwrap();
    reached(&video, "the first frame", || {
        video.frame().is_some() && video.status() == VideoStatus::Paused
    });
    assert_eq!(video.decoder(), "software");
    assert_eq!(video.size(), PhysicalSize::new(160, 120));
    let first = video.frame().unwrap();
    assert_eq!(first.timestamp, Duration::ZERO);
    assert_halves(&first.image, RED, BLUE, "the first frame");
    let shown = record(&video);
    video.play();
    reached(&video, "the end", || video.status() == VideoStatus::Ended);
    let shown = shown.lock().unwrap();
    let t = times(&shown);
    assert!(t.windows(2).all(|w| w[0] < w[1]), "out of order: {t:?}");
    assert_eq!(t.last(), Some(&900), "{t:?}");
    assert_halves(
        &shown[shown.len() - 1].image,
        LIME,
        YELLOW,
        "the last frame",
    );
}

/// MP3 in MPEG-TS segments plays with the picture (the `audio` feature's
/// decoder).
#[cfg(all(feature = "h264", feature = "audio"))]
#[test]
#[ignore = "on trial: CI's on-trial steps run it"]
fn mp3_ts_segments_play_with_their_sound() {
    let rig = Rig::new(StreamOptions::new(), VideoOptions::new().hardware(false));
    rig.start(ms(200));
    for (i, ts) in TS_MP3.iter().enumerate() {
        rig.feed
            .video()
            .ts_segment(ms(500 * i as u64), *ts)
            .unwrap();
    }
    rig.feed.end();
    assert_eq!(
        rig.video.sound(),
        VideoSound::Plays {
            codec: "mp3".into()
        }
    );
    reached(&rig.video, "the first frame", || {
        rig.video.frame().is_some() && rig.video.status() == VideoStatus::Paused
    });
    rig.video.play();
    reached(&rig.video, "playing", || {
        rig.video.status() == VideoStatus::Playing
    });
    let out = rig.render(ms(350));
    assert_pitch(part(&out, 0.05, 0.3), 440.0, "the start");
    let out = rig.render(ms(400));
    assert_pitch(part(&out, 0.2, 0.35), 880.0, "the second half");
    rig.assert_never_ahead();
}
