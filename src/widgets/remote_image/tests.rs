//! Remote images (#120): loads off the UI thread, the cache bounded in
//! bytes, loads no longer shown cancelled, failures and retries, decoding
//! at the size shown, and the frames a window draws (the placeholder, the
//! picture fading in, a tap retrying).
//!
//! The loader's fetches are the test's: each sends its key down a channel
//! with where to answer it, and blocks until the test answers, so the test
//! decides what arrives when. The picture is a committed 16×16 green PNG.

use super::decode::{self, Want};
use super::loader::{Look, Showing};
use super::*;
use crate::App;
use crate::geometry::{Insets, PhysicalSize, Point, Size};
use crate::platform::WindowId;
use crate::platform::time::test_clock::advance;
use crate::widgets::column;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// A 16×16 opaque green PNG.
const GREEN_PNG: &[u8] = include_bytes!("testdata/green.png");
const GREEN: [u8; 4] = [0, 255, 0, 255];
const RED: Color = Color::rgb(255, 0, 0);
const RED_PX: [u8; 4] = [255, 0, 0, 255];
/// How long a test waits for a thread of the loader's.
const WAIT: Duration = Duration::from_secs(10);
/// How long a test waits to be sure nothing comes.
const QUIET: Duration = Duration::from_millis(150);

/// Where a fetch is answered.
type Reply = mpsc::Sender<Result<Vec<u8>, String>>;

/// A loader whose fetches wait for the test, `loads` at once: each sends
/// its key and a [`Reply`] down the channel returned, then blocks until the
/// test answers.
fn gated(loads: usize) -> (ImageLoader, mpsc::Receiver<(String, Reply)>) {
    let (tx, rx) = mpsc::channel::<(String, Reply)>();
    let tx = Mutex::new(tx);
    let loader = ImageLoader::new(move |key: &str| {
        let (reply, answer) = mpsc::channel();
        tx.lock()
            .unwrap()
            .send((key.to_owned(), reply))
            .map_err(|_| "the test is over".to_string())?;
        answer
            .recv()
            .map_err(|_| "the test didn't answer".to_string())?
    })
    .concurrent_loads(loads);
    (loader, rx)
}

/// The next fetch the loader started.
fn next_fetch(asked: &mpsc::Receiver<(String, Reply)>) -> (String, Reply) {
    asked.recv_timeout(WAIT).expect("a fetch to start")
}

/// Wait (in real time) for `done`, which a thread of the loader's brings
/// about.
fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let end = Instant::now() + WAIT;
    while !done() {
        assert!(Instant::now() < end, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(2));
    }
}

/// Wait until `key` is no longer loading.
fn landed(loader: &ImageLoader, key: &str) -> ImageState {
    wait_until(key, || loader.state(key) != ImageState::Loading);
    loader.state(key)
}

/// One window's builds, as views showing pictures make them, without an
/// app: each [`show`](Screen::show) is a build showing those keys.
struct Screen<'a> {
    loader: &'a ImageLoader,
    /// The build under way.
    build: u64,
    /// The frame time.
    now: Duration,
    want: Want,
}

impl<'a> Screen<'a> {
    fn new(loader: &'a ImageLoader) -> Self {
        Screen {
            loader,
            build: 1,
            now: Duration::ZERO,
            want: Want::default(),
        }
    }

    /// A complete build showing `keys`, and how each looked.
    fn show(&mut self, keys: &[&str]) -> Vec<Look> {
        let looks = self.showing(keys);
        self.done();
        looks
    }

    /// The build under way shows `keys` (more may follow before
    /// [`done`](Self::done)).
    fn showing(&mut self, keys: &[&str]) -> Vec<Look> {
        let at = Showing {
            window: WindowId::PRIMARY,
            build: self.build,
            want: self.want,
            now: self.now,
        };
        keys.iter()
            .map(|key| self.loader.shared().show(key, &at))
            .collect()
    }

    /// The build under way is complete; the next starts.
    fn done(&mut self) {
        self.loader
            .shared()
            .build_done(WindowId::PRIMARY, self.build);
        self.build += 1;
    }
}

/// Motion as the test says, whatever the machine's setting.
fn motion(reduced: bool) {
    crate::anim::set_reduced_motion(Some(reduced));
}

