//! HDR and wide-gamut pictures drawn on a BT.709 target: a YUV picture's
//! R′G′B′ (what its matrix gives, `0..=1`) taken to linear light, tone
//! mapped, mapped to BT.709's primaries and encoded with the sRGB transfer
//! the renderers' targets hold. Every renderer does the same steps with the
//! same constants: the shaders in floating point (`toSdr` in
//! `quad_yuv.frag`, the GLES and WebGL programs, `to_sdr` in the MSL and
//! HLSL and WGSL), the software renderer through the tables here
//! ([`ToSdr`]); `map_at`, the steps computed, is what the tests hold them
//! to.
//!
//! The target is SDR (its white, 1, the brightest it shows) unless it has
//! headroom: an extended-range target a window that asked for HDR output
//! draws into on a display that shows light past SDR white (EDR), its
//! headroom being how many times SDR white the display shows now. Its
//! colors are encoded as an SDR target's, the sRGB transfer carried on past
//! 1, so everything else drawn on it is what it is on an SDR one; only a PQ
//! or HLG picture's light goes past 1, tone mapped to the headroom rather
//! than to SDR white. A headroom of 1 is an SDR target, step for step.
//!
//! 1. Linear light, in units of SDR white (BT.2408's HDR reference white,
//!    203 cd/m², is 1): PQ (SMPTE ST 2084) through its EOTF, over 203; HLG
//!    (ARIB STD-B67) through its inverse OETF, then its OOTF for a
//!    nominal 1000 cd/m² display (γ 1.2 on the scene luminance `Ys`, in the
//!    picture's primaries' weights), over 203; an SDR picture (mapped only
//!    for its BT.2020 primaries) through the sRGB EOTF.
//! 2. Tone mapping, PQ and HLG: BT.2390's EETF on the brightest of R, G
//!    and B (all three scaled by what it does to that one, so hue and
//!    saturation hold and no channel ends past the target's peak), in PQ
//!    space, from the source's peak down to the target's: SDR white, or on
//!    a target with headroom, the headroom times SDR white
//!    ([`target_peak`]). A PQ picture's peak is the one its stream says
//!    ([`source_peak`]: its MaxCLL, else its mastering display's), else a
//!    nominal 1000 cd/m²; an HLG picture's is its nominal display's 1000
//!    cd/m². Below the knee (about 88 cd/m² from a 1000 cd/m² peak to SDR
//!    white) light is as it was; above, a Hermite spline takes the peak,
//!    and anything brighter, to the target's. A peak at or under the
//!    target's leaves light as it was.
//! 3. BT.2020's primaries to BT.709's, in linear light (BT.2087's matrix).
//! 4. Gamut clipping: each channel clamped to `0..=1`, or for a PQ or HLG
//!    picture to `0..=headroom`.
//! 5. The sRGB OETF (carried on past 1 on a target with headroom).
//!
//! The shaders take the source peak in PQ (`PQ⁻¹(peak)`, what
//! [`source_peak`] gives and `YuvColor::hdr` passes on) and the headroom
//! (`YuvConvert::headroom`, 1 on an SDR target), and work the EETF's target
//! and knee out from them as [`target_peak`] and [`eetf_to`] do.
//!
//! An SDR picture in BT.709's primaries takes none of these: it is drawn
//! as its matrix gives it, as it always was.

use super::{YuvPrimaries, YuvTransfer};
use std::sync::{Arc, Mutex, OnceLock};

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
/// The peak assumed of a PQ stream that doesn't say its own, and the HLG
/// display's: 1000 cd/m².
pub(crate) const PEAK_NITS: f32 = 1000.0;
/// PQ's full scale, 10000 cd/m², in units of SDR white.
const PQ_WHITES: f32 = 10000.0 / WHITE_NITS;
/// SDR white in PQ (`PQ⁻¹(203 cd/m²)`): the EETF's target peak.
const PQ_WHITE: f32 = 0.580_688_9;
/// The nominal source peak in PQ (`PQ⁻¹(1000 cd/m²)`).
const PQ_PEAK: f32 = 0.751_827_1;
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

