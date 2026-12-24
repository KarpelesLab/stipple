//! Apple Color Emoji drawn here as Core Text draws it, on the systems that
//! have it: PNG bitmaps on macOS, `emjc` ones on iOS (where this runs in
//! the simulator, as a test binary under `xcrun simctl spawn`).

#![cfg(any(target_os = "macos", target_os = "ios"))]

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use stipple::geometry::{Point, ScaleFactor, Size};
use stipple::render::{Color, Font, FontStyle, Scene, SoftwareRenderer, TextPaint};

type Ref = *const c_void;

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFStringCreateWithBytes(
        alloc: Ref,
        bytes: *const u8,
        len: isize,
        encoding: u32,
        external: u8,
    ) -> Ref;
    fn CFDictionaryCreate(
        alloc: Ref,
        keys: *const Ref,
        values: *const Ref,
        count: isize,
        key_callbacks: *const c_void,
        value_callbacks: *const c_void,
    ) -> Ref;
    fn CFAttributedStringCreate(alloc: Ref, string: Ref, attributes: Ref) -> Ref;
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: Ref,
        path: *const u8,
        len: isize,
        is_directory: u8,
    ) -> Ref;
    fn CFArrayGetCount(array: Ref) -> isize;
    fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
    fn CFRelease(cf: Ref);
    // Structs of function pointers; only their address is used.
    static kCFTypeDictionaryKeyCallBacks: u8;
    static kCFTypeDictionaryValueCallBacks: u8;
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    static kCGColorSpaceSRGB: Ref;
    fn CGColorSpaceCreateWithName(name: Ref) -> Ref;
    fn CGColorSpaceRelease(space: Ref);
    fn CGBitmapContextCreate(
        data: *mut c_void,
        width: usize,
        height: usize,
        bits_per_component: usize,
        bytes_per_row: usize,
        space: Ref,
        info: u32,
    ) -> Ref;
    fn CGContextRelease(ctx: Ref);
    fn CGContextSetTextPosition(ctx: Ref, x: f64, y: f64);
}

#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontAttributeName: Ref;
    fn CTFontManagerCreateFontDescriptorsFromURL(url: Ref) -> Ref;
    fn CTFontCreateWithFontDescriptor(descriptor: Ref, size: f64, matrix: *const c_void) -> Ref;
    fn CTLineCreateWithAttributedString(string: Ref) -> Ref;
    fn CTLineDraw(line: Ref, ctx: Ref);
}

/// A Core Foundation object, released when dropped; `None` for a call that
/// failed.
struct Owned(Ref);

impl Owned {
    fn new(object: Ref) -> Option<Self> {
        (!object.is_null()).then_some(Self(object))
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: a non-null object this test created, released once.
        unsafe { CFRelease(self.0) }
    }
}

fn cf_string(text: &str) -> Option<Owned> {
    const UTF8: u32 = 0x0800_0100;
    // SAFETY: `text` is valid UTF-8 for its length; Core Foundation copies it.
    Owned::new(unsafe {
        CFStringCreateWithBytes(
            std::ptr::null(),
            text.as_ptr(),
            text.len() as isize,
            UTF8,
            0,
        )
    })
}

/// The file of Apple Color Emoji: macOS's, iOS's, or the simulator's (in
/// `$SIMULATOR_ROOT`, where Core Text doesn't find it by name: it falls
/// back to LastResort under `simctl spawn`).
fn emoji_file() -> Option<PathBuf> {
    let root = std::env::var("SIMULATOR_ROOT").unwrap_or_default();
    let fonts = PathBuf::from(format!("{root}/System/Library/Fonts"));
    let dirs = std::fs::read_dir(&fonts).ok()?.flatten().map(|e| e.path());
    [fonts.clone()]
        .into_iter()
        .chain(dirs)
        .filter_map(|dir| std::fs::read_dir(dir).ok())
        .flat_map(|entries| entries.flatten().map(|e| e.path()))
        .find(|path| {
            path.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("AppleColorEmoji") || n == "Apple Color Emoji.ttc")
        })
}

/// `text` as Core Text draws it in the first face of `file` at `size`
/// points, into a `side`-pixel square sRGB bitmap (premultiplied RGBA, the
/// top row first), its baseline's left end `pen` pixels from the left and
/// `base` from the top.
fn core_text_draws(
    file: &Path,
    text: &str,
    size: f64,
    side: usize,
    pen: f64,
    base: f64,
) -> Option<Vec<u8>> {
    const PREMULTIPLIED_LAST: u32 = 1;
    let path = file.as_os_str().as_encoded_bytes();
    let mut px = vec![0u8; side * side * 4];
    // SAFETY: each object is checked for null and released once (the
    // context and the color space by their own calls); the array's item is
    // borrowed while the array lives; the context draws into `px`, which
    // outlives it; the dictionary's callbacks are Core Foundation's own, so
    // it retains its key and value.
    unsafe {
        let url = Owned::new(CFURLCreateFromFileSystemRepresentation(
            std::ptr::null(),
            path.as_ptr(),
            path.len() as isize,
            0,
        ))?;
        let faces = Owned::new(CTFontManagerCreateFontDescriptorsFromURL(url.0))?;
        if CFArrayGetCount(faces.0) < 1 {
            return None;
        }
        let face = CFArrayGetValueAtIndex(faces.0, 0);
        let font = Owned::new(CTFontCreateWithFontDescriptor(face, size, std::ptr::null()))?;
        let keys = [kCTFontAttributeName];
        let values = [font.0];
        let attributes = Owned::new(CFDictionaryCreate(
            std::ptr::null(),
            keys.as_ptr(),
            values.as_ptr(),
            1,
            (&raw const kCFTypeDictionaryKeyCallBacks).cast(),
            (&raw const kCFTypeDictionaryValueCallBacks).cast(),
        ))?;
        let string = cf_string(text)?;
        let attributed = Owned::new(CFAttributedStringCreate(
            std::ptr::null(),
            string.0,
            attributes.0,
        ))?;
        let line = Owned::new(CTLineCreateWithAttributedString(attributed.0))?;
        let space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
        if space.is_null() {
            return None;
        }
        let ctx = CGBitmapContextCreate(
            px.as_mut_ptr().cast(),
            side,
            side,
            8,
            side * 4,
            space,
            PREMULTIPLIED_LAST,
        );
        CGColorSpaceRelease(space);
        if ctx.is_null() {
            return None;
        }
        CGContextSetTextPosition(ctx, pen, side as f64 - base);
        CTLineDraw(line.0, ctx);
        CGContextRelease(ctx);
    }
    Some(px)
}