#[test]
fn a_load_runs_off_the_ui_thread_then_fades_in() {
    motion(false);
    let (loader, asked) = gated(2);
    let mut screen = Screen::new(&loader);
    assert_eq!(loader.state("a"), ImageState::NotLoaded);
    assert!(matches!(screen.show(&["a"])[..], [Look::Waiting]));
    assert_eq!(loader.state("a"), ImageState::Loading);
    let (key, reply) = next_fetch(&asked);
    assert_eq!(key, "a");
    assert_eq!(
        loader.stats(),
        LoaderStats {
            loading: 1,
            ..LoaderStats::default()
        }
    );
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let ImageState::Ready(picture) = landed(&loader, "a") else {
        panic!("a didn't load: {:?}", loader.state("a"));
    };
    assert_eq!(picture.size(), PhysicalSize::new(16, 16));
    assert_eq!(picture.pixel(8, 8), Some(GREEN));
    let stats = loader.stats();
    assert_eq!(
        (
            stats.images,
            stats.decoded_bytes,
            stats.loading,
            stats.queued
        ),
        (1, 16 * 16 * 4, 0, 0)
    );

    // It was waited for, so it fades in over 200 ms from the first build
    // that has it.
    screen.now = Duration::from_millis(1000);
    assert!(matches!(screen.show(&["a"])[..], [Look::Fading(_, t)] if t == 0.0));
    screen.now = Duration::from_millis(1100);
    assert!(matches!(screen.show(&["a"])[..], [Look::Fading(_, t)] if (t - 0.5).abs() < 1e-9));
    screen.now = Duration::from_millis(1200);
    assert!(matches!(screen.show(&["a"])[..], [Look::Shown(_)]));
    // And it's fetched once.
    assert!(asked.recv_timeout(QUIET).is_err());
    crate::anim::set_reduced_motion(None);
}

/// A loader lives in app state that may cross threads, and a request goes
/// to whatever thread the app's load answers on.
#[test]
fn loaders_and_requests_cross_threads() {
    fn send_sync<T: Send + Sync>() {}
    send_sync::<ImageLoader>();
    send_sync::<ImageRequest>();
    send_sync::<ImageState>();
}

#[test]
fn fetches_run_on_the_loaders_threads() {
    let (tx, rx) = mpsc::channel::<Option<String>>();
    let tx = Mutex::new(tx);
    let loader = ImageLoader::new(move |_: &str| {
        let name = std::thread::current().name().map(str::to_owned);
        let _ = tx.lock().unwrap().send(name);
        Ok::<_, String>(GREEN_PNG.to_vec())
    });
    Screen::new(&loader).show(&["a"]);
    let name = rx.recv_timeout(WAIT).expect("a fetch");
    assert!(
        name.as_deref()
            .is_some_and(|n| n.starts_with("stipple-images-")),
        "fetched on {name:?}"
    );
}

#[test]
fn under_reduced_motion_a_picture_shows_at_once() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut screen = Screen::new(&loader);
    screen.show(&["a"]);
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    landed(&loader, "a");
    assert!(matches!(screen.show(&["a"])[..], [Look::Shown(_)]));
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_failure_shows_until_retried() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut screen = Screen::new(&loader);
    screen.show(&["a"]);
    let (_, reply) = next_fetch(&asked);
    reply.send(Err("404 Not Found".into())).unwrap();
    assert_eq!(
        landed(&loader, "a"),
        ImageState::Failed("404 Not Found".into())
    );
    assert!(matches!(screen.show(&["a"])[..], [Look::Failed]));
    assert_eq!(loader.stats().failed, 1);
    // Shown again, it isn't fetched again.
    assert!(asked.recv_timeout(QUIET).is_err());

    // Retried, it loads again.
    assert!(loader.retry("a"));
    assert_eq!(loader.state("a"), ImageState::Loading);
    let (key, reply) = next_fetch(&asked);
    assert_eq!(key, "a");
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    assert!(matches!(landed(&loader, "a"), ImageState::Ready(_)));
    assert!(matches!(screen.show(&["a"])[..], [Look::Shown(_)]));
    assert!(!loader.retry("a"), "nothing to retry");

    // Bytes that aren't a picture fail as well, with the decoder's error.
    screen.show(&["b"]);
    next_fetch(&asked)
        .1
        .send(Ok(b"not a picture".to_vec()))
        .unwrap();
    assert!(matches!(landed(&loader, "b"), ImageState::Failed(_)));
    // And `retry_failed` asks again for every failure.
    assert_eq!(loader.retry_failed(), 1);
    assert_eq!(next_fetch(&asked).0, "b");
    crate::anim::set_reduced_motion(None);
}

