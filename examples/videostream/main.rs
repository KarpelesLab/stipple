//! A streaming video player: what an HLS or DASH client does with
//! `Video::open_stream`. The "server" here is in memory: a clip in two
//! renditions (fragmented MP4, cut into its init segment and media
//! segments) and its sound as a rendition of its own, played 30 times over
//! as one 30 s stream (each time a discontinuity: the clip's times start
//! again). The app fetches what the video asks for (`VideoFeed::on_need`)
//! on a thread of its own, with a network delay, and feeds it; a quality
//! button switches rendition from the next segment on. The window shows
//! the position, how far is buffered, and `Buffering` while it waits.
//!
//! ```sh
//! cargo run --example videostream --features video            # MPEG-2, silent PCM played
//! cargo run --example videostream --features video -- --ts    # MPEG-TS segments
//! cargo run --example videostream --features video -- --selftest
//! ```
//!
//! Natively the renditions are the MPEG-2 test clips (160×120 and 80×60,
//! which oxideav decodes in software everywhere) and the sound is PCM; in
//! the browser (Media Source Extensions) they are the H.264 and AV1 clips
//! and AAC sound, fed as the page asks, without a delay (no threads there).
//! With `--ts` (natively) the renditions are MPEG-TS segments instead, as
//! an HLS playlist without `EXT-X-MAP` has them (`TrackFeed::ts_segment`,
//! no init segment): the same MPEG-2 clips with their AAC sound in them
//! (heard with the `audio` feature).
//!
//! **Self-test** (`--selftest`): off screen and muted, the stream's first
//! frame must show in the window (a picture: not black, several colors),
//! then it plays across a discontinuity, switches to the small rendition
//! (its frames 80×60), seeks to where nothing was fed (asked for, buffering,
//! then on), and waits through a network stall (`Buffering`, then playing
//! again). Natively the MPEG-TS stream then shows its first frame, plays
//! across a discontinuity and switches to its small rendition. Prints
//! `videostream: selftest ok (...)`.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use stipple::prelude::*;
use stipple::video::{
    StreamOptions, StreamTrack, Video, VideoFeed, VideoOptions, VideoSound, VideoStatus, video_view,
};

/// The renditions, smallest last; the sound's.
#[cfg(not(target_arch = "wasm32"))]
const RENDITIONS: [(&str, &[u8]); 2] = [
    (
        "160×120",
        include_bytes!("../../src/video/testdata/bars-mpeg2-frag.mp4"),
    ),
    (
        "80×60",
        include_bytes!("../../src/video/testdata/bars-mpeg2-small-frag.mp4"),
    ),
];
#[cfg(not(target_arch = "wasm32"))]
const SOUND: &[u8] = include_bytes!("../../src/video/testdata/tones-pcm-frag.mp4");
/// What browsers play through Media Source Extensions.
#[cfg(target_arch = "wasm32")]
const RENDITIONS: [(&str, &[u8]); 2] = [
    (
        "H.264",
        include_bytes!("../../src/video/testdata/bars-h264-frag.mp4"),
    ),
    (
        "AV1",
        include_bytes!("../../src/video/testdata/bars-av1.mp4"),
    ),
];
#[cfg(target_arch = "wasm32")]
const SOUND: &[u8] = include_bytes!("../../src/video/testdata/tones-aac-frag.mp4");

/// The renditions as MPEG-TS segments (MPEG-2 with its AAC sound, cut by
/// ffmpeg's HLS muxer), in [`RENDITIONS`]' order, starting at
/// [`TS_STARTS`]. Natively only: the web's build has no `video` feature,
/// which remuxes them.
#[cfg(not(target_arch = "wasm32"))]
const TS_RENDITIONS: [[&[u8]; 3]; 2] = [
    [
        include_bytes!("../../src/video/testdata/bars-mpeg2-0.ts"),
        include_bytes!("../../src/video/testdata/bars-mpeg2-1.ts"),
        include_bytes!("../../src/video/testdata/bars-mpeg2-2.ts"),
    ],
    [
        include_bytes!("../../src/video/testdata/bars-mpeg2-small-0.ts"),
        include_bytes!("../../src/video/testdata/bars-mpeg2-small-1.ts"),
        include_bytes!("../../src/video/testdata/bars-mpeg2-small-2.ts"),
    ],
];
#[cfg(target_arch = "wasm32")]
const TS_RENDITIONS: [[&[u8]; 3]; 0] = [];
/// Where each MPEG-TS segment starts in the clip (the playlist's `EXTINF`
/// durations before it).
const TS_STARTS: [Duration; 3] = [
    Duration::ZERO,
    Duration::from_millis(400),
    Duration::from_millis(800),
];

