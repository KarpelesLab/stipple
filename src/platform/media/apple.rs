//! macOS and iOS: the session as the app's Now Playing entry
//! (`MPNowPlayingInfoCenter`), its commands from `MPRemoteCommandCenter`.
//!
//! MediaPlayer.framework is loaded on the first session (nothing links it).
//! The now-playing dictionary carries the title, artist, album, duration,
//! elapsed time and rate, and the artwork as an `MPMediaItemArtwork` whose
//! request handler (one block for the process) hands over the current
//! picture. On macOS the info center's `playbackState` says playing, paused
//! or stopped, which is what makes the app the one Control Center shows and
//! the media keys go to. Each command the app offers gets the
//! `StippleMediaTarget` object as its target (and is enabled); the target's
//! actions [`post`](super::post) the [`MediaCommand`]s, on the main thread.
//! Ending the session removes the targets and the dictionary.
//!
//! On iOS the system shows an app as Now Playing only while its audio
//! session plays (the `playback` category): a player that plays nothing
//! shows nowhere.

use super::{Changed, MediaCommand, PlaybackState, SessionState};
use crate::platform::native::objc::{self, Id, Sel, class, msg, nsstring, sel};
use std::ffi::{c_char, c_void};
use std::sync::Mutex;
use std::time::Duration;

#[link(name = "objc", kind = "dylib")]
unsafe extern "C" {
    fn objc_allocateClassPair(superclass: Id, name: *const c_char, extra: usize) -> Id;
    fn objc_registerClassPair(cls: Id);
    fn class_addMethod(cls: Id, name: Sel, imp: *const c_void, types: *const c_char) -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFDataCreate(alloc: *const c_void, bytes: *const u8, len: isize) -> *mut c_void;
    fn CFRelease(cf: *const c_void);
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGDataProviderCreateWithCFData(data: *mut c_void) -> *mut c_void;
    fn CGDataProviderRelease(provider: *mut c_void);
    fn CGColorSpaceCreateDeviceRGB() -> *mut c_void;
    fn CGColorSpaceRelease(space: *mut c_void);
    fn CGImageCreate(
        width: usize,
        height: usize,
        bits_per_component: usize,
        bits_per_pixel: usize,
        bytes_per_row: usize,
        space: *mut c_void,
        bitmap_info: u32,
        provider: *mut c_void,
        decode: *const f64,
        should_interpolate: bool,
        intent: i32,
    ) -> *mut c_void;
    fn CGImageRelease(image: *mut c_void);
}

/// Straight-alpha RGBA, byte by byte (`kCGImageAlphaLast`,
/// `kCGBitmapByteOrder32Big`): a [`Pixmap`](crate::render::Pixmap)'s layout.
const CG_BITMAP_RGBA8: u32 = 3 | (4 << 12);

fn debug(args: std::fmt::Arguments) {
    if std::env::var_os("STIPPLE_DEBUG_MEDIA").is_some() {
        eprintln!("stipple media: {args}");
    }
}

/// The commands, by the remote command center's getter, the target's
/// action, and the command it stands for.
const COMMANDS: [(&str, &str); 9] = [
    ("playCommand", "stipplePlay:"),
    ("pauseCommand", "stipplePause:"),
    ("togglePlayPauseCommand", "stippleToggle:"),
    ("stopCommand", "stippleStop:"),
    ("nextTrackCommand", "stippleNext:"),
    ("previousTrackCommand", "stipplePrevious:"),
    ("changePlaybackPositionCommand", "stippleSeek:"),
    ("skipForwardCommand", "stippleSkipForward:"),
    ("skipBackwardCommand", "stippleSkipBackward:"),
];

/// What's held between syncs (on the main thread).
struct Held {
    /// The `StippleMediaTarget` instance, once made.
    target: usize,
    /// Whether it's the commands' target now.
    attached: bool,
    /// The commands offered, for the skip commands' intervals.
    commands: super::Commands,
}

static HELD: Mutex<Held> = Mutex::new(Held {
    target: 0,
    attached: false,
    commands: super::Commands {
        bits: 0,
        forward: super::DEFAULT_SKIP,
        backward: super::DEFAULT_SKIP,
    },
});

/// The current artwork image (retained; 0 for none), which the artwork's
/// request handler hands out.
static ARTWORK: Mutex<usize> = Mutex::new(0);

