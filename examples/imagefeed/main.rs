//! A feed of cards whose thumbnails arrive later, as a video app's do:
//! a `virtual_list` paging in more rows near its end, each card a
//! `remote_image` an `ImageLoader` fetches off the UI thread, with a
//! placeholder while it loads, a fade-in when it arrives and an error look
//! (tap it to try again) when it fails.
//!
//! The network is pretend, so the example needs none: the loader's fetch
//! draws each thumbnail and encodes it as a PNG after a delay, as a server
//! would answer, and one in seventeen fails its first time.
//!
//! ```sh
//! cargo run --example imagefeed                         # the window
//! cargo run --example imagefeed -- --selftest [OUT.png] # off-screen: load, retry, scroll, check
//! ```

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use stipple::prelude::*;
use stipple::widgets::{ImageState, ListState, SelectionMode, VirtualList, virtual_list};

/// A card's height, and its thumbnail's size (16:9), in logical pixels.
const ROW: f64 = 106.0;
const THUMB_W: f64 = 160.0;
const THUMB_H: f64 = 90.0;
/// How far the thumbnail is from the card's edges.
const INSET: f64 = 8.0;
/// Rows paged in at a time, and all there are.
const PAGE: usize = 40;
const TOTAL: usize = 1000;
/// What shows while a thumbnail loads (and, with a mark, if it failed).
const PLACEHOLDER: Color = Color::rgb(0xdd, 0xd8, 0xe8);

/// The rows the view has built, for the self-test.
static BUILT: Mutex<BTreeSet<usize>> = Mutex::new(BTreeSet::new());

/// The pretend server: each thumbnail drawn on request, after a delay.
#[derive(Default)]
struct Server {
    /// Fetches started, all told.
    fetches: AtomicUsize,
    /// How many times each thumbnail was asked for.
    attempts: Mutex<HashMap<usize, u32>>,
}

impl Server {
    /// The bytes of `key` ("thumb/12"), as a network would hand them over:
    /// later, and now and then not at all.
    fn fetch(&self, key: &str) -> Result<Vec<u8>, String> {
        let i: usize = key
            .strip_prefix("thumb/")
            .and_then(|n| n.parse().ok())
            .ok_or_else(|| format!("404 for {key}"))?;
        self.fetches.fetch_add(1, Ordering::Relaxed);
        let attempt = {
            let mut attempts = self.attempts.lock().unwrap();
            let n = attempts.entry(i).or_insert(0);
            *n += 1;
            *n
        };
        // 40 to 200 ms, as a busy server takes.
        std::thread::sleep(Duration::from_millis(40 + (i as u64 * 37) % 160));
        if i % 17 == 5 && attempt == 1 {
            return Err(format!("503 for {key}"));
        }
        Ok(thumbnail(i).encode_png())
    }
}

/// Thumbnail `i`: a 320×180 sky of its own hue over a darker hill.
fn thumbnail(i: usize) -> Pixmap {
    let (w, h) = (320u32, 180u32);
    let hue = (i as f64 * 47.0) % 360.0;
    let sky = hsv(hue, 0.55, 0.95);
    let low = hsv((hue + 30.0) % 360.0, 0.65, 0.75);
    let hill = hsv((hue + 180.0) % 360.0, 0.6, 0.45);
    let mut data = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        let t = y as f64 / h as f64;
        for x in 0..w {
            let ridge = 120.0 + 25.0 * ((x as f64 / w as f64) * 6.0 + i as f64).sin();
            let c = if (y as f64) > ridge {
                hill
            } else {
                [0, 1, 2].map(|k| (sky[k] as f64 * (1.0 - t) + low[k] as f64 * t) as u8)
            };
            data.extend_from_slice(&[c[0], c[1], c[2], 255]);
        }
    }
    Pixmap::from_rgba8(PhysicalSize::new(w, h), data)
}

/// A color from hue (degrees), saturation and value (0 to 1).
fn hsv(h: f64, s: f64, v: f64) -> [u8; 3] {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = v - c;
    [r, g, b].map(|u| ((u + m) * 255.0).round() as u8)
}

