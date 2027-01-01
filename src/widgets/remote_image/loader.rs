//! [`ImageLoader`]: the queue, the threads and the cache behind
//! [`remote_image`](super::remote_image).
//!
//! Everything is kept under one lock, by the app's key:
//!
//! - **Entries.** One per key a view showed: its decoded picture (once
//!   there), why its load failed (if it did), its load (queued or under
//!   way), and which builds showed it, by window.
//! - **The queue.** Queued entries start, a few at once, most recently shown
//!   first (the rows on screen now before those scrolled past). When a
//!   window's build ends (the app tells every loader of its thread,
//!   [`build_done`]), an entry queued that it didn't show (nor another
//!   window's last build) is dropped. A load under way runs to its end and
//!   its picture is kept.
//! - **The cache.** Decoded pictures are kept up to a budget of bytes, the
//!   least recently shown let go of first, never one on screen. The encoded
//!   bytes can be kept too, in a budget of their own, so a picture let go of
//!   decodes again without being fetched.
//!
//! Natively the loads run on the loader's own threads (as many as loads may
//! run at once, started as needed). The web has no threads: each load (and
//! each decode) runs on the page's thread, one per turn of its event loop,
//! through the app's [`AppHandle`](crate::core::AppHandle).

use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::time::Duration;

use super::decode::{self, Decoded, Want};
use crate::geometry::PhysicalSize;
use crate::platform::WindowId;
use crate::render::Pixmap;

/// Runs a closure on the UI thread, between events, after which the view
/// is built again: the app's [`AppHandle::update`](crate::core::AppHandle::update).
pub(crate) type UiRunner = Arc<dyn Fn(Box<dyn FnOnce() + Send>) + Send + Sync>;

type FetchFn = dyn Fn(&str) -> Result<Vec<u8>, String> + Send + Sync;
type StartFn = dyn Fn(ImageRequest) + Send + Sync;

/// The default budget for decoded pictures: 64 MB.
const CACHE_BYTES: usize = 64 << 20;
/// How many loads run at once by default.
const LOADS: usize = 4;
/// How long a picture takes to fade in by default.
const FADE: Duration = Duration::from_millis(200);
/// Failures remembered, at most (each costs its key and message).
const MAX_FAILED: usize = 512;

/// Where the bytes come from.
enum Source {
    /// The app's blocking fetch, run on the loader's threads.
    Fetch(Box<FetchFn>),
    /// The app's own asynchronous load, started with an [`ImageRequest`].
    Requests(Box<StartFn>),
}

/// Pictures fetched by the app's code, decoded off the UI thread at the size
/// they're shown at, and kept in a cache bounded in bytes: what
/// [`remote_image`](super::remote_image) shows.
///
/// The app says how to get a key's bytes (a key is the app's own string, a
/// URL say): a blocking closure, run on the loader's few threads
/// ([`new`](Self::new)), or a load of its own it answers later
/// ([`from_requests`](Self::from_requests): an asynchronous HTTP client, or
/// the browser's `fetch` on the web, which has no threads). The network
/// stays the app's. Keep the loader in the app's state and show its pictures
/// with [`remote_image`](super::remote_image); it's a cheap handle, so clone
/// it into handlers and threads.
///
/// ```no_run
/// use stipple::prelude::*;
///
/// struct Feed {
///     thumbs: ImageLoader,
///     urls: Vec<String>,
/// }
///
/// # fn http_get(_: &str) -> Result<Vec<u8>, String> { Err("offline".into()) }
/// let feed = Feed {
///     // Run on the loader's threads, never on the UI thread.
///     thumbs: ImageLoader::new(|url: &str| http_get(url)),
///     urls: vec!["https://example.com/a.jpg".into()],
/// };
///
/// fn view(s: &Feed, cx: &mut Cx<Feed>) -> Element {
///     let cards = s.urls.iter().map(|url| {
///         remote_image(&s.thumbs, url)
///             .fit(ImageFit::Cover)
///             .width(320.0)
///             .height(180.0)
///             .radius(10.0)
///             .view(cx)
///     });
///     column(cards.collect())
/// }
/// App::new(feed, view).run();
/// ```
///
/// - **Loading.** A key a view shows for the first time is queued; a few
///   loads run at once ([`concurrent_loads`](Self::concurrent_loads), 4 by
///   default), the pictures shown most recently first. Each is decoded off
///   the UI thread at the size it's shown at (a JPEG through its decoder's
///   DCT scaling, then any format averaged down), never bigger than its
///   file's. Shown bigger later, it's decoded again, the smaller one shown
///   meanwhile.
/// - **Cancelling.** A queued load whose picture a build didn't show (a
///   row scrolled out of a [`virtual_list`](crate::widgets::virtual_list)
///   before its turn) is dropped once that build is done, and queued again
///   if it comes back. A load under way runs to its end, and its picture is
///   kept: [`ImageRequest::is_cancelled`] tells an app's own load it may
///   stop. Pictures in a [memoized](crate::core::Cx::memo) part of the view
///   stay visible while the subtree is reused. Closing a window releases
///   the pictures that only that window showed.
/// - **The cache.** Decoded pictures are kept up to
///   [`cache_bytes`](Self::cache_bytes) (64 MB by default; 4 bytes a
///   pixel), the least recently shown let go of first, never one on screen:
///   a picture that scrolls back in shows at once. The encoded bytes can be
///   kept too ([`encoded_cache_bytes`](Self::encoded_cache_bytes), none by
///   default), so a picture let go of decodes again without a fetch.
/// - **Failures** are remembered, and shown as such, until
///   [`retry`](Self::retry) (or [`retry_failed`](Self::retry_failed)) asks
///   again.
///
/// The loader's threads end when its last clone is dropped.
#[derive(Clone)]
pub struct ImageLoader {
    owner: Arc<Owner>,
}