/// The clip's length, and how many times the stream plays it.
const CLIP: Duration = Duration::from_secs(1);
const REPEATS: u32 = 30;

// ---- The "server": a fragmented MP4 cut as a CDN would serve it, or
// MPEG-TS segments --------------------------------------------------------

/// A rendition: its init segment (none for MPEG-TS), and its media
/// segments with where each starts in the clip (what a playlist says).
struct Clip {
    init: Option<Vec<u8>>,
    segments: Vec<(Duration, Vec<u8>)>,
}

/// The top-level boxes of `b`: where each starts and ends, its type.
fn boxes(b: &[u8]) -> Vec<(usize, usize, [u8; 4])> {
    let mut out = Vec::new();
    let mut at = 0;
    while at + 8 <= b.len() {
        let size = u32::from_be_bytes(b[at..at + 4].try_into().unwrap()) as usize;
        let kind: [u8; 4] = b[at + 4..at + 8].try_into().unwrap();
        let size = match size {
            0 => b.len() - at,
            1 => u64::from_be_bytes(b[at + 8..at + 16].try_into().unwrap()) as usize,
            s => s,
        };
        if size < 8 || at + size > b.len() {
            break;
        }
        out.push((at, at + size, kind));
        at += size;
    }
    out
}

/// The body of the box at `path` inside `b`.
fn find<'a>(b: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    let (first, rest) = path.split_first()?;
    let (s, e, _) = boxes(b).into_iter().find(|bx| &bx.2 == *first)?;
    let body = &b[s + 8..e];
    if rest.is_empty() {
        Some(body)
    } else {
        find(body, rest)
    }
}

fn be32(b: &[u8], at: usize) -> u64 {
    u64::from(u32::from_be_bytes(b[at..at + 4].try_into().unwrap()))
}

/// Cut a fragmented MP4: what comes before the first `moof` is the init
/// segment; each `moof` with its `mdat` is a media segment, starting at its
/// `tfdt` (in the track's timescale, the `mdhd`'s).
fn cut(file: &[u8]) -> Clip {
    let tops = boxes(file);
    let first = tops
        .iter()
        .position(|b| &b.2 == b"moof")
        .expect("a fragmented MP4");
    let init = file[..tops[first].0].to_vec();
    let mdhd = find(&init, &[b"moov", b"trak", b"mdia", b"mdhd"]).expect("a track");
    let timescale = be32(mdhd, if mdhd[0] == 1 { 20 } else { 12 }).max(1);
    let mut segments = Vec::new();
    let mut i = first;
    while i < tops.len() {
        if &tops[i].2 != b"moof" {
            i += 1;
            continue;
        }
        let Some(mdat) = (i + 1..tops.len()).find(|&j| &tops[j].2 == b"mdat") else {
            break;
        };
        let moof = &file[tops[i].0..tops[i].1];
        let tfdt = find(&moof[8..], &[b"traf", b"tfdt"]).expect("a tfdt");
        let ticks = if tfdt[0] == 1 {
            u64::from_be_bytes(tfdt[4..12].try_into().unwrap())
        } else {
            be32(tfdt, 4)
        };
        let at = Duration::from_nanos(
            (u128::from(ticks) * 1_000_000_000 / u128::from(timescale)) as u64,
        );
        segments.push((at, file[tops[i].0..tops[mdat].1].to_vec()));
        i = mdat + 1;
    }
    Clip {
        init: Some(init),
        segments,
    }
}

