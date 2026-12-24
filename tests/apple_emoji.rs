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
    fn CFAttributedStringCreateMutable(alloc: Ref, max_length: isize) -> Ref;
    fn CFAttributedStringReplaceString(string: Ref, range: CFRange, replacement: Ref);
    fn CFAttributedStringSetAttribute(string: Ref, range: CFRange, name: Ref, value: Ref);
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: Ref,
        path: *const u8,
        len: isize,
        is_directory: u8,
    ) -> Ref;
    fn CFArrayGetCount(array: Ref) -> isize;
    fn CFArrayGetValueAtIndex(array: Ref, index: isize) -> Ref;
    fn CFRelease(cf: Ref);
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CFRange {
    location: isize,
    length: isize,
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
    fn CTFontCreateUIFontForLanguage(kind: u32, size: f64, language: Ref) -> Ref;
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

/// The first face of `file` at `size` points, as Core Text makes it from
/// the file.
fn file_font(file: &Path, size: f64) -> Option<Owned> {
    let path = file.as_os_str().as_encoded_bytes();
    // SAFETY: each object is checked for null and released once; the
    // array's item is borrowed while the array lives.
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
        Owned::new(CTFontCreateWithFontDescriptor(face, size, std::ptr::null()))
    }
}

/// The system's interface font at `size` points, as Core Text gives it to
/// native text (emoji fall back from it to the system's Apple Color Emoji).
fn interface_font(size: f64) -> Option<Owned> {
    const SYSTEM: u32 = 2; // kCTFontUIFontSystem
    // SAFETY: a font Core Text creates, released once.
    Owned::new(unsafe { CTFontCreateUIFontForLanguage(SYSTEM, size, std::ptr::null()) })
}