/// What every clone of an [`ImageLoader`] holds: when the last goes, the
/// loader closes and its threads end.
struct Owner {
    shared: Arc<Shared>,
}

impl Drop for Owner {
    fn drop(&mut self) {
        self.shared.close();
    }
}

impl fmt::Debug for ImageLoader {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageLoader")
            .field("stats", &self.stats())
            .finish_non_exhaustive()
    }
}

impl ImageLoader {
    /// A loader whose `fetch` gets a key's bytes, blocking, on one of the
    /// loader's threads (never the UI thread): the app's HTTP client, a
    /// file, a database. Its error is shown as the picture's failure.
    ///
    /// On the web, which has no threads, `fetch` runs on the page's thread
    /// (one per turn of its event loop), so it must not wait: use
    /// [`from_requests`](Self::from_requests) there for the network.
    pub fn new<E: fmt::Display>(
        fetch: impl Fn(&str) -> Result<Vec<u8>, E> + Send + Sync + 'static,
    ) -> Self {
        Self::with_source(Source::Fetch(Box::new(move |key| {
            fetch(key).map_err(|e| e.to_string())
        })))
    }

    /// A loader that hands each load to `start`, which starts it and
    /// returns at once; the app answers later through the
    /// [`ImageRequest`], from any thread: an asynchronous HTTP client's
    /// task, or a callback of the browser's `fetch` on the web. The bytes
    /// are decoded on the loader's threads (on the web, on the page's).
    ///
    /// `start` is called on a thread of the loader's (on the web, the
    /// page's), as many at once as [`concurrent_loads`](Self::concurrent_loads)
    /// allows: a load counts until it's answered.
    ///
    /// ```no_run
    /// use stipple::widgets::{ImageLoader, ImageRequest};
    ///
    /// # fn fetch_async(_: &str, _done: Box<dyn FnOnce(Result<Vec<u8>, String>) + Send>) {}
    /// let thumbs = ImageLoader::from_requests(|request: ImageRequest| {
    ///     let url = request.key().to_owned();
    ///     // The app's own asynchronous fetch, calling back when it's done.
    ///     fetch_async(
    ///         &url,
    ///         Box::new(move |result: Result<Vec<u8>, String>| request.finish(result)),
    ///     );
    /// });
    /// # drop(thumbs);
    /// ```
    pub fn from_requests(start: impl Fn(ImageRequest) + Send + Sync + 'static) -> Self {
        Self::with_source(Source::Requests(Box::new(start)))
    }

    fn with_source(source: Source) -> Self {
        ImageLoader {
            owner: Arc::new(Owner {
                shared: Arc::new(Shared {
                    source,
                    cache: Mutex::new(Cache::new()),
                    #[cfg(not(target_arch = "wasm32"))]
                    work: std::sync::Condvar::new(),
                }),
            }),
        }
    }

    /// Keep decoded pictures up to `bytes` (4 a pixel; 64 MB by default),
    /// letting go of the least recently shown first. Pictures on screen are
    /// kept whatever their size.
    pub fn cache_bytes(self, bytes: usize) -> Self {
        self.shared().lock().config.cache_bytes = bytes;
        self
    }

    /// Keep the encoded bytes of loaded pictures too, up to `bytes` (none by
    /// default), so a picture let go of decodes again without a fetch.
    pub fn encoded_cache_bytes(self, bytes: usize) -> Self {
        self.shared().lock().config.encoded_bytes = bytes;
        self
    }

    /// Run up to `loads` loads at once (4 by default; at least 1): natively,
    /// the threads the loader starts as it needs them.
    pub fn concurrent_loads(self, loads: usize) -> Self {
        self.shared().lock().config.loads = loads.max(1);
        self
    }

    /// Fade a picture in over `duration` when it arrives (200 ms by
    /// default; [`Duration::ZERO`] shows it at once). A picture already
    /// loaded when it's shown shows at once, and under
    /// [reduced motion](crate::anim::reduced_motion) every one does.
    pub fn fade(self, duration: Duration) -> Self {
        self.shared().lock().config.fade = duration;
        self
    }

    /// Where `key`'s picture is.
    pub fn state(&self, key: &str) -> ImageState {
        let c = self.shared().lock();
        match c.entries.get(key) {
            None => ImageState::NotLoaded,
            Some(e) => match (&e.shown, &e.failed) {
                (Some(shown), _) => ImageState::Ready(shown.pixmap.clone()),
                (None, Some(message)) => ImageState::Failed(message.clone()),
                (None, None) => ImageState::Loading,
            },
        }
    }

    /// Whether a fetch or decode is queued or running, including a
    /// [refresh](Self::refresh) that still has a picture to show.
    pub fn is_loading(&self, key: &str) -> bool {
        self.shared()
            .lock()
            .entries
            .get(key)
            .is_some_and(|e| e.job != Job::None)
    }