/// The EETF's source peak in PQ for a picture in `transfer` whose stream
/// says its brightest light is `peak` cd/m² (0: it doesn't say): a PQ
/// picture's own (within PQ's 10000 cd/m²), else the nominal 1000 cd/m²;
/// an HLG picture's nominal display's 1000 cd/m², whatever it says (its
/// OOTF takes its peak there); 0 for SDR, which isn't tone mapped.
pub(crate) fn source_peak(transfer: YuvTransfer, peak: u16) -> f32 {
    match transfer {
        YuvTransfer::Sdr => 0.0,
        YuvTransfer::Pq if peak > 0 => pq_inverse(f32::from(peak.min(10000)) / WHITE_NITS),
        YuvTransfer::Pq | YuvTransfer::Hlg => PQ_PEAK,
    }
}

/// The EETF's target peak in PQ on a target that shows `headroom` times
/// SDR white: SDR white itself ([`PQ_WHITE`], exactly) for a headroom of 1
/// or less (an SDR target), else `PQ⁻¹(headroom)` (within PQ's 10000
/// cd/m²).
#[cfg_attr(not(test), allow(dead_code))] // the shaders' step, as the tests hold it
pub(crate) fn target_peak(headroom: f32) -> f32 {
    if headroom > 1.0 {
        pq_inverse(headroom.min(PQ_WHITES))
    } else {
        PQ_WHITE
    }
}

/// The brightest light a picture in `transfer` is drawn with on a target
/// that shows `headroom` times SDR white, in units of SDR white: the
/// headroom for a PQ or HLG picture, SDR white for an SDR one (and on an
/// SDR target).
#[cfg_attr(not(test), allow(dead_code))] // the shaders' step, as the tests hold it
pub(crate) fn top(transfer: YuvTransfer, headroom: f32) -> f32 {
    if transfer == YuvTransfer::Sdr {
        1.0
    } else {
        headroom.max(1.0)
    }
}

/// The EETF's knee for source peak `src` and target peak `dst` (both in
/// PQ): `KS = 1.5 × maxLum − 0.5`, `maxLum` being the target's peak over
/// the source's. At or past 1 (a source peak at or under the target's)
/// there's nothing to compress.
fn knee_to(src: f32, dst: f32) -> f32 {
    1.5 * dst / src - 0.5
}

/// [`knee_to`] SDR white.
fn knee(src: f32) -> f32 {
    knee_to(src, PQ_WHITE)
}

/// BT.2390's EETF on light `m` (units of SDR white) from source peak `src`
/// (in PQ: [`source_peak`]) to SDR white: itself up to the knee, then the
/// spline to white at the peak (and past it).
pub(crate) fn eetf(m: f32, src: f32) -> f32 {
    eetf_to(m, src, PQ_WHITE)
}

/// BT.2390's EETF on light `m` (units of SDR white) from source peak `src`
/// to target peak `dst` (both in PQ: [`source_peak`], [`target_peak`]):
/// itself up to the knee, then the spline to the target's peak at the
/// source's (and past it).
pub(crate) fn eetf_to(m: f32, src: f32, dst: f32) -> f32 {
    let ks = knee_to(src, dst);
    let e1 = (pq_inverse(m) / src).min(1.0);
    if e1 <= ks {
        return m;
    }
    let max_lum = dst / src;
    let t = (e1 - ks) / (1.0 - ks);
    let (t2, t3) = (t * t, t * t * t);
    let e2 = (2.0 * t3 - 3.0 * t2 + 1.0) * ks
        + (t3 - 2.0 * t2 + t) * (1.0 - ks)
        + (3.0 * t2 - 2.0 * t3) * max_lum;
    pq_eotf(e2 * src)
}

/// The luminance weights of `primaries`.
fn weights(primaries: YuvPrimaries) -> [f32; 3] {
    match primaries {
        YuvPrimaries::Bt709 => Y_BT709,
        YuvPrimaries::Bt2020 => Y_BT2020,
    }
}

/// Steps 2 to 4 on linear light `l`, the EETF `eetf` (on the brightest
/// channel, `None` where nothing is compressed), clipped to `0..=top`
/// ([`top`]).
fn finish(
    mut l: [f32; 3],
    primaries: YuvPrimaries,
    eetf: Option<impl Fn(f32) -> f32>,
    top: f32,
) -> [f32; 3] {
    if let Some(eetf) = eetf {
        let m = l[0].max(l[1]).max(l[2]);
        if m > 0.0 {
            let k = eetf(m) / m;
            l = l.map(|c| c * k);
        }
    }
    if primaries == YuvPrimaries::Bt2020 {
        l = TO_BT709.map(|row| dot(row, l));
    }
    l.map(|c| c.clamp(0.0, top))
}

