//! Windows: the session as the main window's `SystemMediaTransportControls`
//! (WinRT, by COM vtable), which the volume flyout, the lock screen and the
//! media keys use.
//!
//! The controls come from `ISystemMediaTransportControlsInterop::GetForWindow`
//! with the app's main window, so a session made before the window waits for
//! it (the backend asks for a [`resend`](super::resend) once it exists). The
//! metadata goes through the display updater (music properties: title,
//! artist, album title; the artwork as a PNG in a memory stream behind a
//! `RandomAccessStreamReference`), the state and the commands through the
//! controls' own properties, and the position through the timeline
//! properties. `ButtonPressed` and `PlaybackPositionChangeRequested` come on
//! a thread of the system's and are [`post`](super::post)ed as
//! [`MediaCommand`]s: the Play/Pause key comes as Play or Pause, as the
//! playback status has it. Ending the session disables the controls, which
//! takes the app out of the flyout.
//!
//! `combase.dll`, `shcore.dll` and `shlwapi.dll` are loaded at run time.
//! `STIPPLE_DEBUG_MEDIA=1` logs what happens on stderr.

use super::{Changed, MediaCommand, PlaybackState, SessionState};
use std::cell::RefCell;
use std::ffi::c_void;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::time::Duration;

type Hresult = i32;
type Hstring = *mut c_void;

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Guid(u32, u16, u16, [u8; 8]);

const fn guid(a: u32, b: u16, c: u16, d: u64) -> Guid {
    Guid(a, b, c, d.to_be_bytes())
}

const IID_IUNKNOWN: Guid = guid(0x0000_0000, 0x0000, 0x0000, 0xc000_0000_0000_0046);
const IID_IAGILE_OBJECT: Guid = guid(0x94ea_2b94, 0xe9cc, 0x49e0, 0xc0ff_ee64_ca8f_5b90);
const IID_INTEROP: Guid = guid(0xddb0_472d, 0xc911, 0x4a1f, 0x86d9_dc3d_71a9_5f5a);
const IID_SMTC: Guid = guid(0x99fa_3ff4, 0x1742, 0x42a6, 0x902e_087d_41f9_65ec);
const IID_SMTC2: Guid = guid(0xea98_d2f6, 0x7f3c, 0x4af2, 0xa586_7288_9808_efb1);
const IID_MUSIC2: Guid = guid(0x0036_8462, 0x97d3, 0x44b9, 0xb00f_008a_fcef_af18);
const IID_TIMELINE: Guid = guid(0x5125_316a, 0xc3a2, 0x475b, 0x8507_9353_4dc8_8f15);
const IID_RANDOM_ACCESS_STREAM: Guid = guid(0x905a_0fe1, 0xbc53, 0x11df, 0x8c49_001e_4fc6_86da);
const IID_STREAM_REFERENCE_STATICS: Guid = guid(0x8573_09dc, 0x3fbf, 0x4e7d, 0x986f_ef3b_1a07_a964);
/// `TypedEventHandler<SystemMediaTransportControls,
/// SystemMediaTransportControlsButtonPressedEventArgs>` (the parameterized
/// interface's IID, as WinRT derives it from its signature).
const IID_BUTTON_HANDLER: Guid = guid(0x0557_e996, 0x7b23, 0x5bae, 0xaa81_ea0d_6711_43a4);
/// `TypedEventHandler<SystemMediaTransportControls,
/// PlaybackPositionChangeRequestedEventArgs>`.
const IID_POSITION_HANDLER: Guid = guid(0x44e3_4f15, 0xbdc0, 0x50a7, 0xace4_39e9_1fb7_53f1);