    /// Fetch a visible picture again, bypassing its encoded cache entry.
    /// The current picture stays visible until the new one arrives, and
    /// stays in place on failure. Returns whether a fetch was queued.
    ///
    /// For a changed avatar or thumbnail, call this once when notified
    /// of a change. For a failed first load, use [`retry`](Self::retry).
    pub fn refresh(&self, key: &str) -> bool {
        let shared = self.shared();
        let mut c = shared.lock();
        let Cache {
            entries,
            builds,
            seq,
            ..
        } = &mut *c;
        let Some(entry) = entries.get_mut(key) else {
            return false;
        };
        if entry.shown.is_none() || entry.job != Job::None || !entry.visible(builds) {
            return false;
        }
        *seq += 1;
        entry.job = Job::Queued(*seq);
        entry.no_more = false;
        if let Some(kept) = c.encoded.remove(key) {
            c.encoded_bytes -= kept.bytes.len();
        }
        shared.kick(&mut c);
        true
    }

    /// Release all cached file bytes and forget pictures, failures and
    /// pending loads outside the visible windows. A load already running
    /// can finish, but its result is discarded. Useful in response to
    /// [`LowMemory`](crate::platform::Lifecycle::LowMemory).
    ///
    /// Returns the number of decoded and encoded bytes removed from the
    /// cache. Other owners of a picture can still hold its pixels.
    pub fn trim(&self) -> usize {
        let mut c = self.shared().lock();
        let before = c.decoded_bytes + c.encoded_bytes;
        c.encoded.clear();
        c.encoded_bytes = 0;
        let Cache {
            entries,
            builds,
            decoded_bytes,
            cancelled,
            ..
        } = &mut *c;
        entries.retain(|_, entry| {
            if entry.visible(builds) {
                return true;
            }
            if let Some(shown) = &entry.shown {
                *decoded_bytes -= shown.bytes;
            }
            *cancelled += usize::from(matches!(entry.job, Job::Queued(_)));
            false
        });
        before - c.decoded_bytes
    }

    /// Load `key` again if its last load failed; its picture fades in when
    /// it comes. Returns whether it had failed.
    pub fn retry(&self, key: &str) -> bool {
        let shared = self.shared();
        let mut c = shared.lock();
        let retried = c.retry(key);
        if retried {
            shared.kick(&mut c);
        }
        retried
    }

    /// [`retry`](Self::retry) every failed load. Returns how many there
    /// were.
    pub fn retry_failed(&self) -> usize {
        let shared = self.shared();
        let mut c = shared.lock();
        let failed: Vec<Arc<str>> = c
            .entries
            .iter()
            .filter(|(_, e)| e.failed.is_some())
            .map(|(k, _)| k.clone())
            .collect();
        for key in &failed {
            c.retry(key);
        }
        if !failed.is_empty() {
            shared.kick(&mut c);
        }
        failed.len()
    }

    /// Forget `key`: its picture, its encoded bytes, its failure. Shown
    /// again, it loads again (a load under way is let go of).
    pub fn remove(&self, key: &str) {
        let mut c = self.shared().lock();
        if let Some(e) = c.entries.remove(key)
            && let Some(shown) = e.shown
        {
            c.decoded_bytes -= shown.bytes;
        }
        if let Some(kept) = c.encoded.remove(key) {
            c.encoded_bytes -= kept.bytes.len();
        }
    }

    /// Forget every picture, as [`remove`](Self::remove) does, and start
    /// the [`cancelled`](LoaderStats::cancelled) count again.
    pub fn clear(&self) {
        let mut c = self.shared().lock();
        c.cancelled = 0;
        c.entries.clear();
        c.encoded.clear();
        c.decoded_bytes = 0;
        c.encoded_bytes = 0;
    }

    /// What the loader holds and does now.
    pub fn stats(&self) -> LoaderStats {
        let c = self.shared().lock();
        let mut stats = LoaderStats {
            decoded_bytes: c.decoded_bytes,
            encoded_bytes: c.encoded_bytes,
            loading: c.running,
            cancelled: c.cancelled,
            ..LoaderStats::default()
        };
        for e in c.entries.values() {
            stats.images += usize::from(e.shown.is_some());
            stats.failed += usize::from(e.failed.is_some());
            stats.queued += usize::from(matches!(e.job, Job::Queued(_)));
        }
        stats
    }

    pub(crate) fn shared(&self) -> &Arc<Shared> {
        &self.owner.shared
    }
}

/// Where a key's picture is: [`ImageLoader::state`].
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub enum ImageState {
    /// Not asked for, cancelled before it started, or let go of.
    NotLoaded,
    /// Waiting for its turn, being fetched, or being decoded.
    Loading,
    /// Decoded and kept: the picture.
    Ready(Arc<Pixmap>),
    /// Its load failed, with the app's error (or the decoder's); kept until
    /// [`ImageLoader::retry`].
    Failed(String),
}

/// What an [`ImageLoader`] holds and does: [`ImageLoader::stats`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct LoaderStats {
    /// Pictures decoded and kept.
    pub images: usize,
    /// Their size decoded, 4 bytes a pixel: what
    /// [`ImageLoader::cache_bytes`] bounds.
    pub decoded_bytes: usize,
    /// Encoded bytes kept ([`ImageLoader::encoded_cache_bytes`]).
    pub encoded_bytes: usize,
    /// Loads waiting for their turn.
    pub queued: usize,
    /// Loads under way: being fetched or decoded.
    pub loading: usize,
    /// Loads that failed, remembered until retried.
    pub failed: usize,
    /// Queued loads dropped, since the loader was made, because no build
    /// showed their pictures any more before their turn came.
    pub cancelled: usize,
}