#[test]
fn queued_loads_no_longer_shown_are_cancelled() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut screen = Screen::new(&loader);
    // Three rows come into view; one load runs at a time.
    screen.show(&["a", "b", "c"]);
    let (first, reply_a) = next_fetch(&asked);
    assert_eq!(first, "a", "the first queued of a build goes first");
    let stats = loader.stats();
    assert_eq!((stats.queued, stats.loading), (2, 1));

    // The list scrolls on before b and c had their turn: the build that
    // doesn't show them drops them. `a`, under way, runs to its end.
    screen.show(&["d"]);
    assert_eq!(loader.state("b"), ImageState::NotLoaded);
    assert_eq!(loader.state("c"), ImageState::NotLoaded);
    assert_eq!(loader.state("a"), ImageState::Loading);
    let stats = loader.stats();
    assert_eq!((stats.queued, stats.loading, stats.cancelled), (1, 1, 2));

    // The free place goes to what's on screen.
    reply_a.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let (next, reply_d) = next_fetch(&asked);
    assert_eq!(next, "d");
    reply_d.send(Ok(GREEN_PNG.to_vec())).unwrap();
    assert!(matches!(landed(&loader, "d"), ImageState::Ready(_)));
    assert!(asked.recv_timeout(QUIET).is_err(), "b and c were fetched");

    // `a`, which arrived after it scrolled out, is kept: back in view, it
    // shows at once, without a fade.
    motion(false);
    assert!(matches!(screen.show(&["a"])[..], [Look::Shown(_)]));
    // Back in view, b is queued again.
    screen.show(&["b"]);
    assert_eq!(next_fetch(&asked).0, "b");
    crate::anim::set_reduced_motion(None);
}

#[test]
fn the_most_recently_shown_goes_first() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut screen = Screen::new(&loader);
    screen.show(&["a", "b"]);
    let (_, reply_a) = next_fetch(&asked);
    // A build under way shows c (and not b, which it will drop when it's
    // done): a place freed meanwhile goes to c, the most recently shown.
    screen.showing(&["c"]);
    reply_a.send(Ok(GREEN_PNG.to_vec())).unwrap();
    assert_eq!(next_fetch(&asked).0, "c");
    screen.done();
    assert_eq!(loader.state("b"), ImageState::NotLoaded);
    crate::anim::set_reduced_motion(None);
}

#[test]
fn the_cache_lets_go_of_the_least_recently_shown_past_its_budget() {
    motion(true);
    let one = 16 * 16 * 4;
    let loader =
        ImageLoader::new(|_: &str| Ok::<_, String>(GREEN_PNG.to_vec())).cache_bytes(2 * one);
    let mut screen = Screen::new(&loader);
    for key in ["a", "b", "c"] {
        screen.show(&[key]);
        assert!(matches!(landed(&loader, key), ImageState::Ready(_)));
    }
    // `a`, shown least recently, went for `c`.
    assert_eq!(loader.state("a"), ImageState::NotLoaded);
    assert!(matches!(loader.state("b"), ImageState::Ready(_)));
    let stats = loader.stats();
    assert_eq!((stats.images, stats.decoded_bytes), (2, 2 * one));
    // `b`, kept, shows at once when it comes back.
    assert!(matches!(screen.show(&["b"])[..], [Look::Shown(_)]));

    // Pictures on screen stay, whatever the budget... (`a`, which loads, is
    // shown last: one landing mid-build may let go of a picture the build
    // hasn't shown yet.)
    screen.show(&["b", "c", "a"]);
    assert!(matches!(landed(&loader, "a"), ImageState::Ready(_)));
    let stats = loader.stats();
    assert_eq!((stats.images, stats.decoded_bytes), (3, 3 * one));
    // ...until they're off it.
    screen.show(&[]);
    let stats = loader.stats();
    assert_eq!((stats.images, stats.decoded_bytes), (2, 2 * one));

    loader.clear();
    assert_eq!(loader.stats(), LoaderStats::default());
    crate::anim::set_reduced_motion(None);
}

