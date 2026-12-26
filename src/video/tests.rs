//! Playing the committed clips: one second at 10 frames per second, 160×120,
//! red on the left and blue on the right for half a second, then lime and
//! yellow. `bars-mpeg2.mkv` (MPEG-2 in Matroska, closed GOPs, B-frames)
//! decodes in software everywhere; `bars-h264.mp4` (H.264 Main with
//! B-frames, in MP4) through the platform's decoder: VideoToolbox, VA-API,
//! Media Foundation or `MediaCodec`. A platform decoder that can't be
//! opened (there's none; the GPU's driver refuses another one, as a busy
//! one does) skips those tests, at the start or at a seek, which opens
//! VA-API's again; one that opens and decodes wrong fails them. With
//! `STIPPLE_REQUIRE_VIDEO` set, the decoder must open (CI's Windows and
//! Android runs).
//!
//! With the `h264`, `hevc`, `av1` and `vp9` features, that clip,
//! `bars-hevc.mp4` (x265, Main with B-frames, `hvc1`), `bars-av1.mp4`
//! (SVT-AV1 in fragmented MP4, as CMAF segments are) and `bars-vp9.webm`
//! with `bars-vp9.mp4` (libvpx-vp9 in WebM, and the same remuxed into MP4
//! with its `vpcC` record: key frames at 0 and 0.5 s, a hidden alternate
//! reference frame in a superframe at 0.1 s) decode in software
//! everywhere, checked the same way. The VP9 clips were made from the
//! MPEG-2 one with ffmpeg 9.0.1 and libvpx, in two passes:
//!
//! ```text
//! vp9="-c:v libvpx-vp9 -crf 24 -b:v 0 -g 5 -keyint_min 5 -auto-alt-ref 1
//!   -arnr-maxframes 7 -arnr-strength 5 -lag-in-frames 25 -deadline good -cpu-used 1"
//! ffmpeg -i bars-mpeg2.mkv $vp9 -pass 1 -passlogfile p -f null -
//! ffmpeg -i bars-mpeg2.mkv $vp9 -pass 2 -passlogfile p -an bars-vp9.webm
//! ffmpeg -i bars-vp9.webm -c copy bars-vp9.mp4
//! ```

use super::player::Stream;
use super::*;
use crate::geometry::{Rect, ScaleFactor, Size};
use crate::render::{Color, Pixmap, Scene, SoftwareRenderer};
use std::time::Instant;

const MPEG2: &[u8] = include_bytes!("testdata/bars-mpeg2.mkv");
const H264: &[u8] = include_bytes!("testdata/bars-h264.mp4");
const HEVC: &[u8] = include_bytes!("testdata/bars-hevc.mp4");
const AV1: &[u8] = include_bytes!("testdata/bars-av1.mp4");
const VP9: &[u8] = include_bytes!("testdata/bars-vp9.webm");
#[cfg(feature = "vp9")]
const VP9_MP4: &[u8] = include_bytes!("testdata/bars-vp9.mp4");

const RED: [u8; 3] = [255, 0, 0];
const BLUE: [u8; 3] = [0, 0, 255];
const LIME: [u8; 3] = [0, 255, 0];
const YELLOW: [u8; 3] = [255, 255, 0];

/// `image` drawn into a scene its size.
fn scene_of(image: &Arc<ExternalImage>) -> Scene {
    let size = image.size();
    let (w, h) = (size.width as f64, size.height as f64);
    let mut scene = Scene::new(Size::new(w, h));
    scene.draw_external(Rect::from_xywh(0.0, 0.0, w, h), image);
    scene
}

fn on_cpu(image: &Arc<ExternalImage>) -> Pixmap {
    SoftwareRenderer::new()
        .background(Color::BLACK)
        .render(scene_of(image), ScaleFactor::IDENTITY)
}

