//! macOS and iOS: Game Center, through the Objective-C runtime.
//!
//! GameKit is loaded on first use (`dlopen`), so apps that never ask don't
//! link it. [`authenticate`] sets `GKLocalPlayer.localPlayer`'s
//! `authenticateHandler` to a block built by hand (global, so GameKit's copy
//! of it is the block itself), once. Its answers are handled on the main
//! queue: a view controller when the player must sign in (kept, retained, and
//! presented over the app as soon as there's something to present it from:
//! the app window's top view controller on iOS, `GKDialogController` over the
//! key window on macOS), then the outcome (signed in, or an `NSError`), and
//! again each time the player changes, as when they sign out in Settings
//! and come back. Each outcome is [`report`]ed.
//!
//! Achievements go through `GKAchievement reportAchievements:`, scores
//! through `GKLeaderboard submitScore:context:player:leaderboardIDs:` (iOS
//! 14, macOS 11; `GKScore reportScores:` before); their completion handlers
//! log a failure.
//!
//! Everything runs on the main dispatch queue, which also holds a call made
//! before the app's run loop starts until it does.

use std::ffi::c_void;
use std::sync::Mutex;
use std::sync::OnceLock;

use super::{GamePlayer, GameServicesError, GameServicesKind, game_center_error, last, report};
use crate::platform::native::objc::{
    Id, class, load_framework, msg, nsstring, once_block, rust_string, sel, with_pool,
};