/// A rendition's MPEG-TS segments, as they are.
fn ts_clip(segments: &[&[u8]; 3]) -> Clip {
    Clip {
        init: None,
        segments: TS_STARTS
            .iter()
            .zip(segments)
            .map(|(at, s)| (*at, s.to_vec()))
            .collect(),
    }
}

/// The stream as the app fetches it: which rendition, and what was fed.
struct Fetcher {
    feed: VideoFeed,
    renditions: Vec<Clip>,
    sound: Clip,
    /// The rendition asked for (the quality button's).
    quality: Arc<AtomicUsize>,
    /// The init segment last fed to each track (the video's rendition).
    fed_init: Mutex<[Option<usize>; 2]>,
    /// Shows the window again (what's buffered moved, the status may
    /// have), once the app runs.
    redraw: Mutex<Option<Box<dyn Fn() + Send>>>,
}

impl Fetcher {
    /// Fetch and feed what holds `from` on `track`: the segment of the
    /// clip's pass `from` is in, after the rendition's init segment if
    /// it's another than the last fed. Each pass is a discontinuity.
    fn fetch(&self, track: StreamTrack, from: Duration) {
        let pass = (from.as_secs_f64() / CLIP.as_secs_f64()).floor() as u32;
        if pass >= REPEATS {
            return;
        }
        let (which, clip) = match track {
            StreamTrack::Video => {
                let q = self
                    .quality
                    .load(Ordering::Relaxed)
                    .min(self.renditions.len() - 1);
                (q, &self.renditions[q])
            }
            _ => (0, &self.sound),
        };
        let slot = usize::from(track == StreamTrack::Audio);
        let t = self.feed.track(track);
        // (MPEG-TS segments have none: each says its own settings.)
        if let Some(init) = &clip.init {
            let mut fed = self.fed_init.lock().unwrap();
            if fed[slot] != Some(which) {
                if let Err(e) = t.init(init.clone()) {
                    eprintln!("videostream: the {track:?} init segment: {e}");
                    return;
                }
                fed[slot] = Some(which);
            }
        }
        let base = CLIP * pass;
        let within = from.saturating_sub(base) + Duration::from_millis(1);
        let i = clip
            .segments
            .iter()
            .rposition(|(at, _)| *at <= within)
            .unwrap_or(0);
        let (at, bytes) = &clip.segments[i];
        t.discontinuity(u64::from(pass));
        let fed = match clip.init {
            Some(_) => t.segment(base + *at, bytes.clone()),
            None => t.ts_segment(base + *at, bytes.clone()),
        };
        if let Err(e) = fed {
            eprintln!("videostream: a {track:?} segment: {e}");
        }
        if let Some(redraw) = &*self.redraw.lock().unwrap() {
            redraw();
        }
    }
}

/// The stream playing, and the controls of the app's network.
struct Stream {
    video: Video,
    fetcher: Arc<Fetcher>,
    /// Each fetch takes this long (ms).
    delay: Arc<AtomicUsize>,
    /// The network is down: fetches wait.
    stalled: Arc<AtomicBool>,
}