/// `runs` (each text in its font, one after the other in a line) as Core
/// Text draws them into a `side`-pixel square sRGB bitmap (premultiplied
/// RGBA, the top row first), the line's baseline's left end `pen` pixels
/// from the left and `base` from the top.
fn core_text_draws(runs: &[(&str, &Owned)], side: usize, pen: f64, base: f64) -> Option<Vec<u8>> {
    const PREMULTIPLIED_LAST: u32 = 1;
    let mut px = vec![0u8; side * side * 4];
    // SAFETY: each object is checked for null and released once (the
    // context and the color space by their own calls); the attributed
    // string retains each font it is given; the ranges are within the
    // string, in UTF-16 units; the context draws into `px`, which outlives
    // it.
    unsafe {
        let attributed = Owned::new(CFAttributedStringCreateMutable(std::ptr::null(), 0))?;
        let mut at = 0;
        for (text, font) in runs {
            let string = cf_string(text)?;
            let length = text.encode_utf16().count() as isize;
            let range = CFRange {
                location: at,
                length: 0,
            };
            CFAttributedStringReplaceString(attributed.0, range, string.0);
            let range = CFRange {
                location: at,
                length,
            };
            CFAttributedStringSetAttribute(attributed.0, range, kCTFontAttributeName, font.0);
            at += length;
        }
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

/// `text` drawn here in `font` at `size` pixels into a `side`-pixel square
/// (premultiplied RGBA, the top row first, as Core Graphics keeps it), the
/// text's box's top-left corner at `(pen, top)`.
fn stipple_draws(font: &Font, text: &str, size: f64, side: usize, pen: f64, top: f64) -> Vec<u8> {
    let mut scene = Scene::new(Size::new(side as f64, side as f64));
    scene.fill_text(
        text,
        Point::new(pen, top),
        &TextPaint::new(font, size, Color::BLACK),
    );
    let ours = SoftwareRenderer::new().render(scene, ScaleFactor::IDENTITY);
    ours.as_bytes()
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
        .collect()
}

/// The box `(left, top, right, bottom)` of what isn't transparent in
/// `rgba`, `width` wide.
fn ink(rgba: &[u8], width: usize) -> Option<(usize, usize, usize, usize)> {
    let inked = || (0..rgba.len() / 4).filter(|&i| rgba[i * 4 + 3] != 0);
    let (xs, ys) = (inked().map(|i| i % width), inked().map(|i| i / width));
    Some((
        xs.clone().min()?,
        ys.clone().min()?,
        xs.max()? + 1,
        ys.max()? + 1,
    ))
}

/// The pixels of image `b` where it differs from image `a`, the others
/// transparent.
fn changed(a: &[u8], b: &[u8]) -> Vec<u8> {
    let (a, b) = (a.as_chunks::<4>().0, b.as_chunks::<4>().0);
    a.iter()
        .zip(b)
        .flat_map(|(p, q)| if p == q { [0; 4] } else { *q })
        .collect()
}

/// How wide and high what `rgba` (a `side`-pixel square) draws is, each
/// column and row counted for the most it covers (its highest alpha), and
/// its middle, weighted by alpha.
fn extent(rgba: &[u8], side: usize) -> Option<(f64, f64, f64, f64)> {
    let alpha = |x: usize, y: usize| rgba[(y * side + x) * 4 + 3] as f64 / 255.0;
    let column = |x: usize| (0..side).map(|y| alpha(x, y)).fold(0.0, f64::max);
    let row = |y: usize| (0..side).map(|x| alpha(x, y)).fold(0.0, f64::max);
    let (mut total, mut cx, mut cy) = (0.0, 0.0, 0.0);
    for y in 0..side {
        for x in 0..side {
            let a = alpha(x, y);
            total += a;
            cx += a * (x as f64 + 0.5);
            cy += a * (y as f64 + 0.5);
        }
    }
    (total > 0.0).then(|| {
        (
            (0..side).map(column).sum(),
            (0..side).map(row).sum(),
            cx / total,
            cy / total,
        )
    })
}

/// Pixel `(x, y)` of `rgba`, a `side`-pixel square, or transparent outside
/// it.
fn at(rgba: &[u8], side: usize, x: isize, y: isize) -> [u8; 4] {
    if (0..side as isize).contains(&x) && (0..side as isize).contains(&y) {
        let o = (y as usize * side + x as usize) * 4;
        [rgba[o], rgba[o + 1], rgba[o + 2], rgba[o + 3]]
    } else {
        [0; 4]
    }
}

/// How `ours` differs from `theirs` (two `side`-pixel squares) once moved
/// by `(dx, dy)`, over every pixel either draws: the most a channel
/// differs, the mean of each channel's difference, how many pixels were
/// compared and how many of them are equal.
fn compare(
    ours: &[u8],
    theirs: &[u8],
    side: usize,
    dx: isize,
    dy: isize,
) -> (u8, f64, usize, usize) {
    let (mut worst, mut sum, mut compared, mut exact) = (0, 0u64, 0, 0);
    for y in -dy.abs()..side as isize + dy.abs() {
        for x in -dx.abs()..side as isize + dx.abs() {
            let (p, q) = (at(ours, side, x, y), at(theirs, side, x + dx, y + dy));
            if p[3] == 0 && q[3] == 0 {
                continue;
            }
            let diff = (0..4).map(|c| p[c].abs_diff(q[c])).max().unwrap();
            sum += (0..4).map(|c| p[c].abs_diff(q[c]) as u64).sum::<u64>();
            worst = worst.max(diff);
            compared += 1;
            exact += (diff == 0) as usize;
        }
    }
    (
        worst,
        sum as f64 / (compared.max(1) * 4) as f64,
        compared,
        exact,
    )
}

/// The emoji font here, and the file Core Text is to draw it from, or
/// `None` when it isn't Apple Color Emoji.
fn apple_color_emoji() -> Option<(Font, PathBuf)> {
    let Ok(font) = Font::from_family("emoji", FontStyle::NORMAL) else {
        eprintln!("skipping: no emoji font");
        return None;
    };
    let (Some(file), Some("Apple Color Emoji")) = (emoji_file(), font.family_name()) else {
        eprintln!("skipping: the emoji font is {:?}", font.family_name());
        return None;
    };
    Some((font, file))
}

/// Where the text's box's top goes for its baseline to be on a pixel's
/// edge (as the bitmaps' bottom is) near `size / 2` from the top: that
/// top, and the baseline.
fn on_a_pixel(font: &Font, size: f64) -> (f64, f64) {
    let base = (size / 2.0 + font.baseline(size)).round();
    (base - font.baseline(size), base)
}

/// Each of a few emoji drawn here at the size of each of the font's
/// bitmaps, on a transparent background, is the bitmap Core Text draws for
/// it from the same file: each channel, premultiplied as Core Graphics
/// keeps it, within one level. On macOS it is where Core Text puts it, on
/// the baseline as the `sbix` table says. In the iOS simulator, where the
/// file is the system's font, Core Text draws it as it draws the system's
/// Apple Color Emoji, lower and to the right (0.15 em, and from 29 points
/// half a point; see `an_emoji_in_a_line_of_text`); that is only reported.
#[test]
fn apple_color_emoji_draws_as_core_text_does() {
    let Some((font, file)) = apple_color_emoji() else {
        return;
    };
    let (mut compared, mut exact, mut offsets) = (0, 0, Vec::new());
    for size in [40usize, 64, 96, 160] {
        let side = size * 2;
        let pen = size as f64 / 2.0;
        let (top, base) = on_a_pixel(&font, size as f64);
        let Some(theirs_font) = file_font(&file, size as f64) else {
            eprintln!("skipping: Core Text didn't open {}", file.display());
            return;
        };
        // The last, a person walking facing right, is a `flip` of the one
        // facing left.
        for text in ["👍🏽", "🇯🇵", "👩🏽‍💻", "❤️", "1️⃣", "🚶\u{200D}➡️"]
        {
            let ours = stipple_draws(&font, text, size as f64, side, pen, top);
            let Some(theirs) = core_text_draws(&[(text, &theirs_font)], side, pen, base) else {
                eprintln!("skipping: Core Text didn't draw");
                return;
            };
            let (Some(a), Some(b)) = (ink(&ours, side), ink(&theirs, side)) else {
                panic!("{text} at {size} px: nothing drawn here or by Core Text");
            };
            // Ours moved onto Core Text's, everything either draws.
            let (dx, dy) = (b.0 as isize - a.0 as isize, b.1 as isize - a.1 as isize);
            if cfg!(target_os = "macos") {
                assert_eq!((dx, dy), (0, 0), "{text} at {size} px: placed elsewhere");
            }
            offsets.push((size, dx, dy));
            let (worst, _, n, same) = compare(&ours, &theirs, side, dx, dy);
            compared += n;
            exact += same;
            assert!(worst <= 1, "{text} at {size} px: a channel off by {worst}");
        }
    }
    eprintln!("{exact} of {compared} pixels exactly Core Text's");
    offsets.dedup();
    eprintln!("Core Text's (size, px right, px down) from ours: {offsets:?}");
}

/// Emoji that a strike lacks at the size they're drawn at (macOS 26's
/// Apple Color Emoji: 🇩🇴 and 🛞 at 20 ppem, the flags and ⛓️‍💥 at 40,
/// 🤽‍♂️ at 96; the iOS 27.1 simulator's: the flags at 40, 🤽‍♂️ at 96) are
/// drawn from another strike, as Core Text draws them: from the smallest
/// bigger strike that has them (64 for 🇮🇳 at 40, not 32, the nearer),
/// scaled to the size asked for. How much they cover is Core Text's within
/// a pixel, and so is where they are on macOS; the pixels differ as two
/// ways of resampling do (Core Graphics interpolates, this averages).
/// Below 24 points Core Text draws the system's emoji bigger, which in the
/// iOS simulator the file is, so 20 is compared on macOS only.
#[test]
fn a_strike_lacking_a_glyph_gives_way_to_a_bigger_one() {
    let Some((font, file)) = apple_color_emoji() else {
        return;
    };
    let sizes: &[usize] = if cfg!(target_os = "macos") {
        &[20, 40, 96]
    } else {
        &[40, 96]
    };
    let mut report = Vec::new();
    for &size in sizes {
        let side = size * 2;
        let pen = size as f64 / 2.0;
        let (top, base) = on_a_pixel(&font, size as f64);
        let Some(theirs_font) = file_font(&file, size as f64) else {
            eprintln!("skipping: Core Text didn't open {}", file.display());
            return;
        };
        for text in [
            "🇩🇴",
            "🛞",
            "🇮🇳",
            "🇨🇶",
            "⛓\u{FE0F}\u{200D}💥",
            "🤽\u{200D}♂\u{FE0F}",
        ] {
            let ours = stipple_draws(&font, text, size as f64, side, pen, top);
            let Some(theirs) = core_text_draws(&[(text, &theirs_font)], side, pen, base) else {
                eprintln!("skipping: Core Text didn't draw");
                return;
            };
            // Resampled two ways, the edges' pixels differ: the drawing's
            // size is how much of each row and column it covers, and where
            // it is is its middle, weighted by alpha.
            let (Some(a), Some(b)) = (extent(&ours, side), extent(&theirs, side)) else {
                panic!("{text} at {size} px: nothing drawn here or by Core Text");
            };
            assert!(
                (a.0 - b.0).abs() <= 1.0 && (a.1 - b.1).abs() <= 1.0,
                "{text} at {size} px: {:.1}×{:.1} here, {:.1}×{:.1} by Core Text",
                a.0,
                a.1,
                b.0,
                b.1
            );
            let (dx, dy) = ((b.2 - a.2).round() as isize, (b.3 - a.3).round() as isize);
            if cfg!(target_os = "macos") {
                assert_eq!((dx, dy), (0, 0), "{text} at {size} px: placed elsewhere");
            }
            let (worst, mean, n, same) = compare(&ours, &theirs, side, dx, dy);
            report.push(format!(
                "{text} at {size} px: {:.1}×{:.1} (Core Text {:.1}×{:.1}), {same} of {n} pixels equal, channels off by {mean:.2} on average, {worst} at most",
                a.0, a.1, b.0, b.1
            ));
        }
    }
    eprintln!("{}", report.join("\n"));
}

/// How Core Text draws the system's Apple Color Emoji at `size` points
/// (the font it falls back to for emoji, or opens by name; on macOS not the
/// same file opened by its path, which it draws as the `sbix` table says),
/// measured on macOS 26 and in the iOS 26.3 and 27.1 simulators (where the
/// file is the system's): how many times bigger than an em, and how many
/// pixels below the baseline the em's bottom is. A quarter bigger up to 16
/// points, an em from 24 (in between, the box grows half a pixel a point);
/// 1/4 em lower up to 16 points, 1/8 em from 24 (in between, it rises an
/// eighth of a pixel a point); 0.025 em lower still on iOS. No table of the
/// font says so (iOS's file has macOS's metrics): it is Core Text's.
fn core_text_emoji(size: f64) -> (f64, f64) {
    let (em, down) = if size <= 16.0 {
        (1.25 * size, size / 4.0)
    } else if size < 24.0 {
        (20.0 + (size - 16.0) / 2.0, 4.0 - (size - 16.0) / 8.0)
    } else {
        (size, size / 8.0)
    };
    let ios = if cfg!(target_os = "ios") {
        0.025 * size
    } else {
        0.0
    };
    (em / size, down + ios)
}

/// An emoji after an H in a line of the interface font, as Core Text draws
/// native text: it is the emoji drawn here at [`core_text_emoji`]'s size
/// (from the strike for that size, as Core Text takes it), moved down as
/// that says, to a pixel. Here an emoji is drawn as the font's `sbix` table
/// says, on the baseline and an em wide; nothing does what Core Text does
/// for the system's emoji. How much farther right than the H's advance
/// here Core Text puts it is reported. In the iOS simulator Core Text
/// doesn't fall back to the system's fonts under `simctl spawn`: the emoji
/// is given its file, which Core Text takes for the system's there.
#[test]
fn an_emoji_in_a_line_of_text() {
    let Some(font) = Font::system_default() else {
        eprintln!("skipping: no system font");
        return;
    };
    let file = emoji_file();
    let mut report = Vec::new();
    for size in [12usize, 13, 16, 17, 20, 24, 40, 64] {
        let side = size * 4;
        let pen = size as f64 / 2.0;
        let (_, base) = on_a_pixel(&font, size as f64);
        let (Some(ui), emoji) = (
            interface_font(size as f64),
            file.as_deref().and_then(|f| file_font(f, size as f64)),
        ) else {
            eprintln!("skipping: no interface font");
            return;
        };
        let runs: Vec<(&str, &Owned)> = match &emoji {
            Some(emoji) if cfg!(target_os = "ios") => vec![("H", &ui), ("👍", emoji)],
            _ => vec![("H👍", &ui)],
        };
        let (Some(line), Some(h)) = (
            core_text_draws(&runs, side, pen, base),
            core_text_draws(&[("H", &ui)], side, pen, base),
        ) else {
            eprintln!("skipping: Core Text didn't draw");
            return;
        };
        // Core Text's emoji: where its line differs from its H alone.
        let theirs = changed(&h, &line);
        // Ours at the size Core Text draws it, on the same baseline.
        let (k, down) = core_text_emoji(size as f64);
        let em = k * size as f64;
        let ours = stipple_draws(&font, "👍", em, side, pen, base - font.baseline(em));
        // Resampled two ways, the edges' pixels differ: a drawing's size is
        // how much of each row and column it covers, and where it is is its
        // middle, weighted by alpha.
        let (Some(a), Some(b)) = (extent(&ours, side), extent(&theirs, side)) else {
            panic!("{size} px: nothing drawn here or by Core Text");
        };
        assert!(
            (a.0 - b.0).abs() <= 1.0 && (a.1 - b.1).abs() <= 1.0,
            "{size} px: {:.1}×{:.1} by Core Text, {:.1}×{:.1} here at {em} px",
            b.0,
            b.1,
            a.0,
            a.1
        );
        let lower = b.3 - a.3;
        assert!(
            (lower - down).abs() <= 1.0,
            "{size} px: Core Text's emoji {lower:.1} px lower than ours at {em} px, not {down}"
        );
        let right = b.2 - a.2 - font.measure("H", size as f64).width;
        let (dx, dy) = ((b.2 - a.2).round() as isize, lower.round() as isize);
        let (worst, mean, n, same) = compare(&ours, &theirs, side, dx, dy);
        report.push(format!(
            "{size} px: drawn {em} px wide, {lower:.2} px lower ({down}), {right:.2} px right of the H's advance; \
             {same} of {n} pixels equal, channels off by {mean:.2} on average, {worst} at most"
        ));
    }
    eprintln!("{}", report.join("\n"));
}