/// One load an [`ImageLoader::from_requests`] loader handed to the app:
/// answer it with [`finish`](Self::finish), from any thread, once the bytes
/// are in (or the load failed). Dropped unanswered, the load fails (or, if
/// it was [cancelled](Self::is_cancelled), is forgotten).
pub struct ImageRequest {
    shared: Arc<Shared>,
    key: Arc<str>,
    generation: u64,
    want: Want,
    answered: bool,
}

impl fmt::Debug for ImageRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ImageRequest")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}

impl ImageRequest {
    /// The key whose bytes are asked for.
    pub fn key(&self) -> &str {
        &self.key
    }

    /// Whether nothing shows this picture any more (it scrolled away before
    /// its bytes came), it was removed, or the loader was dropped: the app
    /// may stop its load and drop the request.
    pub fn is_cancelled(&self) -> bool {
        self.shared.cancelled(&self.key, self.generation)
    }

    /// Hand the bytes over (they're decoded off the UI thread), or the
    /// error, which the picture shows as its failure.
    pub fn finish<E: fmt::Display>(mut self, result: Result<Vec<u8>, E>) {
        self.answered = true;
        let result = result.map_err(|e| e.to_string());
        self.shared
            .answer(self.key.clone(), self.generation, self.want, result);
    }
}

impl Drop for ImageRequest {
    fn drop(&mut self) {
        if self.answered {
            return;
        }
        if self.is_cancelled() {
            self.shared.forget(&self.key, self.generation);
        } else {
            self.shared.answer(
                self.key.clone(),
                self.generation,
                self.want,
                Err("the load was dropped unanswered".into()),
            );
        }
    }
}

/// How a picture looks in this build: what
/// [`remote_image`](super::remote_image) draws.
#[derive(Debug)]
pub(crate) enum Look {
    /// Not there yet: the placeholder.
    Waiting,
    /// Just arrived: the picture over the placeholder, this far (0 to 1)
    /// into its fade.
    Fading(Arc<Pixmap>, f64),
    /// The picture.
    Shown(Arc<Pixmap>),
    /// Its load failed.
    Failed,
}

/// A build showing a picture.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Showing {
    pub(crate) window: WindowId,
    /// [`Cx::build_id`](crate::core::Cx::build_id).
    pub(crate) build: u64,
    pub(crate) want: Want,
    /// The frame's time.
    pub(crate) now: Duration,
}

/// The loader proper, shared by its clones, its threads and its requests.
pub(crate) struct Shared {
    source: Source,
    cache: Mutex<Cache>,
    /// Natively, where the loader's threads wait for work.
    #[cfg(not(target_arch = "wasm32"))]
    work: std::sync::Condvar,
}

thread_local! {
    /// The loaders views on this thread (the UI thread) showed pictures of,
    /// to tell when a build ends.
    static LOADERS: RefCell<Vec<Weak<Shared>>> = const { RefCell::new(Vec::new()) };
}

/// `window`'s build number `build` ([`Cx::build_id`](crate::core::Cx::build_id))
/// is complete: every loader a view on this thread showed pictures of
/// drops the queued loads that neither it nor another window's last build
/// showed. The app calls it once the view is built.
pub(crate) fn build_done(window: WindowId, build: u64) {
    for_each_loader(|shared| shared.build_done(window, build));
}

/// A pane goes away without another build. Release only its claims,
/// even if it was the last visible window and the app keeps running.
pub(crate) fn window_closed(window: WindowId) {
    for_each_loader(|shared| shared.window_closed(window));
}

fn for_each_loader(mut visit: impl FnMut(&Shared)) {
    let loaders: Vec<Arc<Shared>> = LOADERS.with(|l| {
        let mut l = l.borrow_mut();
        l.retain(|w| w.strong_count() > 0);
        l.iter().filter_map(Weak::upgrade).collect()
    });
    for shared in loaders {
        visit(&shared);
    }
}

/// A ready image inside a memoized subtree. Reuse only while the cache
/// holds the same pixels at the same display scale. Neither the loader
/// nor a removed picture should be kept alive by this observation.
#[derive(Clone, Debug)]
pub(crate) struct MemoImage {
    loader: Weak<Shared>,
    key: Arc<str>,
    pixels: Weak<Pixmap>,
    scale: f64,
}

impl MemoImage {
    pub(super) fn new(loader: &Arc<Shared>, key: &str, pixels: &Arc<Pixmap>, scale: f64) -> Self {
        Self {
            loader: Arc::downgrade(loader),
            key: Arc::from(key),
            pixels: Arc::downgrade(pixels),
            scale,
        }
    }

    pub(crate) fn reuse(&self, window: WindowId, build: u64, scale: f64) -> bool {
        if scale != self.scale {
            return false;
        }
        let Some(loader) = self.loader.upgrade() else {
            return false;
        };
        let mut cache = loader.lock();
        if cache.closed {
            return false;
        }
        let Some(entry) = cache.entries.get_mut(&self.key) else {
            return false;
        };
        if entry
            .shown
            .as_ref()
            .is_none_or(|shown| Arc::as_ptr(&shown.pixmap) != self.pixels.as_ptr())
        {
            return false;
        }
        entry.visit(window, build);
        true
    }
}

