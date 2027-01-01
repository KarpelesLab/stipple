//! Color glyphs (`COLR`/`CPAL`, `sbix`) and the default OpenType features,
//! with fonts built here from the TrueType font of `cff_tests`: glyph 1 a
//! square, glyph 2 an arch, mapped from two characters.

use super::cff_tests::ttf_with;
use crate::geometry::{Point, ScaleFactor, Size, Vec2};
use crate::render::color_glyph::{composite_px, premultiplied};
use crate::render::{
    Color, Font, Pixmap, Scene, SoftwareRenderer, TextDirection, TextLayout, TextOutline,
    TextPaint, TextShadow,
};
use oxideav_ttf::CompositeMode;

fn be16(v: impl Into<i32>) -> [u8; 2] {
    (v.into() as u16).to_be_bytes()
}

fn words(ws: &[i32]) -> Vec<u8> {
    ws.iter().flat_map(|&w| be16(w)).collect()
}

const RED: [u8; 4] = [255, 0, 0, 255];

/// `COLR` version 0 making glyph 1 the square in red under the arch in
/// the text's color, and its one-palette `CPAL`.
fn colr_v0() -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let mut colr = words(&[0, 1]); // version, one base glyph
    colr.extend_from_slice(&14u32.to_be_bytes()); // base records
    colr.extend_from_slice(&20u32.to_be_bytes()); // layer records
    colr.extend_from_slice(&be16(2));
    colr.extend(words(&[1, 0, 2])); // glyph 1: layers 0..2
    colr.extend(words(&[1, 0, 2, 0xFFFF])); // square in red, arch in fg
    let mut cpal = words(&[0, 1, 1, 1]); // v0, 1 entry, 1 palette, 1 color
    cpal.extend_from_slice(&14u32.to_be_bytes());
    cpal.extend(words(&[0]));
    cpal.extend_from_slice(&[RED[2], RED[1], RED[0], RED[3]]); // BGRA
    vec![(b"COLR", colr), (b"CPAL", cpal)]
}

/// An `sbix` table with one strike at 10 ppem holding a 10×10 green PNG
/// for glyph 2, its bottom-left corner on the pen.
fn sbix() -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let png = oxideav_png::encode_rgba8(10, 10, &[0, 200, 0, 255].repeat(100), &Default::default())
        .unwrap();
    sbix_of(b"png ", &png)
}

/// An `sbix` table with one strike at 10 ppem holding `bitmap` of type
/// `kind` for glyph 2, its bottom-left corner on the pen.
fn sbix_of(kind: &[u8; 4], bitmap: &[u8]) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    sbix_strike([None, None, Some((kind, bitmap))])
}

/// An `sbix` table with one strike at 10 ppem holding, for glyphs 0 to 2,
/// the bitmap of each type and data given, its bottom-left corner on the
/// pen.
fn sbix_strike(glyphs: SbixGlyphs) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    sbix_strikes(&[(10, glyphs)])
}

/// Glyphs 0 to 2's bitmaps in a strike: each one's type and data, or
/// nothing.
type SbixGlyphs<'a> = [Option<(&'a [u8; 4], &'a [u8])>; 3];

/// An `sbix` table with a strike at each ppem given holding, for glyphs 0
/// to 2, the bitmap of each type and data given, its bottom-left corner on
/// the pen.
fn sbix_strikes(strikes: &[(i32, SbixGlyphs)]) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    let mut table = words(&[1, 1]); // version, flags
    table.extend_from_slice(&(strikes.len() as u32).to_be_bytes());
    let mut body = Vec::new();
    for (ppem, glyphs) in strikes {
        table.extend_from_slice(&((8 + 4 * strikes.len() + body.len()) as u32).to_be_bytes());
        // Strike: ppem, ppi, then 4 offsets (3 glyphs + end) from its start.
        let head = 4 + 4 * 4;
        let mut data = Vec::new();
        let mut strike = words(&[*ppem, 72]);
        for glyph in glyphs.iter().map(Some).chain([None]) {
            strike.extend_from_slice(&((head + data.len()) as u32).to_be_bytes());
            if let Some(Some((kind, bitmap))) = glyph {
                data.extend(words(&[0, 0])); // origin offsets
                data.extend_from_slice(*kind);
                data.extend_from_slice(bitmap);
            }
        }
        body.extend(strike);
        body.extend(data);
    }
    table.extend(body);
    vec![(b"sbix", table)]
}

fn render(font: &Font, text: &str, color: Color, scale: f64) -> (Pixmap, f64) {
    let mut scene = Scene::new(Size::new(120.0, 120.0));
    scene.set_scale(scale);
    scene.fill_text(
        text,
        Point::new(0.0, 0.0),
        &TextPaint::new(font, 100.0, color),
    );
    let px = SoftwareRenderer::new()
        .background(Color::WHITE)
        .render(scene, ScaleFactor::new(scale));
    (px, font.baseline(100.0))
}

fn near(p: Option<[u8; 4]>, want: [u8; 3]) -> bool {
    p.is_some_and(|p| (0..3).all(|i| (p[i] as i32 - want[i] as i32).abs() < 40))
}

/// COLR v0 layers draw in their palette colors, and the foreground layer
/// in the text's color, whatever color the text is.
#[test]
fn colr_layers_draw_in_their_colors() {
    let font = Font::from_bytes(ttf_with("Colr Test", ['X', 'Y'], colr_v0())).unwrap();
    for (color, rgb) in [
        (Color::rgb(0, 0, 255), [0, 0, 255]),
        (Color::rgb(0, 160, 0), [0, 160, 0]),
    ] {
        let (px, base) = render(&font, "X", color, 1.0);
        // The square's top left corner, above the arch: red.
        assert!(
            near(px.pixel(15, (base - 65.0) as u32), [255, 0, 0]),
            "square {:?}",
            px.pixel(15, (base - 65.0) as u32)
        );
        // Inside the arch: the text's color.
        assert!(
            near(px.pixel(40, (base - 10.0) as u32), rgb),
            "arch {:?}",
            px.pixel(40, (base - 10.0) as u32)
        );
    }
    // Glyph 2 isn't a color glyph: an outline in the text's color.
    let (px, base) = render(&font, "Y", Color::rgb(0, 0, 255), 1.0);
    assert!(near(px.pixel(40, (base - 10.0) as u32), [0, 0, 255]));
}

