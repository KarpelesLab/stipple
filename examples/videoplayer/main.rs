//! A video player: a clip (or the file given) playing in a `video_view`,
//! with play and pause, a seek bar, looping, mute and volume, and what
//! decodes it.
//!
//! ```sh
//! cargo run --example videoplayer --features video            # the bundled clip, silent
//! cargo run --example videoplayer --features video,audio      # with its sound (Opus)
//! cargo run --example videoplayer --features video -- FILE    # an MP4 or Matroska file
//! cargo run --example videoplayer --features video,mtl        # drawn by Metal (macOS)
//! cargo run --example videoplayer --features video -- --selftest [DIR]
//! cargo run --example videoplayer --features video,audio -- --log   # a line per second played
//! ```
//!
//! `android.rs` is this example as an Android app (see there for the APK).
//!
//! The bundled clip is H.264 in MP4 (`clip.mp4`), which VideoToolbox decodes
//! on macOS and iOS (its buffers drawn by Metal without a copy), VA-API on
//! Linux, Media Foundation on Windows and `MediaCodec` on Android, and with
//! the `h264` feature oxideav's software decoder where none of them can;
//! without it, the same clip in MPEG-2 (`clip.mkv`) plays there through
//! oxideav's MPEG-2 decoder. (`--features video,h264,hevc,av1,vp9` and a
//! file's path play H.264, HEVC, AV1 and VP9 everywhere; build it
//! `--release`.) In the browser, the MP4 plays in a `<video>` the GPU
//! renderer draws from.
//!
//! Both clips have a sound track, in Opus (which needs the `audio` feature
//! natively): a blip as each second starts, a step higher each time, so the
//! counter in the picture and the sound can be checked against each other.
//! In the browser the clip starts muted, as a page can't start sound by
//! itself: untick Mute.
//!
//! **The log** (`--log`; always on Android and iOS, in logcat under the
//! `stipple` tag there): what plays it, then a line as each second of the
//! clip starts and at each change of state, with the frame's time, how long
//! the app has run, and how much sound the output has asked the mixer for
//! (with the frames it had to play as silence, the track not decoded in
//! time). The picture follows the sound where, from one line to the next
//! while it plays, the frame's time moves by what the output played.
//!
//! **Self-test** (`--selftest`): off screen, each clip this platform plays
//! (the MPEG-2 one everywhere) must show its first frame in the window (the
//! picture's middle not black, and colorful), then play: its position has to
//! move on (by the sound's clock where its sound plays, muted here). Prints
//! `videoplayer: selftest ok (...)` with the decoders and the sound used;
//! with a directory, writes each clip's window there as a PNG.

use std::time::Duration;
use stipple::prelude::*;
use stipple::video::{Video, VideoError, VideoOptions, VideoSound, VideoStatus, video_view};

const CLIP_H264: &[u8] = include_bytes!("clip.mp4");
#[cfg(not(target_arch = "wasm32"))]
const CLIP_MPEG2: &[u8] = include_bytes!("clip.mkv");
/// The browser plays the MP4 (and no browser plays MPEG-2).
#[cfg(target_arch = "wasm32")]
const CLIP_MPEG2: &[u8] = &[];

struct State {
    video: Option<Video>,
    error: Option<String>,
    /// The frame showing's time (from the video's frame callback).
    position: Duration,
    /// With `--log`: the log, and the last frame for it.
    log: Option<std::cell::RefCell<Log>>,
    shown: Option<Shown>,
}

/// The file given, else the H.264 clip, else (no hardware decoder) the
/// MPEG-2 one.
fn open(path: Option<&str>, options: VideoOptions) -> Result<Video, VideoError> {
    if let Some(path) = path {
        return Video::open_file(path, options);
    }
    match Video::open(CLIP_H264, options) {
        Err(VideoError::Unsupported(why)) if !cfg!(target_arch = "wasm32") => {
            println!("videoplayer: H.264 unsupported here ({why}); playing the MPEG-2 clip");
            Video::open(CLIP_MPEG2, options)
        }
        other => other,
    }
}

fn secs(d: Duration) -> String {
    format!("{:.1}", d.as_secs_f64())
}

