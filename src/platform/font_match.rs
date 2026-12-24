//! Core Text's answers about the system's fonts on macOS and iOS:
//!
//! - which font draws a character the interface font has no glyph for
//!   ([`font_for`]: `CTFontCreateForString` on the system interface font),
//!   which follows the system's cascade list rather than a guess of ours;
//! - which files hold a family ([`family_files`]), for the families Core
//!   Text has outside the directories the font index scans (PingFang lives
//!   in a mobile asset on macOS 26, under `/System/Library/AssetsV2`);
//! - which file holds the interface font itself ([`system_font_file`]).
//!
//! Only names and files are taken: the faces are read and drawn like any
//! other (`render::font::system`).
//! The two frameworks are loaded at run time, so a system where either (or
//! one of the functions) is missing, and any call that fails, leaves the
//! caller with its own search of the installed fonts.

use std::ffi::{CStr, c_char, c_void};
use std::path::PathBuf;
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
/// The longest path or name read back.
const MAX_LEN: usize = 1024;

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
            fn CFDictionaryCreate(
                alloc: CFTypeRef,
                keys: *const CFTypeRef,
                values: *const CFTypeRef,
                count: isize,
                key_callbacks: *const c_void,
                value_callbacks: *const c_void,
            ) -> CFTypeRef;
            fn CFArrayGetCount(array: CFTypeRef) -> isize;
            fn CFArrayGetValueAtIndex(array: CFTypeRef, index: isize) -> CFTypeRef;
            fn CFURLGetFileSystemRepresentation(
                url: CFTypeRef,
                resolve_against_base: u8,
                buffer: *mut u8,
                size: isize,
            ) -> u8;
            fn CFRelease(cf: CFTypeRef);
            // Structs of function pointers; only their address is used.
            static kCFTypeDictionaryKeyCallBacks: u8;
            static kCFTypeDictionaryValueCallBacks: u8;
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
            fn CTFontCopyAttribute(font: CFTypeRef, attribute: CFTypeRef) -> CFTypeRef;
            fn CTFontDescriptorCreateWithAttributes(attributes: CFTypeRef) -> CFTypeRef;
            fn CTFontDescriptorCreateMatchingFontDescriptors(
                descriptor: CFTypeRef,
                mandatory: CFTypeRef,
            ) -> CFTypeRef;
            fn CTFontDescriptorCopyAttribute(descriptor: CFTypeRef, attribute: CFTypeRef) -> CFTypeRef;
            static kCTFontURLAttribute: CFTypeRef;
            static kCTFontFamilyNameAttribute: CFTypeRef;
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
    /// `object`, unless the call that made it failed (null). Nothing is
    /// made of a null one, which would be released when dropped.
    fn new(object: CFTypeRef, cf: &'a CoreFoundation) -> Option<Self> {
        (!object.is_null()).then(|| Self(object, cf))
    }
}

impl Drop for Owned<'_> {
    fn drop(&mut self) {
        // SAFETY: a non-null object this code owns one reference to.
        unsafe { self.1.CFRelease(self.0) }
    }
}

/// `text` as a Core Foundation string.
///
/// # Safety
///
/// `cf` is the loaded framework.
unsafe fn cf_string<'a>(cf: &'a CoreFoundation, text: &str) -> Option<Owned<'a>> {
    // SAFETY: the bytes are valid UTF-8 for the length given, and alive for
    // the call (the string copies them).
    let string = unsafe {
        cf.CFStringCreateWithBytes(
            std::ptr::null(),
            text.as_ptr(),
            text.len() as isize,
            UTF8,
            0,
        )
    };
    Owned::new(string, cf)
}

/// A Core Foundation string's text.
///
/// # Safety
///
/// `string` is a live `CFString`.
unsafe fn read_string(cf: &CoreFoundation, string: CFTypeRef) -> Option<String> {
    let mut buf = [0 as c_char; MAX_LEN];
    // SAFETY: the buffer is as long as said; the string is live.
    if unsafe { cf.CFStringGetCString(string, buf.as_mut_ptr(), buf.len() as isize, UTF8) } == 0 {
        return None;
    }
    // SAFETY: the call wrote a NUL-terminated string into `buf`.
    let text = unsafe { CStr::from_ptr(buf.as_ptr()) }
        .to_str()
        .ok()?
        .trim();
    (!text.is_empty()).then(|| text.to_string())
}