/// `COLR` version 1 giving glyph 1 the paint graph `paints` (its tables'
/// bytes, the root first, each child at an offset from its parent's
/// start), with the clip box `clip` (font units) when given, and a `CPAL`
/// of red (entry 0), blue (1), and orange (2) and sky blue (3), whose
/// channels the blend modes tell apart (see [`ORANGE`], [`SKY`]).
fn colr_v1(paints: &[&[u8]], clip: Option<[i32; 4]>) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    const LIST: u32 = 34; // the BaseGlyphList, after the header
    let mut list = 1u32.to_be_bytes().to_vec(); // one record: glyph 1,
    list.extend(be16(1));
    list.extend(10u32.to_be_bytes()); // its paint right after it
    list.extend(paints.concat());
    let clip_list = if clip.is_some() {
        LIST + list.len() as u32
    } else {
        0
    };
    let mut colr = words(&[1, 0, 0, 0, 0, 0, 0]); // v1, no v0 records or layers
    for offset in [LIST, 0, clip_list, 0, 0] {
        colr.extend(offset.to_be_bytes()); // no LayerList, VarIndexMap, store
    }
    colr.extend(list);
    if let Some(b) = clip {
        colr.push(1); // ClipList format 1, one clip: glyph 1 to 1,
        colr.extend(1u32.to_be_bytes());
        colr.extend(words(&[1, 1]));
        colr.extend([0, 0, 12]); // its box after the list,
        colr.push(1); // format 1
        colr.extend(words(&b));
    }
    let mut cpal = words(&[0, 4, 1, 4]); // v0, 4 entries, 1 palette, 4 colors
    cpal.extend_from_slice(&14u32.to_be_bytes());
    cpal.extend(words(&[0]));
    cpal.extend_from_slice(&[0, 0, 255, 255]); // red, BGRA
    cpal.extend_from_slice(&[255, 0, 0, 255]); // blue
    for [r, g, b] in [ORANGE, SKY] {
        cpal.extend_from_slice(&[b, g, r, 255]);
    }
    vec![(b"COLR", colr), (b"CPAL", cpal)]
}

/// `PaintSolid`s: palette entries 0 and 1, opaque, and 1 at half alpha.
const RED_FILL: &[u8] = &[2, 0, 0, 0x40, 0];
const BLUE_FILL: &[u8] = &[2, 0, 1, 0x40, 0];
const HALF_BLUE_FILL: &[u8] = &[2, 0, 1, 0x20, 0];

/// `PaintGlyph`: `glyph`'s outline, filled by the paint right after it.
fn paint_glyph(glyph: u8) -> [u8; 6] {
    [10, 0, 0, 6, 0, glyph]
}

/// `PaintComposite` in `mode` of the paints `source` and `backdrop`
/// bytes after its start.
fn composite(mode: u8, source: u8, backdrop: u8) -> [u8; 8] {
    [32, 0, 0, source, mode, 0, 0, backdrop]
}

/// Palette entries 2 and 3: (0.8, 0.4, 0.2) and (0.2, 0.6, 1.0).
const ORANGE: [u8; 3] = [204, 102, 51];
const SKY: [u8; 3] = [51, 153, 255];

/// Composite modes.
const SRC_IN: u8 = 5;
const DEST_IN: u8 = 6;
const SOFT_LIGHT: u8 = 20;

/// Every composite mode, by its number in the font.
const MODES: [(u8, CompositeMode); 28] = {
    use CompositeMode::*;
    [
        (0, Clear),
        (1, Src),
        (2, Dest),
        (3, SrcOver),
        (4, DestOver),
        (5, SrcIn),
        (6, DestIn),
        (7, SrcOut),
        (8, DestOut),
        (9, SrcAtop),
        (10, DestAtop),
        (11, Xor),
        (12, Plus),
        (13, Screen),
        (14, Overlay),
        (15, Darken),
        (16, Lighten),
        (17, ColorDodge),
        (18, ColorBurn),
        (19, HardLight),
        (20, SoftLight),
        (21, Difference),
        (22, Exclusion),
        (23, Multiply),
        (24, HslHue),
        (25, HslSaturation),
        (26, HslColor),
        (27, HslLuminosity),
    ]
};

/// Each composite mode combines its sides as the W3C's Compositing and
/// Blending has it (`render::color_glyph`'s unit tests check the formulas
/// by hand), each drawn into a layer of its own: a sky-blue square at 0.4
/// moved 300 units right (`PaintTranslate`), the source, over an orange
/// one at 0.75, the backdrop. Where the backdrop is alone, where they
/// overlap and where the source is alone, each pixel is the formula's,
/// drawn over the white page, at 1x and 2x; nothing is drawn beside them.
///
/// `SrcIn` and `DestIn` keep a side inside a square of one alpha with a
/// clip and an opacity; each side also drawn through a `Src` composite of
/// itself, which hides that, they are drawn in layers like the others,
/// to the same pixels.
#[test]
fn each_composite_mode_combines_its_layers_as_the_spec_says() {
    let sky = [&[14, 0, 0, 8][..], &be16(300), &be16(0), &paint_glyph(1)].concat();
    let sky = [sky, vec![2, 0, 3, 0x19, 0x9A]].concat(); // at 0.4, 19 bytes
    let orange = [&paint_glyph(1)[..], &[2, 0, 2, 0x30, 0]].concat(); // at 0.75
    let plain = |mode: u8| [composite(mode, 8, 27).to_vec(), sky.clone(), orange.clone()];
    // Each side the source of a `Src` composite (whose backdrop is the
    // same paint).
    let hidden = |mode: u8| {
        let src = |at: &[u8]| [composite(1, 8, 8).to_vec(), at.to_vec()].concat();
        [composite(mode, 8, 35).to_vec(), src(&sky), src(&orange)]
    };
    let s = premultiplied([SKY[0], SKY[1], SKY[2], 102]);
    let b = premultiplied([ORANGE[0], ORANGE[1], ORANGE[2], 191]);
    let ins = MODES.iter().filter(|m| [SRC_IN, DEST_IN].contains(&m.0));
    let cases = MODES
        .iter()
        .map(|m| (m, plain(m.0)))
        .chain(ins.map(|m| (m, hidden(m.0))));
    for (&(_, mode), paints) in cases {
        let paints: Vec<&[u8]> = paints.iter().map(Vec::as_slice).collect();
        let font =
            Font::from_bytes(ttf_with("Colr Mode", ['X', 'Y'], colr_v1(&paints, None))).unwrap();
        for scale in [1.0, 2.0] {
            let (px, base) = render(&font, "X", Color::BLACK, scale);
            let at = |x: f64| px.pixel((x * scale) as u32, ((base - 35.0) * scale) as u32);
            // The backdrop is 10..70 px across, the source 40..100.
            for (x, s, b) in [(25.0, [0.0; 4], b), (55.0, s, b), (85.0, s, [0.0; 4])] {
                let o = composite_px(mode, s, b);
                // Over white.
                let want: [u8; 3] =
                    std::array::from_fn(|i| ((o[i] + 1.0 - o[3]) * 255.0).round() as u8);
                let got = at(x).unwrap();
                assert!(
                    (0..3).all(|i| (got[i] as i32 - want[i] as i32).abs() <= 3),
                    "{mode:?} at {x} ({scale}x): {got:?}, not {want:?}"
                );
            }
            for x in [5.0, 110.0] {
                assert!(near(at(x), [255, 255, 255]), "{mode:?} at {x}: {:?}", at(x));
            }
        }
    }
}

