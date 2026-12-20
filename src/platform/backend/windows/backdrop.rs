//! Transparent windows (`WindowAttributes::transparent`) and the blur behind
//! them (`WindowAttributes::blur`).
//!
//! `DwmEnableBlurBehindWindow` tells the desktop window manager to honor
//! the client's premultiplied BGRA pixels. Since Windows 8 that API has
//! no blur effect. For blur on Windows 11 22H2 and later we ask for the
//! acrylic system backdrop and extend it across the client area. Extending
//! the plain frame would blend the pixels over the title bar's solid color.
//!
//! Under a GPU renderer the frames go to a premultiplied swap chain that
//! DirectComposition shows over the window (`gpu::d3d`'s `dcomp`); the
//! window's own surface under it is cleared to transparent, so only the
//! swap chain's frames show.

use core::ffi::c_void;

/// `DWMWA_SYSTEMBACKDROP_TYPE` (Windows 11 22H2 and later).
const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
/// `DWMSBT_TRANSIENTWINDOW`: acrylic, a blur of what is behind the window.
const DWMSBT_TRANSIENTWINDOW: i32 = 3;

const DWM_BB_ENABLE: u32 = 1;
const DWM_BB_BLURREGION: u32 = 2;

/// `DWM_BLURBEHIND` (packed in dwmapi.h).
#[repr(C, packed)]
struct BlurBehind {
    flags: u32,
    enable: i32,
    region: *mut c_void,
    transition_on_maximized: i32,
}

/// `MARGINS`: how far the frame reaches into the client area, from each edge;
/// -1 everywhere for all of it.
#[repr(C)]
struct Margins {
    left: i32,
    right: i32,
    top: i32,
    bottom: i32,
}

/// `BLACK_BRUSH`: zero the client's pixels, including the alpha channel.
const BLACK_BRUSH: i32 = 4;

#[link(name = "user32")]
unsafe extern "system" {
    fn FillRect(hdc: *mut c_void, rect: *const super::Rect, brush: *mut c_void) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetStockObject(which: i32) -> *mut c_void;
    fn CreateRectRgn(left: i32, top: i32, right: i32, bottom: i32) -> *mut c_void;
    fn DeleteObject(object: *mut c_void) -> i32;
}

#[link(name = "dwmapi")]
unsafe extern "system" {
    fn DwmEnableBlurBehindWindow(hwnd: *mut c_void, settings: *const BlurBehind) -> i32;
    fn DwmExtendFrameIntoClientArea(hwnd: *mut c_void, margins: *const Margins) -> i32;
    fn DwmSetWindowAttribute(hwnd: *mut c_void, attr: u32, value: *const c_void, size: u32) -> i32;
}

/// Let what is behind `hwnd` show through where its frames are translucent,
/// blurred with `blur` where the system can.
pub(super) fn make_transparent(hwnd: *mut c_void, blur: bool) {
    let all = Margins {
        left: -1,
        right: -1,
        top: -1,
        bottom: -1,
    };
    unsafe {
        if blur
            && DwmSetWindowAttribute(
                hwnd,
                DWMWA_SYSTEMBACKDROP_TYPE,
                std::ptr::from_ref(&DWMSBT_TRANSIENTWINDOW).cast(),
                4,
            ) >= 0
        {
            DwmExtendFrameIntoClientArea(hwnd, &all);
            return;
        }

        // Enable alpha for the client, with the blur region outside it.
        // DWM copies the region during the call.
        let region = CreateRectRgn(-1, -1, 0, 0);
        if !region.is_null() {
            let settings = BlurBehind {
                flags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
                enable: 1,
                region,
                transition_on_maximized: 0,
            };
            let hr = DwmEnableBlurBehindWindow(hwnd, &settings);
            DeleteObject(region);
            if hr >= 0 {
                return;
            }
        }
        // Keep the frame material as a last resort when client alpha fails.
        DwmExtendFrameIntoClientArea(hwnd, &all);
    }
}

/// Clear `rect` of a transparent window's surface (`hdc`, being painted) to
/// transparent: under GPU frames, which DirectComposition shows over it, so
/// a CPU frame painted before doesn't show through them.
///
/// # Safety
/// `hdc` is the device context `BeginPaint` gave.
pub(super) unsafe fn clear(hdc: *mut c_void, rect: &super::Rect) {
    unsafe { FillRect(hdc, rect, GetStockObject(BLACK_BRUSH)) };
}