/// R′G′B′ `rgb` of a picture in `transfer` and `primaries` whose stream
/// says its peak is `peak` cd/m² (0: it doesn't) as the sRGB values drawn
/// on an SDR target (`0..=1`), each step computed: [`map_at`] a headroom
/// of 1.
#[cfg(test)]
pub(crate) fn map(
    rgb: [f32; 3],
    transfer: YuvTransfer,
    primaries: YuvPrimaries,
    peak: u16,
) -> [f32; 3] {
    map_at(rgb, transfer, primaries, peak, 1.0)
}

/// R′G′B′ `rgb` of a picture in `transfer` and `primaries` whose stream
/// says its peak is `peak` cd/m² (0: it doesn't) as the values drawn on a
/// target that shows `headroom` times SDR white (the sRGB transfer's
/// encoding, past 1 for light past SDR white), each step computed: what
/// the shaders do.
#[cfg(test)]
pub(crate) fn map_at(
    rgb: [f32; 3],
    transfer: YuvTransfer,
    primaries: YuvPrimaries,
    peak: u16,
    headroom: f32,
) -> [f32; 3] {
    let e = rgb.map(|c| c.clamp(0.0, 1.0));
    let l = match transfer {
        YuvTransfer::Pq => e.map(pq_eotf),
        YuvTransfer::Hlg => hlg_ootf(e.map(hlg_inverse), weights(primaries)),
        YuvTransfer::Sdr => e.map(srgb_decode),
    };
    let (src, dst) = (source_peak(transfer, peak), target_peak(headroom));
    let eetf = (transfer != YuvTransfer::Sdr).then_some(|m| eetf_to(m, src, dst));
    finish(l, primaries, eetf, top(transfer, headroom)).map(srgb_encode)
}

/// Samples in a table over `0..=1`.
const STEPS: usize = 4096;

/// The software renderer's tables: each transfer's linearization and the
/// sRGB OETF, each a curve sampled at [`STEPS`] intervals and read between
/// its samples.
struct Tables {
    pq: Vec<f32>,
    hlg: Vec<f32>,
    srgb: Vec<f32>,
    encode: Vec<f32>,
}