/// A composite's layers are drawn in the pixels the glyph is drawn into:
/// the source alone through layers (`Xor` with a transparent backdrop)
/// draws the pixels it draws as vectors (`Src`), edges and all, at 1x and
/// 2x.
#[test]
fn a_composite_lands_on_the_pixels_its_vectors_would() {
    let sky = [&[14, 0, 0, 8][..], &be16(300), &be16(0), &paint_glyph(1)].concat();
    let sky = [sky, vec![2, 0, 3, 0x19, 0x9A]].concat();
    let font_for = |mode: u8| {
        let paints = [&composite(mode, 8, 27)[..], &sky, &[2, 0, 2, 0, 0]];
        Font::from_bytes(ttf_with("Colr Land", ['X', 'Y'], colr_v1(&paints, None))).unwrap()
    };
    let (vectors, layers) = (font_for(1), font_for(11));
    for scale in [1.0, 2.0] {
        let (a, _) = render(&vectors, "X", Color::BLACK, scale);
        let (b, _) = render(&layers, "X", Color::BLACK, scale);
        let worst = a
            .as_bytes()
            .iter()
            .zip(b.as_bytes())
            .map(|(x, y)| (*x as i32 - *y as i32).abs())
            .max();
        assert!(worst <= Some(3), "{scale}x: {worst:?} levels apart");
    }
}

/// A color glyph's paint kept inside another (`SrcIn`, `DestIn`) is
/// clipped to the other's outline: a red fill kept inside the arch is red
/// inside the arch and nowhere else, not the whole plane.
#[test]
fn a_paint_kept_inside_another_is_clipped_to_its_outline() {
    let arch_in_blue = [&paint_glyph(2)[..], BLUE_FILL].concat();
    for paints in [
        // The red fill inside the arch, then the arch inside the red fill.
        [&composite(SRC_IN, 8, 13)[..], RED_FILL, &arch_in_blue],
        [&composite(DEST_IN, 8, 19)[..], &arch_in_blue, RED_FILL],
    ] {
        let tables = colr_v1(&paints, None);
        let font = Font::from_bytes(ttf_with("Colr In", ['X', 'Y'], tables)).unwrap();
        let (px, base) = render(&font, "X", Color::BLACK, 1.0);
        let at = |x: f64, y: f64| px.pixel(x as u32, (base - y) as u32);
        // Inside the arch (its top 30 px over the baseline): red.
        assert!(near(at(40.0, 10.0), [255, 0, 0]), "{:?}", at(40.0, 10.0));
        // Over it, beside it and past the glyph: nothing.
        for (x, y) in [(40.0, 50.0), (5.0, 10.0), (100.0, 10.0)] {
            assert!(near(at(x, y), [255, 255, 255]), "({x}, {y}) {:?}", at(x, y));
        }
    }
}

/// A color glyph is clipped to its clip box: a fill reaching the whole
/// plane fills the box.
#[test]
fn a_color_glyph_is_clipped_to_its_clip_box() {
    let tables = colr_v1(&[RED_FILL], Some([100, 0, 700, 700]));
    let font = Font::from_bytes(ttf_with("Colr Clip", ['X', 'Y'], tables)).unwrap();
    let (px, base) = render(&font, "X", Color::BLACK, 1.0);
    let at = |x: f64, y: f64| px.pixel(x as u32, (base - y) as u32);
    assert!(near(at(40.0, 30.0), [255, 0, 0]), "{:?}", at(40.0, 30.0));
    for (x, y) in [(5.0, 30.0), (75.0, 30.0), (40.0, 75.0), (40.0, -5.0)] {
        assert!(near(at(x, y), [255, 255, 255]), "({x}, {y}) {:?}", at(x, y));
    }
}

/// Noto Color Emoji's COLR flags (England's, Scotland's, Wales's, in
/// Android 13's and later): a half-transparent shading kept inside the
/// flag, soft-lit onto it. The flag shows as its own colors (soft light
/// changes no channel at 0 or 1, and pure red has only those), not under a
/// wash of the shading, and nothing outside it.
#[test]
fn a_flag_soft_lit_by_its_shading_keeps_its_colors() {
    let square_in_red = [&paint_glyph(1)[..], RED_FILL].concat();
    let paints = [
        &composite(SOFT_LIGHT, 8, 32)[..],
        &composite(SRC_IN, 8, 13),
        HALF_BLUE_FILL,
        &square_in_red,
        &square_in_red,
    ];
    let font = Font::from_bytes(ttf_with("Colr Flag", ['X', 'Y'], colr_v1(&paints, None))).unwrap();
    let (px, base) = render(&font, "X", Color::BLACK, 1.0);
    let at = |x: f64, y: f64| px.pixel(x as u32, (base - y) as u32);
    assert!(near(at(40.0, 35.0), [255, 0, 0]), "{:?}", at(40.0, 35.0));
    for (x, y) in [(5.0, 35.0), (100.0, 35.0), (40.0, 80.0)] {
        assert!(near(at(x, y), [255, 255, 255]), "({x}, {y}) {:?}", at(x, y));
    }
}

