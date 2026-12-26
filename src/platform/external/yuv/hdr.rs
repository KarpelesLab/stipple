//! HDR and wide-gamut pictures drawn on an SDR, BT.709 target: a YUV
//! picture's R′G′B′ (what its matrix gives, `0..=1`) taken to linear
//! light, tone mapped, mapped to BT.709's primaries and encoded with the
//! sRGB transfer the renderers' targets hold. Every renderer does the same
//! steps with the same constants: the shaders in floating point (`toSdr`
//! in `quad_yuv.frag`, the GLES and WebGL programs, `to_sdr` in the MSL
//! and HLSL and WGSL), the software renderer through the tables here
//! ([`map8`]); `map`, the steps computed, is what the tests hold them to.
//!
//! 1. Linear light, in units of SDR white (BT.2408's HDR reference white,
//!    203 cd/m², is 1): PQ (SMPTE ST 2084) through its EOTF, over 203; HLG
//!    (ARIB STD-B67) through its inverse OETF, then its OOTF for a
//!    nominal 1000 cd/m² display (γ 1.2 on the scene luminance `Ys`, in the
//!    picture's primaries' weights), over 203; an SDR picture (mapped only
//!    for its BT.2020 primaries) through the sRGB EOTF.
//! 2. Tone mapping, PQ and HLG: BT.2390's EETF on the brightest of R, G
//!    and B (all three scaled by what it does to that one, so hue and
//!    saturation hold and no channel ends past white), in PQ space, from a
//!    nominal 1000 cd/m² peak (streams don't say theirs here) down to SDR
//!    white. Below its knee (about 88 cd/m²) light is as it was; above, a
//!    Hermite spline takes 1000 cd/m², and anything brighter, to white.
//! 3. BT.2020's primaries to BT.709's, in linear light (BT.2087's matrix).
//! 4. Gamut clipping: each channel clamped to `0..=1`.
//! 5. The sRGB OETF.
//!
//! An SDR picture in BT.709's primaries takes none of these: it is drawn
//! as its matrix gives it, as it always was.

use super::{YuvPrimaries, YuvTransfer};
use std::sync::OnceLock;

/// PQ's constants (SMPTE ST 2084).
const PQ_M1: f32 = 0.159_301_76; // 2610 / 16384
const PQ_M2: f32 = 78.843_75; // 2523 / 4096 × 128
const PQ_C1: f32 = 0.835_937_5; // 3424 / 4096
const PQ_C2: f32 = 18.851_563; // 2413 / 4096 × 32
const PQ_C3: f32 = 18.6875; // 2392 / 4096 × 32
/// HLG's constants (ARIB STD-B67, BT.2100).
const HLG_A: f32 = 0.178_832_77;
const HLG_B: f32 = 0.284_668_92; // 1 − 4a
const HLG_C: f32 = 0.559_910_7; // 0.5 − a ln(4a)
/// SDR white in cd/m²: BT.2408's HDR reference white (HLG's 75%).
pub(crate) const WHITE_NITS: f32 = 203.0;
/// The peak assumed of a PQ stream, and the HLG display's: 1000 cd/m².
pub(crate) const PEAK_NITS: f32 = 1000.0;
/// PQ's full scale, 10000 cd/m², in units of SDR white.
const PQ_WHITES: f32 = 10000.0 / WHITE_NITS;
/// The EETF's source peak in PQ (`PQ⁻¹(1000 cd/m²)`), its target peak
/// over that (`PQ⁻¹(203) / PQ⁻¹(1000)`), and its knee (`1.5 × that −
/// 0.5`), below which it leaves light alone.
const PQ_PEAK: f32 = 0.751_827_1;
const MAX_LUM: f32 = 0.772_370_3;
const KS: f32 = 0.658_555_4;
/// The knee in linear light (units of SDR white): `PQ(KS × PQ_PEAK)`.
const KNEE: f32 = 0.432_690_97;
/// BT.2087's BT.2020 to BT.709 matrix (linear light), by rows.
const TO_BT709: [[f32; 3]; 3] = [
    [1.660_491, -0.587_641_1, -0.072_849_9],
    [-0.124_550_5, 1.132_899_9, -0.008_349_4],
    [-0.018_150_8, -0.100_578_9, 1.118_729_7],
];
/// The luminance weights of BT.2020's and BT.709's primaries.
const Y_BT2020: [f32; 3] = [0.2627, 0.678, 0.0593];
const Y_BT709: [f32; 3] = [0.2126, 0.7152, 0.0722];

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// PQ's EOTF: `e` (`0..=1`) to light in units of SDR white (`0..=49.26`).
pub(crate) fn pq_eotf(e: f32) -> f32 {
    let p = e.max(0.0).powf(1.0 / PQ_M2);
    ((p - PQ_C1).max(0.0) / (PQ_C2 - PQ_C3 * p)).powf(1.0 / PQ_M1) * PQ_WHITES
}