fn view(state: &State, cx: &mut Cx<State>) -> Element {
    let theme = *cx.theme();
    if let (Some(log), Some(video), Some(shown)) = (&state.log, &state.video, state.shown) {
        log.borrow_mut().line(video, shown);
    }
    let Some(video) = state.video.clone() else {
        return column(vec![
            heading(cx, "Video"),
            label(
                cx,
                state.error.clone().unwrap_or_else(|| "No video.".into()),
            ),
        ])
        .gap(theme.spacing.md)
        .padding(Insets::uniform(theme.spacing.lg))
        .grow(1.0);
    };
    let duration = video.duration().unwrap_or(Duration::ZERO);
    let fraction = if duration.is_zero() {
        0.0
    } else {
        state.position.as_secs_f64() / duration.as_secs_f64()
    };
    let toggle = video.clone();
    let seek = video.clone();
    let looping = video.clone();
    let mute = video.clone();
    let volume = video.clone();
    let size = video.size();
    let status = match video.status() {
        VideoStatus::Failed(e) => format!("failed: {e}"),
        other => format!("{other:?}").to_lowercase(),
    };
    let sound = match video.sound() {
        VideoSound::None => "no sound track".to_owned(),
        VideoSound::Plays { codec } => format!("sound: {codec}"),
        VideoSound::Silent { reason } => format!("silent ({reason})"),
        _ => String::new(),
    };
    let info = format!(
        "{} / {} s · {}×{} · {} · {status} · {sound}",
        secs(state.position),
        secs(duration),
        size.width,
        size.height,
        video.decoder(),
    );
    let play_label = if video.is_playing() { "Pause" } else { "Play" };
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
            checkbox(cx, "Loop", video.is_looping(), move |_| {
                looping.set_looping(!looping.is_looping());
            }),
        ])
        .gap(theme.spacing.md)
        .align(Align::Center, Align::Center),
        row(vec![
            checkbox(cx, "Mute", video.is_muted(), move |_| {
                mute.set_muted(!mute.is_muted());
            }),
            slider(cx, f64::from(video.volume()), move |_, v| {
                volume.set_volume(v.clamp(0.0, 1.0) as f32);
            })
            .a11y_label("Volume")
            .grow(1.0),
        ])
        .gap(theme.spacing.md)
        .align(Align::Center, Align::Center),
        label(cx, info),
    ])
    .gap(theme.spacing.sm)
    .padding(Insets::uniform(theme.spacing.md))
    .grow(1.0)
}

/// What `--log` prints: see the top of the file.
struct Log {
    start: std::time::Instant,
    /// The clip's second and the state last written.
    last: Option<(u64, String)>,
}

/// A frame as it was shown, for the log: its time, when, and the output's
/// counters then (where the video has sound: frames asked for, the mixer's
/// rate, underrun frames, voices).
#[derive(Clone, Copy)]
struct Shown {
    time: Duration,
    at: std::time::Instant,
    sound: Option<(u64, u32, u64, u32)>,
}

impl Log {
    fn line(&mut self, video: &Video, shown: Shown) {
        let state = format!(
            "{}{} volume {:.2}",
            format!("{:?}", video.status()).to_lowercase(),
            if video.is_muted() { " muted" } else { "" },
            video.volume()
        );
        let now = (shown.time.as_secs(), state);
        if self.last.as_ref() == Some(&now) {
            return;
        }
        let sound = match shown.sound {
            Some((frames, rate, underruns, voices)) => format!(
                "output asked for {:.3} s ({underruns} underrun frames, {voices} voices)",
                frames as f64 / f64::from(rate.max(1)),
            ),
            None => "no sound".to_owned(),
        };
        println!(
            "videoplayer: frame {:.3} s, {}, run {:.3} s, {sound}",
            shown.time.as_secs_f64(),
            now.1,
            (shown.at - self.start).as_secs_f64()
        );
        self.last = Some(now);
    }
}

fn app(path: Option<&str>, options: VideoOptions, log: bool) -> App<State> {
    let (video, error) = match open(path, options) {
        Ok(v) => (Some(v), None),
        Err(e) => (None, Some(e.to_string())),
    };
    if log {
        match (&video, &error) {
            (Some(v), _) => println!(
                "videoplayer: {} decodes it, {:?}, {:?} long, sound: {:?}",
                v.decoder(),
                v.size(),
                v.duration().unwrap_or_default(),
                v.sound()
            ),
            (None, e) => println!("videoplayer: no video: {e:?}"),
        }
    }
    let app = App::new(
        State {
            video: video.clone(),
            error,
            position: Duration::ZERO,
            log: log.then(|| {
                std::cell::RefCell::new(Log {
                    start: std::time::Instant::now(),
                    last: None,
                })
            }),
            shown: None,
        },
        view,
    )
    .title("Stipple Video")
    .logical_size(Size::new(560.0, 420.0));
    if let Some(video) = video {
        let handle = app.handle();
        // The output's own counters, only where the video opened one.
        let audio = (log && matches!(video.sound(), VideoSound::Plays { .. }))
            .then(stipple::audio::Audio::shared);
        video.on_frame(move |f| {
            let shown = log.then(|| Shown {
                time: f.timestamp,
                at: std::time::Instant::now(),
                sound: audio.as_ref().map(|a| {
                    let s = a.stats();
                    (s.frames, a.rate(), s.underruns, s.voices)
                }),
            });
            let t = f.timestamp;
            handle.update(move |s| {
                s.position = t;
                s.shown = shown;
            });
        });
    }
    app
}