/// Open the stream: of fragmented MP4 (the sound a rendition of its own),
/// or of MPEG-TS segments (`ts`: the sound in them).
fn open(options: VideoOptions, ahead: Duration, ts: bool) -> Result<Stream, String> {
    if ts && TS_RENDITIONS.is_empty() {
        return Err("this example plays MPEG-TS segments natively only".into());
    }
    let stream = StreamOptions::new()
        .duration(CLIP * REPEATS)
        .separate_audio(!ts)
        .ahead(ahead);
    let (video, feed) = Video::open_stream(stream, options).map_err(|e| e.to_string())?;
    let renditions = if ts {
        TS_RENDITIONS.iter().map(ts_clip).collect()
    } else {
        RENDITIONS.iter().map(|(_, c)| cut(c)).collect()
    };
    let fetcher = Arc::new(Fetcher {
        feed: feed.clone(),
        renditions,
        sound: cut(SOUND),
        quality: Arc::new(AtomicUsize::new(0)),
        fed_init: Mutex::new([None, None]),
        redraw: Mutex::new(None),
    });
    let delay = Arc::new(AtomicUsize::new(60));
    let stalled = Arc::new(AtomicBool::new(false));
    #[cfg(not(target_arch = "wasm32"))]
    {
        // The app's network: a thread that fetches, one at a time.
        let (tx, rx) = std::sync::mpsc::channel::<(StreamTrack, Duration)>();
        let (f, d, s) = (fetcher.clone(), delay.clone(), stalled.clone());
        std::thread::spawn(move || {
            for (track, from) in rx {
                while s.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                std::thread::sleep(Duration::from_millis(d.load(Ordering::Relaxed) as u64));
                f.fetch(track, from);
            }
        });
        // The start is the app's to fetch; then the video asks.
        let _ = tx.send((StreamTrack::Video, Duration::ZERO));
        if !ts {
            let _ = tx.send((StreamTrack::Audio, Duration::ZERO));
        }
        feed.on_need(move |track, from| {
            let _ = tx.send((track, from));
        });
    }
    #[cfg(target_arch = "wasm32")]
    {
        // No threads in the page: fed as it's asked.
        fetcher.fetch(StreamTrack::Video, Duration::ZERO);
        if !ts {
            fetcher.fetch(StreamTrack::Audio, Duration::ZERO);
        }
        let f = fetcher.clone();
        feed.on_need(move |track, from| f.fetch(track, from));
    }
    Ok(Stream {
        video,
        fetcher,
        delay,
        stalled,
    })
}

// ---- The app ----------------------------------------------------------------

struct State {
    stream: Option<Arc<Stream>>,
    error: Option<String>,
    /// The frame showing's time (from the video's frame callback).
    position: Duration,
}

fn secs(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64())
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    let Some(stream) = state.stream.clone() else {
        return column(vec![
            heading(cx, "Video stream"),
            label(cx, state.error.clone().unwrap_or_default()),
        ])
        .gap(theme.spacing.md)
        .padding(Insets::uniform(theme.spacing.lg))
        .grow(1.0);
    };
    let video = stream.video.clone();
    let duration = video.duration().unwrap_or(Duration::ZERO);
    let fraction = if duration.is_zero() {
        0.0
    } else {
        state.position.as_secs_f64() / duration.as_secs_f64()
    };
    let status = match video.status() {
        VideoStatus::Failed(e) => format!("failed: {e}"),
        other => format!("{other:?}").to_lowercase(),
    };
    let sound = match video.sound() {
        VideoSound::Plays { codec } => format!("sound: {codec}"),
        VideoSound::Silent { reason } => format!("silent ({reason})"),
        _ => "no sound yet".to_owned(),
    };
    let size = video.size();
    let info = format!(
        "{} / {} s · buffered to {} s · {}×{} · {} · {status} · {sound}",
        secs(state.position),
        secs(duration),
        secs(video.buffered()),
        size.width,
        size.height,
        video.decoder(),
    );
    let (toggle, seek) = (video.clone(), video.clone());
    let play_label = if video.is_playing() { "Pause" } else { "Play" };
    let quality = stream.fetcher.quality.load(Ordering::Relaxed);
    let mut qualities = vec![label(cx, "Quality:")];
    for (i, (name, _)) in RENDITIONS.iter().enumerate() {
        let q = stream.fetcher.quality.clone();
        let text = if i == quality {
            format!("• {name}")
        } else {
            (*name).to_owned()
        };
        // From the next segment fetched on.
        qualities.push(button(cx, text).on_tap(cx, move |_| q.store(i, Ordering::Relaxed)));
    }
    let slow = stream.delay.clone();
    let is_slow = slow.load(Ordering::Relaxed) > 100;
    qualities.push(checkbox(cx, "Slow network", is_slow, move |_| {
        let d = if slow.load(Ordering::Relaxed) > 100 {
            60
        } else {
            900
        };
        slow.store(d, Ordering::Relaxed);
    }));
    column(vec![
        video_view(cx, &video),
        row(vec![
            button(cx, play_label).on_tap(cx, move |_| {
                if toggle.is_playing() {
                    toggle.pause();
                } else {
                    toggle.play();
                }
            }),
            slider(cx, fraction, move |_, f| {
                seek.seek(duration.mul_f64(f.clamp(0.0, 1.0)));
            })
            .a11y_label("Position")
            .grow(1.0),
        ])
        .gap(theme.spacing.md)
        .align(Align::Center, Align::Center),
        row(qualities)
            .gap(theme.spacing.md)
            .align(Align::Start, Align::Center),
        label(cx, info),
    ])
    .gap(theme.spacing.sm)
    .padding(Insets::uniform(theme.spacing.md))
    .grow(1.0)
}