/// The top-left corner of what isn't transparent in `rgba`, `width` wide.
fn corner(rgba: &[u8], width: usize) -> Option<(usize, usize)> {
    let opaque = || (0..rgba.len() / 4).filter(|&i| rgba[i * 4 + 3] != 0);
    Some((opaque().map(|i| i % width).min()?, opaque().next()? / width))
}

/// Each of a few emoji drawn here at the size of each of the font's
/// bitmaps, on a transparent background, is the bitmap Core Text draws for
/// it from the same file: each channel, premultiplied as Core Graphics
/// keeps it, within one level. On macOS it is where Core Text puts it, on
/// the baseline as the `sbix` table says; iOS's Core Text draws it lower
/// (0.15 em in the iOS 26.3 simulator) and a pixel to the right, which is
/// only reported.
#[test]
fn apple_color_emoji_draws_as_core_text_does() {
    let Ok(font) = Font::from_family("emoji", FontStyle::NORMAL) else {
        eprintln!("skipping: no emoji font");
        return;
    };
    let (Some(file), Some("Apple Color Emoji")) = (emoji_file(), font.family_name()) else {
        eprintln!("skipping: the emoji font is {:?}", font.family_name());
        return;
    };
    let (mut compared, mut exact, mut offsets) = (0, 0, Vec::new());
    for size in [40usize, 64, 96, 160] {
        let side = size * 2;
        let (pen, top) = (size as f64 / 2.0, size as f64 / 2.0);
        let base = top + font.baseline(size as f64);
        // The last, a person walking facing right, is a `flip` of the one
        // facing left.
        for text in ["👍🏽", "🇯🇵", "👩🏽‍💻", "❤️", "1️⃣", "🚶\u{200D}➡️"]
        {
            let mut scene = Scene::new(Size::new(side as f64, side as f64));
            scene.fill_text(
                text,
                Point::new(pen, top),
                &TextPaint::new(&font, size as f64, Color::BLACK),
            );
            let ours = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
            let ours: Vec<u8> = ours
                .as_bytes()
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| {
                    let a = p[3] as u32;
                    [0, 1, 2]
                        .map(|c| ((p[c] as u32 * a + 127) / 255) as u8)
                        .into_iter()
                        .chain([p[3]])
                })
                .collect();
            let Some(theirs) = core_text_draws(&file, text, size as f64, side, pen, base) else {
                eprintln!("skipping: Core Text didn't draw");
                return;
            };
            let (Some(a), Some(b)) = (corner(&ours, side), corner(&theirs, side)) else {
                panic!("{text} at {size} px: nothing drawn here or by Core Text");
            };
            // Ours moved onto Core Text's, everything either draws.
            let at = |px: &[u8], x: isize, y: isize| -> [u8; 4] {
                if (0..side as isize).contains(&x) && (0..side as isize).contains(&y) {
                    let o = (y as usize * side + x as usize) * 4;
                    [px[o], px[o + 1], px[o + 2], px[o + 3]]
                } else {
                    [0; 4]
                }
            };
            let (dx, dy) = (b.0 as isize - a.0 as isize, b.1 as isize - a.1 as isize);
            if cfg!(target_os = "macos") {
                assert_eq!((dx, dy), (0, 0), "{text} at {size} px: placed elsewhere");
            }
            offsets.push((size, dx, dy));
            let mut worst = 0;
            for y in -dy.abs()..side as isize + dy.abs() {
                for x in -dx.abs()..side as isize + dx.abs() {
                    let (p, q) = (at(&ours, x, y), at(&theirs, x + dx, y + dy));
                    if p[3] == 0 && q[3] == 0 {
                        continue;
                    }
                    let diff = (0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap();
                    worst = worst.max(diff);
                    compared += 1;
                    exact += (diff == 0) as usize;
                }
            }
            assert!(worst <= 1, "{text} at {size} px: a channel off by {worst}");
        }
    }
    eprintln!("{exact} of {compared} pixels exactly Core Text's");
    offsets.dedup();
    eprintln!("Core Text's (size, px right, px down) from ours: {offsets:?}");
}