pub(super) fn apply(state: Option<&SessionState>, changed: Changed) -> bool {
    let framework = objc::load_framework("MediaPlayer");
    if framework.is_null() {
        debug(format_args!("no MediaPlayer.framework"));
        return true;
    }
    objc::with_pool(|| unsafe {
        let center = msg!(class("MPNowPlayingInfoCenter"), "defaultCenter", () -> Id);
        let commands = msg!(class("MPRemoteCommandCenter"), "sharedCommandCenter", () -> Id);
        if center.is_null() || commands.is_null() {
            return;
        }
        let mut held = HELD.lock().unwrap_or_else(|e| e.into_inner());
        let Some(state) = state else {
            if held.attached {
                for (getter, _) in COMMANDS {
                    let command = msg!(commands, getter, () -> Id);
                    let target = held.target as Id;
                    let off = false;
                    if !command.is_null() {
                        msg!(command, "removeTarget:", (target: Id) -> ());
                        msg!(command, "setEnabled:", (off: bool) -> ());
                    }
                }
                held.attached = false;
            }
            let nil: Id = std::ptr::null_mut();
            msg!(center, "setNowPlayingInfo:", (nil: Id) -> ());
            set_playback_state(center, 4); // MPNowPlayingPlaybackStateStopped
            set_artwork(None);
            debug(format_args!("session ended"));
            return;
        };
        if !held.attached || changed.commands {
            if held.target == 0 {
                held.target = make_target() as usize;
            }
            let target = held.target as Id;
            if target.is_null() {
                return;
            }
            held.commands = state.commands;
            for (getter, action) in COMMANDS {
                let command = msg!(commands, getter, () -> Id);
                if command.is_null() {
                    continue;
                }
                if !held.attached {
                    let action = sel(action);
                    msg!(command, "addTarget:action:", (target: Id, action: Sel) -> ());
                }
                let on = offered(&state.commands, getter);
                msg!(command, "setEnabled:", (on: bool) -> ());
                if let Some(by) = match getter {
                    "skipForwardCommand" => Some(state.commands.forward),
                    "skipBackwardCommand" => Some(state.commands.backward),
                    _ => None,
                } {
                    let secs = by.as_secs_f64();
                    let n = msg!(class("NSNumber"), "numberWithDouble:", (secs: f64) -> Id);
                    let intervals = msg!(class("NSArray"), "arrayWithObject:", (n: Id) -> Id);
                    msg!(command, "setPreferredIntervals:", (intervals: Id) -> ());
                }
            }
            held.attached = true;
        }
        drop(held);
        if changed.metadata {
            set_artwork(state.metadata.artwork.as_deref());
        }
        let info = now_playing_info(framework, state);
        msg!(center, "setNowPlayingInfo:", (info: Id) -> ());
        set_playback_state(
            center,
            match state.playback.state {
                PlaybackState::Playing => 1,
                PlaybackState::Paused => 2,
                _ => 4,
            },
        );
        debug(format_args!(
            "now playing {:?}, {:?}",
            state.metadata.title, state.playback.state
        ));
    });
    true
}

/// Whether the command `getter` returns is one the app offers.
fn offered(commands: &super::Commands, getter: &str) -> bool {
    match getter {
        "playCommand" | "pauseCommand" | "togglePlayPauseCommand" => commands.play_pause(),
        "stopCommand" => commands.has(MediaCommand::Stop),
        "nextTrackCommand" => commands.has(MediaCommand::Next),
        "previousTrackCommand" => commands.has(MediaCommand::Previous),
        "changePlaybackPositionCommand" => commands.has(MediaCommand::SeekTo(Duration::ZERO)),
        "skipForwardCommand" => commands.has(commands.skip_forward()),
        "skipBackwardCommand" => commands.has(commands.skip_backward()),
        _ => false,
    }
}

/// `MPNowPlayingInfoCenter.playbackState` (macOS; not on iOS, where the
/// audio session says it).
unsafe fn set_playback_state(center: Id, state: usize) {
    unsafe {
        let s = sel("setPlaybackState:");
        if msg!(center, "respondsToSelector:", (s: Sel) -> bool) {
            msg!(center, "setPlaybackState:", (state: usize) -> ());
        }
    }
}

/// The value of the framework's `NSString *const` named `name` (its key's
/// spelling where the symbol is missing).
unsafe fn key(framework: objc::Framework, name: &std::ffi::CStr, fallback: &str) -> Id {
    let p = objc::symbol(framework, name) as *const Id;
    if p.is_null() {
        return nsstring(fallback);
    }
    unsafe { *p }
}