/// A `PaintSweepGradient` (format 8; with `var`, `PaintVarSweepGradient`,
/// format 9, varying nothing) around (400, 350), the square's middle, from
/// `start` to `end` degrees counter-clockwise, red (entry 0) at its color
/// line's 0 and blue (1) at its 1, extended by `extend` (0 pad, 1 repeat, 2
/// reflect). The angles go in as a font has them: F2DOT14, 180° each, less
/// one (OpenType 1.9.1's bias).
fn sweep(var: bool, start: f64, end: f64, extend: u8) -> Vec<u8> {
    let angle = |degrees: f64| be16(((degrees / 180.0 - 1.0) * 16384.0).round() as i32);
    let no_variation = u32::MAX.to_be_bytes();
    // The color line right after the paint (12 bytes, 16 with its
    // varIndexBase).
    let mut p = vec![if var { 9 } else { 8 }, 0, 0, if var { 16 } else { 12 }];
    p.extend(be16(400));
    p.extend(be16(350));
    p.extend(angle(start));
    p.extend(angle(end));
    if var {
        p.extend(no_variation);
    }
    p.push(extend);
    p.extend(be16(2));
    for (offset, entry) in [(0, 0), (16384, 1)] {
        p.extend(be16(offset));
        p.extend(be16(entry));
        p.extend(be16(16384)); // opaque
        if var {
            p.extend(no_variation);
        }
    }
    p
}

/// A font whose glyph 1 is the square filled with the sweep `sweep`.
fn swept_square(sweep: &[u8]) -> Font {
    let paints = [&paint_glyph(1)[..], sweep].concat();
    Font::from_bytes(ttf_with(
        "Colr Sweep",
        ['X', 'Y'],
        colr_v1(&[&paints], None),
    ))
    .unwrap()
}

/// Red mixed with blue, `k` of the way.
fn red_blue(k: f64) -> [u8; 3] {
    let c = |v: f64| v.round() as u8;
    [c(255.0 * (1.0 - k)), 0, c(255.0 * k)]
}

/// Whether `p` is `want`, each channel within `tolerance`.
fn close(p: Option<[u8; 4]>, want: [u8; 3], tolerance: i32) -> bool {
    p.is_some_and(|p| (0..3).all(|i| (p[i] as i32 - want[i] as i32).abs() <= tolerance))
}

/// The pixel `radius` px from the square's middle (40 px across, 35 over
/// the baseline), `degrees` counter-clockwise from the right (up the
/// screen is up the glyph's grid).
fn around(px: &Pixmap, base: f64, scale: f64, degrees: f64, radius: f64) -> Option<[u8; 4]> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (x, y) = (40.0 + radius * cos, base - 35.0 - radius * sin);
    px.pixel((x * scale) as u32, (y * scale) as u32)
}

/// A sweep gradient colors each ray from its center by its angle,
/// counter-clockwise on the glyph's y-up grid (counter-clockwise on screen
/// too): a full turn from the right, red to blue, is an eighth of the way
/// at 45° (up and to the right), and so on round. The variable form draws
/// as the plain one; both are clipped to the square they fill, at 1x and
/// 2x.
#[test]
fn a_sweep_gradient_colors_each_ray_by_its_angle() {
    for var in [false, true] {
        let font = swept_square(&sweep(var, 0.0, 360.0, 0));
        for scale in [1.0, 2.0] {
            let (px, base) = render(&font, "X", Color::BLACK, scale);
            for degrees in [45.0, 100.0, 135.0, 225.0, 260.0, 315.0] {
                let p = around(&px, base, scale, degrees, 22.0);
                let want = red_blue(degrees / 360.0);
                assert!(
                    close(p, want, 12),
                    "{degrees}° (format {}) at {scale}x: {p:?}, not {want:?}",
                    if var { 9 } else { 8 }
                );
            }
            // Outside the square: nothing.
            let at = |x: f64, y: f64| px.pixel((x * scale) as u32, ((base - y) * scale) as u32);
            for (x, y) in [(5.0, 35.0), (80.0, 35.0), (40.0, 80.0)] {
                assert!(
                    near(at(x, y), [255, 255, 255]),
                    "({x}, {y}): {:?}",
                    at(x, y)
                );
            }
        }
    }
}

/// Past its color line a sweep's colors are padded, repeated or
/// reflected: a quarter turn from 0° to 90°, at 112.5° (1.25 of the way)
/// blue, a quarter from red to blue again, or three quarters; at 45°
/// halfway in each.
#[test]
fn a_sweep_gradient_extends_past_its_line() {
    for (extend, want) in [(0, red_blue(1.0)), (1, red_blue(0.25)), (2, red_blue(0.75))] {
        let font = swept_square(&sweep(false, 0.0, 90.0, extend));
        let (px, base) = render(&font, "X", Color::BLACK, 1.0);
        let p = around(&px, base, 1.0, 112.5, 22.0);
        assert!(close(p, want, 12), "extend {extend}: {p:?}, not {want:?}");
        let p = around(&px, base, 1.0, 45.0, 22.0);
        assert!(close(p, red_blue(0.5), 12), "extend {extend} at 45°: {p:?}");
    }
    // Both ends on one ray (90°), repeated: nothing drawn.
    let font = swept_square(&sweep(false, 90.0, 90.0, 1));
    let (px, base) = render(&font, "X", Color::BLACK, 1.0);
    for degrees in [45.0, 135.0] {
        let p = around(&px, base, 1.0, degrees, 22.0);
        assert!(near(p, [255, 255, 255]), "{degrees}°: {p:?}");
    }
}