/// PQ's inverse EOTF: light in units of SDR white to `e` (`0..=1`).
pub(crate) fn pq_inverse(l: f32) -> f32 {
    let y = (l / PQ_WHITES).max(0.0).powf(PQ_M1);
    ((PQ_C1 + PQ_C2 * y) / (1.0 + PQ_C3 * y)).powf(PQ_M2)
}

/// HLG's inverse OETF: `e` (`0..=1`) to scene light (`0..=1`).
pub(crate) fn hlg_inverse(e: f32) -> f32 {
    let e = e.clamp(0.0, 1.0);
    if e <= 0.5 {
        e * e / 3.0
    } else {
        (((e - HLG_C) / HLG_A).exp() + HLG_B) / 12.0
    }
}

/// HLG's OOTF for the nominal display, over SDR white: scene light `s`
/// (`0..=1` each) to display light, `Ys` weighted by `weights`.
fn hlg_ootf(s: [f32; 3], weights: [f32; 3]) -> [f32; 3] {
    let g = (PEAK_NITS / WHITE_NITS) * dot(s, weights).max(0.0).powf(0.2);
    s.map(|c| c * g)
}

/// The sRGB EOTF (`0..=1`).
pub(crate) fn srgb_decode(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The sRGB OETF (`0..=1`).
pub(crate) fn srgb_encode(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// BT.2390's EETF on light `m` (units of SDR white): itself up to the
/// knee, then the spline to white at the peak (and past it).
pub(crate) fn eetf(m: f32) -> f32 {
    if m <= KNEE {
        return m;
    }
    let e1 = (pq_inverse(m) / PQ_PEAK).min(1.0);
    let t = (e1 - KS) / (1.0 - KS);
    let (t2, t3) = (t * t, t * t * t);
    let e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * KS
        + (t3 - 2.0 * t2 + t) * (1.0 - KS)
        + (3.0 * t2 - 2.0 * t3) * MAX_LUM;
    pq_eotf(e2 * PQ_PEAK)
}

/// The luminance weights of `primaries`.
fn weights(primaries: YuvPrimaries) -> [f32; 3] {
    match primaries {
        YuvPrimaries::Bt709 => Y_BT709,
        YuvPrimaries::Bt2020 => Y_BT2020,
    }
}

/// Steps 2 to 4 on linear light `l`, the EETF `eetf` (above its knee).
fn finish(
    mut l: [f32; 3],
    transfer: YuvTransfer,
    primaries: YuvPrimaries,
    eetf: impl Fn(f32) -> f32,
) -> [f32; 3] {
    if transfer != YuvTransfer::Sdr {
        let m = l[0].max(l[1]).max(l[2]);
        if m > KNEE {
            let k = eetf(m) / m;
            l = l.map(|c| c * k);
        }
    }
    if primaries == YuvPrimaries::Bt2020 {
        l = TO_BT709.map(|row| dot(row, l));
    }
    l.map(|c| c.clamp(0.0, 1.0))
}

/// R′G′B′ `rgb` of a picture in `transfer` and `primaries` as the sRGB
/// values drawn (`0..=1`), each step computed: what the shaders do.
#[cfg(test)]
pub(crate) fn map(rgb: [f32; 3], transfer: YuvTransfer, primaries: YuvPrimaries) -> [f32; 3] {
    let e = rgb.map(|c| c.clamp(0.0, 1.0));
    let l = match transfer {
        YuvTransfer::Pq => e.map(pq_eotf),
        YuvTransfer::Hlg => hlg_ootf(e.map(hlg_inverse), weights(primaries)),
        YuvTransfer::Sdr => e.map(srgb_decode),
    };
    finish(l, transfer, primaries, eetf).map(srgb_encode)
}

/// Samples in a table over `0..=1`.
const STEPS: usize = 4096;

/// The software renderer's tables: each transfer's linearization, the
/// EETF from the knee to the peak, and the sRGB OETF, each a curve
/// sampled at [`STEPS`] intervals and read between its samples.
struct Tables {
    pq: Vec<f32>,
    hlg: Vec<f32>,
    srgb: Vec<f32>,
    eetf: Vec<f32>,
    encode: Vec<f32>,
}

/// The light (units of SDR white) where the EETF reaches white: past it,
/// everything is white.
const EETF_TOP: f32 = PEAK_NITS / WHITE_NITS;

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let curve = |f: &dyn Fn(f32) -> f32| {
            (0..=STEPS)
                .map(|i| f(i as f32 / STEPS as f32))
                .collect::<Vec<_>>()
        };
        Tables {
            pq: curve(&pq_eotf),
            hlg: curve(&hlg_inverse),
            srgb: curve(&srgb_decode),
            eetf: curve(&|t| eetf(KNEE + (EETF_TOP - KNEE) * t)),
            encode: curve(&srgb_encode),
        }
    })
}