struct Feed {
    list: ListState,
    /// Rows paged in so far.
    rows: usize,
    thumbs: ImageLoader,
}

fn view(s: &Feed, cx: &mut Cx<Feed>) -> Element {
    let theme = *cx.theme();
    let stats = s.thumbs.stats();
    let status = Element::rich_text(
        format!(
            "{} pictures, {:.1} MB · {} loading · {} queued · {} failed",
            stats.images,
            stats.decoded_bytes as f64 / 1e6,
            stats.loading,
            stats.queued,
            stats.failed,
        ),
        theme.typography.caption,
        theme.palette.text_muted,
    )
    .grow(1.0);
    let retry = button(cx, "Retry failed").on_tap(cx, |s: &mut Feed| {
        s.thumbs.retry_failed();
    });
    let header = row(vec![status, retry])
        .gap(theme.spacing.sm)
        .padding(Insets::uniform(theme.spacing.sm));
    let spec =
        VirtualList::fixed(s.rows, ROW)
            .plain(true)
            .on_end_reached(3.0 * ROW, |s: &mut Feed| {
                s.rows = (s.rows + PAGE).min(TOTAL);
            });
    let list = virtual_list(
        cx,
        &s.list,
        |s| &mut s.list,
        spec,
        |cx, r| card(s, cx, r.index),
    );
    column(vec![header, list])
}

/// Row `i`: its thumbnail, and what it is.
fn card(s: &Feed, cx: &mut Cx<Feed>, i: usize) -> Element {
    BUILT.lock().unwrap().insert(i);
    let theme = *cx.theme();
    let key = format!("thumb/{i}");
    let thumb = remote_image(&s.thumbs, &key)
        .fit(ImageFit::Cover)
        .width(THUMB_W)
        .height(THUMB_H)
        .radius(8.0)
        .placeholder(PLACEHOLDER)
        .retry_on_tap()
        .view(cx);
    let views = (i * 7919 + 1234) % 100_000;
    let text = column(vec![
        label(cx, format!("Video {}", i + 1)),
        Element::rich_text(
            format!("{views} views"),
            theme.typography.caption,
            theme.palette.text_muted,
        ),
    ])
    .gap(4.0);
    row(vec![thumb, text])
        .gap(12.0)
        .padding(Insets::uniform(INSET))
        .key(("card", i))
}

fn app(server: Arc<Server>) -> App<Feed> {
    let thumbs = ImageLoader::new(move |key: &str| server.fetch(key)).cache_bytes(32 << 20);
    let feed = Feed {
        list: ListState::new(SelectionMode::None),
        rows: PAGE,
        thumbs,
    };
    App::new(feed, view)
        .on_lifecycle(|s, event| {
            if matches!(event, stipple::platform::Lifecycle::LowMemory) {
                s.thumbs.trim();
            }
        })
        .title("Image feed")
        .logical_size(Size::new(420.0, 640.0))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--selftest") {
        let out = args.iter().skip(1).find(|a| !a.starts_with("--"));
        match selftest(out.map(Path::new)) {
            Ok(()) => println!("imagefeed: selftest ok"),
            Err(e) => {
                println!("imagefeed: selftest FAILED: {e}");
                std::process::exit(1);
            }
        }
        return;
    }
    app(Arc::new(Server::default())).run();
}

/// How many pixels down the thumbnails' middle column show the placeholder.
fn placeholder_pixels(frame: &Pixmap) -> usize {
    let size = frame.size();
    let scale = size.width as f64 / 420.0;
    let x = ((INSET + THUMB_W / 2.0) * scale) as u32;
    let want = [PLACEHOLDER.r, PLACEHOLDER.g, PLACEHOLDER.b, 255];
    (0..size.height)
        .filter(|&y| frame.pixel(x, y) == Some(want))
        .count()
}