// `ISystemMediaTransportControls` slots (after IInspectable's six).
const SMTC_PUT_PLAYBACK_STATUS: usize = 7;
const SMTC_GET_DISPLAY_UPDATER: usize = 8;
const SMTC_PUT_IS_ENABLED: usize = 11;
const SMTC_PUT_IS_PLAY_ENABLED: usize = 13;
const SMTC_PUT_IS_STOP_ENABLED: usize = 15;
const SMTC_PUT_IS_PAUSE_ENABLED: usize = 17;
const SMTC_PUT_IS_FAST_FORWARD_ENABLED: usize = 21;
const SMTC_PUT_IS_REWIND_ENABLED: usize = 23;
const SMTC_PUT_IS_PREVIOUS_ENABLED: usize = 25;
const SMTC_PUT_IS_NEXT_ENABLED: usize = 27;
const SMTC_ADD_BUTTON_PRESSED: usize = 32;
const SMTC_REMOVE_BUTTON_PRESSED: usize = 33;
// `ISystemMediaTransportControls2`.
const SMTC2_PUT_PLAYBACK_RATE: usize = 11;
const SMTC2_UPDATE_TIMELINE: usize = 12;
const SMTC2_ADD_POSITION_REQUESTED: usize = 13;
const SMTC2_REMOVE_POSITION_REQUESTED: usize = 14;
// `ISystemMediaTransportControlsDisplayUpdater`.
const UPDATER_PUT_TYPE: usize = 7;
const UPDATER_PUT_THUMBNAIL: usize = 11;
const UPDATER_GET_MUSIC: usize = 12;
const UPDATER_CLEAR_ALL: usize = 16;
const UPDATER_UPDATE: usize = 17;
// `IMusicDisplayProperties` and `…2`.
const MUSIC_PUT_TITLE: usize = 7;
const MUSIC_PUT_ARTIST: usize = 11;
const MUSIC2_PUT_ALBUM_TITLE: usize = 7;
// `ISystemMediaTransportControlsTimelineProperties`.
const TIMELINE_PUT_START: usize = 7;
const TIMELINE_PUT_END: usize = 9;
const TIMELINE_PUT_MIN_SEEK: usize = 11;
const TIMELINE_PUT_MAX_SEEK: usize = 13;
const TIMELINE_PUT_POSITION: usize = 15;
// `IRandomAccessStreamReferenceStatics.CreateFromStream`.
const STATICS_CREATE_FROM_STREAM: usize = 8;
// Event args' getters.
const ARGS_GET: usize = 6;

/// `MediaPlaybackStatus`.
const STATUS_CLOSED: i32 = 0;
const STATUS_STOPPED: i32 = 2;
const STATUS_PLAYING: i32 = 3;
const STATUS_PAUSED: i32 = 4;
/// `MediaPlaybackType.Music`.
const TYPE_MUSIC: i32 = 1;

const COINIT_APARTMENTTHREADED: u32 = 0x2;

fn debug(args: std::fmt::Arguments) {
    if std::env::var_os("STIPPLE_DEBUG_MEDIA").is_some() {
        eprintln!("stipple media: {args}");
    }
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> Hresult;
}

type GetFactory = unsafe extern "system" fn(Hstring, *const Guid, *mut *mut c_void) -> Hresult;
type Activate = unsafe extern "system" fn(Hstring, *mut *mut c_void) -> Hresult;
type CreateString = unsafe extern "system" fn(*const u16, u32, *mut Hstring) -> Hresult;
type DeleteString = unsafe extern "system" fn(Hstring) -> Hresult;
type MemStream = unsafe extern "system" fn(*const u8, u32) -> *mut c_void;
type OverStream =
    unsafe extern "system" fn(*mut c_void, u32, *const Guid, *mut *mut c_void) -> Hresult;