// libdispatch and the blocks runtime, part of libSystem.
unsafe extern "C" {
    static _dispatch_main_q: u8;
    static _NSConcreteGlobalBlock: c_void;
    fn dispatch_async_f(
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn dispatch_after_f(
        when: u64,
        queue: *const c_void,
        context: *mut c_void,
        work: extern "C" fn(*mut c_void),
    );
    fn dispatch_time(when: u64, delta_ns: i64) -> u64;
}

type Job = Box<dyn FnOnce() + Send>;

extern "C" fn run_job(context: *mut c_void) {
    // SAFETY: the box `after` leaked for this one call.
    let f = unsafe { Box::from_raw(context.cast::<Job>()) };
    f();
}

/// Run `f` on the main queue after `ms` milliseconds (at the queue's next
/// turn for 0): after whatever runs now, and after launch, since the queue
/// drains once the app's run loop runs.
pub(crate) fn after(ms: u64, f: impl FnOnce() + Send + 'static) {
    let job: Box<Job> = Box::new(Box::new(f));
    let context = Box::into_raw(job).cast::<c_void>();
    unsafe {
        let queue = (&raw const _dispatch_main_q).cast::<c_void>();
        if ms == 0 {
            dispatch_async_f(queue, context, run_job);
        } else {
            let ns = i64::try_from(ms.saturating_mul(1_000_000)).unwrap_or(i64::MAX);
            dispatch_after_f(dispatch_time(0, ns), queue, context, run_job);
        }
    }
}

/// Whether GameKit loaded and has `GKLocalPlayer`.
fn gamekit() -> bool {
    static LOADED: OnceLock<bool> = OnceLock::new();
    *LOADED
        .get_or_init(|| !load_framework("GameKit").is_null() && !class("GKLocalPlayer").is_null())
}

pub(crate) fn kind() -> GameServicesKind {
    if gamekit() {
        GameServicesKind::GameCenter
    } else {
        GameServicesKind::Unavailable
    }
}

pub(crate) fn unavailable() -> GameServicesError {
    GameServicesError::Unavailable("GameKit didn't load".into())
}

/// What's waiting on GameKit (object addresses, messaged on the main
/// thread only).
struct State {
    /// The authenticate handler is set.
    started: bool,
    /// The sign-in view controller GameKit handed over, retained, until
    /// it's presented.
    sheet: usize,
}

static STATE: Mutex<State> = Mutex::new(State {
    started: false,
    sheet: 0,
});

fn state<R>(f: impl FnOnce(&mut State) -> R) -> R {
    f(&mut STATE.lock().unwrap_or_else(|e| e.into_inner()))
}

pub(crate) fn authenticate() {
    if !gamekit() {
        report(GamePlayer::signed_out(Some(unavailable()), false));
        return;
    }
    after(0, start);
}

pub(crate) fn sign_in() {
    if !gamekit() {
        report(GamePlayer::signed_out(Some(unavailable()), false));
        return;
    }
    after(0, || {
        if !state(|s| s.started) {
            start();
        } else if state(|s| s.sheet != 0) {
            present_sheet(0);
        } else if !last().is_some_and(|p| p.authenticated) {
            eprintln!(
                "stipple: Game Center has no sign-in sheet waiting: the player signs in \
                 in Settings (Game Center)"
            );
        }
    });
}

// ---- The authenticate handler ------------------------------------------------

#[repr(C)]
struct BlockDescriptor {
    reserved: usize,
    size: usize,
}

/// `^(UIViewController *viewController, NSError *error)` (an
/// `NSViewController` on macOS), called again at every change.
#[repr(C)]
struct AuthBlock {
    isa: *const c_void,
    flags: i32,
    reserved: i32,
    invoke: unsafe extern "C" fn(*mut AuthBlock, Id, Id),
    descriptor: *const BlockDescriptor,
}

static AUTH_DESCRIPTOR: BlockDescriptor = BlockDescriptor {
    reserved: 0,
    size: std::mem::size_of::<AuthBlock>(),
};

/// The handler block, made once (leaked: it's GameKit's for the process).
fn auth_block() -> *mut AuthBlock {
    static BLOCK: OnceLock<usize> = OnceLock::new();
    *BLOCK.get_or_init(|| {
        const BLOCK_IS_GLOBAL: i32 = 1 << 28;
        let block = Box::leak(Box::new(AuthBlock {
            isa: &raw const _NSConcreteGlobalBlock,
            flags: BLOCK_IS_GLOBAL,
            reserved: 0,
            invoke: authenticated,
            descriptor: &AUTH_DESCRIPTOR,
        }));
        (block as *mut AuthBlock) as usize
    }) as *mut AuthBlock
}

fn local_player() -> Id {
    unsafe { msg!(class("GKLocalPlayer"), "localPlayer", () -> Id) }
}

fn responds(obj: Id, name: &str) -> bool {
    let s = sel(name);
    !obj.is_null() && unsafe { msg!(obj, "respondsToSelector:", (s: *mut c_void) -> bool) }
}

/// On the main queue: set the handler, once.
fn start() {
    if state(|s| std::mem::replace(&mut s.started, true)) {
        return;
    }
    with_pool(|| unsafe {
        let player = local_player();
        if player.is_null() {
            report(GamePlayer::signed_out(Some(unavailable()), false));
            return;
        }
        let block = auth_block();
        msg!(player, "setAuthenticateHandler:", (block: *mut AuthBlock) -> ());
    });
}

/// GameKit's answer. Handled on the main queue, in order (GameKit calls
/// from the main thread today; nothing here relies on it): the objects are
/// retained for the trip.
unsafe extern "C" fn authenticated(_block: *mut AuthBlock, sheet: Id, error: Id) {
    unsafe {
        for obj in [sheet, error] {
            if !obj.is_null() {
                msg!(obj, "retain", () -> Id);
            }
        }
    }
    let (sheet, error) = (sheet as usize, error as usize);
    after(0, move || {
        with_pool(|| unsafe { answered(sheet as Id, error as Id) });
        if error != 0 {
            unsafe { msg!(error as Id, "release", () -> ()) };
        }
    });
}

/// On the main queue: keep and present the sign-in sheet (`sheet`,
/// retained: kept until presented), or report the outcome.
unsafe fn answered(sheet: Id, error: Id) {
    unsafe {
        if !sheet.is_null() {
            let old = state(|s| std::mem::replace(&mut s.sheet, sheet as usize));
            if old != 0 {
                msg!(old as Id, "release", () -> ());
            }
            report(GamePlayer::signed_out(None, true));
            present_sheet(0);
            return;
        }
        let player = local_player();
        if !player.is_null() && msg!(player, "isAuthenticated", () -> bool) {
            report(read_player(player));
        } else {
            report(GamePlayer::signed_out(
                (!error.is_null()).then(|| error_of(error)),
                false,
            ));
        }
    }
}

/// The signed-in local player's identity.
unsafe fn read_player(player: Id) -> GamePlayer {
    let text = |name: &str| unsafe {
        if responds(player, name) {
            rust_string(msg!(player, name, () -> Id)).unwrap_or_default()
        } else {
            String::new()
        }
    };
    // `gamePlayerID` and `teamPlayerID` from iOS 12.4 / macOS 10.14.6;
    // the older `playerID` before.
    let mut id = text("gamePlayerID");
    if id.is_empty() {
        id = text("playerID");
    }
    let mut name = text("displayName");
    if name.is_empty() {
        name = text("alias");
    }
    GamePlayer::signed_in(id, name).team_id(text("teamPlayerID"))
}

/// The error for an `NSError` GameKit answered with.
unsafe fn error_of(error: Id) -> GameServicesError {
    unsafe {
        let domain = rust_string(msg!(error, "domain", () -> Id)).unwrap_or_default();
        let code = msg!(error, "code", () -> isize);
        let description =
            rust_string(msg!(error, "localizedDescription", () -> Id)).unwrap_or_default();
        if domain == "GKErrorDomain" {
            game_center_error(code, &description)
        } else {
            GameServicesError::Service(format!("{description} ({domain} {code})"))
        }
    }
}

/// On the main queue: present the sign-in sheet GameKit handed over, or try
/// again a little later while there's nothing to present it from (the
/// window isn't up yet), for ten seconds.
fn present_sheet(tries: u32) {
    let sheet = state(|s| s.sheet);
    if sheet == 0 {
        return;
    }
    let shown = with_pool(|| unsafe { present(sheet as Id) });
    if shown {
        state(|s| s.sheet = 0);
        unsafe { msg!(sheet as Id, "release", () -> ()) };
        // Showing: it can't be shown again.
        report(GamePlayer::signed_out(None, false));
    } else if tries < 40 {
        after(250, move || present_sheet(tries + 1));
    } else {
        eprintln!(
            "stipple: Game Center's sign-in sheet is waiting: nothing to present it from \
             (game_services().sign_in() shows it)"
        );
    }
}

/// Present `sheet` over the app's window, if it has one.
#[cfg(target_os = "ios")]
unsafe fn present(sheet: Id) -> bool {
    unsafe {
        let top = crate::platform::dialog::picker_ios::presenter();
        if top.is_null() {
            return false;
        }
        let (animated, none): (bool, Id) = (true, std::ptr::null_mut());
        msg!(top, "presentViewController:animated:completion:",
            (sheet: Id, animated: bool, none: Id) -> ());
        true
    }
}

/// Present `sheet` with Game Center's dialog controller, over the key
/// window (or the main one, or the app's first).
#[cfg(target_os = "macos")]
unsafe fn present(sheet: Id) -> bool {
    unsafe {
        let app = msg!(class("NSApplication"), "sharedApplication", () -> Id);
        if app.is_null() {
            return false;
        }
        let mut window = msg!(app, "keyWindow", () -> Id);
        if window.is_null() {
            window = msg!(app, "mainWindow", () -> Id);
        }
        if window.is_null() {
            let windows = msg!(app, "windows", () -> Id);
            if !windows.is_null() {
                window = msg!(windows, "firstObject", () -> Id);
            }
        }
        let dialogs = msg!(class("GKDialogController"), "sharedDialogController", () -> Id);
        if window.is_null() || dialogs.is_null() {
            return false;
        }
        msg!(dialogs, "setParentWindow:", (window: Id) -> ());
        msg!(dialogs, "presentViewController:", (sheet: Id) -> bool)
    }
}

// ---- Achievements and leaderboards -------------------------------------------

/// A completion handler `^(NSError *error)` logging a failure of `what`.
fn logged(what: String) -> Id {
    once_block(move |error: Id| {
        if !error.is_null() {
            let e = unsafe { error_of(error) };
            eprintln!("stipple: Game Center: {what} failed: {e}");
        }
    })
}

pub(crate) fn unlock_achievement(id: &str) {
    let id = id.to_string();
    after(0, move || {
        with_pool(|| unsafe {
            let cls = class("GKAchievement");
            let name = nsstring(&id);
            let achievement = msg!(cls, "alloc", () -> Id);
            let achievement = msg!(achievement, "initWithIdentifier:", (name: Id) -> Id);
            if achievement.is_null() {
                return;
            }
            let (percent, banner) = (100.0f64, true);
            msg!(achievement, "setPercentComplete:", (percent: f64) -> ());
            msg!(achievement, "setShowsCompletionBanner:", (banner: bool) -> ());
            let list = msg!(class("NSArray"), "arrayWithObject:", (achievement: Id) -> Id);
            let done = logged(format!("unlocking achievement {id:?}"));
            msg!(cls, "reportAchievements:withCompletionHandler:", (list: Id, done: Id) -> ());
            msg!(achievement, "release", () -> ());
        });
    });
}

pub(crate) fn submit_score(leaderboard: &str, score: i64) {
    let board = leaderboard.to_string();
    after(0, move || {
        with_pool(|| unsafe {
            let name = nsstring(&board);
            let ids = msg!(class("NSArray"), "arrayWithObject:", (name: Id) -> Id);
            let done = logged(format!("submitting a score to {board:?}"));
            let leaderboards = class("GKLeaderboard");
            if responds(
                leaderboards,
                "submitScore:context:player:leaderboardIDs:completionHandler:",
            ) {
                let (context, player) = (0usize, local_player());
                let score = score as isize;
                msg!(leaderboards, "submitScore:context:player:leaderboardIDs:completionHandler:",
                    (score: isize, context: usize, player: Id, ids: Id, done: Id) -> ());
            } else {
                // Before iOS 14 and macOS 11.
                let cls = class("GKScore");
                let entry = msg!(cls, "alloc", () -> Id);
                let entry = msg!(entry, "initWithLeaderboardIdentifier:", (name: Id) -> Id);
                if entry.is_null() {
                    return;
                }
                msg!(entry, "setValue:", (score: i64) -> ());
                let list = msg!(class("NSArray"), "arrayWithObject:", (entry: Id) -> Id);
                msg!(cls, "reportScores:withCompletionHandler:", (list: Id, done: Id) -> ());
                msg!(entry, "release", () -> ());
            }
        });
    });
}