#[derive(Clone, Copy, Debug)]
struct Config {
    cache_bytes: usize,
    encoded_bytes: usize,
    loads: usize,
    fade: Duration,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Job {
    None,
    /// Waiting for its turn, queued `n`th.
    Queued(u64),
    /// Under way, as this generation (a result of another is stale).
    Running(u64),
}

struct Shown {
    pixmap: Arc<Pixmap>,
    /// The picture's size in its file.
    natural: PhysicalSize,
    bytes: usize,
}

struct Entry {
    shown: Option<Shown>,
    /// Why the load failed (with nothing to show).
    failed: Option<String>,
    job: Job,
    /// An explicit prefetch can wait in the queue before any view shows it.
    prefetch: bool,
    /// The latest build of each window that showed it.
    seen: Vec<(WindowId, u64)>,
    /// The latest build of any window that showed it: how recent it is.
    last_seen: u64,
    /// The size to decode it at.
    want: Want,
    /// A loading larger than the picture shown failed: don't try again
    /// until a retry.
    no_more: bool,
    /// A build showed its placeholder (or its failure), so its picture
    /// fades in when it comes.
    waited: bool,
    /// The frame time its fade-in started at.
    fade_from: Option<Duration>,
}

impl Entry {
    fn new(want: Want, job: Job) -> Self {
        Entry {
            shown: None,
            failed: None,
            job,
            prefetch: false,
            seen: Vec::new(),
            last_seen: 0,
            want,
            no_more: false,
            waited: false,
            fade_from: None,
        }
    }

    fn visit(&mut self, window: WindowId, build: u64) {
        self.prefetch = false;
        match self.seen.iter_mut().find(|(w, _)| *w == window) {
            Some(seen) => seen.1 = build,
            None => self.seen.push((window, build)),
        }
        self.last_seen = self.last_seen.max(build);
    }

    /// Shown by a window's last complete build (or the one under way, or
    /// one of a window that hasn't finished a build yet).
    fn visible(&self, builds: &HashMap<WindowId, u64>) -> bool {
        self.seen
            .iter()
            .any(|(w, b)| builds.get(w).is_none_or(|last| b >= last))
    }

    /// How it looks at frame time `now`, fading in over `fade`.
    fn look(&mut self, now: Duration, fade: Duration) -> Look {
        let Some(shown) = &self.shown else {
            self.waited = true;
            return if self.failed.is_some() {
                Look::Failed
            } else {
                Look::Waiting
            };
        };
        let pixmap = shown.pixmap.clone();
        if std::mem::take(&mut self.waited) && !fade.is_zero() {
            self.fade_from = Some(now);
        }
        if let Some(from) = self.fade_from {
            let t = now.saturating_sub(from);
            if t < fade {
                return Look::Fading(pixmap, t.as_secs_f64() / fade.as_secs_f64());
            }
            self.fade_from = None;
        }
        Look::Shown(pixmap)
    }
}

/// Encoded bytes kept.
struct Kept {
    bytes: Arc<[u8]>,
    /// When last used, as [`Cache::tick`] counts.
    used: u64,
}

/// A piece of work for a thread (on the web, for a turn of the loop).
struct Work {
    key: Arc<str>,
    generation: u64,
    want: Want,
    kind: WorkKind,
}

enum WorkKind {
    /// Get the bytes (or start the app's request), then decode them.
    Load,
    /// Decode bytes kept in the encoded cache.
    Kept(Arc<[u8]>),
    /// Decode the bytes a request was answered with.
    Answered(Vec<u8>),
}

struct Cache {
    config: Config,
    entries: HashMap<Arc<str>, Entry>,
    encoded: HashMap<Arc<str>, Kept>,
    decoded_bytes: usize,
    encoded_bytes: usize,
    /// Answered requests waiting to be decoded.
    decodes: VecDeque<Work>,
    /// Loads under way (fetching, waiting for an answer, or decoding).
    running: usize,
    /// Queued loads dropped, all told.
    cancelled: usize,
    /// Each window's last complete build.
    builds: HashMap<WindowId, u64>,
    /// The queue's order.
    seq: u64,
    /// The last load's generation.
    generation: u64,
    /// The encoded cache's clock.
    tick: u64,
    runner: Option<UiRunner>,
    /// A rebuild asked for and not yet run, so a burst of arrivals asks
    /// once.
    woken: bool,
    closed: bool,
    /// Natively: the loader's threads, and how many wait for work.
    #[cfg(not(target_arch = "wasm32"))]
    threads: usize,
    #[cfg(not(target_arch = "wasm32"))]
    idle: usize,
}

impl Cache {
    fn new() -> Self {
        Cache {
            config: Config {
                cache_bytes: CACHE_BYTES,
                encoded_bytes: 0,
                loads: LOADS,
                fade: FADE,
            },
            entries: HashMap::new(),
            encoded: HashMap::new(),
            decoded_bytes: 0,
            encoded_bytes: 0,
            decodes: VecDeque::new(),
            running: 0,
            cancelled: 0,
            builds: HashMap::new(),
            seq: 0,
            generation: 0,
            tick: 0,
            runner: None,
            woken: false,
            closed: false,
            #[cfg(not(target_arch = "wasm32"))]
            threads: 0,
            #[cfg(not(target_arch = "wasm32"))]
            idle: 0,
        }
    }

    /// `window`'s `build` is complete: what's queued and no build shows
    /// any more isn't loaded, and what's let go of fits the budget.
    fn build_done(&mut self, window: WindowId, build: u64) {
        let last = self.builds.entry(window).or_insert(build);
        if build < *last {
            return;
        }
        *last = build;
        self.prune(window, Some(build));
    }

    fn window_closed(&mut self, window: WindowId) {
        self.builds.remove(&window);
        self.prune(window, None);
    }