#[test]
fn encoded_bytes_kept_decode_again_without_a_fetch() {
    motion(true);
    let (loader, asked) = gated(1);
    let loader = loader.encoded_cache_bytes(1 << 20);
    let mut screen = Screen::new(&loader);
    // Shown small, it's decoded small.
    screen.want = Want::new(Some(8.0), Some(8.0), 1.0, ImageFit::Cover);
    screen.show(&["a"]);
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let ImageState::Ready(small) = landed(&loader, "a") else {
        panic!("a didn't load");
    };
    assert_eq!(small.size(), PhysicalSize::new(8, 8));
    assert_eq!(loader.stats().encoded_bytes, GREEN_PNG.len());

    // Shown bigger, it's decoded again from the bytes kept, the small one
    // shown meanwhile.
    screen.want = Want::default();
    assert!(matches!(screen.show(&["a"])[..], [Look::Shown(_)]));
    wait_until(
        "a, bigger",
        || matches!(loader.state("a"), ImageState::Ready(p) if p.size() == PhysicalSize::new(16, 16)),
    );
    assert!(asked.recv_timeout(QUIET).is_err(), "fetched again");

    // Removed, it's fetched again.
    loader.remove("a");
    assert_eq!(loader.stats(), LoaderStats::default());
    screen.show(&["a"]);
    assert_eq!(next_fetch(&asked).0, "a");
    crate::anim::set_reduced_motion(None);
}

