//! Playing the committed clips: one second at 10 frames per second, 160×120,
//! red on the left and blue on the right for half a second, then lime and
//! yellow. `bars-mpeg2.mkv` (MPEG-2 in Matroska, closed GOPs, B-frames)
//! decodes in software everywhere; `bars-h264.mp4` (H.264 Main with
//! B-frames, in MP4) needs the platform's decoder: VideoToolbox, VA-API,
//! Media Foundation or `MediaCodec`. A platform decoder that can't be
//! opened (there's none; the GPU's driver refuses another one, as a busy
//! one does) skips the H.264 tests, at the start or at a seek, which opens
//! VA-API's again; one that opens and decodes wrong fails them. With
//! `STIPPLE_REQUIRE_VIDEO` set, the decoder must open (CI's Windows and
//! Android runs).

use super::player::Stream;
use super::*;
use crate::geometry::{Rect, ScaleFactor, Size};
use crate::render::{Color, Pixmap, Scene, SoftwareRenderer};
use std::time::Instant;

const MPEG2: &[u8] = include_bytes!("testdata/bars-mpeg2.mkv");
const H264: &[u8] = include_bytes!("testdata/bars-h264.mp4");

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
fn h264_needs_a_platform_decoder() {
    match Video::open(H264, VideoOptions::new().hardware(false)) {
        Err(VideoError::Unsupported(_)) => {}
        other => panic!("{other:?}"),
    }
    let not_video = Video::open(&b"not a video at all"[..], VideoOptions::new());
    assert!(matches!(not_video, Err(VideoError::Unsupported(_))));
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

/// The H.264 clip opened with the platform's decoder; `None` (the test
/// skips) where there's none, unless `STIPPLE_REQUIRE_VIDEO` says there
/// must be.
fn open_h264_stream() -> Option<Stream> {
    match Stream::open(Source::Bytes(H264.into()), true) {
        Ok(s) => {
            assert_eq!(Some(s.decoder_name()), platform_decoder());
            Some(s)
        }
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
fn seek_h264(s: &mut Stream, at: Duration) -> Option<super::player::Decoded> {
    match s.seek(at) {
        Ok(f) => Some(f.expect("a frame at a seek")),
        Err(VideoError::Unsupported(why)) if may_skip() => {
            eprintln!("skipping the rest: the decoder didn't open again: {why}");
            None
        }
        Err(e) => panic!("seeking to {at:?}: {e}"),
    }
}

/// Every frame of the H.264 clip in presentation order, at its time, the
/// right colors (on the CPU), each checked by `each` too; then seeking.
fn check_h264_stream(mut s: Stream, mut each: impl FnMut(&Arc<ExternalImage>)) {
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
    let Some(f) = seek_h264(&mut s, Duration::from_millis(600)) else {
        return;
    };
    assert_eq!(f.time, Duration::from_millis(600));
    assert_halves(&on_cpu(&f.image), LIME, YELLOW, "after seeking");
    let Some(f) = seek_h264(&mut s, Duration::from_millis(260)) else {
        return;
    };
    assert_eq!(f.time, Duration::from_millis(300));
    assert_halves(&on_cpu(&f.image), RED, BLUE, "after seeking back");
    // Past the end: the last frame.
    let Some(f) = seek_h264(&mut s, Duration::from_secs(5)) else {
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
        check_h264_stream(s, |_| {});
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
    assert_eq!(Some(video.decoder()), platform_decoder());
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
/// here (their planes locked) with the right colors.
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

/// VideoToolbox decodes the H.264 clip into `IOSurface`s: NV12 buffers
/// (no copy made), drawn by the software renderer from the locked surface.
#[cfg(any(target_os = "macos", target_os = "ios"))]
#[test]
fn h264_decodes_through_videotoolbox_into_io_surfaces() {
    let Some(s) = open_h264_stream() else {
        return;
    };
    check_h264_stream(s, |image| {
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
    // The same frame as pixels (a software decoder's) is an upload: the
    // count above means something.
    let pixels = Arc::new(ExternalImage::from_pixels(Arc::new(on_cpu(
        &video.frame().unwrap().image,
    ))));
    crate::gpu::render_scene_scaled(&scene_of(&pixels), Color::BLACK, ScaleFactor::IDENTITY)
        .unwrap();
    assert_eq!(crate::gpu::stats().uploads, 1);
}
