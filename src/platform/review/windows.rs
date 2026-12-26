//! Windows: the Microsoft Store's review page, for a packaged (MSIX) app.
//!
//! Windows' in-app rating dialog (`StoreContext.RequestRateAndReviewAppAsync`)
//! is a WinRT call needing the app's window handle through
//! `IInitializeWithWindow`; the Store's own review page, opened by its
//! `ms-windows-store://review/?PFN=` link with the app's package family name
//! (`GetCurrentPackageFamilyName`, Windows 8), does the same job without
//! it. An unpackaged app has no family name, and no Store page.

use std::ffi::c_void;

use super::{ReviewRequest, windows_store_review_url};

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *const c_void;
}

/// `GetCurrentPackageFamilyName(UINT32 *length, PWSTR name)`.
type FamilyName = unsafe extern "system" fn(*mut u32, *mut u16) -> i32;

const ERROR_SUCCESS: i32 = 0;
const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

/// The running app's package family name; `None` when it isn't packaged
/// (`APPMODEL_ERROR_NO_PACKAGE`) or Windows is older than 8.
fn package_family() -> Option<String> {
    unsafe {
        let dll: Vec<u16> = "kernel32.dll\0".encode_utf16().collect();
        let module = LoadLibraryW(dll.as_ptr());
        if module.is_null() {
            return None;
        }
        let p = GetProcAddress(module, c"GetCurrentPackageFamilyName".as_ptr().cast());
        if p.is_null() {
            return None;
        }
        let family_name = std::mem::transmute::<*const c_void, FamilyName>(p);
        let mut len = 0u32;
        if family_name(&mut len, std::ptr::null_mut()) != ERROR_INSUFFICIENT_BUFFER || len == 0 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if family_name(&mut len, buf.as_mut_ptr()) != ERROR_SUCCESS {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..end]))
    }
}

pub(crate) fn request_review() -> ReviewRequest {
    let Some(family) = package_family() else {
        eprintln!(
            "stipple: no review prompt: the app isn't packaged (MSIX), so it has no Store page"
        );
        return ReviewRequest::Unavailable;
    };
    match crate::platform::open_url(&windows_store_review_url(&family)) {
        Ok(()) => ReviewRequest::StorePage,
        Err(e) => {
            eprintln!("stipple: the Microsoft Store's review page didn't open: {e}");
            ReviewRequest::Unavailable
        }
    }
}