/// The run-time-loaded functions.
struct Api {
    get_factory: GetFactory,
    activate: Activate,
    create_string: CreateString,
    delete_string: DeleteString,
    /// `SHCreateMemStream` (shlwapi) and `CreateRandomAccessStreamOverStream`
    /// (shcore), for the artwork.
    mem_stream: Option<MemStream>,
    over_stream: Option<OverStream>,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn api() -> Option<&'static Api> {
    static API: OnceLock<Option<Api>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let load = |dll: &str| LoadLibraryW(wide(dll).as_ptr());
        let combase = load("combase.dll");
        if combase.is_null() {
            return None;
        }
        let f = |module: *mut c_void, name: &std::ffi::CStr| {
            if module.is_null() {
                std::ptr::null()
            } else {
                GetProcAddress(module, name.as_ptr().cast())
            }
        };
        let get_factory = f(combase, c"RoGetActivationFactory");
        let activate = f(combase, c"RoActivateInstance");
        let create_string = f(combase, c"WindowsCreateString");
        let delete_string = f(combase, c"WindowsDeleteString");
        if [get_factory, activate, create_string, delete_string]
            .iter()
            .any(|p| p.is_null())
        {
            return None;
        }
        let mem_stream = f(load("shlwapi.dll"), c"SHCreateMemStream");
        let over_stream = f(load("shcore.dll"), c"CreateRandomAccessStreamOverStream");
        Some(Api {
            get_factory: std::mem::transmute::<*const c_void, GetFactory>(get_factory),
            activate: std::mem::transmute::<*const c_void, Activate>(activate),
            create_string: std::mem::transmute::<*const c_void, CreateString>(create_string),
            delete_string: std::mem::transmute::<*const c_void, DeleteString>(delete_string),
            mem_stream: (!mem_stream.is_null())
                .then(|| std::mem::transmute::<*const c_void, MemStream>(mem_stream)),
            over_stream: (!over_stream.is_null())
                .then(|| std::mem::transmute::<*const c_void, OverStream>(over_stream)),
        })
    })
    .as_ref()
}

/// An `HSTRING`, deleted when dropped.
struct HString(&'static Api, Hstring);

impl HString {
    fn new(api: &'static Api, s: &str) -> HString {
        let w: Vec<u16> = s.encode_utf16().collect();
        let mut h = std::ptr::null_mut();
        let hr = unsafe { (api.create_string)(w.as_ptr(), w.len() as u32, &mut h) };
        if hr < 0 {
            h = std::ptr::null_mut();
        }
        HString(api, h)
    }
}

impl Drop for HString {
    fn drop(&mut self) {
        if !self.1.is_null() {
            unsafe { (self.0.delete_string)(self.1) };
        }
    }
}

/// Slot `n` of the vtable of the COM object at `p`, as `F`.
unsafe fn slot<F: Copy>(p: *mut c_void, n: usize) -> F {
    unsafe {
        let vtbl = *(p as *const *const usize);
        std::mem::transmute_copy::<usize, F>(&*vtbl.add(n))
    }
}

unsafe fn release(p: *mut c_void) {
    if !p.is_null() {
        unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> u32>(p, 2)(p) };
    }
}

unsafe fn query(p: *mut c_void, iid: &Guid) -> *mut c_void {
    let mut out = std::ptr::null_mut();
    let hr = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult>(
            p, 0,
        )(p, iid, &mut out)
    };
    if hr < 0 { std::ptr::null_mut() } else { out }
}

/// Call a setter taking one value (`put_X(value)`).
unsafe fn put<T>(p: *mut c_void, n: usize, value: T) -> Hresult {
    unsafe { slot::<unsafe extern "system" fn(*mut c_void, T) -> Hresult>(p, n)(p, value) }
}

/// Call a getter of an interface pointer (`get_X(&out)`).
unsafe fn get(p: *mut c_void, n: usize) -> *mut c_void {
    let mut out = std::ptr::null_mut();
    let hr = unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> Hresult>(p, n)(
            p, &mut out,
        )
    };
    if hr < 0 { std::ptr::null_mut() } else { out }
}

/// The controls held for the main window (UI thread).
#[derive(Default)]
struct Held {
    hwnd: usize,
    smtc: usize,
    smtc2: usize,
    button_token: i64,
    position_token: i64,
    /// The artwork's stream reference, kept while it's shown.
    thumbnail: usize,
}

thread_local! {
    static HELD: RefCell<Held> = RefCell::new(Held::default());
}

/// The offered skips, in milliseconds, for the buttons (heard elsewhere).
static SKIP_FORWARD_MS: AtomicU64 = AtomicU64::new(10_000);
static SKIP_BACKWARD_MS: AtomicU64 = AtomicU64::new(10_000);