/// The now-playing dictionary for `state`.
unsafe fn now_playing_info(framework: objc::Framework, state: &SessionState) -> Id {
    unsafe {
        let dict = msg!(class("NSMutableDictionary"), "dictionary", () -> Id);
        let put = |k: Id, v: Id| {
            if !v.is_null() && !k.is_null() {
                msg!(dict, "setObject:forKey:", (v: Id, k: Id) -> ());
            }
        };
        let number = |x: f64| msg!(class("NSNumber"), "numberWithDouble:", (x: f64) -> Id);
        let meta = &state.metadata;
        put(
            key(framework, c"MPMediaItemPropertyTitle", "title"),
            nsstring(&meta.title),
        );
        if let Some(artist) = &meta.artist {
            put(
                key(framework, c"MPMediaItemPropertyArtist", "artist"),
                nsstring(artist),
            );
        }
        if let Some(album) = &meta.album {
            put(
                key(framework, c"MPMediaItemPropertyAlbumTitle", "albumTitle"),
                nsstring(album),
            );
        }
        if let Some(d) = meta.duration {
            put(
                key(
                    framework,
                    c"MPMediaItemPropertyPlaybackDuration",
                    "playbackDuration",
                ),
                number(d.as_secs_f64()),
            );
        }
        let now = crate::platform::time::now();
        let mut at = state.playback.position_at(now);
        if let Some(d) = meta.duration {
            at = at.min(d);
        }
        put(
            key(
                framework,
                c"MPNowPlayingInfoPropertyElapsedPlaybackTime",
                "MPNowPlayingInfoPropertyElapsedPlaybackTime",
            ),
            number(at.as_secs_f64()),
        );
        let playing = state.playback.state == PlaybackState::Playing;
        put(
            key(
                framework,
                c"MPNowPlayingInfoPropertyPlaybackRate",
                "MPNowPlayingInfoPropertyPlaybackRate",
            ),
            number(if playing { state.playback.rate } else { 0.0 }),
        );
        put(
            key(
                framework,
                c"MPNowPlayingInfoPropertyDefaultPlaybackRate",
                "MPNowPlayingInfoPropertyDefaultPlaybackRate",
            ),
            number(1.0),
        );
        if let Some(art) = &meta.artwork {
            put(
                key(framework, c"MPMediaItemPropertyArtwork", "artwork"),
                artwork_item(art),
            );
        }
        dict
    }
}

// ---- Artwork --------------------------------------------------------------------

/// The image `art` is, retained: an `NSImage` on macOS, a `UIImage` on iOS.
unsafe fn image_of(art: &crate::render::Pixmap) -> Id {
    let size = art.size();
    let (w, h) = (size.width as usize, size.height as usize);
    if w == 0 || h == 0 {
        return std::ptr::null_mut();
    }
    let bytes = art.as_bytes();
    unsafe {
        let data = CFDataCreate(std::ptr::null(), bytes.as_ptr(), bytes.len() as isize);
        let provider = CGDataProviderCreateWithCFData(data);
        CFRelease(data);
        let space = CGColorSpaceCreateDeviceRGB();
        let cg = CGImageCreate(
            w,
            h,
            8,
            32,
            art.stride(),
            space,
            CG_BITMAP_RGBA8,
            provider,
            std::ptr::null(),
            true,
            0,
        );
        CGColorSpaceRelease(space);
        CGDataProviderRelease(provider);
        if cg.is_null() {
            return std::ptr::null_mut();
        }
        #[cfg(target_os = "macos")]
        let image = {
            let size = objc::CgSize {
                width: w as f64,
                height: h as f64,
            };
            let alloc = msg!(class("NSImage"), "alloc", () -> Id);
            msg!(alloc, "initWithCGImage:size:", (cg: *mut c_void, size: objc::CgSize) -> Id)
        };
        #[cfg(target_os = "ios")]
        let image = {
            let image = msg!(class("UIImage"), "imageWithCGImage:", (cg: *mut c_void) -> Id);
            if !image.is_null() {
                msg!(image, "retain", () -> Id);
            }
            image
        };
        CGImageRelease(cg);
        image
    }
}

/// Make `art` the picture the artwork's handler hands out (`None`: none).
fn set_artwork(art: Option<&crate::render::Pixmap>) {
    let new = art.map_or(std::ptr::null_mut(), |a| unsafe { image_of(a) });
    let old = std::mem::replace(
        &mut *ARTWORK.lock().unwrap_or_else(|e| e.into_inner()),
        new as usize,
    );
    if old != 0 {
        unsafe { msg!(old as Id, "release", () -> ()) };
    }
}

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

/// The artwork's request handler, `^(CGSize) -> image`: a global block
/// (never copied or freed) handing out the current picture.
#[repr(C)]
struct ArtBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut ArtBlock, objc::CgSize) -> Id,
    descriptor: *const BlockDescriptor,
}

// SAFETY: the block holds no state; the pointers are to statics.
unsafe impl Sync for ArtBlock {}

unsafe extern "C" {
    static _NSConcreteGlobalBlock: c_void;
}

static ART_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<ArtBlock>(),
};

static ART_BLOCK: ArtBlock = ArtBlock {
    isa: &raw const _NSConcreteGlobalBlock,
    flags: 1 << 28, // BLOCK_IS_GLOBAL
    reserved: 0,
    invoke: art_invoke,
    descriptor: &ART_DESCRIPTOR,
};