fn app(options: VideoOptions, ts: bool) -> App<State> {
    let (stream, error) = match open(options, Duration::from_secs(10), ts) {
        Ok(s) => (Some(Arc::new(s)), None),
        Err(e) => (None, Some(e)),
    };
    let app = App::new(
        State {
            stream: stream.clone(),
            error,
            position: Duration::ZERO,
        },
        view,
    )
    .title("Stipple Video Stream")
    .logical_size(Size::new(620.0, 460.0));
    if let Some(stream) = stream {
        let handle = app.handle();
        let h = handle.clone();
        *stream.fetcher.redraw.lock().unwrap() = Some(Box::new(move || h.update(|_| {})));
        stream.video.on_frame(move |f| {
            let t = f.timestamp;
            handle.update(move |s| s.position = t);
        });
    }
    app
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--selftest") {
        match selftest() {
            Ok(done) => println!("videostream: selftest ok ({done})"),
            Err(e) => {
                println!("videostream: selftest FAILED: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    // A page can't start sound by itself: muted there.
    let options = VideoOptions::new()
        .autoplay(true)
        .muted(cfg!(target_arch = "wasm32"));
    app(options, args.iter().any(|a| a == "--ts")).run();
}

// ---- Self-test ----------------------------------------------------------------

/// What the self-test goes through: see the top of the file.
fn selftest() -> Result<String, String> {
    stipple::anim::set_reduced_motion(Some(true));
    let fragmented = selftest_fragmented()?;
    if TS_RENDITIONS.is_empty() {
        return Ok(fragmented);
    }
    let ts = selftest_ts()?;
    Ok(format!("{fragmented}; {ts}"))
}

/// The stream of fragmented MP4: all of the self-test but MPEG-TS.
fn selftest_fragmented() -> Result<String, String> {
    // 2 s ahead: a stall shows soon.
    let stream = Arc::new(open(
        VideoOptions::new().muted(true),
        Duration::from_secs(2),
        false,
    )?);
    let video = stream.video.clone();
    let mut app = App::new(
        State {
            stream: Some(stream.clone()),
            error: None,
            position: Duration::ZERO,
        },
        view,
    )
    .logical_size(Size::new(620.0, 460.0));
    let failed = || match video.status() {
        VideoStatus::Failed(e) => Err(format!("the video failed: {e}")),
        _ => Ok(()),
    };
    wait("the first frame", || {
        failed()?;
        Ok(video.frame().is_some())
    })?;
    check_picture(&app.render_once()).map_err(|e| format!("the first frame: {e}"))?;
    let first = video.size();

    // Across the first discontinuity, at 1 s.
    video.play();
    wait("1.5 s played", || {
        failed()?;
        Ok(video.position() >= Duration::from_millis(1500))
    })?;

    // The small rendition, from the next segment fetched.
    stream.fetcher.quality.store(1, Ordering::Relaxed);
    wait("the small rendition's frames", || {
        failed()?;
        Ok(video
            .frame()
            .is_some_and(|f| f.image.size() == PhysicalSize::new(80, 60)))
    })?;
    check_picture(&app.render_once()).map_err(|e| format!("the small rendition: {e}"))?;

    // Where nothing was fed: asked for, buffering meanwhile, then on.
    let target = Duration::from_millis(12_300);
    video.seek(target);
    wait("the seek to 12.3 s", || {
        failed()?;
        Ok(video.position() >= target && video.status() == VideoStatus::Playing)
    })?;

    // The network stalls: it plays what's fed, waits, and goes on.
    stream.stalled.store(true, Ordering::Relaxed);
    wait("buffering", || {
        failed()?;
        Ok(video.status() == VideoStatus::Buffering)
    })?;
    let held = video.position();
    if video.buffered() > held + Duration::from_millis(500) {
        return Err(format!(
            "buffering at {held:?} with {:?} buffered",
            video.buffered()
        ));
    }
    stream.stalled.store(false, Ordering::Relaxed);
    wait("playing again", || {
        failed()?;
        Ok(video.status() == VideoStatus::Playing && video.position() > held)
    })?;
    check_picture(&app.render_once()).map_err(|e| format!("after the stall: {e}"))?;
    let sound = match video.sound() {
        VideoSound::Plays { codec } => format!("{codec} sound, muted"),
        VideoSound::Silent { reason } => format!("silent: {reason}"),
        _ => "no sound".to_owned(),
    };
    Ok(format!(
        "{} decodes it, {}×{} then 80×60, {sound}",
        video.decoder(),
        first.width,
        first.height
    ))
}

/// The stream of MPEG-TS segments: its first frame, a discontinuity
/// played across, the small rendition from the next segment fetched.
fn selftest_ts() -> Result<String, String> {
    let stream = Arc::new(open(
        VideoOptions::new().muted(true),
        Duration::from_secs(2),
        true,
    )?);
    let video = stream.video.clone();
    let mut app = App::new(
        State {
            stream: Some(stream.clone()),
            error: None,
            position: Duration::ZERO,
        },
        view,
    )
    .logical_size(Size::new(620.0, 460.0));
    let failed = || match video.status() {
        VideoStatus::Failed(e) => Err(format!("the MPEG-TS stream failed: {e}")),
        _ => Ok(()),
    };
    wait("the MPEG-TS stream's first frame", || {
        failed()?;
        Ok(video.frame().is_some())
    })?;
    check_picture(&app.render_once()).map_err(|e| format!("MPEG-TS's first frame: {e}"))?;
    video.play();
    wait("1.5 s of MPEG-TS played", || {
        failed()?;
        Ok(video.position() >= Duration::from_millis(1500))
    })?;
    stream.fetcher.quality.store(1, Ordering::Relaxed);
    wait("the small MPEG-TS rendition's frames", || {
        failed()?;
        Ok(video
            .frame()
            .is_some_and(|f| f.image.size() == PhysicalSize::new(80, 60)))
    })?;
    check_picture(&app.render_once()).map_err(|e| format!("MPEG-TS's small rendition: {e}"))?;
    let sound = match video.sound() {
        VideoSound::Plays { codec } => format!("{codec} sound, muted"),
        VideoSound::Silent { reason } => format!("silent: {reason}"),
        _ => "no sound".to_owned(),
    };
    Ok(format!(
        "MPEG-TS: {} decodes it, then 80×60, {sound}",
        video.decoder()
    ))
}

fn wait(what: &str, mut ok: impl FnMut() -> Result<bool, String>) -> Result<(), String> {
    let start = std::time::Instant::now();
    while !ok().map_err(|e| format!("waiting for {what}: {e}"))? {
        if start.elapsed() > Duration::from_secs(30) {
            return Err(format!("timed out waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// The video's area (the upper middle of the window) shows a picture: not
/// black, and of several colors (the clip's).
fn check_picture(frame: &Pixmap) -> Result<(), String> {
    let (w, h) = (frame.size().width, frame.size().height);
    let mut colors = std::collections::HashSet::new();
    let mut lit = 0;
    let mut n = 0;
    for gy in 1..8 {
        for gx in 1..8 {
            let (x, y) = (w * gx / 8, h * gy / 16 + h / 8);
            let Some(px) = frame.pixel(x, y) else {
                continue;
            };
            n += 1;
            if px[0] as u32 + px[1] as u32 + px[2] as u32 > 60 {
                lit += 1;
            }
            colors.insert([px[0] / 64, px[1] / 64, px[2] / 64]);
        }
    }
    if lit * 2 < n || colors.len() < 2 {
        return Err(format!(
            "no picture: {lit} of {n} samples lit, {} colors",
            colors.len()
        ));
    }
    Ok(())
}

stipple::web_app!(main);