    fn prune(&mut self, window: WindowId, build: Option<u64>) {
        let Cache {
            entries,
            builds,
            cancelled,
            ..
        } = self;
        entries.retain(|_, e| {
            // Older builds of this window say nothing any more.
            e.seen
                .retain(|(w, b)| *w != window || build.is_some_and(|last| *b >= last));
            if !matches!(e.job, Job::Queued(_)) || e.prefetch || e.visible(builds) {
                return true;
            }
            // Queued and no longer shown: a picture waiting for a larger
            // decode keeps its picture; one waiting for its first goes.
            *cancelled += 1;
            e.job = Job::None;
            e.shown.is_some() || e.failed.is_some()
        });
        self.evict();
    }

    /// The next piece of work: an answered request to decode, else the
    /// queued load shown most recently (the first queued among those), if
    /// fewer than the limit are under way.
    fn next_work(&mut self) -> Option<Work> {
        if self.closed {
            return None;
        }
        while let Some(work) = self.decodes.pop_front() {
            if self
                .entries
                .get(&work.key)
                .is_some_and(|e| e.job == Job::Running(work.generation))
            {
                return Some(work);
            }
            // The request was forgotten while waiting for a decoder.
            self.running = self.running.saturating_sub(1);
        }
        if self.running >= self.config.loads {
            return None;
        }
        let key = self
            .entries
            .iter()
            .filter_map(|(k, e)| match e.job {
                Job::Queued(seq) => Some((k, (!e.prefetch, e.last_seen), seq)),
                _ => None,
            })
            .max_by(|a, b| a.1.cmp(&b.1).then(b.2.cmp(&a.2)))
            .map(|(k, ..)| k.clone())?;
        self.generation += 1;
        self.tick += 1;
        let (generation, tick) = (self.generation, self.tick);
        let kept = self.encoded.get_mut(&key).map(|k| {
            k.used = tick;
            k.bytes.clone()
        });
        let entry = self.entries.get_mut(&key)?;
        entry.job = Job::Running(generation);
        let want = entry.want;
        self.running += 1;
        Some(Work {
            key,
            generation,
            want,
            kind: kept.map_or(WorkKind::Load, WorkKind::Kept),
        })
    }

    /// Whether there's work a thread could take now.
    #[cfg(not(target_arch = "wasm32"))]
    fn has_work(&self) -> bool {
        !self.decodes.is_empty()
            || (self.running < self.config.loads
                && self
                    .entries
                    .values()
                    .any(|e| matches!(e.job, Job::Queued(_))))
    }

    /// A load of `key` (as `generation`) ended with `result`; `bytes` are
    /// what it fetched, to keep. Returns whether a view needs a rebuild.
    fn land(
        &mut self,
        key: &Arc<str>,
        generation: u64,
        result: Result<Decoded, String>,
        bytes: Option<Vec<u8>>,
    ) -> bool {
        let Cache {
            entries,
            builds,
            decoded_bytes,
            ..
        } = self;
        let Some(entry) = entries.get_mut(key) else {
            return false;
        };
        if entry.job != Job::Running(generation) {
            return false;
        }
        entry.job = Job::None;
        let prefetched = std::mem::take(&mut entry.prefetch);
        let ok = result.is_ok();
        match result {
            Ok(Decoded { pixmap, natural }) => {
                let size = pixmap.as_bytes().len();
                match entry.shown.take() {
                    Some(old) => *decoded_bytes -= old.bytes,
                    // Arrived unseen: it shows at once when it comes into
                    // view.
                    None if !entry.visible(builds) => entry.waited = false,
                    None => {}
                }
                *decoded_bytes += size;
                entry.shown = Some(Shown {
                    pixmap: Arc::new(pixmap),
                    natural,
                    bytes: size,
                });
                entry.failed = None;
            }
            Err(message) => match entry.shown {
                // A larger decode failed: keep the picture there is.
                Some(_) => entry.no_more = true,
                None => entry.failed = Some(message),
            },
        }
        if ok && let Some(bytes) = bytes {
            self.keep_encoded(key, bytes);
        }
        self.evict();
        // A prefetch with no consumers must not trigger a rebuild that
        // queues it again immediately if it exceeded the cache budget.
        !prefetched
    }

    /// Keep `bytes` as `key`'s, within the encoded budget, letting go of the
    /// least recently used.
    fn keep_encoded(&mut self, key: &Arc<str>, bytes: Vec<u8>) {
        let budget = self.config.encoded_bytes;
        if bytes.is_empty() || bytes.len() > budget {
            return;
        }
        self.tick += 1;
        let len = bytes.len();
        let kept = Kept {
            bytes: bytes.into(),
            used: self.tick,
        };
        if let Some(old) = self.encoded.insert(key.clone(), kept) {
            self.encoded_bytes -= old.bytes.len();
        }
        self.encoded_bytes += len;
        while self.encoded_bytes > budget {
            let Some(oldest) = self
                .encoded
                .iter()
                .min_by_key(|(_, k)| k.used)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            if let Some(gone) = self.encoded.remove(&oldest) {
                self.encoded_bytes -= gone.bytes.len();
            }
        }
    }