/// The left and right halves' colors are about `left` and `right`.
fn assert_halves(p: &Pixmap, left: [u8; 3], right: [u8; 3], what: &str) {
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

/// How long a test waits for another thread to get somewhere: only a
/// test that would hang runs into it, however loaded the machine.
const PATIENCE: Duration = Duration::from_secs(120);

fn wait_until(what: &str, mut ok: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ok() {
        assert!(start.elapsed() < PATIENCE, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Whether a platform decoder that can't be opened skips the test rather
/// than failing it.
fn may_skip() -> bool {
    std::env::var_os("STIPPLE_REQUIRE_VIDEO").is_none()
}

/// Wait until `ok` of a playing video; `false` (the test skips) if its
/// decoder couldn't be opened again on the way (VA-API's is at a seek).
/// Any other failure of the video fails the test, at once.
fn reached(video: &Video, what: &str, mut ok: impl FnMut() -> bool) -> bool {
    let mut failed = None;
    wait_until(what, || {
        if let VideoStatus::Failed(e) = video.status() {
            failed = Some(e);
        }
        failed.is_some() || ok()
    });
    match failed {
        None => true,
        Some(VideoError::Unsupported(why)) if may_skip() => {
            eprintln!("skipping: the decoder didn't open again: {why}");
            false
        }
        Some(e) => panic!("waiting for {what}: the video failed: {e}"),
    }
}

#[test]
fn an_mpeg2_stream_decodes_in_software_in_presentation_order() {
    let mut s = Stream::open(Source::Bytes(MPEG2.into()), true).unwrap();
    assert_eq!(s.decoder_name(), "software");
    assert_eq!(s.size, PhysicalSize::new(160, 120));
    assert_eq!(s.duration, Some(Duration::from_secs(1)));
    let mut times = Vec::new();
    while let Some(f) = s.next().unwrap() {
        if times.is_empty() {
            assert_halves(&on_cpu(&f.image), RED, BLUE, "the first frame");
        }
        times.push(f.time.as_millis());
        if times.len() == 10 {
            assert_halves(&on_cpu(&f.image), LIME, YELLOW, "the last frame");
        }
    }
    assert_eq!(times, (0..10).map(|i| i * 100).collect::<Vec<_>>());

    // Seeking lands on the frame at (or just after) the time asked for.
    let f = s.seek(Duration::from_millis(700)).unwrap().unwrap();
    assert_eq!(f.time, Duration::from_millis(700));
    assert_halves(&on_cpu(&f.image), LIME, YELLOW, "after seeking");
    let f = s.seek(Duration::from_millis(260)).unwrap().unwrap();
    assert_eq!(f.time, Duration::from_millis(300));
    assert_halves(&on_cpu(&f.image), RED, BLUE, "after seeking back");
}

#[test]
fn a_video_shows_its_first_frame_plays_to_the_end_and_seeks() {
    let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
    assert_eq!(video.decoder(), "software");
    plays_to_the_end_and_seeks(video);
}

/// The player's part, whichever decoder: the first frame shown paused,
/// played to the last frame in about the clip's time, in order, then a
/// seek while ended.
fn plays_to_the_end_and_seeks(video: Video) {
    assert_eq!(video.size(), PhysicalSize::new(160, 120));
    // (The player shows the frame, then says it's paused.)
    if !reached(&video, "the first frame", || {
        video.frame().is_some() && video.status() == VideoStatus::Paused
    }) {
        return;
    }
    assert!(!video.is_playing());
    let first = video.frame().unwrap();
    assert_eq!(first.timestamp, Duration::ZERO);
    assert_halves(&on_cpu(&first.image), RED, BLUE, "the first frame");

    let shown = Arc::new(Mutex::new(Vec::new()));
    let seen = shown.clone();
    video.on_frame(move |f| seen.lock().unwrap().push(f.timestamp));
    let start = Instant::now();
    video.play();
    if !reached(&video, "the end", || video.status() == VideoStatus::Ended) {
        return;
    }
    let took = start.elapsed();
    // Nine more frames, a tenth of a second apart: no sooner than their
    // times (how much later is the machine's business).
    assert!(took >= Duration::from_millis(800), "played in {took:?}");
    let times = shown.lock().unwrap().clone();
    assert!(times.len() >= 5, "only {times:?} shown");
    assert!(
        times.windows(2).all(|w| w[0] < w[1]),
        "out of order: {times:?}"
    );
    assert_eq!(video.position(), Duration::from_millis(900));
    assert!(!video.is_playing());

    video.seek(Duration::from_millis(200));
    if !reached(&video, "the seek", || {
        video.position() == Duration::from_millis(200)
    }) {
        return;
    }
    assert_halves(&on_cpu(&video.frame().unwrap().image), RED, BLUE, "seeked");
}

#[test]
fn a_looping_video_starts_again() {
    let video = Video::open(MPEG2, VideoOptions::new().autoplay(true).looping(true)).unwrap();
    let wrapped = Arc::new(Mutex::new((Duration::ZERO, false)));
    let w = wrapped.clone();
    video.on_frame(move |f| {
        let mut w = w.lock().unwrap();
        if f.timestamp < w.0 {
            w.1 = true;
        }
        w.0 = f.timestamp;
    });
    wait_until("the loop", || wrapped.lock().unwrap().1);
    assert!(video.is_playing());
    assert_eq!(video.status(), VideoStatus::Playing);
}

/// The last handle's drop waits for the player's thread, which closes the
/// decoder on its way out: nothing of the video is left when it returns.
#[test]
fn dropping_a_video_waits_for_its_player() {
    let bytes: Arc<[u8]> = MPEG2.into();
    let video = Video::open(bytes.clone(), VideoOptions::new().autoplay(true)).unwrap();
    let shared = video.shared().clone();
    let again = video.clone();
    drop(video);
    // A clone keeps it going.
    assert!(Arc::strong_count(&shared) > 1);
    drop(again);
    assert_eq!(Arc::strong_count(&shared), 1, "the player is still there");
    assert_eq!(Arc::strong_count(&bytes), 1, "the file is still held");
}

/// A callback that drops the last handle does so on the player's thread,
/// which can't wait for itself: it stops all the same.
#[test]
fn a_video_dropped_from_its_own_callback_stops() {
    let video = Video::open(MPEG2, VideoOptions::new().autoplay(true)).unwrap();
    let shared = video.shared().clone();
    let last = Arc::new(Mutex::new(None::<Video>));
    let slot = last.clone();
    video.on_frame(move |_| drop(slot.lock().unwrap().take()));
    *last.lock().unwrap() = Some(video);
    wait_until("the player to stop", || Arc::strong_count(&shared) == 1);
    assert!(last.lock().unwrap().is_none());
}

/// A player that doesn't stop (here: its frame callback waiting for the
/// test) is given up on after the drop's limit, and left to end by itself:
/// the drop returns, and the thread goes when it can.
#[test]
fn a_drop_gives_up_on_a_player_that_does_not_stop() {
    use std::sync::mpsc;
    let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
    let shared = video.shared().clone();
    wait_until("the first frame", || video.frame().is_some());
    let (entered, is_in) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    video.on_frame(move |_| {
        let _ = entered.send(());
        let _ = released.recv();
    });
    // A frame, for the callback to be held in.
    video.seek(Duration::from_millis(300));
    is_in.recv_timeout(PATIENCE).expect("the callback, called");

    // No time at all, where an app's drop gives it 5 s: the player is held
    // in the callback, so it hasn't stopped however long the drop waits.
    super::CLOSE_WAIT_IN_TEST.with(|w| w.set(Some(Duration::ZERO)));
    let given_up = super::LEFT_RUNNING.with(|n| n.get());
    drop(video);
    super::CLOSE_WAIT_IN_TEST.with(|w| w.set(None));
    assert_eq!(
        super::LEFT_RUNNING.with(|n| n.get()),
        given_up + 1,
        "the drop didn't give up"
    );
    assert!(Arc::strong_count(&shared) > 1, "the player went away");
    assert!(!shared.lock().exited);

    // Let go, it sees it was told to stop and ends.
    release.send(()).unwrap();
    wait_until("the player to stop", || Arc::strong_count(&shared) == 1);
    assert!(shared.lock().exited);
}

/// A drop that has all the time it needs waits for the player whatever the
/// limit's clock says: the limit only bounds a player that doesn't stop.
#[test]
fn a_drop_with_no_time_left_still_takes_a_player_that_has_stopped() {
    let video = Video::open(MPEG2, VideoOptions::new()).unwrap();
    let shared = video.shared().clone();
    wait_until("the first frame", || video.frame().is_some());
    // Stopped already, as after a failure: told to quit through a clone's
    // state, not a drop.
    shared.update(|st| st.quit = true);
    wait_until("the player to stop", || shared.lock().exited);
    super::CLOSE_WAIT_IN_TEST.with(|w| w.set(Some(Duration::ZERO)));
    let given_up = super::LEFT_RUNNING.with(|n| n.get());
    drop(video);
    super::CLOSE_WAIT_IN_TEST.with(|w| w.set(None));
    assert_eq!(super::LEFT_RUNNING.with(|n| n.get()), given_up);
    assert_eq!(Arc::strong_count(&shared), 1, "the thread wasn't joined");
}

#[test]
fn what_is_not_a_video_is_unsupported() {
    let not_video = Video::open(&b"not a video at all"[..], VideoOptions::new());
    assert!(matches!(not_video, Err(VideoError::Unsupported(_))));
}

/// Without its feature a codec has no software decoder, and says which
/// feature brings it.
#[test]
fn a_codec_without_its_software_decoder_names_its_feature() {
    for (clip, feature, built) in [
        (H264, "h264", cfg!(feature = "h264")),
        (HEVC, "hevc", cfg!(feature = "hevc")),
        (AV1, "av1", cfg!(feature = "av1")),
        (VP9, "vp9", cfg!(feature = "vp9")),
    ] {
        match Video::open(clip, VideoOptions::new().hardware(false)) {
            Ok(v) => {
                assert!(built, "{feature} played without its feature");
                assert_eq!(v.decoder(), "software");
            }
            Err(VideoError::Unsupported(why)) => {
                assert!(!built, "{feature}: {why}");
                assert!(why.contains(&format!("`{feature}` feature")), "{why}");
            }
            Err(e) => panic!("{feature}: {e}"),
        }
    }
}

/// A clip in software: every frame in presentation order at its time with
/// the right colors, seeking; then a `Video` of it, played to the end.
#[cfg(any(feature = "h264", feature = "hevc", feature = "av1", feature = "vp9"))]
fn decodes_in_software(clip: &'static [u8]) {
    let s = Stream::open(Source::Bytes(clip.into()), false).unwrap();
    assert_eq!(s.decoder_name(), "software");
    assert_eq!(s.size, PhysicalSize::new(160, 120));
    check_bars_stream(s, |image| {
        assert_eq!(image.size(), PhysicalSize::new(160, 120));
    });
    let video = Video::open(clip, VideoOptions::new().hardware(false)).unwrap();
    assert_eq!(video.decoder(), "software");
    plays_to_the_end_and_seeks(video);
}

#[cfg(feature = "h264")]
#[test]
fn h264_decodes_in_software() {
    decodes_in_software(H264);
}

#[cfg(feature = "hevc")]
#[test]
fn hevc_decodes_in_software() {
    decodes_in_software(HEVC);
}

#[cfg(feature = "av1")]
#[test]
fn av1_in_fragmented_mp4_decodes_in_software() {
    decodes_in_software(AV1);
}

#[cfg(feature = "vp9")]
#[test]
fn vp9_in_webm_decodes_in_software() {
    decodes_in_software(VP9);
}

#[cfg(feature = "vp9")]
#[test]
fn vp9_in_mp4_decodes_in_software() {
    decodes_in_software(VP9_MP4);
}

/// Where the platform has no VP9 decoder that opens, the software one
/// takes the stream.
#[cfg(feature = "vp9")]
#[test]
fn vp9_falls_back_to_software_where_the_platform_has_no_decoder() {
    let video = Video::open(VP9, VideoOptions::new()).unwrap();
    if Some(video.decoder()) != platform_decoder() {
        assert_eq!(video.decoder(), "software");
    }
}

/// Where the platform has no decoder that opens, the software one takes
/// the stream, `hardware` on or not.
#[cfg(feature = "av1")]
#[test]
fn av1_falls_back_to_software_where_the_platform_has_no_decoder() {
    let video = Video::open(AV1, VideoOptions::new()).unwrap();
    // (The platform's decodes AV1 where the hardware has it, or the
    // system's extension: VA-API, VideoToolbox, Media Foundation,
    // MediaCodec.)
    if Some(video.decoder()) != platform_decoder() {
        assert_eq!(video.decoder(), "software");
    }
}

/// The platform's H.264 decoder here, and what it's called.
fn platform_decoder() -> Option<&'static str> {
    if cfg!(any(target_os = "macos", target_os = "ios")) {
        Some("VideoToolbox")
    } else if cfg!(target_os = "linux") {
        Some("VA-API")
    } else if cfg!(target_os = "windows") {
        Some("Media Foundation")
    } else if cfg!(target_os = "android") {
        Some("MediaCodec")
    } else {
        None
    }
}

/// Whether a stream opened for the platform's decoder fell back to the
/// software one (the `h264` feature's, where the platform's didn't open):
/// the test skips, unless `STIPPLE_REQUIRE_VIDEO` says the platform's must
/// open.
fn fell_back(decoder: &str) -> bool {
    if decoder == "software" && cfg!(feature = "h264") && may_skip() {
        eprintln!("skipping: no platform decoder here (software took the stream)");
        return true;
    }
    assert_eq!(Some(decoder), platform_decoder());
    false
}

/// The H.264 clip opened with the platform's decoder; `None` (the test
/// skips) where there's none, unless `STIPPLE_REQUIRE_VIDEO` says there
/// must be.
fn open_h264_stream() -> Option<Stream> {
    match Stream::open(Source::Bytes(H264.into()), true) {
        Ok(s) => (!fell_back(s.decoder_name())).then_some(s),
        Err(VideoError::Unsupported(why)) if may_skip() => {
            // A Linux machine without VA-API (or whose driver won't start
            // another decoder just now), a Mac VM without the media engine,
            // a Windows without Media Foundation.
            eprintln!("skipping: no H.264 decoder here: {why}");
            None
        }
        Err(e) => panic!("{e}"),
    }
}

/// The frame a seek to `at` shows; `None` (the test skips) where the seek
/// had to open the decoder again (VA-API's starts afresh) and couldn't.
fn seek_bars(s: &mut Stream, at: Duration) -> Option<super::player::Decoded> {
    match s.seek(at) {
        Ok(f) => Some(f.expect("a frame at a seek")),
        Err(VideoError::Unsupported(why)) if may_skip() => {
            eprintln!("skipping the rest: the decoder didn't open again: {why}");
            None
        }
        Err(e) => panic!("seeking to {at:?}: {e}"),
    }
}

/// Every frame of a `bars-*` clip in presentation order, at its time, the
/// right colors (on the CPU), each checked by `each` too; then seeking.
fn check_bars_stream(mut s: Stream, mut each: impl FnMut(&Arc<ExternalImage>)) {
    let mut times = Vec::new();
    while let Some(f) = s.next().unwrap() {
        each(&f.image);
        let cpu = on_cpu(&f.image);
        if f.time < Duration::from_millis(500) {
            assert_halves(&cpu, RED, BLUE, "an early frame");
        } else {
            assert_halves(&cpu, LIME, YELLOW, "a late frame");
        }
        times.push(f.time.as_millis());
    }
    assert_eq!(times, (0..10).map(|i| i * 100).collect::<Vec<_>>());
    let Some(f) = seek_bars(&mut s, Duration::from_millis(600)) else {
        return;
    };
    assert_eq!(f.time, Duration::from_millis(600));
    assert_halves(&on_cpu(&f.image), LIME, YELLOW, "after seeking");
    let Some(f) = seek_bars(&mut s, Duration::from_millis(260)) else {
        return;
    };
    assert_eq!(f.time, Duration::from_millis(300));
    assert_halves(&on_cpu(&f.image), RED, BLUE, "after seeking back");
    // Past the end: the last frame.
    let Some(f) = seek_bars(&mut s, Duration::from_secs(5)) else {
        return;
    };
    assert_eq!(f.time, Duration::from_millis(900));
}

/// Elsewhere than Apple's platforms (whose test below checks the
/// surfaces), H.264 plays through the platform's decoder where there's
/// one: every frame, in order, the right colors, seeking.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
#[test]
fn h264_decodes_through_the_platform_decoder() {
    if let Some(s) = open_h264_stream() {
        check_bars_stream(s, |_| {});
    }
}

/// A `Video` of the H.264 clip plays as the MPEG-2 one does: its first
/// frame, to the last frame in about its time, seeking after the end.
#[test]
fn an_h264_video_plays_to_the_end_and_seeks() {
    // (Not a stream opened first to see: on VA-API that is a decoder
    // started and closed for nothing.)
    let video = match Video::open(H264, VideoOptions::new()) {
        Ok(v) => v,
        Err(VideoError::Unsupported(why)) if may_skip() => {
            eprintln!("skipping: no H.264 decoder here: {why}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    if fell_back(video.decoder()) {
        return;
    }
    plays_to_the_end_and_seeks(video);
}

/// While the renderer imports NV12 textures (Direct3D 11's), Media
/// Foundation's pictures are DXGI shared textures: uploaded once from the
/// software decoder's memory (or copied on the GPU from DXVA's) and drawn
/// by Direct3D 11 straight from them, the picture as the CPU draws it.
#[cfg(target_os = "windows")]
#[test]
fn media_foundation_hands_shared_textures_to_direct3d() {
    use crate::platform::external::{NATIVE_TEST, note_native};
    use crate::render::ExternalFormat;
    let _lock = NATIVE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    note_native(&[ExternalFormat::Nv12]);
    let Some(mut s) = open_h264_stream() else {
        return;
    };
    #[cfg_attr(not(feature = "d3d"), allow(unused_mut))]
    let mut drawn = 0;
    loop {
        note_native(&[ExternalFormat::Nv12]);
        let Some(f) = s.next().unwrap() else {
            break;
        };
        assert_eq!(f.image.format(), ExternalFormat::Nv12);
        assert!(
            format!("{:?}", f.image).contains("DXGI shared handle"),
            "{:?}",
            f.image
        );
        assert_eq!(f.image.size(), PhysicalSize::new(160, 120));
        #[cfg(feature = "d3d")]
        if f.time.as_millis() % 400 == 0 {
            let scene = scene_of(&f.image);
            let gpu = match crate::gpu::render_scene_scaled(
                &scene,
                Color::BLACK,
                ScaleFactor::IDENTITY,
            ) {
                Ok(p) => p,
                Err(e) if std::env::var_os("STIPPLE_REQUIRE_GPU").is_none() => {
                    eprintln!("skipping the draw: no Direct3D 11 device: {e}");
                    continue;
                }
                Err(e) => panic!("{e}"),
            };
            assert_eq!(
                crate::gpu::stats().uploads,
                0,
                "the frame was uploaded, not imported"
            );
            let (left, right) = if f.time < Duration::from_millis(500) {
                (RED, BLUE)
            } else {
                (LIME, YELLOW)
            };
            assert_halves(&gpu, left, right, "Direct3D 11's frame");
            drawn += 1;
        }
    }
    eprintln!("Media Foundation: shared textures, {drawn} drawn by Direct3D 11");
    note_native(&[]);
}

/// While the renderer imports Android's YUV hardware buffers, MediaCodec's
/// pictures are the `AImageReader`'s `AHardwareBuffer`s, read on the CPU
/// here (their planes locked) with the right colors; a buffer the decoder
/// aligned past the picture's 120 lines shows only the picture (its crop).
#[cfg(target_os = "android")]
#[test]
fn media_codec_hands_hardware_buffers_over() {
    use crate::platform::external::{NATIVE_TEST, note_native};
    use crate::render::ExternalFormat;
    let _lock = NATIVE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    note_native(&[ExternalFormat::Yuv420]);
    let Some(mut s) = open_h264_stream() else {
        return;
    };
    let (mut buffers, mut frames) = (0, 0);
    #[cfg_attr(not(feature = "gl"), allow(unused_mut))]
    let mut drawn = 0;
    loop {
        note_native(&[ExternalFormat::Yuv420]);
        let Some(f) = s.next().unwrap() else {
            break;
        };
        frames += 1;
        assert_eq!(f.image.size(), PhysicalSize::new(160, 120), "{:?}", f.image);
        if format!("{:?}", f.image).contains("AHardwareBuffer") {
            buffers += 1;
            assert_eq!(f.image.format(), ExternalFormat::Yuv420);
            let (left, right) = if f.time < Duration::from_millis(500) {
                (RED, BLUE)
            } else {
                (LIME, YELLOW)
            };
            assert_halves(&on_cpu(&f.image), left, right, "a hardware buffer");
            // OpenGL ES samples it as an external texture.
            #[cfg(feature = "gl")]
            if f.time.as_millis() % 400 == 0 {
                let scene = scene_of(&f.image);
                match crate::gpu::render_scene_scaled(&scene, Color::BLACK, ScaleFactor::IDENTITY) {
                    Ok(gpu) => {
                        assert_eq!(crate::gpu::stats().uploads, 0, "uploaded, not imported");
                        assert_halves(&gpu, left, right, "OpenGL ES's frame");
                        drawn += 1;
                    }
                    Err(e) if std::env::var_os("STIPPLE_REQUIRE_GPU").is_none() => {
                        eprintln!("skipping the draw: no OpenGL ES: {e}");
                    }
                    Err(e) => panic!("{e}"),
                }
            }
        }
    }
    eprintln!(
        "MediaCodec: {buffers} of {frames} frames as hardware buffers, {drawn} drawn on the GPU"
    );
    assert_eq!(frames, 10);
    note_native(&[]);
}

/// The HDR10 clip (`gray-pq-hevc10-cll.mp4`: HEVC Main 10, PQ, BT.2020,
/// MaxCLL 1000; see `light.rs`) through whichever decoder takes it: the
/// platform's where it decodes HEVC Main 10 (VideoToolbox's 10-bit
/// surfaces, Media Foundation's and `MediaCodec`'s P010), else the software
/// one. Every picture says PQ, BT.2020's primaries and the stream's peak,
/// and is drawn tone mapped as the software decoder's are: its grays of
/// 100 cd/m² about as the sRGB of their light over SDR white, 203 cd/m² at
/// 78% of white, 1000 cd/m² white. Where nothing here decodes it, or the
/// platform's decoder refuses it before its first picture, it skips.
#[test]
fn an_hdr10_clip_is_tone_mapped_whichever_decoder_takes_it() {
    use crate::render::external::{YuvPrimaries, YuvTransfer};
    let clip: &[u8] = include_bytes!("testdata/gray-pq-hevc10-cll.mp4");
    let mut s = match Stream::open(Source::Bytes(clip.into()), true) {
        Ok(s) => s,
        Err(VideoError::Unsupported(why)) => {
            eprintln!("skipping: no HEVC Main 10 decoder here: {why}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    let srgb = |l: f64| ((1.055 * l.powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8;
    let stripes = [(12, srgb(100.0 / 203.0)), (36, srgb(0.7835)), (56, 255)];
    let mut frames = 0;
    loop {
        let decoder = s.decoder_name();
        let f = match s.next() {
            Ok(Some(f)) => f,
            Ok(None) => break,
            Err(e) if frames == 0 && decoder != "software" => {
                eprintln!("skipping: {decoder} refused the 10-bit stream: {e}");
                return;
            }
            Err(e) => panic!("{decoder}, frame {frames}: {e}"),
        };
        let image = &f.image;
        let decoder = s.decoder_name();
        if frames == 0 {
            let layout = match image.yuv_image() {
                Some(yuv) => format!("a {:?} picture", yuv.format()),
                None => format!("{:?}", image.format()),
            };
            eprintln!("{decoder}: the HDR10 clip's pictures are {layout}");
        }
        assert_eq!(image.yuv_transfer(), YuvTransfer::Pq, "{decoder}");
        assert_eq!(image.yuv_primaries(), YuvPrimaries::Bt2020, "{decoder}");
        assert_eq!(
            image.yuv_peak_luminance(),
            Some(1000),
            "{decoder}, frame {frames}"
        );
        let px = on_cpu(image);
        for (x, want) in stripes {
            let p = px.pixel(x, 24).unwrap();
            for c in 0..3 {
                assert!(
                    p[c].abs_diff(want) <= 4,
                    "{decoder}, frame {frames} at {x}: {p:?} vs {want}"
                );
            }
        }
        frames += 1;
    }
    assert_eq!(frames, 3);
}

/// VideoToolbox decodes the H.264 clip into `IOSurface`s: NV12 buffers
/// (no copy made), drawn by the software renderer from the locked surface.
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[test]
fn h264_decodes_through_videotoolbox_into_io_surfaces() {
    let Some(s) = open_h264_stream() else {
        return;
    };
    check_bars_stream(s, |image| {
        assert_eq!(image.format(), crate::render::ExternalFormat::Nv12);
        assert!(format!("{image:?}").contains("IOSurface"));
    });
}

/// Metal draws VideoToolbox's buffers straight from their `IOSurface`s:
/// nothing uploaded, the picture as the software renderer draws it.
#[cfg(all(target_os = "macos", feature = "mtl"))]
#[test]
fn metal_draws_videotoolbox_frames_without_a_copy() {
    let video = match Video::open(H264, VideoOptions::new()) {
        Ok(v) => v,
        Err(VideoError::Unsupported(why)) => {
            eprintln!("skipping: {why}");
            return;
        }
        Err(e) => panic!("{e}"),
    };
    for at in [0u64, 700] {
        video.seek(Duration::from_millis(at));
        wait_until("the frame", || {
            video.position() == Duration::from_millis(at) && video.frame().is_some()
        });
        let frame = video.frame().unwrap();
        let scene = scene_of(&frame.image);
        let gpu = match crate::gpu::render_scene_scaled(&scene, Color::BLACK, ScaleFactor::IDENTITY)
        {
            Ok(p) => p,
            Err(e) if std::env::var_os("STIPPLE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping: no Metal device: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        assert_eq!(
            crate::gpu::stats().uploads,
            0,
            "the frame was uploaded, not imported"
        );
        let (left, right) = if at == 0 { (RED, BLUE) } else { (LIME, YELLOW) };
        assert_halves(&gpu, left, right, "Metal's frame");
        let cpu = on_cpu(&frame.image);
        let mean = gpu
            .as_bytes()
            .iter()
            .zip(cpu.as_bytes())
            .map(|(a, b)| a.abs_diff(*b) as f64)
            .sum::<f64>()
            / gpu.as_bytes().len() as f64;
        assert!(mean < 3.0, "Metal and the CPU differ by {mean} on average");
    }
    // The same frame as pixels (a frame in a layout the renderers don't
    // take as YUV) is an upload: the count above means something.
    let pixels = Arc::new(ExternalImage::from_pixels(Arc::new(on_cpu(
        &video.frame().unwrap().image,
    ))));
    crate::gpu::render_scene_scaled(&scene_of(&pixels), Color::BLACK, ScaleFactor::IDENTITY)
        .unwrap();
    assert_eq!(crate::gpu::stats().uploads, 1);
}

/// A software decoder's frames go to the GPU as their YUV planes (no RGBA
/// made on the CPU) and are converted in the shader: the picture as the
/// software renderer draws it (chroma sampled smoothly there, by block
/// here: the halves' border differs a little).
#[cfg(any(feature = "mtl", feature = "vk", feature = "gl", feature = "d3d"))]
#[test]
fn software_decoded_frames_are_converted_on_the_gpu() {
    use crate::platform::external::{NATIVE_TEST, note_native};
    // (The renderer says what it imports: the tests that set it wait.)
    let _lock = NATIVE_TEST.lock().unwrap_or_else(|e| e.into_inner());
    let mut s = Stream::open(Source::Bytes(MPEG2.into()), false).unwrap();
    while let Some(f) = s.next().unwrap() {
        if f.time.as_millis() % 600 != 0 {
            continue;
        }
        assert!(f.image.yuv_image().is_some(), "{:?}", f.image);
        let gpu = match crate::gpu::render_scene_scaled(
            &scene_of(&f.image),
            Color::BLACK,
            ScaleFactor::IDENTITY,
        ) {
            Ok(p) => p,
            Err(e) if std::env::var_os("STIPPLE_REQUIRE_GPU").is_none() => {
                eprintln!("skipping: no GPU renderer here: {e}");
                return;
            }
            Err(e) => panic!("{e}"),
        };
        let (left, right) = if f.time < Duration::from_millis(500) {
            (RED, BLUE)
        } else {
            (LIME, YELLOW)
        };
        assert_halves(&gpu, left, right, "the GPU's frame");
        let cpu = on_cpu(&f.image);
        let mean = gpu
            .as_bytes()
            .iter()
            .zip(cpu.as_bytes())
            .map(|(a, b)| a.abs_diff(*b) as f64)
            .sum::<f64>()
            / gpu.as_bytes().len() as f64;
        assert!(
            mean < 3.0,
            "the GPU and the CPU differ by {mean} on average"
        );
    }
    note_native(&[]);
}

/// The clips `.github/scripts/video-clips.sh` makes with ffmpeg (and
/// fdkaac), in the directory `STIPPLE_VIDEO_CLIPS` names, as its
/// `clips.txt` lists them: H.264, HEVC (Main, Main 10) and AV1 at 720p and
/// 1080p, in MP4 and fragmented MP4, decoded in software (every frame, its
/// size and time; two of them against ffmpeg's own decode), and their AAC
/// and HE-AAC sound (the rate, the channels, the length, the pitch) as a
/// video plays it and as `Sound::decode` reads it. Every clip is tried and
/// what failed is listed at the end. Run with `--release --ignored` (CI's
/// software video job).
#[test]
#[ignore = "reads the clips CI makes with ffmpeg (STIPPLE_VIDEO_CLIPS)"]
fn clips_made_by_ffmpeg_decode() {
    let Some(dir) = std::env::var_os("STIPPLE_VIDEO_CLIPS") else {
        eprintln!("skipping: STIPPLE_VIDEO_CLIPS names no directory of clips");
        return;
    };
    let dir = std::path::PathBuf::from(dir);
    let manifest = std::fs::read_to_string(dir.join("clips.txt")).expect("clips.txt");
    let mut failed = Vec::new();
    for line in manifest.lines().filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize| -> f64 { f.get(i).and_then(|v| v.parse().ok()).unwrap_or(0.0) };
        let path = dir.join(f.get(1).copied().unwrap_or(""));
        let result = match f[0] {
            "video" => clip_video(
                &path,
                (num(2) as u32, num(3) as u32),
                num(4) as usize,
                num(5),
                f.get(6).and_then(|v| v.parse().ok()),
            ),
            "audio" | "music" if !cfg!(feature = "audio") => {
                Ok("skipped: the `audio` feature decodes AAC".into())
            }
            "audio" => clip_sound(
                &path,
                false,
                (num(2) as u32, num(3) as u16),
                (num(4), num(5)),
            ),
            "music" => clip_sound(
                &path,
                true,
                (num(2) as u32, num(3) as u16),
                (num(4), num(5)),
            ),
            other => Err(format!("unknown line kind {other}")),
        };
        match result {
            Ok(said) => eprintln!("ok    {line}: {said}"),
            Err(why) => {
                eprintln!("FAIL  {line}: {why}");
                failed.push(format!("{line}: {why}"));
            }
        }
    }
    assert!(
        failed.is_empty(),
        "{} failed:\n{}",
        failed.len(),
        failed.join("\n")
    );
}

/// A clip's picture in software: `frames` frames of `size`, `fps` apart,
/// the first and the middle one as ffmpeg decodes them. `span` is how far
/// the last frame's time is from the first's in the file (ffprobe's), where
/// the manifest gives it: an encoder may make one frame longer than the
/// others (SVT-AV1's first, in fragmented MP4).
fn clip_video(
    path: &std::path::Path,
    size: (u32, u32),
    frames: usize,
    fps: f64,
    span: Option<f64>,
) -> Result<String, String> {
    let mut s = Stream::open(Source::File(path.into()), false).map_err(|e| e.to_string())?;
    if s.decoder_name() != "software" {
        return Err(format!("decoded by {}", s.decoder_name()));
    }
    let want = PhysicalSize::new(size.0, size.1);
    let start = Instant::now();
    let (mut times, mut kept) = (Vec::new(), Vec::new());
    while let Some(f) = s
        .next()
        .map_err(|e| format!("frame {}: {e}", times.len()))?
    {
        if f.image.size() != want {
            return Err(format!("frame {} is {:?}", times.len(), f.image.size()));
        }
        if times.is_empty() || times.len() == frames / 2 {
            kept.push((times.len(), f.image.clone()));
        }
        times.push(f.time);
    }
    let took = start.elapsed();
    if times.len() != frames {
        return Err(format!("{} frames, not {frames}", times.len()));
    }
    if !times.windows(2).all(|w| w[0] < w[1]) {
        return Err(format!("times out of order: {times:?}"));
    }
    let want_span = span.unwrap_or((frames - 1) as f64 / fps);
    let span = (times[frames - 1] - times[0]).as_secs_f64();
    if (span - want_span).abs() > 0.5 / fps {
        return Err(format!("the frames span {span:.3} s, not {want_span:.3} s"));
    }
    let mut diffs = Vec::new();
    for (n, image) in kept {
        let which = if n == 0 { "ref0" } else { "refmid" };
        let name = format!("{}.{which}.rgb", path.display());
        let reference = std::fs::read(&name).map_err(|e| format!("{name}: {e}"))?;
        let ours = image.pixmap().ok_or("the frame has no pixels")?;
        let (w, h) = (size.0 as usize, size.1 as usize);
        if reference.len() != w * h * 3 {
            return Err(format!("{name}: {} bytes", reference.len()));
        }
        let bytes = ours.as_bytes();
        let stride = ours.stride();
        let (mut sum, mut far) = (0u64, 0usize);
        for y in 0..h {
            for x in 0..w {
                let a = &bytes[y * stride + x * 4..y * stride + x * 4 + 3];
                let b = &reference[(y * w + x) * 3..(y * w + x) * 3 + 3];
                let d = (0..3).map(|i| a[i].abs_diff(b[i]) as u64).max().unwrap();
                sum += d;
                far += usize::from(d > 48);
            }
        }
        let mean = sum as f64 / (w * h) as f64;
        let far = far as f64 / (w * h) as f64;
        diffs.push(format!(
            "frame {n} off ffmpeg's by {mean:.2} on average, {:.2}% by more than 48",
            far * 100.0
        ));
        // (Chroma is upsampled by nearest sample here, bilinearly by
        // ffmpeg: edges differ a little.)
        if mean > 6.0 || far > 0.02 {
            return Err(diffs.join("; "));
        }
    }
    Ok(format!(
        "{frames} frames in {:.2} s ({:.0} fps, {} threads at most); {}",
        took.as_secs_f64(),
        frames as f64 / took.as_secs_f64(),
        std::thread::available_parallelism().map_or(1, |n| n.get().min(8)),
        diffs.join("; ")
    ))
}

/// A clip's sound, as a video plays it (`music` false: its audio track) or
/// as `Sound::decode` reads the file: `want` rate and channels, about
/// `secs` long (within `tolerance`), a 440 Hz tone in each channel.
#[cfg(feature = "audio")]
fn clip_sound(
    path: &std::path::Path,
    music: bool,
    want: (u32, u16),
    (secs, tolerance): (f64, f64),
) -> Result<String, String> {
    use crate::audio::PcmStream;
    let (samples, channels, rate) = if music {
        let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
        let s = crate::audio::Sound::decode(&bytes).map_err(|e| e.to_string())?;
        (s.samples().to_vec(), s.channels(), s.rate())
    } else {
        let mut s = super::sound::TrackStream::open(&Source::File(path.into()), Duration::ZERO)?;
        let mut out = Vec::new();
        while let Some(chunk) = s.next_chunk().map_err(|e| e.to_string())? {
            out.extend(chunk);
        }
        (out, s.channels(), s.rate())
    };
    if (rate, channels) != want {
        return Err(format!("{rate} Hz, {channels} channels"));
    }
    let ch = usize::from(channels);
    let len = samples.len() as f64 / ch as f64 / f64::from(rate);
    if (len - secs).abs() > tolerance {
        return Err(format!("{len:.3} s of sound"));
    }
    let mut said = format!("{len:.3} s");
    for c in 0..ch {
        let one: Vec<f32> = samples.iter().skip(c).step_by(ch).copied().collect();
        let mid = &one[one.len() / 4..one.len() * 3 / 4];
        let peak = mid.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let ups = mid.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        let hz = ups as f64 / (mid.len() as f64 / f64::from(rate));
        said += &format!(", channel {c}: {hz:.0} Hz, peak {peak:.3}");
        if peak < 0.05 || (hz - 440.0).abs() > 440.0 * 0.03 {
            return Err(said);
        }
    }
    Ok(said)
}

#[cfg(not(feature = "audio"))]
fn clip_sound(
    _: &std::path::Path,
    _: bool,
    _: (u32, u16),
    _: (f64, f64),
) -> Result<String, String> {
    unreachable!("skipped above")
}