pub(super) fn apply(state: Option<&SessionState>, changed: Changed) -> bool {
    let Some(state) = state else {
        HELD.with(|h| teardown(&mut h.borrow_mut()));
        return true;
    };
    let Some(api) = api() else {
        debug(format_args!("no WinRT"));
        return true;
    };
    let Some(hwnd) = crate::platform::backend::windows::main_window() else {
        // No window yet (or none left): wait for one.
        HELD.with(|h| teardown(&mut h.borrow_mut()));
        return false;
    };
    HELD.with(|h| {
        let mut held = h.borrow_mut();
        let mut changed = changed;
        if held.hwnd != hwnd as usize {
            teardown(&mut held);
            if !unsafe { attach(api, &mut held, hwnd) } {
                return;
            }
            changed = Changed::ALL;
        }
        unsafe { update(api, &mut held, state, changed) };
    });
    true
}

/// Get the controls for `hwnd` and hear their buttons.
unsafe fn attach(api: &'static Api, held: &mut Held, hwnd: *mut c_void) -> bool {
    unsafe {
        let _ = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED);
        let name = HString::new(api, "Windows.Media.SystemMediaTransportControls");
        let mut interop = std::ptr::null_mut();
        let hr = (api.get_factory)(name.1, &IID_INTEROP, &mut interop);
        if hr < 0 || interop.is_null() {
            debug(format_args!("no SMTC interop factory: {hr:#x}"));
            return false;
        }
        let mut smtc = std::ptr::null_mut();
        let get_for_window: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *const Guid,
            *mut *mut c_void,
        ) -> Hresult = slot(interop, 6);
        let hr = get_for_window(interop, hwnd, &IID_SMTC, &mut smtc);
        release(interop);
        if hr < 0 || smtc.is_null() {
            debug(format_args!("GetForWindow failed: {hr:#x}"));
            return false;
        }
        held.hwnd = hwnd as usize;
        held.smtc = smtc as usize;
        held.smtc2 = query(smtc, &IID_SMTC2) as usize;
        let add: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> Hresult =
            slot(smtc, SMTC_ADD_BUTTON_PRESSED);
        let handler = Delegate::make(&BUTTON_VTBL, IID_BUTTON_HANDLER);
        let hr = add(smtc, handler, &mut held.button_token);
        release(handler);
        debug(format_args!("ButtonPressed added: {hr:#x}"));
        if held.smtc2 != 0 {
            let smtc2 = held.smtc2 as *mut c_void;
            let add: unsafe extern "system" fn(*mut c_void, *mut c_void, *mut i64) -> Hresult =
                slot(smtc2, SMTC2_ADD_POSITION_REQUESTED);
            let handler = Delegate::make(&POSITION_VTBL, IID_POSITION_HANDLER);
            let hr = add(smtc2, handler, &mut held.position_token);
            release(handler);
            debug(format_args!(
                "PlaybackPositionChangeRequested added: {hr:#x}"
            ));
        }
        true
    }
}

/// Take the app out of the controls and let them go.
fn teardown(held: &mut Held) {
    if held.smtc == 0 {
        return;
    }
    unsafe {
        let smtc = held.smtc as *mut c_void;
        put(smtc, SMTC_PUT_IS_ENABLED, 0u8);
        put(smtc, SMTC_PUT_PLAYBACK_STATUS, STATUS_CLOSED);
        let updater = get(smtc, SMTC_GET_DISPLAY_UPDATER);
        if !updater.is_null() {
            slot::<unsafe extern "system" fn(*mut c_void) -> Hresult>(updater, UPDATER_CLEAR_ALL)(
                updater,
            );
            slot::<unsafe extern "system" fn(*mut c_void) -> Hresult>(updater, UPDATER_UPDATE)(
                updater,
            );
            release(updater);
        }
        put(smtc, SMTC_REMOVE_BUTTON_PRESSED, held.button_token);
        if held.smtc2 != 0 {
            let smtc2 = held.smtc2 as *mut c_void;
            put(smtc2, SMTC2_REMOVE_POSITION_REQUESTED, held.position_token);
            release(smtc2);
        }
        release(smtc);
        release(held.thumbnail as *mut c_void);
    }
    debug(format_args!("controls let go"));
    *held = Held::default();
}