pub fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--selftest") {
        let out = args
            .iter()
            .find(|a| !a.starts_with("--"))
            .map(String::as_str);
        match selftest(out) {
            Ok(used) => println!("videoplayer: selftest ok ({used})"),
            Err(e) => {
                println!("videoplayer: selftest FAILED: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    let path = args
        .iter()
        .find(|a| !a.starts_with("--"))
        .map(String::as_str);
    // A page can't start sound by itself: muted there until Mute is
    // unticked (a tap, which lets it).
    let options = VideoOptions::new()
        .autoplay(true)
        .looping(true)
        .muted(cfg!(target_arch = "wasm32"));
    let log =
        cfg!(any(target_os = "android", target_os = "ios")) || args.iter().any(|a| a == "--log");
    let app = app(path, options, log);
    // Built with a GPU backend, drawn with it: VideoToolbox's buffers then
    // reach Metal as they are.
    #[cfg(any(feature = "mtl", feature = "vk", feature = "gl", feature = "d3d"))]
    let app = app.renderer(stipple::render::Renderer::Gpu);
    app.run();
}

/// Each clip this platform plays shows in the window and plays.
fn selftest(png_dir: Option<&str>) -> Result<String, String> {
    stipple::anim::set_reduced_motion(Some(true));
    let mut used = Vec::new();
    for (name, clip) in [("MPEG-2", CLIP_MPEG2), ("H.264", CLIP_H264)] {
        let video = match Video::open(clip, VideoOptions::new().muted(true)) {
            Ok(v) => v,
            Err(VideoError::Unsupported(why)) if name == "H.264" => {
                println!("videoplayer: H.264 skipped: {why}");
                continue;
            }
            Err(e) => return Err(format!("{name}: {e}")),
        };
        let mut app = App::new(
            State {
                video: Some(video.clone()),
                error: None,
                position: Duration::ZERO,
                log: None,
                shown: None,
            },
            view,
        )
        .logical_size(Size::new(560.0, 420.0));
        wait(&format!("{name}'s first frame"), || video.frame().is_some())?;
        let frame = app.render_once();
        check_picture(&frame).map_err(|e| format!("{name}: {e}"))?;
        video.play();
        wait(&format!("{name} to play"), || {
            video.position() >= Duration::from_millis(500)
        })?;
        if let VideoStatus::Failed(e) = video.status() {
            return Err(format!("{name}: {e}"));
        }
        let frame = app.render_once();
        check_picture(&frame).map_err(|e| format!("{name}, playing: {e}"))?;
        if let Some(dir) = png_dir {
            let path = std::path::Path::new(dir).join(format!(
                "videoplayer-{}.png",
                name.replace(['.', '-'], "").to_lowercase()
            ));
            frame
                .save_png(&path)
                .map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let sound = match video.sound() {
            VideoSound::Plays { codec } => format!("{codec} sound, muted"),
            VideoSound::Silent { reason } => format!("silent: {reason}"),
            _ => "no sound".to_owned(),
        };
        used.push(format!("{name}: {} ({sound})", video.decoder()));
    }
    Ok(used.join(", "))
}

fn wait(what: &str, mut ok: impl FnMut() -> bool) -> Result<(), String> {
    let start = std::time::Instant::now();
    while !ok() {
        if start.elapsed() > Duration::from_secs(20) {
            return Err(format!("timed out waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(())
}

/// The video's area (the upper middle of the window) shows a picture: not
/// black, and of several colors (the test pattern's).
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
    if lit * 2 < n || colors.len() < 4 {
        return Err(format!(
            "no picture: {lit} of {n} samples lit, {} colors",
            colors.len()
        ));
    }
    Ok(())
}

stipple::web_app!(main);