/// Only `pass` (an outline or a shadow, no fill) of "X" in `font` at 100
/// px, at `scale`, over white; and the baseline.
fn render_pass(
    font: &Font,
    scale: f64,
    pass: impl Fn(&mut Scene, &TextLayout<'_>),
) -> (Pixmap, f64) {
    let mut scene = Scene::new(Size::new(120.0, 120.0));
    scene.set_scale(scale);
    let layout = font.layout("X", 100.0, TextDirection::Auto, None);
    pass(&mut scene, &layout);
    let px = SoftwareRenderer::new()
        .background(Color::WHITE)
        .render(scene, ScaleFactor::new(scale));
    (px, font.baseline(100.0))
}

/// A color glyph built of composites (drawn as an image of their layers
/// combined) or filled with a sweep (an image too, clipped to the
/// outline) gets a shadow and an outline of its shape: where any of its
/// layers inks, in the pass's color, not in the glyph's own colors; an
/// outline grown by its width all round, at 1x and 2x. Here a red square
/// moved 300 units right multiplied onto a blue one: both squares and
/// where they overlap, 10 to 100 px across and up to 70 over the baseline.
#[test]
fn a_composite_glyphs_outline_and_shadow_take_its_layers_shape() {
    const MULTIPLY: u8 = 23;
    let red = [
        &[14, 0, 0, 8][..],
        &be16(300),
        &be16(0),
        &paint_glyph(1),
        RED_FILL,
    ]
    .concat();
    let blue = [&paint_glyph(1)[..], BLUE_FILL].concat();
    let paints = [&composite(MULTIPLY, 8, 27)[..], &red, &blue];
    let composite =
        Font::from_bytes(ttf_with("Colr Shadow", ['X', 'Y'], colr_v1(&paints, None))).unwrap();
    let green = Color::rgb(0, 160, 0);
    let shadow = TextShadow::new(Vec2::new(0.0, 0.0), green);
    let outline = TextOutline::new(4.0, green);
    for scale in [1.0, 2.0] {
        // The shadow: the composite's shape, all of it green.
        let (px, base) = render_pass(&composite, scale, |s, l| {
            s.shadow_layout(l, Point::new(0.0, 0.0), &shadow)
        });
        let at =
            |px: &Pixmap, x: f64, y: f64| px.pixel((x * scale) as u32, ((base - y) * scale) as u32);
        for x in [15.0, 55.0, 95.0] {
            let p = at(&px, x, 35.0);
            assert!(close(p, [0, 160, 0], 6), "shadow at {x} ({scale}x): {p:?}");
        }
        for (x, y) in [(5.0, 35.0), (105.0, 35.0), (55.0, 75.0)] {
            let p = at(&px, x, y);
            assert!(
                close(p, [255, 255, 255], 6),
                "no shadow at ({x}, {y}) ({scale}x): {p:?}"
            );
        }
        // The outline: that shape, 4 px wider all round.
        let (px, _) = render_pass(&composite, scale, |s, l| {
            s.outline_layout(l, Point::new(0.0, 0.0), &outline)
        });
        for (x, y) in [
            (55.0, 35.0),
            (8.0, 35.0),
            (102.0, 35.0),
            (55.0, 72.0),
            (12.0, 72.0),
        ] {
            let p = at(&px, x, y);
            assert!(
                close(p, [0, 160, 0], 6),
                "outline at ({x}, {y}) ({scale}x): {p:?}"
            );
        }
        for (x, y) in [(3.0, 35.0), (107.0, 35.0), (55.0, 77.0)] {
            let p = at(&px, x, y);
            assert!(
                close(p, [255, 255, 255], 6),
                "no outline at ({x}, {y}) ({scale}x): {p:?}"
            );
        }
    }
    // A sweep in the square: its shadow is the square, green.
    let swept = swept_square(&sweep(false, 0.0, 360.0, 0));
    let (px, base) = render_pass(&swept, 1.0, |s, l| {
        s.shadow_layout(l, Point::new(0.0, 0.0), &shadow)
    });
    for degrees in [45.0, 135.0, 225.0, 315.0] {
        let p = around(&px, base, 1.0, degrees, 22.0);
        assert!(
            close(p, [0, 160, 0], 6),
            "sweep's shadow at {degrees}°: {p:?}"
        );
    }
    let p = px.pixel(80, (base - 35.0) as u32);
    assert!(close(p, [255, 255, 255], 6), "beside the square: {p:?}");
}

/// An sbix bitmap fills its box (strike pixels scaled to the text size),
/// at 1x and 2x.
#[test]
fn sbix_bitmaps_fill_their_box() {
    let font = Font::from_bytes(ttf_with("Sbix Test", ['X', 'Y'], sbix())).unwrap();
    for scale in [1.0, 2.0] {
        let (px, base) = render(&font, "Y", Color::BLACK, scale);
        let at = |x: f64, y: f64| px.pixel((x * scale) as u32, (y * scale) as u32);
        assert!(
            near(at(50.0, base - 50.0), [0, 200, 0]),
            "{:?}",
            at(50.0, base - 50.0)
        );
        assert!(near(at(5.0, base - 50.0), [0, 200, 0]));
        // Nothing above the bitmap's top (100 px over the baseline).
        if base > 101.0 {
            assert!(near(at(50.0, base - 101.0), [255, 255, 255]));
        }
    }
    // Glyph 1 has no bitmap: the square outline.
    let (px, base) = render(&font, "X", Color::rgb(0, 0, 255), 1.0);
    assert!(near(px.pixel(15, (base - 65.0) as u32), [0, 0, 255]));
}

/// A bitmap from another strike than the one for the size (which lacks
/// the glyph) is scaled from its own strike's size: it fills the em box
/// still, at 1x and 2x.
#[test]
fn a_bitmap_from_another_strike_fills_its_box() {
    let png = oxideav_png::encode_rgba8(20, 20, &[0, 200, 0, 255].repeat(400), &Default::default())
        .unwrap();
    // 100 px text takes the 200 ppem strike, which lacks glyph 2.
    let x = oxideav_png::encode_rgba8(1, 1, &[200, 0, 0, 255], &Default::default()).unwrap();
    let tables = sbix_strikes(&[
        (200, [None, Some((b"png ", &x)), None]),
        (20, [None, None, Some((b"png ", &png))]),
    ]);
    let font = Font::from_bytes(ttf_with("Strike Test", ['X', 'Y'], tables)).unwrap();
    for scale in [1.0, 2.0] {
        let (px, base) = render(&font, "Y", Color::BLACK, scale);
        let at = |x: f64, y: f64| px.pixel((x * scale) as u32, (y * scale) as u32);
        for (x, y) in [(50.0, 50.0), (5.0, 95.0), (95.0, 5.0)] {
            let p = at(x, base - y);
            assert!(near(p, [0, 200, 0]), "({x}, {y}) at {scale}x: {p:?}");
        }
        if base > 101.0 {
            assert!(near(at(50.0, base - 101.0), [255, 255, 255]));
        }
    }
}

/// An `emjc` bitmap (iOS's Apple Color Emoji keeps all its emoji so)
/// draws as a PNG one does, the right way up.
#[test]
fn emjc_bitmaps_fill_their_box() {
    // Green, its bottom row red, each row's filter another.
    let mut rgba = [0, 200, 0, 255].repeat(100);
    rgba[360..].copy_from_slice(&[200, 0, 0, 255].repeat(10));
    let emjc = crate::render::color_glyph::emjc::encode(10, 10, &rgba, |y| (y % 5) as u8);
    let tables = sbix_of(b"emjc", &emjc);
    let font = Font::from_bytes(ttf_with("Emjc Test", ['X', 'Y'], tables)).unwrap();
    for scale in [1.0, 2.0] {
        let (px, base) = render(&font, "Y", Color::BLACK, scale);
        let at = |x: f64, y: f64| px.pixel((x * scale) as u32, (y * scale) as u32);
        for (y, rgb) in [(50.0, [0, 200, 0]), (5.0, [200, 0, 0]), (15.0, [0, 200, 0])] {
            let p = at(50.0, base - y);
            assert!(near(p, rgb), "{y} px over the baseline at {scale}x: {p:?}");
        }
    }
}

/// A `flip` bitmap (Apple Color Emoji's people facing right) is another
/// glyph's, mirrored.
#[test]
fn flipped_bitmaps_are_mirrored() {
    // Glyph 2 red on the left and green on the right; glyph 1 its flip.
    let rgba: Vec<u8> = (0..100)
        .flat_map(|i| match i % 10 < 5 {
            true => [200, 0, 0, 255],
            false => [0, 200, 0, 255],
        })
        .collect();
    let png = oxideav_png::encode_rgba8(10, 10, &rgba, &Default::default()).unwrap();
    let flip = be16(2);
    let tables = sbix_strike([None, Some((b"flip", &flip)), Some((b"png ", &png))]);
    let font = Font::from_bytes(ttf_with("Flip Test", ['X', 'Y'], tables)).unwrap();
    let (red, green) = ([200, 0, 0], [0, 200, 0]);
    for (text, left, right) in [("Y", red, green), ("X", green, red)] {
        let (px, base) = render(&font, text, Color::BLACK, 1.0);
        let y = (base - 50.0) as u32;
        assert!(near(px.pixel(25, y), left), "{text}: {:?}", px.pixel(25, y));
        assert!(
            near(px.pixel(75, y), right),
            "{text}: {:?}",
            px.pixel(75, y)
        );
    }
}

/// A `GSUB` with a `dlig` ligature (glyphs 1 2 → 2) and a `liga` one
/// (2 1 → 1), under `DFLT`.
fn gsub() -> Vec<(&'static [u8; 4], Vec<u8>)> {
    gsub_with(b"dlig", [1, 2, 2], [2, 1, 1])
}

/// A `GSUB` with lookup 0 (`first` feature) and lookup 1 (`liga`), each a
/// ligature `[first glyph, second glyph, ligature]`, under `DFLT`.
fn gsub_with(first: &[u8; 4], l0: [i32; 3], l1: [i32; 3]) -> Vec<(&'static [u8; 4], Vec<u8>)> {
    // One LigatureSubst format 1 lookup: `first second` → `out`.
    let lookup = |first: i32, second: i32, out: i32| {
        // Lookup header (8), subtable at 8: format, coverage at 8,
        // 1 set at 14; coverage (6 bytes) at 8; set at 14: 1 ligature at 4;
        // ligature: glyph, 2 components, the second.
        let mut l = words(&[4, 0, 1, 8]);
        l.extend(words(&[1, 8, 1, 14]));
        l.extend(words(&[1, 1, first]));
        l.extend(words(&[1, 4]));
        l.extend(words(&[out, 2, second]));
        l
    };
    let (dlig, liga) = (lookup(l0[0], l0[1], l0[2]), lookup(l1[0], l1[1], l1[2]));
    // ScriptList: DFLT → default LangSys with features 0 and 1.
    let mut scripts = words(&[1]);
    scripts.extend_from_slice(b"DFLT");
    scripts.extend(words(&[8, 4, 0, 0, 0xFFFF, 2, 0, 1]));
    // FeatureList: dlig → lookup 0, liga → lookup 1.
    let mut features = words(&[2]);
    features.extend_from_slice(first);
    features.extend(words(&[14]));
    features.extend_from_slice(b"liga");
    features.extend(words(&[20]));
    features.extend(words(&[0, 1, 0, 0, 1, 1]));
    // LookupList.
    let mut lookups = words(&[2, 6, 6 + dlig.len() as i32]);
    lookups.extend(dlig);
    lookups.extend(liga);
    let s = 10;
    let f = s + scripts.len();
    let l = f + features.len();
    let mut table = words(&[1, 0, s as i32, f as i32, l as i32]);
    table.extend(scripts);
    table.extend(features);
    table.extend(lookups);
    vec![(b"GSUB", table)]
}

/// Ligatures of the default features form; discretionary ones don't.
#[test]
fn only_default_ligatures_form() {
    let font = Font::from_bytes(ttf_with("Liga Test", ['X', 'Y'], gsub())).unwrap();
    let ids = |s: &str| -> Vec<u16> { font.shaped(s, 16.0).iter().map(|g| g.glyph_id).collect() };
    // Prove the font really has the discretionary ligature by opting in.
    let discretionary = font
        .chain()
        .shape_with_features("XY", 16.0, &[*b"dlig"])
        .unwrap();
    assert_eq!(discretionary.len(), 1, "the font's dlig is read");
    assert_eq!(ids("YX"), [1], "liga applies");
    assert_eq!(ids("XY"), [1, 2], "dlig doesn't");
    assert_eq!(
        ids("XYX"),
        [1, 1],
        "liga after a glyph dlig would have taken"
    );
}

/// Ligature lookups apply one after the other over the whole run: the
/// second sees the first's ligatures (X Y → Y, then Y Y → X).
#[test]
fn ligature_lookups_apply_in_turn() {
    let font = Font::from_bytes(ttf_with(
        "Lookup Order",
        ['X', 'Y'],
        gsub_with(b"liga", [1, 2, 2], [2, 2, 1]),
    ))
    .unwrap();
    let ids = |s: &str| -> Vec<u16> { font.shaped(s, 16.0).iter().map(|g| g.glyph_id).collect() };
    assert_eq!(ids("XYY"), [1]);
    assert_eq!(ids("YY"), [1]);
    assert_eq!(ids("XY"), [2]);
}

/// Like Segoe UI Emoji and Noto Color Emoji: both have the letters,
/// but only the second face has the flag.
#[test]
fn a_color_fallback_can_join_a_flag_the_first_face_draws_as_letters() {
    let chars = ['\u{1F1EF}', '\u{1F1F5}'];
    let flag = "\u{1F1EF}\u{1F1F5}";
    let letters = Font::from_bytes(ttf_with("Letters", chars, colr_v0())).unwrap();
    let mut tables = colr_v0();
    tables.extend(gsub_with(b"liga", [1, 2, 1], [2, 2, 2]));
    let joined = Font::from_bytes(ttf_with("Flags", chars, tables)).unwrap();
    assert!(!letters.has_emoji(flag));
    assert!(joined.has_emoji(flag));
    for text in ["", "US", "x🇯🇵", "🇯🇵🇯🇵", "❤︎"] {
        assert!(!joined.has_emoji(text), "{text:?}");
    }
    let split = letters.shaped_run(flag, 40.0);
    assert!(split.missing_emoji && !split.missing);
    assert_eq!(split.glyphs.len(), 2);
    for (font, face) in [
        (letters.with_fallback(&joined), 1),
        (joined.with_fallback(&letters), 0),
    ] {
        let run = font.with_system_fallbacks();
        assert!(run.has_emoji(flag));
        let flag = run.shaped_run(flag, 40.0);
        assert!(!flag.missing_emoji);
        assert_eq!(flag.glyphs.len(), 1);
        assert_eq!(flag.glyphs[0].face_idx, face);
        assert!(
            run.chain().system.is_empty(),
            "no need to load another font"
        );
    }

    // With no flag, prefer both letters to a box for the second one.
    let partial = Font::from_bytes(ttf_with("J", [chars[0], 'b'], colr_v0())).unwrap();
    let run = partial.with_fallback(&letters).shaped_run(flag, 40.0);
    assert!(run.missing_emoji && !run.missing);
    assert!(run.glyphs.iter().all(|g| g.face_idx == 1));
}

/// A family can need a fallback even when the primary face has each
/// person. Only the joined family should switch fonts.
#[test]
fn a_family_uses_the_fallback_but_the_individual_people_keep_their_face() {
    let chars = ['\u{1F468}', '\u{1F466}'];
    let people = Font::from_bytes(ttf_with("People", chars, colr_v0())).unwrap();
    let mut tables = colr_v0();
    // Man and boy → glyph 1, then that and the other boy → glyph 1.
    tables.extend(gsub_with(b"liga", [1, 2, 1], [1, 2, 1]));
    let family = Font::from_bytes(ttf_with("Families", chars, tables)).unwrap();
    let font = people.with_fallback(&family);
    let together = "\u{1F468}\u{200D}\u{1F466}\u{200D}\u{1F466}";
    assert!(!people.has_emoji(together));
    assert!(font.has_emoji(together));
    let text = format!("{}{}{}", chars[0], together, chars[1]);
    let glyphs = font.shaped(&text, 40.0);
    let faces: Vec<_> = glyphs.iter().map(|g| g.face_idx).collect();
    assert_eq!(faces, [0, 1, 0]);
}

#[test]
fn a_plain_black_flag_does_not_cover_a_tag_sequence() {
    let font = Font::from_bytes(ttf_with("Black flag", ['\u{1F3F4}', 'a'], colr_v0())).unwrap();
    let england = "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}";
    assert!(!font.shaped_run("\u{1F3F4}", 40.0).missing_emoji);
    assert!(font.has_emoji("🏴"));
    assert!(!font.has_emoji(england));
    let run = font.shaped_run(england, 40.0);
    assert_eq!(run.glyphs.len(), 1);
    assert!(run.missing_emoji);
}

/// Apple Color Emoji (`sbix`) draws emoji in color, where the system has
/// it.
#[test]
fn apple_color_emoji_draws_in_color() {
    let path = "/System/Library/Fonts/Apple Color Emoji.ttc";
    let Ok(bytes) = std::fs::read(path) else {
        return;
    };
    let Ok(font) = Font::from_bytes(bytes) else {
        return;
    };
    let mut scene = Scene::new(Size::new(60.0, 60.0));
    scene.fill_text(
        "\u{1F600}",
        Point::new(5.0, 5.0),
        &TextPaint::new(&font, 40.0, Color::BLACK),
    );
    let px = SoftwareRenderer::new()
        .background(Color::WHITE)
        .render(scene, ScaleFactor::IDENTITY);
    // The face is yellow: plenty of pixels with much more red than blue.
    let yellow = (0..60)
        .flat_map(|y| (0..60).map(move |x| (x, y)))
        .filter(|&(x, y)| {
            px.pixel(x, y)
                .is_some_and(|p| p[0] > 180 && p[1] > 120 && p[2] < 100)
        })
        .count();
    assert!(yellow > 200, "{yellow} yellow pixels");
}

/// Real emoji sequences: skin tone, flag, keycap, ZWJ ones (one with a
/// skin tone, one with a selector inside), the rainbow
/// flag (selector and joiner), England's tag flag, a heart with its
/// selector. `true` for the ones every system font joins (Segoe UI Emoji
/// has no country flags, by design).
pub(crate) const SEQUENCES: &[(&str, &str, bool)] = &[
    ("skin tone", "\u{1F44D}\u{1F3FD}", true),
    ("flag", "\u{1F1EF}\u{1F1F5}", false),
    ("keycap", "1\u{FE0F}\u{20E3}", true),
    ("technologist", "\u{1F469}\u{1F3FD}\u{200D}\u{1F4BB}", true),
    (
        "couple with heart",
        "\u{1F469}\u{200D}\u{2764}\u{FE0F}\u{200D}\u{1F468}",
        true,
    ),
    ("rainbow flag", "\u{1F3F3}\u{FE0F}\u{200D}\u{1F308}", true),
    (
        "England",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0065}\u{E006E}\u{E0067}\u{E007F}",
        true,
    ),
    ("heart", "\u{2764}\u{FE0F}", true),
    // Two people, two skin tones, two joiners. (Not a family: recent
    // fonts draw those as gray silhouettes, and this checks for color.)
    (
        "people holding hands",
        "\u{1F9D1}\u{1F3FB}\u{200D}\u{1F91D}\u{200D}\u{1F9D1}\u{1F3FF}",
        true,
    ),
    ("firefighter", "\u{1F9D1}\u{1F3FD}\u{200D}\u{1F692}", true),
    ("keycap #", "#\u{FE0F}\u{20E3}", true),
    (
        "Scotland",
        "\u{1F3F4}\u{E0067}\u{E0062}\u{E0073}\u{E0063}\u{E0074}\u{E007F}",
        false,
    ),
];