/// Render frames, running what the loader hands back, until one is built
/// with nothing loading or queued, before or after: every thumbnail it
/// shows had arrived (or failed).
fn settle(app: &mut App<Feed>, what: &str) -> Result<Pixmap, String> {
    let end = Instant::now() + Duration::from_secs(20);
    let idle = |app: &App<Feed>| {
        let stats = app.state().thumbs.stats();
        stats.loading == 0 && stats.queued == 0
    };
    loop {
        let before = idle(app);
        app.run_pending();
        let frame = app.render_once();
        if before && idle(app) {
            return Ok(frame);
        }
        let stats = app.state().thumbs.stats();
        if Instant::now() > end {
            return Err(format!("{what}: still loading after 20 s: {stats:?}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// Off-screen: the first frame shows placeholders; the thumbnails in view
/// all arrive (one failing, then retried); a fast scroll down the feed
/// drops the loads of the rows it passes; the rows it stops at all load.
fn selftest(png: Option<&Path>) -> Result<(), String> {
    // Pictures show as soon as they arrive, without the fade.
    stipple::anim::set_reduced_motion(Some(true));
    let started = Instant::now();
    let server = Arc::new(Server::default());
    let mut app = app(server.clone());

    let first = app.render_once();
    let waiting = placeholder_pixels(&first);
    if waiting < THUMB_H as usize {
        return Err(format!(
            "the first frame should show placeholders: {waiting} pixels"
        ));
    }

    // Thumbnail 5 fails its first time; the others in view arrive.
    settle(&mut app, "the first page")?;
    let state = app.state().thumbs.state("thumb/5");
    if !matches!(state, ImageState::Failed(_)) {
        return Err(format!("thumbnail 5 should have failed: {state:?}"));
    }
    if !app.click(Role::Button, "Retry failed") {
        return Err("no Retry failed button".into());
    }
    let frame = settle(&mut app, "the retry")?;
    let left = placeholder_pixels(&frame);
    if left != 0 {
        return Err(format!(
            "every thumbnail in view should show: {left} placeholder pixels"
        ));
    }
    let stats = app.state().thumbs.stats();
    println!(
        "imagefeed: first page: {} pictures, {} bytes, {} fetches",
        stats.images,
        stats.decoded_bytes,
        server.fetches.load(Ordering::Relaxed)
    );

    // Fling down the feed ten cards a frame: each build shows rows the
    // last didn't, so the loads still queued for those are dropped.
    let before = server.fetches.load(Ordering::Relaxed);
    let built_before = BUILT.lock().unwrap().len();
    app.hover_at(Point::new(300.0, 400.0));
    for _ in 0..12 {
        app.scroll_by(10.0 * ROW);
        app.run_pending(); // pages in more rows near the end
        app.render_once();
    }
    // The rows it stopped at load (failures there retried).
    settle(&mut app, "after the scroll")?;
    app.click(Role::Button, "Retry failed");
    let frame = settle(&mut app, "the retry after the scroll")?;
    let fetched = server.fetches.load(Ordering::Relaxed) - before;
    let built = BUILT.lock().unwrap().len() - built_before;
    let stats = app.state().thumbs.stats();
    println!(
        "imagefeed: the scroll built {built} new rows: {fetched} fetched, {} cancelled; \
         {} pictures kept ({} bytes) of {} rows",
        stats.cancelled,
        stats.images,
        stats.decoded_bytes,
        app.state().rows
    );
    if stats.cancelled == 0 {
        return Err("a fast scroll should drop the loads it passed".into());
    }
    if fetched >= built {
        return Err(format!(
            "{fetched} fetches for {built} rows built: the loads passed weren't dropped"
        ));
    }
    let left = placeholder_pixels(&frame);
    if left != 0 {
        return Err(format!(
            "every thumbnail where the scroll stopped should show: {left} placeholder pixels"
        ));
    }
    if let Some(png) = png {
        frame
            .save_png(png)
            .map_err(|e| format!("{}: {e}", png.display()))?;
        println!("imagefeed: wrote {}", png.display());
    }
    println!("imagefeed: done in {} ms", started.elapsed().as_millis());
    Ok(())
}