#[test]
fn requests_are_answered_later_and_cancelled_when_scrolled_away() {
    motion(true);
    let (tx, rx) = mpsc::channel::<ImageRequest>();
    let tx = Mutex::new(tx);
    let loader = ImageLoader::from_requests(move |request| {
        let _ = tx.lock().unwrap().send(request);
    });
    let mut screen = Screen::new(&loader);
    screen.show(&["a", "b", "c"]);
    let mut requests: Vec<ImageRequest> = (0..3).map(|_| rx.recv_timeout(WAIT).unwrap()).collect();
    requests.sort_by(|x, y| x.key().cmp(y.key()));
    let [a, b, c] = <[ImageRequest; 3]>::try_from(requests).unwrap();
    assert_eq!((a.key(), b.key(), c.key()), ("a", "b", "c"));
    assert!(!a.is_cancelled() && !b.is_cancelled());
    assert_eq!(loader.stats().loading, 3);

    // b scrolls away: the app may stop its load, and dropping the request
    // forgets it.
    screen.show(&["a", "c"]);
    assert!(b.is_cancelled());
    assert!(!a.is_cancelled());
    drop(b);
    assert_eq!(loader.state("b"), ImageState::NotLoaded);

    // A request dropped while its picture shows is a failure.
    drop(c);
    assert!(matches!(loader.state("c"), ImageState::Failed(_)));

    // The bytes are decoded off the UI thread.
    a.finish(Ok::<_, String>(GREEN_PNG.to_vec()));
    assert!(matches!(landed(&loader, "a"), ImageState::Ready(_)));
    assert_eq!(loader.stats().loading, 0);
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_dropped_loader_cancels_its_requests() {
    let (tx, rx) = mpsc::channel::<ImageRequest>();
    let tx = Mutex::new(tx);
    let loader = ImageLoader::from_requests(move |request| {
        let _ = tx.lock().unwrap().send(request);
    });
    Screen::new(&loader).show(&["a"]);
    let a = rx.recv_timeout(WAIT).unwrap();
    assert!(!a.is_cancelled());
    drop(loader);
    assert!(a.is_cancelled());
    a.finish(Ok::<_, String>(GREEN_PNG.to_vec()));
}

#[test]
fn wants_decode_at_the_size_shown() {
    let natural = PhysicalSize::new(400, 300);
    // Covering 40×30 at 2x: 80×60.
    let cover = Want::new(Some(40.0), Some(30.0), 2.0, ImageFit::Cover);
    assert_eq!(cover.size_for(natural), PhysicalSize::new(80, 60));
    // Contained in 80×80: the width decides.
    let contain = Want::new(Some(80.0), Some(80.0), 1.0, ImageFit::Contain);
    assert_eq!(contain.size_for(natural), PhysicalSize::new(80, 60));
    // Covering 80×80: the height decides.
    let wide = Want::new(Some(80.0), Some(80.0), 1.0, ImageFit::Cover);
    assert_eq!(wide.size_for(natural), PhysicalSize::new(107, 80));
    // One side: the other follows.
    let width = Want::new(Some(40.0), None, 1.0, ImageFit::Contain);
    assert_eq!(width.size_for(natural), PhysicalSize::new(40, 30));
    // Never bigger than the file's, nor for no size given.
    let big = Want::new(Some(4000.0), Some(4000.0), 1.0, ImageFit::Cover);
    assert_eq!(big.size_for(natural), natural);
    assert_eq!(Want::default().size_for(natural), natural);
    // Two showings: what serves both.
    assert_eq!(width.merge(Want::default()), Want::default());
    let tall = Want::new(None, Some(150.0), 1.0, ImageFit::Contain);
    assert_eq!(
        width.merge(tall).size_for(natural),
        PhysicalSize::new(200, 150)
    );
    // Decoded at 8×8, shown at its size it wants more; at 8×8 it doesn't.
    let (have, full) = (PhysicalSize::new(8, 8), PhysicalSize::new(16, 16));
    assert!(Want::default().wants_more(have, full));
    assert!(!Want::new(Some(8.0), Some(8.0), 1.0, ImageFit::Cover).wants_more(have, full));
}

#[test]
fn a_jpeg_decodes_reduced_then_shrinks_to_the_size_shown() {
    let (w, h) = (256u32, 128u32);
    let rgba = [200u8, 40, 40, 255].repeat((w * h) as usize);
    let jpeg = oxideav_mjpeg::encode_rgba8(w, h, &rgba, &oxideav_mjpeg::EncodeOptions::default())
        .expect("encode a JPEG");
    let want = Want::new(Some(40.0), Some(20.0), 1.0, ImageFit::Cover);
    let decoded = decode::decode(&jpeg, want).expect("decode it");
    assert_eq!(decoded.natural, PhysicalSize::new(w, h));
    assert_eq!(decoded.pixmap.size(), PhysicalSize::new(40, 20));
    let [r, g, b, a] = decoded.pixmap.pixel(20, 10).unwrap();
    assert!(
        r.abs_diff(200) < 12 && g.abs_diff(40) < 12 && b.abs_diff(40) < 12 && a == 255,
        "{:?}",
        [r, g, b, a]
    );
    // Wanted whole, it's whole.
    let whole = decode::decode(&jpeg, Want::default()).unwrap();
    assert_eq!(whole.pixmap.size(), PhysicalSize::new(w, h));
    // A PNG shrinks after its decode.
    let png = decode::decode(
        GREEN_PNG,
        Want::new(Some(4.0), Some(4.0), 1.0, ImageFit::Cover),
    )
    .unwrap();
    assert_eq!(png.pixmap.size(), PhysicalSize::new(4, 4));
    assert_eq!(png.pixmap.pixel(2, 2), Some(GREEN));
}

#[test]
fn shrinking_weighs_pixels_by_their_alpha() {
    // Opaque red beside transparent black: the average is half-covered red,
    // not a darker red.
    let src = Pixmap::from_rgba8(PhysicalSize::new(2, 1), vec![255, 0, 0, 255, 0, 0, 0, 0]);
    let out = decode::shrink(src, PhysicalSize::new(1, 1));
    assert_eq!(out.pixel(0, 0), Some([255, 0, 0, 128]));
}

/// The app the frame tests draw: one 40×40 remote image, 10 px in from the
/// window's corner, over a red placeholder.
struct Thumbs {
    loader: ImageLoader,
    retry: bool,
}

fn thumbs_app(loader: ImageLoader, retry: bool) -> App<Thumbs> {
    App::new(
        Thumbs { loader, retry },
        |s: &Thumbs, cx: &mut Cx<Thumbs>| {
            let mut picture = remote_image(&s.loader, "thumb")
                .width(40.0)
                .height(40.0)
                .placeholder(RED);
            if s.retry {
                picture = picture.retry_on_tap();
            }
            column(vec![picture.view(cx)]).padding(Insets::uniform(10.0))
        },
    )
    .no_font()
    .logical_size(Size::new(100.0, 100.0))
}

/// Wait for the picture to land and the app to hear of it (the update that
/// has the view built again).
fn arrive(app: &mut App<Thumbs>) {
    wait_until("the picture to arrive", || {
        app.run_pending() && app.state().loader.state("thumb") != ImageState::Loading
    });
}

/// The middle of the picture's box.
fn middle(frame: &Pixmap) -> [u8; 4] {
    frame.pixel(30, 30).unwrap()
}

#[test]
fn a_frame_shows_the_placeholder_then_the_picture() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut app = thumbs_app(loader, false);
    assert_eq!(middle(&app.render_once()), RED_PX);
    let (key, reply) = next_fetch(&asked);
    assert_eq!(key, "thumb");
    // Still the placeholder while the bytes are on their way.
    assert_eq!(middle(&app.render_once()), RED_PX);
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    arrive(&mut app);
    let frame = app.render_once();
    assert_eq!(middle(&frame), GREEN);
    // Outside the box, the window.
    assert_ne!(frame.pixel(70, 70), Some(GREEN));
    assert!(!app.animating());
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_frame_fades_the_picture_in_over_the_placeholder() {
    motion(false);
    let (loader, asked) = gated(1);
    let mut app = thumbs_app(loader, false);
    assert_eq!(middle(&app.render_once()), RED_PX);
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    arrive(&mut app);
    // The first frame with it starts the fade: still the placeholder.
    assert_eq!(middle(&app.render_once()), RED_PX);
    assert!(app.animating());
    // Halfway: some of each.
    advance(Duration::from_millis(100));
    let [r, g, _, _] = middle(&app.render_once());
    assert!(r > 16 && r < 240 && g > 16 && g < 240, "halfway: {r}, {g}");
    // Done: the picture, and no more frames asked for.
    advance(Duration::from_millis(150));
    assert_eq!(middle(&app.render_once()), GREEN);
    assert_eq!(middle(&app.render_once()), GREEN);
    assert!(!app.animating());
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_tap_on_a_failed_picture_retries_it() {
    motion(true);
    let (loader, asked) = gated(1);
    let mut app = thumbs_app(loader, true);
    app.render_once();
    next_fetch(&asked).1.send(Err("timed out".into())).unwrap();
    arrive(&mut app);
    // The error look: the placeholder, a mark over it.
    let frame = app.render_once();
    assert_ne!(middle(&frame), GREEN);
    assert_eq!(frame.pixel(12, 12), Some(RED_PX));
    assert_eq!(
        app.state().loader.state("thumb"),
        ImageState::Failed("timed out".into())
    );

    assert!(app.click_at(Point::new(30.0, 30.0)));
    assert_eq!(app.state().loader.state("thumb"), ImageState::Loading);
    let (key, reply) = next_fetch(&asked);
    assert_eq!(key, "thumb");
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    arrive(&mut app);
    assert_eq!(middle(&app.render_once()), GREEN);
    crate::anim::set_reduced_motion(None);
}

#[test]
fn closing_the_last_preview_releases_pixels_and_queued_work() {
    let (loader, asked) = gated(1);
    let loader = loader.cache_bytes(0);
    let mut screen = Screen::new(&loader);
    screen.show(&["both"]);
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    assert!(matches!(landed(&loader, "both"), ImageState::Ready(_)));

    let other = WindowId(8);
    let shared = loader.shared();
    let at = Showing {
        window: other,
        build: 2,
        want: Want::default(),
        now: Duration::ZERO,
    };
    shared.show("both", &at);
    shared.show("loading", &at);
    let (_, reply) = next_fetch(&asked);
    shared.show("queued", &at);
    shared.build_done(other, 2);
    shared.window_closed(WindowId::PRIMARY);
    assert_eq!(loader.stats().images, 1);
    assert_eq!(loader.stats().queued, 1);
    shared.window_closed(other);
    assert_eq!(loader.stats().decoded_bytes, 0);
    assert_eq!(loader.stats().queued, 0);
    assert_eq!(loader.stats().cancelled, 1);
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    assert_eq!(landed(&loader, "loading"), ImageState::NotLoaded);
}

#[test]
fn a_memoized_picture_arrives_stays_visible_and_can_be_reloaded() {
    let (loader, asked) = gated(1);
    let loader = loader.cache_bytes(0).fade(Duration::ZERO);
    let builds = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let count = builds.clone();
    let mut app = App::new(
        Thumbs {
            loader,
            retry: false,
        },
        move |s: &Thumbs, cx: &mut Cx<Thumbs>| {
            cx.memo("card", (), |cx| {
                cx.memo("thumbnail", (), |cx| {
                    count.set(count.get() + 1);
                    remote_image(&s.loader, "thumb")
                        .width(40.0)
                        .height(40.0)
                        .placeholder(RED)
                        .view(cx)
                })
            })
        },
    )
    .no_font()
    .logical_size(Size::new(40.0, 40.0));
    assert_eq!(middle(&app.render_once()), RED_PX);
    let (_, reply) = next_fetch(&asked);
    app.state_mut();
    assert_eq!(middle(&app.render_once()), RED_PX);
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    arrive(&mut app);
    assert_eq!(middle(&app.render_once()), GREEN);
    let settled = builds.get();
    for _ in 0..3 {
        app.state_mut();
        assert_eq!(middle(&app.render_once()), GREEN);
        assert_eq!(builds.get(), settled, "the ready image was rebuilt");
        assert_eq!(app.state().loader.stats().images, 1);
    }
    app.state_mut().loader.remove("thumb");
    assert_eq!(middle(&app.render_once()), RED_PX);
    assert!(builds.get() > settled);
    assert_eq!(next_fetch(&asked).0, "thumb");
}

#[test]
fn prefetch_runs_after_visible_work_and_shows_without_fading() {
    motion(false);
    let (loader, asked) = gated(1);
    let mut screen = Screen::new(&loader);
    screen.show(&["first"]);
    let (_, first) = next_fetch(&asked);
    let theme = Theme::light();
    let cx = Cx::<()>::new(&theme);
    let upcoming = || remote_image(&loader, "next").width(8.0).height(8.0);
    assert!(upcoming().prefetch(&cx));
    assert!(!upcoming().prefetch(&cx));
    assert!(loader.is_loading("next"));
    screen.show(&["now"]);
    first.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let (key, now) = next_fetch(&asked);
    assert_eq!(key, "now");
    now.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let (key, next) = next_fetch(&asked);
    assert_eq!(key, "next");
    next.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let ImageState::Ready(pixels) = landed(&loader, "next") else {
        panic!()
    };
    assert_eq!(pixels.size(), PhysicalSize::new(8, 8));
    assert!(!loader.is_loading("next"));
    assert!(!upcoming().prefetch(&cx));
    screen.want = Want::new(Some(8.0), Some(8.0), 1.0, ImageFit::Contain);
    assert!(matches!(screen.show(&["next"])[..], [Look::Shown(_)]));
    assert_eq!(loader.stats().queued, 0);
    crate::anim::set_reduced_motion(None);
}

#[test]
fn a_refresh_bypasses_cached_bytes_and_keeps_the_old_picture_until_success() {
    let (loader, asked) = gated(1);
    let loader = loader.encoded_cache_bytes(4096);
    let mut screen = Screen::new(&loader);
    assert!(!loader.refresh("a"));
    screen.show(&["a"]);
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    let ImageState::Ready(first) = landed(&loader, "a") else {
        panic!()
    };
    assert_eq!(loader.stats().encoded_bytes, GREEN_PNG.len());
    assert!(loader.refresh("a"));
    assert!(!loader.refresh("a"));
    assert!(loader.is_loading("a"));
    assert_eq!(loader.stats().encoded_bytes, 0);
    let ImageState::Ready(still) = loader.state("a") else {
        panic!()
    };
    assert!(Arc::ptr_eq(&first, &still));
    next_fetch(&asked).1.send(Err("offline".into())).unwrap();
    wait_until("refresh failed", || !loader.is_loading("a"));
    let ImageState::Ready(still) = loader.state("a") else {
        panic!()
    };
    assert!(Arc::ptr_eq(&first, &still));
    assert!(loader.refresh("a"));
    next_fetch(&asked).1.send(Ok(GREEN_PNG.to_vec())).unwrap();
    wait_until("refresh completed", || !loader.is_loading("a"));
    let ImageState::Ready(last) = loader.state("a") else {
        panic!()
    };
    assert!(!Arc::ptr_eq(&first, &last));
    assert_eq!(loader.stats().decoded_bytes, 16 * 16 * 4);
    screen.show(&[]);
    assert!(!loader.refresh("a"));
}

#[test]
fn trimming_drops_unseen_work_and_encoded_bytes_but_keeps_the_screen() {
    let (loader, asked) = gated(1);
    let loader = loader.encoded_cache_bytes(4096);
    let mut screen = Screen::new(&loader);
    screen.show(&["a", "b"]);
    for _ in 0..2 {
        let (key, reply) = next_fetch(&asked);
        reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
        assert!(matches!(landed(&loader, &key), ImageState::Ready(_)));
    }
    screen.show(&["b"]);
    let theme = Theme::light();
    let cx = Cx::<()>::new(&theme);
    assert!(remote_image(&loader, "c").prefetch(&cx));
    let (_, reply) = next_fetch(&asked);
    assert!(remote_image(&loader, "d").prefetch(&cx));
    assert_eq!(loader.trim(), 16 * 16 * 4 + 2 * GREEN_PNG.len());
    assert!(matches!(loader.state("b"), ImageState::Ready(_)));
    assert_eq!(loader.stats().cancelled, 1);
    assert_eq!(loader.stats().encoded_bytes, 0);
    reply.send(Ok(GREEN_PNG.to_vec())).unwrap();
    wait_until("stale load", || loader.stats().loading == 0);
    for key in ["a", "c", "d"] {
        assert_eq!(loader.state(key), ImageState::NotLoaded);
    }
    assert_eq!(loader.trim(), 0);
    screen.show(&[]);
    assert_eq!(loader.trim(), 16 * 16 * 4);
}

#[test]
fn an_explicit_prefetch_stays_wanted_until_removed_or_taken_over() {
    let (tx, rx) = mpsc::channel();
    let loader = ImageLoader::from_requests(move |request| tx.send(request).unwrap());
    let theme = Theme::light();
    let cx = Cx::<()>::new(&theme);
    let mut screen = Screen::new(&loader);
    assert!(remote_image(&loader, "a").prefetch(&cx));
    let request = rx.recv_timeout(WAIT).unwrap();
    screen.show(&[]);
    assert!(!request.is_cancelled());
    screen.show(&["a"]);
    assert!(!request.is_cancelled());
    screen.show(&[]);
    assert!(request.is_cancelled());
    drop(request);
    assert!(remote_image(&loader, "b").prefetch(&cx));
    let request = rx.recv_timeout(WAIT).unwrap();
    loader.remove("b");
    assert!(request.is_cancelled());
}

#[test]
fn leaving_a_gallery_evicts_many_pictures_but_keeps_the_newest_and_visible() {
    let one = 16 * 16 * 4;
    let loader =
        ImageLoader::new(|_: &str| Ok::<_, String>(GREEN_PNG.to_vec())).cache_bytes(2 * one);
    let mut screen = Screen::new(&loader);
    let keys = (0..48).map(|n| n.to_string()).collect::<Vec<_>>();
    let keys = keys.iter().map(String::as_str).collect::<Vec<_>>();
    screen.show(&keys);
    for key in &keys {
        assert!(matches!(landed(&loader, key), ImageState::Ready(_)));
    }
    assert_eq!(loader.stats().images, keys.len());
    // Make "8" more recent than the rest, and keep "0" on screen.
    screen.show(&["0", "8"]);
    screen.show(&["0"]);
    assert_eq!(loader.stats().decoded_bytes, 2 * one);
    for key in keys {
        assert_eq!(
            matches!(loader.state(key), ImageState::Ready(_)),
            matches!(key, "0" | "8")
        );
    }
}

#[test]
fn orientation_sizes_reduced_jpegs_and_cache_entries_in_display_coordinates() {
    let (w, h) = (256, 128);
    let rgba: Vec<_> = (0..w * h)
        .flat_map(|i| {
            if i / w < h / 2 {
                [230, 20, 20, 255]
            } else {
                [20, 20, 230, 255]
            }
        })
        .collect();
    let tag = b"MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
    let metadata = oxideav_mjpeg::Metadata::default().with_exif(tag.to_vec());
    let options = oxideav_mjpeg::EncodeOptions::default().with_metadata(metadata);
    let jpeg = oxideav_mjpeg::encode_rgba8(w, h, &rgba, &options).unwrap();
    for (want, expected) in [
        (Want::default(), PhysicalSize::new(h, w)),
        (
            Want::new(Some(20.), None, 1., ImageFit::Contain),
            PhysicalSize::new(20, 40),
        ),
        (
            Want::new(Some(30.), Some(30.), 1., ImageFit::Cover),
            PhysicalSize::new(30, 60),
        ),
    ] {
        let decoded = decode::decode(&jpeg, want).unwrap();
        assert_eq!(decoded.natural, PhysicalSize::new(h, w));
        assert_eq!(decoded.pixmap.size(), expected);
        assert!(!want.wants_more(decoded.pixmap.size(), decoded.natural));
        let sample = |x| decoded.pixmap.pixel(x, expected.height / 2).unwrap();
        assert!(sample(2)[2] > 200);
        assert!(sample(expected.width - 3)[0] > 200);
    }
}