/// Hand what changed to the controls.
unsafe fn update(api: &'static Api, held: &mut Held, state: &SessionState, changed: Changed) {
    let smtc = held.smtc as *mut c_void;
    let commands = &state.commands;
    unsafe {
        if changed.commands {
            let on = |b: bool| u8::from(b);
            put(smtc, SMTC_PUT_IS_ENABLED, 1u8);
            put(smtc, SMTC_PUT_IS_PLAY_ENABLED, on(commands.play_pause()));
            put(smtc, SMTC_PUT_IS_PAUSE_ENABLED, on(commands.play_pause()));
            put(
                smtc,
                SMTC_PUT_IS_STOP_ENABLED,
                on(commands.has(MediaCommand::Stop)),
            );
            put(
                smtc,
                SMTC_PUT_IS_NEXT_ENABLED,
                on(commands.has(MediaCommand::Next)),
            );
            put(
                smtc,
                SMTC_PUT_IS_PREVIOUS_ENABLED,
                on(commands.has(MediaCommand::Previous)),
            );
            put(
                smtc,
                SMTC_PUT_IS_FAST_FORWARD_ENABLED,
                on(commands.has(commands.skip_forward())),
            );
            put(
                smtc,
                SMTC_PUT_IS_REWIND_ENABLED,
                on(commands.has(commands.skip_backward())),
            );
            SKIP_FORWARD_MS.store(commands.forward.as_millis() as u64, Ordering::Relaxed);
            SKIP_BACKWARD_MS.store(commands.backward.as_millis() as u64, Ordering::Relaxed);
        }
        if changed.metadata {
            metadata(api, held, state);
        }
        if changed.playback || changed.metadata || changed.commands {
            let status = match state.playback.state {
                PlaybackState::Playing => STATUS_PLAYING,
                PlaybackState::Paused => STATUS_PAUSED,
                _ => STATUS_STOPPED,
            };
            let hr = put(smtc, SMTC_PUT_PLAYBACK_STATUS, status);
            debug(format_args!("status {status}: {hr:#x}"));
            if held.smtc2 != 0 {
                let smtc2 = held.smtc2 as *mut c_void;
                put(smtc2, SMTC2_PUT_PLAYBACK_RATE, state.playback.rate);
                timeline(api, smtc2, state);
            }
        }
    }
}

/// The display updater: music, with the title, artist, album and artwork.
unsafe fn metadata(api: &'static Api, held: &mut Held, state: &SessionState) {
    let smtc = held.smtc as *mut c_void;
    let meta = &state.metadata;
    unsafe {
        let updater = get(smtc, SMTC_GET_DISPLAY_UPDATER);
        if updater.is_null() {
            debug(format_args!("no display updater"));
            return;
        }
        slot::<unsafe extern "system" fn(*mut c_void) -> Hresult>(updater, UPDATER_CLEAR_ALL)(
            updater,
        );
        put(updater, UPDATER_PUT_TYPE, TYPE_MUSIC);
        let music = get(updater, UPDATER_GET_MUSIC);
        if !music.is_null() {
            let title = HString::new(api, &meta.title);
            put(music, MUSIC_PUT_TITLE, title.1);
            if let Some(artist) = &meta.artist {
                let artist = HString::new(api, artist);
                put(music, MUSIC_PUT_ARTIST, artist.1);
            }
            if let Some(album) = &meta.album {
                let music2 = query(music, &IID_MUSIC2);
                if !music2.is_null() {
                    let album = HString::new(api, album);
                    put(music2, MUSIC2_PUT_ALBUM_TITLE, album.1);
                    release(music2);
                }
            }
            release(music);
        }
        release(held.thumbnail as *mut c_void);
        held.thumbnail = 0;
        if let Some(art) = &meta.artwork {
            let reference = stream_reference(api, &art.encode_png());
            if !reference.is_null() {
                let hr = put(updater, UPDATER_PUT_THUMBNAIL, reference);
                debug(format_args!("thumbnail: {hr:#x}"));
                held.thumbnail = reference as usize;
            }
        }
        let hr = slot::<unsafe extern "system" fn(*mut c_void) -> Hresult>(updater, UPDATER_UPDATE)(
            updater,
        );
        debug(format_args!("metadata {:?}: {hr:#x}", meta.title));
        release(updater);
    }
}