/// Checks an installed emoji font joins [`SEQUENCES`], alone and as the
/// fallback of a text font, and draws them in color. Returns the names of
/// the sequences that didn't join, or `None` when the font isn't there.
fn joins_sequences(paths: &[&str]) -> Option<Vec<&'static str>> {
    let bytes = paths.iter().find_map(|p| std::fs::read(p).ok())?;
    let emoji = Font::from_bytes(bytes).ok()?;
    let text = super::cff_tests::ttf_with("Emoji Host", ['a', 'b'], vec![]);
    let host = Font::from_bytes(text)
        .unwrap()
        .with_fallbacks(std::slice::from_ref(&emoji));
    let mut split = Vec::new();
    for &(name, seq, _) in SEQUENCES {
        let alone = emoji.shaped(seq, 40.0);
        let hosted = host.shaped(&format!("a{seq}b"), 40.0);
        eprintln!(
            "{name}: alone {:?}, hosted {:?}",
            alone.iter().map(|g| g.glyph_id).collect::<Vec<_>>(),
            hosted
                .iter()
                .map(|g| (g.face_idx, g.glyph_id))
                .collect::<Vec<_>>()
        );
        // Even when a sequence draws as separate glyphs, it must have
        // only one caret step and selection must cover its full width.
        let w = host.measure(seq, 40.0).width;
        let text = format!("a{seq}b");
        let layout = host.layout(&text, 40.0, TextDirection::Ltr, None);
        let (before, after) = (1, 1 + seq.len());
        let mut stops: Vec<usize> = (0..=(layout.size().width as usize + 4) * 2)
            .map(|x| layout.index_at(Point::new(x as f64 / 2.0, 5.0)))
            .collect();
        stops.dedup();
        let span = layout.caret_position(after).x - layout.caret_position(before).x;
        let rects = layout.selection_rects(before, after);
        let caret_ok = stops == [0, before, after, text.len()]
            && (span - w).abs() < 0.01
            && rects.len() == 1
            && (rects[0].width() - w).abs() < 0.01;
        eprintln!("{name}: caret stops {stops:?}, {span} apart, selection {rects:?}");
        assert!(caret_ok, "{name}: expected one caret step {w} wide");
        // One glyph that takes room (Apple Color Emoji leaves an empty one
        // after some of its ligatures).
        let alone: Vec<_> = alone.into_iter().filter(|g| g.x_advance > 0.0).collect();
        if alone.len() != 1 {
            split.push(name);
            continue;
        }
        // The same glyph between the host's letters, from the emoji face.
        let hosted: Vec<_> = hosted.into_iter().filter(|g| g.x_advance > 0.0).collect();
        assert_eq!(hosted.len(), 3, "{name} between letters");
        assert_eq!(hosted[1].glyph_id, alone[0].glyph_id, "{name} hosted");
        assert_eq!(hosted[1].face_idx, 1, "{name} from the emoji face");
        // One emoji wide.
        let one = emoji.measure("\u{1F600}", 40.0).width;
        assert!(
            (w - one).abs() < one * 0.25,
            "{name}: {w} wide, one emoji {one}"
        );
        // Drawn in color: plenty of saturated pixels.
        let mut scene = Scene::new(Size::new(80.0, 80.0));
        scene.fill_text(
            seq,
            Point::new(5.0, 5.0),
            &TextPaint::new(&host, 48.0, Color::BLACK),
        );
        let px = SoftwareRenderer::new()
            .background(Color::WHITE)
            .render(scene, ScaleFactor::IDENTITY);
        let colored = (0..80u32)
            .flat_map(|y| (0..80u32).map(move |x| (x, y)))
            .filter(|&(x, y)| {
                px.pixel(x, y).is_some_and(|p| {
                    let (hi, lo) = (p[0].max(p[1]).max(p[2]), p[0].min(p[1]).min(p[2]));
                    hi as i32 - lo as i32 > 24
                })
            })
            .count();
        assert!(colored > 100, "{name}: {colored} colored pixels");
    }
    Some(split)
}