/// `table` (a curve over `0..=1`) at `x`, clamped to that range, read
/// between its samples.
#[inline(always)]
fn lookup(table: &[f32], x: f32) -> f32 {
    let f = x.clamp(0.0, 1.0) * STEPS as f32;
    let i = (f as usize).min(STEPS - 1);
    let t = f - i as f32;
    table[i] + (table[i + 1] - table[i]) * t
}

/// R′G′B′ `rgb` (`0..=1`) of a picture in `transfer` and `primaries` as
/// the 8-bit sRGB drawn, the steps read from tables (within a step of
/// them computed): the software renderer's conversion.
pub(crate) fn map8(rgb: [f32; 3], transfer: YuvTransfer, primaries: YuvPrimaries) -> [u8; 3] {
    let t = tables();
    let l = match transfer {
        YuvTransfer::Pq => rgb.map(|c| lookup(&t.pq, c)),
        YuvTransfer::Hlg => hlg_ootf(rgb.map(|c| lookup(&t.hlg, c)), weights(primaries)),
        YuvTransfer::Sdr => rgb.map(|c| lookup(&t.srgb, c)),
    };
    let eetf = |m: f32| lookup(&t.eetf, (m - KNEE) / (EETF_TOP - KNEE));
    finish(l, transfer, primaries, eetf).map(|c| (lookup(&t.encode, c) * 255.0 + 0.5) as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: f32, b: f32, within: f32) -> bool {
        (a - b).abs() <= within
    }

    /// PQ's EOTF at its standard points: 0.508 is about 100 cd/m², 0.58069
    /// is 203, 0.75183 1000, 1 is 10000; its inverse undoes it.
    #[test]
    fn pq_takes_its_known_values() {
        let nits = |e: f32| pq_eotf(e) * WHITE_NITS;
        assert!(near(nits(0.508), 99.92, 0.05), "{}", nits(0.508));
        assert!(near(nits(0.508_078), 100.0, 0.05), "{}", nits(0.508_078));
        assert!(near(nits(0.580_689), 203.0, 0.1), "{}", nits(0.580_689));
        assert!(near(nits(PQ_PEAK), 1000.0, 0.5), "{}", nits(PQ_PEAK));
        assert!(near(nits(1.0), 10000.0, 1.0), "{}", nits(1.0));
        assert_eq!(pq_eotf(0.0), 0.0);
        for e in [0.05f32, 0.2, 0.5, 0.58, 0.75, 0.9, 1.0] {
            assert!(near(pq_inverse(pq_eotf(e)), e, 1e-4), "{e}");
        }
    }

    /// HLG's inverse OETF: 0.5 is a twelfth of the peak, 1 the peak, the
    /// two pieces meet; BT.2408's reference white (75%) comes to 203 cd/m²
    /// on the nominal 1000 cd/m² display: SDR white.
    #[test]
    fn hlg_takes_its_known_values() {
        assert!(near(hlg_inverse(0.5), 1.0 / 12.0, 1e-6));
        assert!(near(hlg_inverse(0.500_001), 1.0 / 12.0, 1e-5));
        assert!(near(hlg_inverse(1.0), 1.0, 1e-5), "{}", hlg_inverse(1.0));
        assert!(near(hlg_inverse(0.75), 0.264_96, 1e-4));
        let white = hlg_ootf([hlg_inverse(0.75); 3], Y_BT2020);
        for c in white {
            assert!(near(c, 1.0, 0.002), "{white:?}");
        }
        // The peak: 1000 cd/m².
        let peak = hlg_ootf([1.0; 3], Y_BT2020);
        assert!(near(peak[0] * WHITE_NITS, 1000.0, 0.5), "{peak:?}");
    }

    /// The constants are what their formulas give.
    #[test]
    fn the_constants_follow_from_the_standards() {
        let c = |v: f64| v as f32;
        assert_eq!(PQ_M1, c(2610.0 / 16384.0));
        assert_eq!(PQ_M2, c(2523.0 / 4096.0 * 128.0));
        assert_eq!(PQ_C1, c(3424.0 / 4096.0));
        assert_eq!(PQ_C2, c(2413.0 / 4096.0 * 32.0));
        assert_eq!(PQ_C3, c(2392.0 / 4096.0 * 32.0));
        assert!(near(HLG_B, 1.0 - 4.0 * HLG_A, 1e-7));
        assert!(near(HLG_C, 0.5 - HLG_A * (4.0 * HLG_A).ln(), 1e-6));
        // (PQ's exponents magnify f32's rounding: within 5e-5.)
        assert!(near(PQ_PEAK, pq_inverse(PEAK_NITS / WHITE_NITS), 5e-5));
        assert!(near(MAX_LUM, pq_inverse(1.0) / PQ_PEAK, 5e-5));
        assert!(near(KS, 1.5 * MAX_LUM - 0.5, 1e-6));
        assert!(near(KNEE, pq_eotf(KS * PQ_PEAK), 5e-5));
        // BT.2087's matrix keeps white, and luminance (BT.2020's weights
        // before, BT.709's after).
        for row in TO_BT709 {
            assert!(near(row.iter().sum::<f32>(), 1.0, 1e-5), "{row:?}");
        }
        for rgb in [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] {
            let to = TO_BT709.map(|r| dot(r, rgb));
            assert!(near(dot(to, Y_BT709), dot(rgb, Y_BT2020), 1e-4), "{rgb:?}");
        }
    }

    /// Every shader carries the constants the CPU uses, written the same.
    #[test]
    fn the_shaders_carry_these_constants() {
        let constants: [(&str, f32); 27] = [
            ("0.012683314", 1.0 / PQ_M2),
            ("0.8359375", PQ_C1),
            ("18.8515625", PQ_C2),
            ("18.6875", PQ_C3),
            ("6.2773946", 1.0 / PQ_M1),
            ("49.261084", PQ_WHITES),
            ("0.15930176", PQ_M1),
            ("78.84375", PQ_M2),
            ("0.55991073", HLG_C),
            ("0.17883277", HLG_A),
            ("0.28466892", HLG_B),
            ("4.9261084", PEAK_NITS / WHITE_NITS),
            ("0.43269097", KNEE),
            ("0.7518271", PQ_PEAK),
            ("0.65855537", KS),
            ("0.34144463", 1.0 - KS),
            ("0.77237025", MAX_LUM),
            ("1.660491", TO_BT709[0][0]),
            ("-0.5876411", TO_BT709[0][1]),
            ("-0.0728499", TO_BT709[0][2]),
            ("-0.1245505", TO_BT709[1][0]),
            ("1.1328999", TO_BT709[1][1]),
            ("-0.0083494", TO_BT709[1][2]),
            ("-0.0181508", TO_BT709[2][0]),
            ("-0.1005789", TO_BT709[2][1]),
            ("1.1187297", TO_BT709[2][2]),
            ("0.41666667", 1.0 / 2.4),
        ];
        for (text, value) in constants {
            let parsed: f32 = text.parse().unwrap();
            assert!(near(parsed, value, 2e-6), "{text} is {value}");
        }
        // The page's script isn't in the published crate: read where it is
        // (the repository), else left out.
        let js = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/web/gpu.js"));
        let mut sources = vec![
            (
                "quad_yuv.frag",
                include_str!("../../../gpu/shaders/quad_yuv.frag"),
            ),
            (
                "scene.hlsl",
                include_str!("../../../gpu/shaders/scene.hlsl"),
            ),
            (
                "gl/external.rs",
                include_str!("../../../gpu/gl/external.rs"),
            ),
            (
                "metal_scene/external.rs",
                include_str!("../../../gpu/metal_scene/external.rs"),
            ),
        ];
        if let Ok(js) = &js {
            sources.push(("web/gpu.js (WGSL and GLSL)", js.as_str()));
            // The page has the steps twice: in WGSL and in GLSL ES.
            assert_eq!(js.matches("0.43269097").count(), 2);
        }
        for (name, source) in sources {
            for (text, _) in constants {
                assert!(source.contains(text), "{name} lacks {text}");
            }
            for text in ["0.2627", "0.678", "0.0593", "0.2126", "0.7152", "0.0722"] {
                assert!(source.contains(text), "{name} lacks {text}");
            }
        }
    }

    /// The EETF leaves light below its knee alone, rises steadily, and
    /// brings the peak (and past it) to white; SDR white comes to about
    /// 78%, as BT.2390 compresses from the knee.
    #[test]
    fn the_eetf_keeps_the_low_range_and_ends_at_white() {
        for m in [0.0f32, 0.1, 0.3, KNEE] {
            assert_eq!(eetf(m), m);
        }
        assert!(near(eetf(KNEE + 1e-4), KNEE + 1e-4, 1e-4), "continuous");
        assert!(near(eetf(EETF_TOP), 1.0, 1e-4), "{}", eetf(EETF_TOP));
        assert!(near(eetf(PQ_WHITES), 1.0, 1e-4), "past the peak: white");
        assert!(near(eetf(1.0), 0.7835, 0.002), "{}", eetf(1.0));
        let mut last = 0.0;
        for i in 0..=200 {
            let m = EETF_TOP * i as f32 / 200.0;
            let v = eetf(m);
            assert!(v >= last - 1e-6 && v <= 1.0 + 1e-4, "{m}: {v} after {last}");
            last = v;
        }
    }

    /// Whole pictures' colors: grays keep their place (PQ's 50 cd/m², under
    /// the knee, is a quarter of SDR white as it was; its 100 cd/m², just
    /// over the 88 cd/m² knee, a little under half of it; HLG's 75% is SDR
    /// white, tone mapped), the peak is white, a wide-gamut SDR picture's
    /// BT.709 colors come back as they were and BT.2020's pure green is
    /// clipped to BT.709's.
    #[test]
    fn colors_map_as_the_steps_say() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        let gray = |e: f32, t, p| map([e; 3], t, p);
        let g50 = gray(0.440_282, Pq, Bt2020);
        assert!(near(g50[0], srgb_encode(50.0 / 203.0), 1e-3), "{g50:?}");
        let g100 = gray(0.508_078, Pq, Bt2020);
        // (99.4 cd/m²: 0.7284 encoded, where 100 would be 0.7305.)
        let compressed = srgb_encode(eetf(100.0 / 203.0));
        assert!(near(g100[0], compressed, 1e-3), "{g100:?}");
        assert!(near(compressed, 0.7284, 5e-4), "{compressed}");
        // A gray stays gray (to an f32's rounding through the matrix).
        assert!(near(g100[0], g100[1], 1e-6) && near(g100[1], g100[2], 1e-6));
        let white = |rgb: [f32; 3]| rgb.iter().all(|&c| near(c, 1.0, 1e-3));
        assert!(white(gray(PQ_PEAK, Pq, Bt2020)), "the peak");
        assert!(white(gray(1.0, Pq, Bt709)), "past the peak");
        assert_eq!(gray(0.0, Hlg, Bt2020), [0.0; 3]);
        let hlg_white = gray(0.75, Hlg, Bt2020);
        assert!(
            near(hlg_white[0], srgb_encode(eetf(1.0)), 2e-3),
            "{hlg_white:?}"
        );
        assert!(white(gray(1.0, Hlg, Bt2020)), "HLG's peak");
        // SDR in BT.2020: BT.709's colors, as BT.2020 holds them, come back.
        for rgb in [[0.8f32, 0.3, 0.1], [0.2, 0.6, 0.9], [0.5, 0.5, 0.5]] {
            let lin = rgb.map(srgb_decode);
            let to2020 = [
                [0.627_404, 0.329_283, 0.043_313],
                [0.069_097, 0.919_54, 0.011_362],
                [0.016_391, 0.088_013, 0.895_595],
            ]
            .map(|row| dot(row, lin))
            .map(srgb_encode);
            let back = map(to2020, Sdr, Bt2020);
            for c in 0..3 {
                assert!(near(back[c], rgb[c], 2e-3), "{rgb:?}: {back:?}");
            }
        }
        let green = map([0.0, 1.0, 0.0], Sdr, Bt2020);
        assert_eq!((green[0], green[2]), (0.0, 0.0), "{green:?}");
        assert!(near(green[1], 1.0, 1e-6), "{green:?}");
    }

    /// The tables agree with the steps computed, to within one 8-bit step,
    /// over every transfer and primaries and colors across the range.
    #[test]
    fn the_tables_agree_with_the_computed_steps() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        let mut worst = 0u8;
        for (t, p) in [
            (Pq, Bt2020),
            (Pq, Bt709),
            (Hlg, Bt2020),
            (Hlg, Bt709),
            (Sdr, Bt2020),
        ] {
            for r in 0..=16 {
                for g in 0..=16 {
                    for b in 0..=16 {
                        let rgb = [r, g, b].map(|v| v as f32 / 16.0);
                        let exact = map(rgb, t, p).map(|c| (c * 255.0 + 0.5) as u8);
                        let table = map8(rgb, t, p);
                        for c in 0..3 {
                            worst = worst.max(exact[c].abs_diff(table[c]));
                        }
                    }
                }
            }
        }
        assert!(worst <= 1, "off by {worst}");
    }
}