/// `f` over `0..=1`, sampled at [`STEPS`] intervals.
fn sampled(f: impl Fn(f32) -> f32) -> Vec<f32> {
    (0..=STEPS).map(|i| f(i as f32 / STEPS as f32)).collect()
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| Tables {
        pq: sampled(pq_eotf),
        hlg: sampled(hlg_inverse),
        srgb: sampled(srgb_decode),
        encode: sampled(srgb_encode),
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

/// The EETF from one source peak, as the software renderer reads it: its
/// knee and its peak in linear light (units of SDR white), and the curve
/// between them sampled; past the peak, white.
struct Curve {
    /// The source peak in PQ, which it was made for.
    src: f32,
    knee: f32,
    top: f32,
    table: Vec<f32>,
}

impl Curve {
    /// The EETF from source peak `src` (in PQ), where it compresses
    /// anything (`None` for a peak at or under SDR white). Made once for
    /// each of the last few peaks asked for and shared.
    fn of(src: f32) -> Option<Arc<Curve>> {
        if src <= 0.0 || knee(src) >= 1.0 {
            return None;
        }
        static MADE: Mutex<Vec<Arc<Curve>>> = Mutex::new(Vec::new());
        let mut made = MADE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = made.iter().find(|c| c.src == src) {
            return Some(c.clone());
        }
        let knee = pq_eotf(knee(src) * src);
        let top = pq_eotf(src);
        let curve = Arc::new(Curve {
            src,
            knee,
            top,
            table: sampled(|t| eetf(knee + (top - knee) * t, src)),
        });
        // (A stream says one peak; a few streams at once, a few.)
        if made.len() >= 8 {
            made.remove(0);
        }
        made.push(curve.clone());
        Some(curve)
    }

    /// The EETF at `m`, above the knee.
    #[inline(always)]
    fn at(&self, m: f32) -> f32 {
        if m <= self.knee {
            m
        } else {
            lookup(&self.table, (m - self.knee) / (self.top - self.knee))
        }
    }
}

/// A picture's R′G′B′ (`0..=1`) to the 8-bit sRGB drawn, the steps read
/// from tables (within a step of them computed): the software renderer's
/// conversion of an HDR or wide-gamut picture, made once for the picture.
pub(crate) struct ToSdr {
    transfer: YuvTransfer,
    primaries: YuvPrimaries,
    curve: Option<Arc<Curve>>,
}

impl ToSdr {
    /// For a picture in `transfer` and `primaries` whose stream says its
    /// peak is `peak` cd/m² (0: it doesn't).
    pub(crate) fn new(transfer: YuvTransfer, primaries: YuvPrimaries, peak: u16) -> ToSdr {
        ToSdr {
            transfer,
            primaries,
            curve: Curve::of(source_peak(transfer, peak)),
        }
    }

    /// R′G′B′ `rgb` as the 8-bit sRGB drawn.
    pub(crate) fn map8(&self, rgb: [f32; 3]) -> [u8; 3] {
        let t = tables();
        let l = match self.transfer {
            YuvTransfer::Pq => rgb.map(|c| lookup(&t.pq, c)),
            YuvTransfer::Hlg => hlg_ootf(rgb.map(|c| lookup(&t.hlg, c)), weights(self.primaries)),
            YuvTransfer::Sdr => rgb.map(|c| lookup(&t.srgb, c)),
        };
        let eetf = self.curve.as_deref().map(|c| |m| c.at(m));
        finish(l, self.primaries, eetf, 1.0).map(|c| (lookup(&t.encode, c) * 255.0 + 0.5) as u8)
    }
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

    /// The constants are what their formulas give, and the source peak is
    /// a PQ stream's own, else the nominal one.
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
        assert!(near(PQ_WHITE, pq_inverse(1.0), 5e-5));
        // BT.2390's knee from 1000 cd/m²: 1.5 × 0.77237 − 0.5, about 88
        // cd/m² in linear light.
        assert!(near(knee(PQ_PEAK), 0.658_555_4, 1e-6));
        assert!(near(
            pq_eotf(knee(PQ_PEAK) * PQ_PEAK) * WHITE_NITS,
            87.84,
            0.05
        ));
        use YuvTransfer::*;
        assert_eq!(source_peak(Pq, 0), PQ_PEAK);
        assert_eq!(source_peak(Hlg, 0), PQ_PEAK);
        assert_eq!(
            source_peak(Hlg, 4000),
            PQ_PEAK,
            "HLG's display, whatever it says"
        );
        assert_eq!(source_peak(Sdr, 4000), 0.0);
        assert!(near(source_peak(Pq, 1000), PQ_PEAK, 5e-5));
        assert!(near(source_peak(Pq, 203), PQ_WHITE, 5e-5));
        assert_eq!(source_peak(Pq, u16::MAX), source_peak(Pq, 10000));
        assert!(near(source_peak(Pq, 10000), 1.0, 1e-5));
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
        let constants: [(&str, f32); 23] = [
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
            ("0.5806889", PQ_WHITE),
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
            assert_eq!(js.matches("0.5806889").count(), 2);
            assert_eq!(js.matches("max(hdr.w, 1.0)").count(), 2);
        }
        for (name, source) in sources {
            for (text, _) in constants {
                assert!(source.contains(text), "{name} lacks {text}");
            }
            // The headroom (`top`): at least SDR white, for PQ and HLG.
            assert!(
                source.contains("max(hdr.w, 1.0)"),
                "{name} lacks the headroom"
            );
            for text in ["0.2627", "0.678", "0.0593", "0.2126", "0.7152", "0.0722"] {
                assert!(source.contains(text), "{name} lacks {text}");
            }
        }
    }

    /// The EETF from the nominal peak leaves light below its knee alone,
    /// rises steadily, and brings the peak (and past it) to white; SDR
    /// white comes to about 78%, as BT.2390 compresses from the knee.
    #[test]
    fn the_eetf_keeps_the_low_range_and_ends_at_white() {
        let knee = pq_eotf(knee(PQ_PEAK) * PQ_PEAK);
        let top = PEAK_NITS / WHITE_NITS;
        for m in [0.0f32, 0.1, 0.3, knee - 1e-3] {
            assert_eq!(eetf(m, PQ_PEAK), m);
        }
        assert!(
            near(eetf(knee + 1e-4, PQ_PEAK), knee + 1e-4, 1e-4),
            "continuous"
        );
        assert!(
            near(eetf(top, PQ_PEAK), 1.0, 1e-4),
            "{}",
            eetf(top, PQ_PEAK)
        );
        assert!(
            near(eetf(PQ_WHITES, PQ_PEAK), 1.0, 1e-4),
            "past the peak: white"
        );
        assert!(
            near(eetf(1.0, PQ_PEAK), 0.7835, 0.002),
            "{}",
            eetf(1.0, PQ_PEAK)
        );
        let mut last = 0.0;
        for i in 0..=200 {
            let m = top * i as f32 / 200.0;
            let v = eetf(m, PQ_PEAK);
            assert!(v >= last - 1e-6 && v <= 1.0 + 1e-4, "{m}: {v} after {last}");
            last = v;
        }
    }

    /// The stream's peak moves the curve: whatever the peak, it comes to
    /// white and the low range is kept; the brighter the peak, the more a
    /// light between is compressed (SDR white, from 400 cd/m², about 90%;
    /// from 1000, 78%; from 4000, 63%); a peak at or under SDR white leaves
    /// light as it is. HLG keeps its display's 1000 cd/m².
    #[test]
    fn the_peak_moves_the_eetf() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        let mut white_at = Vec::new();
        for peak in [300u16, 400, 1000, 4000, 10000] {
            let src = source_peak(Pq, peak);
            let top = f32::from(peak) / WHITE_NITS;
            assert!(
                near(eetf(top, src), 1.0, 2e-4),
                "{peak}: {}",
                eetf(top, src)
            );
            assert_eq!(eetf(0.1, src), 0.1, "{peak}: under every knee");
            // Never down by more than f32's rounding: at the top the curve
            // flattens out (its slope is 0 at the peak), and PQ's steep
            // EOTF there turns a step of rounding into some hundred-
            // thousandths (4e-5 on CI from 10000 cd/m²), as at the peak
            // itself (2e-4 above).
            let mut last = 0.0;
            for i in 0..=200 {
                let v = eetf(top * i as f32 / 200.0, src);
                assert!(v >= last - 2e-4, "{peak}: steady at {i}: {v} after {last}");
                last = v;
            }
            white_at.push(eetf(1.0, src));
        }
        assert!(white_at.windows(2).all(|w| w[0] > w[1]), "{white_at:?}");
        assert!(near(white_at[1], 0.9029, 0.002), "{white_at:?}");
        assert!(near(white_at[2], 0.7835, 0.002), "{white_at:?}");
        assert!(near(white_at[3], 0.6302, 0.002), "{white_at:?}");
        // 150 cd/m²: nothing to compress, nothing brighter than white.
        let dim = source_peak(Pq, 150);
        for m in [0.1f32, 0.5, 0.7, 1.0] {
            assert_eq!(eetf(m, dim), m);
        }
        assert!(Curve::of(dim).is_none());
        // Pictures: a 1000 cd/m² gray is white from a 1000 cd/m² peak, and
        // less from 4000; HLG is the same whatever its stream says.
        let gray = |e: f32, t, peak| map([e; 3], t, Bt2020, peak)[0];
        assert!(near(gray(PQ_PEAK, Pq, 0), 1.0, 1e-3));
        assert!(near(gray(PQ_PEAK, Pq, 1000), 1.0, 1e-3));
        // From 4000 cd/m² a 1000 cd/m² gray is 95.4% of SDR white, 0.9796
        // encoded (BT.2390 worked through in f64).
        assert!(
            near(gray(PQ_PEAK, Pq, 4000), 0.9796, 1e-3),
            "{}",
            gray(PQ_PEAK, Pq, 4000)
        );
        assert!(
            near(gray(0.3, Pq, 4000), gray(0.3, Pq, 0), 1e-6),
            "under the knee"
        );
        assert_eq!(gray(0.75, Hlg, 4000), gray(0.75, Hlg, 0));
        assert_eq!(gray(0.6, Sdr, 4000), gray(0.6, Sdr, 0));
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
        let gray = |e: f32, t, p| map([e; 3], t, p, 0);
        let g50 = gray(0.440_282, Pq, Bt2020);
        assert!(near(g50[0], srgb_encode(50.0 / 203.0), 1e-3), "{g50:?}");
        let g100 = gray(0.508_078, Pq, Bt2020);
        // (99.4 cd/m²: 0.7284 encoded, where 100 would be 0.7305.)
        let compressed = srgb_encode(eetf(100.0 / 203.0, PQ_PEAK));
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
            near(hlg_white[0], srgb_encode(eetf(1.0, PQ_PEAK)), 2e-3),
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
            let back = map(to2020, Sdr, Bt2020, 0);
            for c in 0..3 {
                assert!(near(back[c], rgb[c], 2e-3), "{rgb:?}: {back:?}");
            }
        }
        let green = map([0.0, 1.0, 0.0], Sdr, Bt2020, 0);
        assert_eq!((green[0], green[2]), (0.0, 0.0), "{green:?}");
        assert!(near(green[1], 1.0, 1e-6), "{green:?}");
    }

    /// A headroom of 1 (or less, or none said) is an SDR target, step for
    /// step: the EETF aims at SDR white's own constant, every picture is
    /// clipped at 1, and its colors come out bit for bit as on an SDR
    /// target (which the tests above hold to their values).
    #[test]
    fn a_headroom_of_one_is_sdr_exactly() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        for h in [1.0f32, 0.5, 0.0, -2.0, f32::NAN] {
            assert_eq!(target_peak(h).to_bits(), PQ_WHITE.to_bits(), "{h}");
            for t in [Sdr, Pq, Hlg] {
                assert_eq!(top(t, h), 1.0, "{t:?} at {h}");
            }
        }
        for src in [PQ_PEAK, source_peak(Pq, 400), source_peak(Pq, 4000)] {
            for m in [0.0f32, 0.3, 0.9, 1.0, 3.0, 20.0, PQ_WHITES] {
                let sdr = eetf(m, src);
                assert_eq!(eetf_to(m, src, target_peak(1.0)).to_bits(), sdr.to_bits());
                assert!(sdr <= 1.0 + 1e-4, "{m} from {src}: {sdr}");
            }
        }
        for (t, p, peak) in [
            (Pq, Bt2020, 0),
            (Pq, Bt709, 4000),
            (Hlg, Bt2020, 0),
            (Sdr, Bt2020, 0),
        ] {
            for e in [0.0f32, 0.25, 0.5, 0.6, 0.75, 0.9, 1.0] {
                for rgb in [[e; 3], [e, 0.2, 0.9], [1.0, e, 0.0]] {
                    let sdr = map(rgb, t, p, peak);
                    for h in [1.0f32, 0.25] {
                        let at = map_at(rgb, t, p, peak, h);
                        assert_eq!(
                            at.map(f32::to_bits),
                            sdr.map(f32::to_bits),
                            "{rgb:?} at {h}"
                        );
                    }
                    assert!(sdr.iter().all(|&c| (0.0..=1.0).contains(&c)), "{sdr:?}");
                }
            }
        }
    }

    /// On a target with headroom the tone curve takes a picture's peak to
    /// the headroom times SDR white rather than to SDR white: at a headroom
    /// of 4, a 1000 cd/m² PQ peak (and anything brighter, and a 4000 cd/m²
    /// stream's peak) comes to 4, encoded past 1 as the sRGB transfer goes
    /// on. Light under the knee, which is higher now (about 730 cd/m²), is
    /// as it was, so SDR white is SDR white (where an SDR target has it at
    /// 78%) and 300 cd/m² is 300; a stream whose peak the display shows as
    /// it is (600 cd/m², under 4 × 203) isn't compressed at all. HLG's
    /// peak comes to the headroom too and its reference white stays SDR
    /// white; an SDR picture stays within SDR white. The headroom stops at
    /// PQ's 10000 cd/m².
    #[test]
    fn the_peak_comes_to_the_headroom() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        let near_rel = |a: f32, b: f32, rel: f32| (a - b).abs() <= rel * b.abs().max(1.0);
        let light = |e: f32, t, peak, h| srgb_decode(map_at([e; 3], t, Bt2020, peak, h)[0]);
        let four = 4.0f32;
        let dst = target_peak(four);
        assert!(near(pq_eotf(dst), four, 1e-3), "{}", pq_eotf(dst));
        assert_eq!(top(Pq, four), four);
        assert_eq!(top(Hlg, four), four);
        assert_eq!(top(Sdr, four), 1.0);
        // The peak, past it, and a brighter stream's peak: 4.
        assert!(
            near_rel(light(PQ_PEAK, Pq, 0, four), four, 2e-3),
            "{}",
            light(PQ_PEAK, Pq, 0, four)
        );
        assert!(near_rel(light(1.0, Pq, 0, four), four, 2e-3));
        let p4000 = source_peak(Pq, 4000);
        assert!(near_rel(light(p4000, Pq, 4000, four), four, 2e-3));
        assert!(
            map_at([1.0; 3], Pq, Bt709, 0, four)[0] > 1.5,
            "encoded past 1"
        );
        // The knee: about 730 cd/m² from a 1000 cd/m² peak.
        let knee_nits = pq_eotf(knee_to(PQ_PEAK, dst) * PQ_PEAK) * WHITE_NITS;
        assert!(near(knee_nits, 731.6, 1.0), "{knee_nits}");
        for nits in [50.0f32, 203.0, 300.0, 600.0] {
            let m = nits / WHITE_NITS;
            assert_eq!(eetf_to(m, PQ_PEAK, dst), m, "{nits} under the knee");
            let got = light(pq_inverse(m), Pq, 0, four);
            assert!(near_rel(got, m, 2e-3), "{nits}: {got}");
        }
        assert!(near(eetf(1.0, PQ_PEAK), 0.7835, 0.002), "SDR white on SDR");
        // A 600 cd/m² stream on a 812 cd/m² display: as it is.
        let p600 = source_peak(Pq, 600);
        assert!(knee_to(p600, dst) >= 1.0);
        for m in [0.5f32, 1.0, 2.0, 600.0 / WHITE_NITS] {
            assert_eq!(eetf_to(m, p600, dst), m);
        }
        // Steady, and never past the headroom: to within f32's rounding,
        // which near the curve's flat top at 4 is a few times what it is at
        // SDR white.
        let mut last = 0.0;
        for i in 0..=200 {
            let m = PQ_WHITES * i as f32 / 200.0;
            let v = eetf_to(m, PQ_PEAK, dst);
            assert!(
                v >= last - 8e-4 && v <= four + 2e-3,
                "{m}: {v} after {last}"
            );
            last = v;
        }
        // HLG: the peak to 4, reference white (75%) to SDR white.
        assert!(near_rel(light(1.0, Hlg, 0, four), four, 2e-3));
        assert!(
            near(light(0.75, Hlg, 0, four), 1.0, 3e-3),
            "{}",
            light(0.75, Hlg, 0, four)
        );
        // SDR, in BT.2020's primaries: as on an SDR target.
        for rgb in [[0.8f32, 0.3, 0.1], [0.0, 1.0, 0.0], [1.0; 3]] {
            assert_eq!(map_at(rgb, Sdr, Bt2020, 0, four), map(rgb, Sdr, Bt2020, 0));
        }
        // A saturated color keeps its hue: its channels scale together
        // below the headroom, the brightest at it.
        let red = map_at([1.0, 0.4, 0.4], Pq, Bt709, 0, four).map(srgb_decode);
        assert!(
            near_rel(red[0], four, 2e-3) && near(red[1], red[2], 1e-4),
            "{red:?}"
        );
        // Past PQ's top: 10000 cd/m².
        assert!(near(target_peak(1000.0), 1.0, 1e-5));
        assert_eq!(target_peak(1000.0), target_peak(PQ_WHITES));
    }

    /// The tables agree with the steps computed, to within one 8-bit step,
    /// over every transfer and primaries, peaks from under SDR white to
    /// PQ's top, and colors across the range.
    #[test]
    fn the_tables_agree_with_the_computed_steps() {
        use YuvPrimaries::*;
        use YuvTransfer::*;
        let mut worst = 0u8;
        for (t, p, peak) in [
            (Pq, Bt2020, 0),
            (Pq, Bt709, 0),
            (Pq, Bt2020, 150),
            (Pq, Bt2020, 400),
            (Pq, Bt2020, 4000),
            (Pq, Bt709, 10000),
            (Hlg, Bt2020, 0),
            (Hlg, Bt709, 600),
            (Sdr, Bt2020, 0),
        ] {
            let table = ToSdr::new(t, p, peak);
            for r in 0..=16 {
                for g in 0..=16 {
                    for b in 0..=16 {
                        let rgb = [r, g, b].map(|v| v as f32 / 16.0);
                        let exact = map(rgb, t, p, peak).map(|c| (c * 255.0 + 0.5) as u8);
                        let read = table.map8(rgb);
                        for c in 0..3 {
                            worst = worst.max(exact[c].abs_diff(read[c]));
                        }
                    }
                }
            }
        }
        assert!(worst <= 1, "off by {worst}");
    }
}