/// A `RandomAccessStreamReference` over `png` in memory (null on failure).
unsafe fn stream_reference(api: &'static Api, png: &[u8]) -> *mut c_void {
    let (Some(mem_stream), Some(over_stream)) = (api.mem_stream, api.over_stream) else {
        return std::ptr::null_mut();
    };
    unsafe {
        let stream = mem_stream(png.as_ptr(), png.len() as u32);
        if stream.is_null() {
            return std::ptr::null_mut();
        }
        let mut ras = std::ptr::null_mut();
        let hr = over_stream(stream, 0, &IID_RANDOM_ACCESS_STREAM, &mut ras);
        release(stream);
        if hr < 0 || ras.is_null() {
            debug(format_args!("CreateRandomAccessStreamOverStream: {hr:#x}"));
            return std::ptr::null_mut();
        }
        let name = HString::new(api, "Windows.Storage.Streams.RandomAccessStreamReference");
        let mut statics = std::ptr::null_mut();
        let hr = (api.get_factory)(name.1, &IID_STREAM_REFERENCE_STATICS, &mut statics);
        if hr < 0 || statics.is_null() {
            release(ras);
            return std::ptr::null_mut();
        }
        let mut reference = std::ptr::null_mut();
        let create: unsafe extern "system" fn(
            *mut c_void,
            *mut c_void,
            *mut *mut c_void,
        ) -> Hresult = slot(statics, STATICS_CREATE_FROM_STREAM);
        let hr = create(statics, ras, &mut reference);
        release(statics);
        release(ras);
        if hr < 0 {
            std::ptr::null_mut()
        } else {
            reference
        }
    }
}

/// The timeline: from 0 to the duration (the position alone for a live
/// stream), seekable over all of it.
unsafe fn timeline(api: &'static Api, smtc2: *mut c_void, state: &SessionState) {
    let ticks = |d: Duration| (d.as_nanos() / 100).min(i64::MAX as u128) as i64;
    unsafe {
        let name = HString::new(
            api,
            "Windows.Media.SystemMediaTransportControlsTimelineProperties",
        );
        let mut inspectable = std::ptr::null_mut();
        let hr = (api.activate)(name.1, &mut inspectable);
        if hr < 0 || inspectable.is_null() {
            debug(format_args!("no timeline properties: {hr:#x}"));
            return;
        }
        let tl = query(inspectable, &IID_TIMELINE);
        release(inspectable);
        if tl.is_null() {
            return;
        }
        let now = crate::platform::time::now();
        let mut at = state.playback.position_at(now);
        let end = state.metadata.duration.unwrap_or(at);
        at = at.min(end);
        put(tl, TIMELINE_PUT_START, 0i64);
        put(tl, TIMELINE_PUT_END, ticks(end));
        put(tl, TIMELINE_PUT_MIN_SEEK, 0i64);
        put(tl, TIMELINE_PUT_MAX_SEEK, ticks(end));
        put(tl, TIMELINE_PUT_POSITION, ticks(at));
        let hr = put(smtc2, SMTC2_UPDATE_TIMELINE, tl);
        debug(format_args!("timeline {at:?} of {end:?}: {hr:#x}"));
        release(tl);
    }
}

// ---- The event handlers --------------------------------------------------------

/// A `TypedEventHandler` delegate: a COM object of our own.
#[repr(C)]
struct Delegate {
    vtbl: *const DelegateVtbl,
    refs: AtomicU32,
    iid: Guid,
}

