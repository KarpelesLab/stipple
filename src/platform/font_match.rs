//! Core Text's answer to "which font draws this character" on macOS and
//! iOS: the family the system's own text falls back to
//! (`CTFontCreateForString` on the system interface font), which follows the
//! system's cascade list rather than a guess of ours.
//!
//! Only the family's name is taken: its faces are the ones the font index
//! (`render::font::system`) already found in the font directories, read and
//! drawn like any other.
//! The two frameworks are loaded at run time, so a system where either (or
//! one of the functions) is missing, and any call that fails, leaves the
//! caller with its own search of the installed fonts.

use std::ffi::{CStr, c_char, c_void};
use std::sync::OnceLock;

type CFTypeRef = *const c_void;

#[repr(C)]
struct CFRange {
    location: isize,
    length: isize,
}

/// `kCFStringEncodingUTF8`.
const UTF8: u32 = 0x0800_0100;
/// `kCTFontUIFontSystem`: the font of the system's interface text.
const SYSTEM_UI_FONT: u32 = 2;

dlsym::library! {
    struct CoreFoundation {
        unsafe extern "C" {
            fn CFStringCreateWithBytes(
                alloc: CFTypeRef,
                bytes: *const u8,
                len: isize,
                encoding: u32,
                is_external: u8,
            ) -> CFTypeRef;
            fn CFStringGetCString(
                string: CFTypeRef,
                buffer: *mut c_char,
                size: isize,
                encoding: u32,
            ) -> u8;
            fn CFRelease(cf: CFTypeRef);
        }
    }
}

dlsym::library! {
    struct CoreText {
        unsafe extern "C" {
            // `CGFloat` is a double on the 64-bit systems this is built for.
            fn CTFontCreateUIFontForLanguage(ui_type: u32, size: f64, language: CFTypeRef) -> CFTypeRef;
            fn CTFontCreateForString(font: CFTypeRef, string: CFTypeRef, range: CFRange) -> CFTypeRef;
            fn CTFontCopyFamilyName(font: CFTypeRef) -> CFTypeRef;
        }
    }
}

/// The two frameworks, opened once and kept for the life of the process.
fn frameworks() -> Option<&'static (CoreFoundation, CoreText)> {
    static LOADED: OnceLock<Option<(CoreFoundation, CoreText)>> = OnceLock::new();
    LOADED
        .get_or_init(|| {
            if cfg!(not(target_pointer_width = "64")) {
                return None;
            }
            // SAFETY: the system's own frameworks, trusted like the rest of
            // the platform.
            unsafe {
                let cf = <CoreFoundation as dlsym::Bindings>::open(
                    "/System/Library/Frameworks/CoreFoundation.framework/CoreFoundation",
                )
                .ok()?;
                let ct = <CoreText as dlsym::Bindings>::open(
                    "/System/Library/Frameworks/CoreText.framework/CoreText",
                )
                .ok()?;
                Some((cf, ct))
            }
        })
        .as_ref()
}

/// A Core Foundation object this code created or copied, released when
/// dropped.
struct Owned<'a>(CFTypeRef, &'a CoreFoundation);

impl<'a> Owned<'a> {
    /// `object`, unless the call that made it failed (null).
    fn new(object: CFTypeRef, cf: &'a CoreFoundation) -> Option<Self> {
        (!object.is_null()).then_some(Self(object, cf))
    }
}

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        // SAFETY: a non-null object this code owns one reference to.
        unsafe { self.1.CFRelease(self.0) }
    }
}

/// The family name of the font the system draws `c` with where its
/// interface font has no glyph for it (`".SF Arabic"`, `"Thonburi"`).
/// `None` when Core Text can't be asked. The font may still not have the
/// character (the system's last resort draws a placeholder for anything):
/// the caller checks.
pub(crate) fn family_for(c: char) -> Option<String> {
    let (cf, ct) = frameworks()?;
    let mut utf8 = [0u8; 4];
    let text = c.encode_utf8(&mut utf8);
    let mut name = [0 as c_char; 256];
    // SAFETY: each call gets the objects and the buffers it documents, all
    // alive for the call; every object made here is checked for null and
    // released once (`Owned`).
    unsafe {
        let string = Owned::new(
            cf.CFStringCreateWithBytes(
                std::ptr::null(),
                text.as_ptr(),
                text.len() as isize,
                UTF8,
                0,
            ),
            cf,
        )?;
        let base = Owned::new(
            ct.CTFontCreateUIFontForLanguage(SYSTEM_UI_FONT, 0.0, std::ptr::null()),
            cf,
        )?;
        // The range counts UTF-16 units.
        let range = CFRange {
            location: 0,
            length: c.len_utf16() as isize,
        };
        let font = Owned::new(ct.CTFontCreateForString(base.0, string.0, range), cf)?;
        let family = Owned::new(ct.CTFontCopyFamilyName(font.0), cf)?;
        if cf.CFStringGetCString(family.0, name.as_mut_ptr(), name.len() as isize, UTF8) == 0 {
            return None;
        }
        let name = CStr::from_ptr(name.as_ptr()).to_str().ok()?.trim();
        (!name.is_empty()).then(|| name.to_string())
    }
}