/// With no emoji font at all (the sequence draws as missing glyphs), and
/// for a letter with a combining mark, the caret still takes each for one
/// character: its stops are the clusters' edges.
#[test]
fn caret_stops_are_cluster_edges_whatever_the_font() {
    let host = Font::from_bytes(ttf_with("Emoji Host", ['a', 'b'], vec![])).unwrap();
    for cluster in ["\u{1F44D}\u{1F3FD}", "a\u{301}", "\u{1F1EF}\u{1F1F5}"] {
        let text = format!("a{cluster}b");
        let layout = host.layout(&text, 40.0, TextDirection::Ltr, None);
        let mut stops: Vec<usize> = (0..=(layout.size().width as usize + 4) * 2)
            .map(|x| layout.index_at(Point::new(x as f64 / 2.0, 5.0)))
            .collect();
        stops.sort_unstable();
        stops.dedup();
        let end = 1 + cluster.len();
        assert!(
            stops.iter().all(|s| [0, 1, end, text.len()].contains(s)),
            "{cluster:?}: {stops:?}"
        );
        // A caret asked for inside the cluster is drawn at its end.
        assert_eq!(
            layout.caret_position(end - 1).x,
            layout.caret_position(end).x,
            "{cluster:?}"
        );
    }
}

fn assert_joined(font: &str, split: Option<Vec<&'static str>>) {
    let Some(split) = split else {
        eprintln!("{font} isn't installed: skipped");
        return;
    };
    for &(name, _, always) in SEQUENCES {
        assert!(!always || !split.contains(&name), "{font} split the {name}");
    }
    eprintln!("{font}: split {split:?}");
}