/// The handler: the current picture, retained and autoreleased while the
/// lock keeps it from being swapped out.
unsafe extern "C" fn art_invoke(_block: *mut ArtBlock, _size: objc::CgSize) -> Id {
    let held = ARTWORK.lock().unwrap_or_else(|e| e.into_inner());
    if *held == 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        let image = msg!(*held as Id, "retain", () -> Id);
        msg!(image, "autorelease", () -> Id)
    }
}

/// An `MPMediaItemArtwork` for `art` (autoreleased), its handler the block.
unsafe fn artwork_item(art: &crate::render::Pixmap) -> Id {
    let size = art.size();
    let bounds = objc::CgSize {
        width: size.width as f64,
        height: size.height as f64,
    };
    let block = (&raw const ART_BLOCK).cast_mut().cast::<c_void>();
    unsafe {
        let alloc = msg!(class("MPMediaItemArtwork"), "alloc", () -> Id);
        if alloc.is_null() {
            return std::ptr::null_mut();
        }
        let item = msg!(
            alloc,
            "initWithBoundsSize:requestHandler:",
            (bounds: objc::CgSize, block: *mut c_void) -> Id
        );
        if item.is_null() {
            return item;
        }
        msg!(item, "autorelease", () -> Id)
    }
}

// ---- The commands' target ---------------------------------------------------------

/// `MPRemoteCommandHandlerStatusSuccess`.
const HANDLED: isize = 0;

/// Make the `StippleMediaTarget` instance (its class registered once).
unsafe fn make_target() -> Id {
    static CLASS: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let cls = *CLASS.get_or_init(|| unsafe {
        let cls = objc_allocateClassPair(class("NSObject"), c"StippleMediaTarget".as_ptr(), 0);
        if cls.is_null() {
            return 0;
        }
        let actions: [(&str, unsafe extern "C" fn(Id, Sel, Id) -> isize); 9] = [
            ("stipplePlay:", on_play),
            ("stipplePause:", on_pause),
            ("stippleToggle:", on_toggle),
            ("stippleStop:", on_stop),
            ("stippleNext:", on_next),
            ("stipplePrevious:", on_previous),
            ("stippleSeek:", on_seek),
            ("stippleSkipForward:", on_skip_forward),
            ("stippleSkipBackward:", on_skip_backward),
        ];
        for (name, imp) in actions {
            class_addMethod(cls, sel(name), imp as *const c_void, c"q@:@".as_ptr());
        }
        objc_registerClassPair(cls);
        cls as usize
    });
    if cls == 0 {
        return std::ptr::null_mut();
    }
    unsafe {
        let alloc = msg!(cls as Id, "alloc", () -> Id);
        msg!(alloc, "init", () -> Id)
    }
}

fn heard(command: MediaCommand) -> isize {
    debug(format_args!("command {command:?}"));
    super::post(command);
    HANDLED
}

unsafe extern "C" fn on_play(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Play)
}
unsafe extern "C" fn on_pause(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Pause)
}
unsafe extern "C" fn on_toggle(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Toggle)
}
unsafe extern "C" fn on_stop(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Stop)
}
unsafe extern "C" fn on_next(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Next)
}
unsafe extern "C" fn on_previous(_: Id, _: Sel, _: Id) -> isize {
    heard(MediaCommand::Previous)
}

/// `MPChangePlaybackPositionCommandEvent.positionTime`.
unsafe extern "C" fn on_seek(_: Id, _: Sel, event: Id) -> isize {
    let secs = unsafe { msg!(event, "positionTime", () -> f64) };
    if !secs.is_finite() || secs < 0.0 {
        return HANDLED;
    }
    heard(MediaCommand::SeekTo(Duration::from_secs_f64(secs)))
}

/// `MPSkipIntervalCommandEvent.interval`, else the offered skip.
unsafe fn interval(event: Id, offered: Duration) -> Duration {
    let secs = unsafe { msg!(event, "interval", () -> f64) };
    if secs.is_finite() && secs > 0.0 {
        Duration::from_secs_f64(secs)
    } else {
        offered
    }
}

unsafe extern "C" fn on_skip_forward(_: Id, _: Sel, event: Id) -> isize {
    let offered = HELD
        .lock()
        .map_or(super::DEFAULT_SKIP, |h| h.commands.forward);
    heard(MediaCommand::SeekForward(unsafe {
        interval(event, offered)
    }))
}

unsafe extern "C" fn on_skip_backward(_: Id, _: Sel, event: Id) -> isize {
    let offered = HELD
        .lock()
        .map_or(super::DEFAULT_SKIP, |h| h.commands.backward);
    heard(MediaCommand::SeekBackward(unsafe {
        interval(event, offered)
    }))
}