/// A file URL's path.
///
/// # Safety
///
/// `url` is a live `CFURL`.
unsafe fn read_path(cf: &CoreFoundation, url: CFTypeRef) -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = [0u8; MAX_LEN];
    // SAFETY: the buffer is as long as said; the URL is live.
    let ok = unsafe {
        cf.CFURLGetFileSystemRepresentation(url, 1, buf.as_mut_ptr(), buf.len() as isize)
    };
    if ok == 0 {
        return None;
    }
    let len = buf.iter().position(|&b| b == 0)?;
    (len > 0).then(|| PathBuf::from(std::ffi::OsStr::from_bytes(&buf[..len])))
}

/// The font Core Text picks for a character: its family's name and the file
/// it is in.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Pick {
    /// `".SF Arabic"`, `".ThonburiUI"`: often a hidden family, whose name
    /// starts with a dot and that no family list shows.
    pub family: String,
    /// `None` when Core Text doesn't say.
    pub file: Option<PathBuf>,
}

/// The font the system draws `c` with where its interface font has no glyph
/// for it. `None` when Core Text can't be asked. The font may still not have
/// the character (the system's last resort draws a placeholder for
/// anything): the caller checks.
pub(crate) fn font_for(c: char) -> Option<Pick> {
    let (cf, ct) = frameworks()?;
    let mut utf8 = [0u8; 4];
    // SAFETY: each call gets the objects it documents, all alive for the
    // call; every object made here is checked for null and released once
    // (`Owned`), and the attribute key is the framework's own constant.
    unsafe {
        let string = cf_string(cf, c.encode_utf8(&mut utf8))?;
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
        let family = read_string(cf, family.0)?;
        let url = Owned::new(
            ct.CTFontCopyAttribute(font.0, *ct.kCTFontURLAttribute()),
            cf,
        );
        let file = url.and_then(|url| read_path(cf, url.0));
        Some(Pick { family, file })
    }
}

/// The file of the system's interface font (San Francisco: `SFNS.ttf` on
/// macOS, `Core/SFUI.ttf` on iOS).
pub(crate) fn system_font_file() -> Option<PathBuf> {
    let (cf, ct) = frameworks()?;
    // SAFETY: as in `font_for`.
    unsafe {
        let font = Owned::new(
            ct.CTFontCreateUIFontForLanguage(SYSTEM_UI_FONT, 0.0, std::ptr::null()),
            cf,
        )?;
        let url = Owned::new(
            ct.CTFontCopyAttribute(font.0, *ct.kCTFontURLAttribute()),
            cf,
        )?;
        read_path(cf, url.0)
    }
}

/// The files Core Text has the family `name` in, one per file, in its
/// order. Empty when it has none, or can't be asked.
pub(crate) fn family_files(name: &str) -> Vec<PathBuf> {
    let Some((cf, ct)) = frameworks() else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = Vec::new();
    // SAFETY: as in `font_for`; the dictionary's callbacks are Core
    // Foundation's own for CF objects, so it retains its key and value; the
    // array's items are borrowed only while the array is alive.
    unsafe {
        let Some(family) = cf_string(cf, name) else {
            return out;
        };
        let keys = [*ct.kCTFontFamilyNameAttribute()];
        let values = [family.0];
        let Some(attributes) = Owned::new(
            cf.CFDictionaryCreate(
                std::ptr::null(),
                keys.as_ptr(),
                values.as_ptr(),
                1,
                std::ptr::from_ref(cf.kCFTypeDictionaryKeyCallBacks()).cast(),
                std::ptr::from_ref(cf.kCFTypeDictionaryValueCallBacks()).cast(),
            ),
            cf,
        ) else {
            return out;
        };
        let Some(descriptor) =
            Owned::new(ct.CTFontDescriptorCreateWithAttributes(attributes.0), cf)
        else {
            return out;
        };
        let Some(matches) = Owned::new(
            ct.CTFontDescriptorCreateMatchingFontDescriptors(descriptor.0, std::ptr::null()),
            cf,
        ) else {
            return out;
        };
        for i in 0..cf.CFArrayGetCount(matches.0) {
            let found = cf.CFArrayGetValueAtIndex(matches.0, i);
            if found.is_null() {
                continue;
            }
            let url = Owned::new(
                ct.CTFontDescriptorCopyAttribute(found, *ct.kCTFontURLAttribute()),
                cf,
            );
            if let Some(path) = url.and_then(|url| read_path(cf, url.0))
                && !out.contains(&path)
            {
                out.push(path);
            }
        }
    }
    out
}