/// Noto Color Emoji (`CBDT`, its sequences in `GSUB`), where installed
/// (Linux): every sequence joins.
#[test]
fn noto_color_emoji_joins_sequences() {
    let split = joins_sequences(&[
        "/usr/share/fonts/noto-emoji/NotoColorEmoji.ttf",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        "/usr/share/fonts/google-noto-emoji/NotoColorEmoji.ttf",
        "/system/fonts/NotoColorEmoji.ttf",
    ]);
    if let Some(split) = &split {
        assert!(split.is_empty(), "Noto Color Emoji split {split:?}");
    }
    assert_joined("Noto Color Emoji", split);
}

/// Segoe UI Emoji (`COLR`, `GSUB`), on Windows.
#[test]
fn segoe_ui_emoji_joins_sequences() {
    let split = joins_sequences(&["C:\\Windows\\Fonts\\seguiemj.ttf"]);
    assert_joined("Segoe UI Emoji", split);
}

/// Apple Color Emoji (`sbix`, its sequences in `morx`), on macOS: every
/// sequence joins.
#[test]
fn apple_color_emoji_joins_sequences() {
    let split = joins_sequences(&["/System/Library/Fonts/Apple Color Emoji.ttc"]);
    if let Some(split) = &split {
        // Scotland hasn't run on macOS yet.
        assert!(
            split.iter().all(|&n| n == "Scotland"),
            "Apple Color Emoji split {split:?}"
        );
    }
    assert_joined("Apple Color Emoji", split);
}