    /// Let go of the least recently shown pictures not on screen until the
    /// decoded ones fit the budget, and of the oldest failures past
    /// [`MAX_FAILED`].
    fn evict(&mut self) {
        let Cache {
            entries,
            builds,
            decoded_bytes,
            config,
            ..
        } = self;
        if *decoded_bytes > config.cache_bytes {
            // One arrival usually displaces just one image. Closing a
            // gallery can release thousands at once. In that case order
            // candidates once instead of rescanning for every eviction.
            let candidates = || {
                entries
                    .iter()
                    .filter(|(_, e)| e.job == Job::None && !e.visible(builds))
                    .filter_map(|(k, e)| Some((e.last_seen, k, e.shown.as_ref()?.bytes)))
            };
            if let Some((_, key, size)) = candidates().min_by_key(|(time, ..)| *time) {
                if *decoded_bytes - size <= config.cache_bytes {
                    let key = key.clone();
                    entries.remove(&key);
                    *decoded_bytes -= size;
                } else {
                    let mut old: Vec<_> = candidates()
                        .map(|(time, key, size)| (time, key.clone(), size))
                        .collect();
                    old.sort_unstable_by_key(|(time, ..)| *time);
                    for (_, key, size) in old {
                        entries.remove(&key);
                        *decoded_bytes -= size;
                        if *decoded_bytes <= config.cache_bytes {
                            break;
                        }
                    }
                }
            }
        }
        if entries.len() <= MAX_FAILED {
            return;
        }
        let failed = entries.values().filter(|e| e.failed.is_some()).count();
        if failed > MAX_FAILED {
            let mut old: Vec<(u64, Arc<str>)> = entries
                .iter()
                .filter(|(_, e)| e.failed.is_some() && !e.visible(builds))
                .map(|(k, e)| (e.last_seen, k.clone()))
                .collect();
            old.sort_unstable();
            for (_, key) in old.into_iter().take(failed - MAX_FAILED) {
                entries.remove(&key);
            }
        }
    }

    /// Queue `key` again if it failed (or a larger decode of it did).
    fn retry(&mut self, key: &str) -> bool {
        let seq = self.seq + 1;
        let Some(e) = self.entries.get_mut(key) else {
            return false;
        };
        let failed = e.failed.take().is_some();
        let no_more = std::mem::take(&mut e.no_more);
        if failed && e.job == Job::None {
            e.job = Job::Queued(seq);
            e.waited = true;
            self.seq = seq;
        }
        failed || no_more
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Cache> {
        // A panicking load can't leave the cache half-written (the app's
        // code runs outside the lock), so a poisoned lock is still usable.
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The app's way back to the UI thread, if the loader has none yet;
    /// then the loader hears when this thread's builds end.
    pub(crate) fn attach(self: &Arc<Self>, runner: impl FnOnce() -> UiRunner) {
        let mut c = self.lock();
        if c.runner.is_some() || c.closed {
            return;
        }
        c.runner = Some(runner());
        drop(c);
        LOADERS.with(|l| l.borrow_mut().push(Arc::downgrade(self)));
    }

    /// See [`build_done`].
    pub(crate) fn build_done(&self, window: WindowId, build: u64) {
        self.lock().build_done(window, build);
    }

    pub(super) fn window_closed(&self, window: WindowId) {
        self.lock().window_closed(window);
    }

    /// Warm the cache without pinning an image to a window or recording a
    /// placeholder. Visible loads take precedence in the same queue.
    pub(super) fn prefetch(self: &Arc<Self>, key: &str, want: Want) -> bool {
        let mut c = self.lock();
        if c.closed
            || c.entries.contains_key(key)
            || (c.config.cache_bytes == 0
                && (c.config.encoded_bytes == 0 || c.encoded.contains_key(key)))
        {
            return false;
        }
        c.seq += 1;
        let mut entry = Entry::new(want, Job::Queued(c.seq));
        entry.prefetch = true;
        c.entries.insert(Arc::from(key), entry);
        self.kick(&mut c);
        true
    }

    /// A build shows `key`: queue it if it's new (or shown larger than it
    /// was decoded), and say how it looks.
    pub(crate) fn show(self: &Arc<Self>, key: &str, at: &Showing) -> Look {
        let mut c = self.lock();
        let fade = crate::anim::motion_duration(c.config.fade);
        if c.closed {
            return Look::Waiting;
        }
        let seq = c.seq + 1;
        let mut queued = false;
        if !c.entries.contains_key(key) {
            c.entries
                .insert(Arc::from(key), Entry::new(at.want, Job::Queued(seq)));
            queued = true;
        }
        let Some(entry) = c.entries.get_mut(key) else {
            return Look::Waiting;
        };
        entry.visit(at.window, at.build);
        match (&entry.shown, entry.job) {
            // Not started: decode it for the largest showing.
            (None, Job::Queued(_)) => entry.want = entry.want.merge(at.want),
            // Neither loaded, nor failed, nor loading: load it.
            (None, Job::None) if entry.failed.is_none() => {
                entry.want = entry.want.merge(at.want);
                entry.job = Job::Queued(seq);
                queued = true;
            }
            // Shown larger than it was decoded: decode it again.
            (Some(shown), Job::None)
                if !entry.no_more && at.want.wants_more(shown.pixmap.size(), shown.natural) =>
            {
                entry.want = entry.want.merge(at.want);
                entry.job = Job::Queued(seq);
                queued = true;
            }
            _ => {}
        }
        let look = entry.look(at.now, fade);
        if queued {
            c.seq = seq;
            self.kick(&mut c);
        }
        look
    }

    /// Start what work there's room for: natively, wake a thread (starting
    /// one if none is idle); on the web, run it on the page's thread.
    fn kick(self: &Arc<Self>, c: &mut Cache) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if c.closed || !c.has_work() {
                return;
            }
            if c.idle == 0 && c.threads < c.config.loads {
                let shared = self.clone();
                let spawned = std::thread::Builder::new()
                    .name(format!("stipple-images-{}", c.threads))
                    .spawn(move || shared.run_thread());
                if spawned.is_ok() {
                    c.threads += 1;
                }
            }
            self.work.notify_one();
        }
        #[cfg(target_arch = "wasm32")]
        {
            let Some(runner) = c.runner.clone() else {
                return;
            };
            while let Some(work) = c.next_work() {
                let shared = self.clone();
                runner(Box::new(move || shared.perform(work)));
            }
        }
    }