#[repr(C)]
struct DelegateVtbl {
    query_interface:
        unsafe extern "system" fn(*mut Delegate, *const Guid, *mut *mut c_void) -> Hresult,
    add_ref: unsafe extern "system" fn(*mut Delegate) -> u32,
    release: unsafe extern "system" fn(*mut Delegate) -> u32,
    invoke: unsafe extern "system" fn(*mut Delegate, *mut c_void, *mut c_void) -> Hresult,
}

static BUTTON_VTBL: DelegateVtbl = DelegateVtbl {
    query_interface: delegate_query,
    add_ref: delegate_add_ref,
    release: delegate_release,
    invoke: button_pressed,
};

static POSITION_VTBL: DelegateVtbl = DelegateVtbl {
    query_interface: delegate_query,
    add_ref: delegate_add_ref,
    release: delegate_release,
    invoke: position_requested,
};

impl Delegate {
    /// A new delegate (one reference, the caller's).
    fn make(vtbl: &'static DelegateVtbl, iid: Guid) -> *mut c_void {
        Box::into_raw(Box::new(Delegate {
            vtbl,
            refs: AtomicU32::new(1),
            iid,
        }))
        .cast()
    }
}

const E_NOINTERFACE: Hresult = 0x8000_4002_u32 as i32;

unsafe extern "system" fn delegate_query(
    this: *mut Delegate,
    iid: *const Guid,
    out: *mut *mut c_void,
) -> Hresult {
    unsafe {
        let iid = *iid;
        if iid == IID_IUNKNOWN || iid == IID_IAGILE_OBJECT || iid == (*this).iid {
            delegate_add_ref(this);
            *out = this.cast();
            0
        } else {
            *out = std::ptr::null_mut();
            E_NOINTERFACE
        }
    }
}

unsafe extern "system" fn delegate_add_ref(this: *mut Delegate) -> u32 {
    unsafe { (*this).refs.fetch_add(1, Ordering::AcqRel) + 1 }
}

unsafe extern "system" fn delegate_release(this: *mut Delegate) -> u32 {
    let left = unsafe { (*this).refs.fetch_sub(1, Ordering::AcqRel) } - 1;
    if left == 0 {
        drop(unsafe { Box::from_raw(this) });
    }
    left
}

/// `ButtonPressed`: the button (`SystemMediaTransportControlsButton`).
unsafe extern "system" fn button_pressed(
    _this: *mut Delegate,
    _sender: *mut c_void,
    args: *mut c_void,
) -> Hresult {
    if args.is_null() {
        return 0;
    }
    let mut button = -1i32;
    unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut i32) -> Hresult>(args, ARGS_GET)(
            args,
            &mut button,
        )
    };
    let ms = |a: &AtomicU64| Duration::from_millis(a.load(Ordering::Relaxed));
    let command = match button {
        0 => MediaCommand::Play,
        1 => MediaCommand::Pause,
        2 => MediaCommand::Stop,
        4 => MediaCommand::SeekForward(ms(&SKIP_FORWARD_MS)),
        5 => MediaCommand::SeekBackward(ms(&SKIP_BACKWARD_MS)),
        6 => MediaCommand::Next,
        7 => MediaCommand::Previous,
        _ => return 0,
    };
    debug(format_args!("button {button}: {command:?}"));
    super::post(command);
    0
}

/// `PlaybackPositionChangeRequested`: the position asked for.
unsafe extern "system" fn position_requested(
    _this: *mut Delegate,
    _sender: *mut c_void,
    args: *mut c_void,
) -> Hresult {
    if args.is_null() {
        return 0;
    }
    let mut ticks = -1i64;
    unsafe {
        slot::<unsafe extern "system" fn(*mut c_void, *mut i64) -> Hresult>(args, ARGS_GET)(
            args, &mut ticks,
        )
    };
    if ticks >= 0 {
        let at = Duration::from_nanos(ticks as u64 * 100);
        debug(format_args!("position requested: {at:?}"));
        super::post(MediaCommand::SeekTo(at));
    }
    0
}