    /// A thread of the loader's: take work until the loader closes.
    #[cfg(not(target_arch = "wasm32"))]
    fn run_thread(self: Arc<Self>) {
        let mut c = self.lock();
        loop {
            if c.closed {
                c.threads -= 1;
                return;
            }
            if let Some(work) = c.next_work() {
                drop(c);
                self.perform(work);
                c = self.lock();
                continue;
            }
            c.idle += 1;
            c = self.work.wait(c).unwrap_or_else(|e| e.into_inner());
            c.idle -= 1;
        }
    }

    /// Do `work`, without the lock.
    fn perform(self: &Arc<Self>, work: Work) {
        let Work {
            key,
            generation,
            want,
            kind,
        } = work;
        match kind {
            WorkKind::Kept(bytes) => {
                let result = decode_caught(&bytes, want);
                self.install(&key, generation, result, None);
            }
            WorkKind::Answered(bytes) => {
                let result = decode_caught(&bytes, want);
                self.install(&key, generation, result, Some(bytes));
            }
            WorkKind::Load => match &self.source {
                Source::Fetch(fetch) => {
                    let fetched = std::panic::catch_unwind(AssertUnwindSafe(|| fetch(&key)))
                        .unwrap_or_else(|_| Err("the loader panicked".into()));
                    match fetched {
                        Ok(bytes) => {
                            let result = decode_caught(&bytes, want);
                            self.install(&key, generation, result, Some(bytes));
                        }
                        Err(e) => self.install(&key, generation, Err(e), None),
                    }
                }
                Source::Requests(start) => {
                    let request = ImageRequest {
                        shared: self.clone(),
                        key,
                        generation,
                        want,
                        answered: false,
                    };
                    // A panic drops the request, which fails the load.
                    let _ = std::panic::catch_unwind(AssertUnwindSafe(|| start(request)));
                }
            },
        }
    }

    /// A load ended: keep what it brought, free its place for the next, and
    /// have the view built again if a picture changed.
    fn install(
        self: &Arc<Self>,
        key: &Arc<str>,
        generation: u64,
        result: Result<Decoded, String>,
        bytes: Option<Vec<u8>>,
    ) {
        let mut c = self.lock();
        c.running = c.running.saturating_sub(1);
        let changed = !c.closed && c.land(key, generation, result, bytes);
        self.kick(&mut c);
        let runner = if changed && !c.woken {
            c.runner.clone()
        } else {
            None
        };
        if runner.is_some() {
            c.woken = true;
        }
        drop(c);
        if let Some(runner) = runner {
            let shared = self.clone();
            runner(Box::new(move || shared.lock().woken = false));
        }
    }

    /// A request was answered.
    fn answer(
        self: &Arc<Self>,
        key: Arc<str>,
        generation: u64,
        want: Want,
        result: Result<Vec<u8>, String>,
    ) {
        match result {
            Ok(bytes) => {
                let mut c = self.lock();
                if c.closed {
                    return;
                }
                c.decodes.push_back(Work {
                    key,
                    generation,
                    want,
                    kind: WorkKind::Answered(bytes),
                });
                self.kick(&mut c);
            }
            Err(message) => self.install(&key, generation, Err(message), None),
        }
    }

    /// A cancelled request was dropped: its load is no more, and the next
    /// can start.
    fn forget(self: &Arc<Self>, key: &str, generation: u64) {
        let mut c = self.lock();
        c.running = c.running.saturating_sub(1);
        if let Some(e) = c.entries.get_mut(key)
            && e.job == Job::Running(generation)
        {
            e.job = Job::None;
            if e.shown.is_none() && e.failed.is_none() {
                c.entries.remove(key);
            }
        }
        self.kick(&mut c);
    }

    /// Whether the load of `key` as `generation` is no longer wanted.
    fn cancelled(&self, key: &str, generation: u64) -> bool {
        let c = self.lock();
        c.closed
            || c.entries.get(key).is_none_or(|e| {
                e.job != Job::Running(generation) || (!e.prefetch && !e.visible(&c.builds))
            })
    }

    /// The last handle went: stop, and let the threads end.
    fn close(&self) {
        let mut c = self.lock();
        c.closed = true;
        c.decodes.clear();
        c.entries.clear();
        c.encoded.clear();
        c.decoded_bytes = 0;
        c.encoded_bytes = 0;
        // The app's handle, which a queued update may hold this loader by.
        c.runner = None;
        drop(c);
        #[cfg(not(target_arch = "wasm32"))]
        self.work.notify_all();
    }
}

/// [`decode::decode`], a panic in a decoder being a failure.
fn decode_caught(bytes: &[u8], want: Want) -> Result<Decoded, String> {
    std::panic::catch_unwind(|| decode::decode(bytes, want))
        .unwrap_or_else(|_| Err("the decoder panicked".into()))
}
