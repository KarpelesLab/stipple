//! Which swapchain a window's frames go to: SDR, or for a window that asked
//! for HDR output on a display that shows light past SDR white
//! ([`Output`](crate::gpu::ops::Output)), an extended-range one: half
//! floats (`R16G16B16A16_SFLOAT`) in extended sRGB
//! (`VK_EXT_swapchain_colorspace`), where 1 is SDR white. Encoded
//! (`EXTENDED_SRGB_NONLINEAR`) takes the frame's values as they are, the
//! sRGB encoding carried on past 1 for a PQ or HLG picture's highlights;
//! linear (`EXTENDED_SRGB_LINEAR`, the one Android offered first) takes
//! them decoded, by a last pass (`decode.frag`). Plain Rust, tested on
//! every host; the executor's side is in `exec/hdr.rs`.

use super::sys::{
    COLOR_SPACE_EXTENDED_SRGB_LINEAR, COLOR_SPACE_EXTENDED_SRGB_NONLINEAR,
    COLOR_SPACE_SRGB_NONLINEAR, FORMAT_B8G8R8A8_UNORM, FORMAT_R8G8B8A8_UNORM,
    FORMAT_R16G16B16A16_SFLOAT, VkSurfaceFormatKHR,
};

/// What a swapchain's images hold.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum Kind {
    /// 8-bit sRGB values: the frame's, copied as they are.
    #[default]
    Sdr,
    /// Half floats in extended sRGB, encoded: the frame's values as they
    /// are.
    Extended,
    /// Half floats in linear extended sRGB: the frame's values decoded.
    ExtendedLinear,
}

impl Kind {
    /// Whether frames to it are extended-range.
    pub(crate) fn extended(self) -> bool {
        self != Kind::Sdr
    }
}

/// The format and color space of a swapchain on a surface offering
/// `formats`, and what its images hold: with `extended`, half floats in
/// extended sRGB where the surface offers them (encoded first, which takes
/// the frame as it is), else, and without `extended`, an 8-bit UNORM
/// format in sRGB (the frame's encoded values copied as they are: an sRGB
/// format would encode them again). `None` if the surface offers neither.
pub(crate) fn pick(formats: &[VkSurfaceFormatKHR], extended: bool) -> Option<(u32, u32, Kind)> {
    let offers = |format, space| {
        formats
            .iter()
            .any(|s| s.format == format && s.colorSpace == space)
    };
    if extended {
        let half = FORMAT_R16G16B16A16_SFLOAT;
        for (space, kind) in [
            (COLOR_SPACE_EXTENDED_SRGB_NONLINEAR, Kind::Extended),
            (COLOR_SPACE_EXTENDED_SRGB_LINEAR, Kind::ExtendedLinear),
        ] {
            if offers(half, space) {
                return Some((half, space, kind));
            }
        }
    }
    [FORMAT_B8G8R8A8_UNORM, FORMAT_R8G8B8A8_UNORM]
        .into_iter()
        .find(|&f| offers(f, COLOR_SPACE_SRGB_NONLINEAR))
        .map(|f| (f, COLOR_SPACE_SRGB_NONLINEAR, Kind::Sdr))
}

/// Whether `layer`'s frames may go to an extended-range swapchain: an
/// Android window that isn't transparent.
pub(crate) fn may_extend(layer: &crate::platform::GpuLayer) -> bool {
    matches!(
        layer,
        crate::platform::GpuLayer::Android { alpha: false, .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(format: u32, space: u32) -> VkSurfaceFormatKHR {
        VkSurfaceFormatKHR {
            format,
            colorSpace: space,
        }
    }

    /// What Android's swapchain offers with `VK_EXT_swapchain_colorspace`
    /// on a device with half-float buffers (abridged).
    fn android(nonlinear: bool) -> Vec<VkSurfaceFormatKHR> {
        let mut v = vec![
            f(FORMAT_R8G8B8A8_UNORM, COLOR_SPACE_SRGB_NONLINEAR),
            f(43, COLOR_SPACE_SRGB_NONLINEAR), // R8G8B8A8_SRGB
            f(FORMAT_R16G16B16A16_SFLOAT, COLOR_SPACE_SRGB_NONLINEAR),
            f(FORMAT_R16G16B16A16_SFLOAT, 1_000_104_013), // pass-through
            f(FORMAT_R16G16B16A16_SFLOAT, COLOR_SPACE_EXTENDED_SRGB_LINEAR),
        ];
        if nonlinear {
            v.push(f(
                FORMAT_R16G16B16A16_SFLOAT,
                COLOR_SPACE_EXTENDED_SRGB_NONLINEAR,
            ));
        }
        v
    }

    #[test]
    fn extended_frames_take_encoded_extended_srgb_first() {
        let half = FORMAT_R16G16B16A16_SFLOAT;
        assert_eq!(
            pick(&android(true), true),
            Some((half, COLOR_SPACE_EXTENDED_SRGB_NONLINEAR, Kind::Extended))
        );
        assert_eq!(
            pick(&android(false), true),
            Some((half, COLOR_SPACE_EXTENDED_SRGB_LINEAR, Kind::ExtendedLinear))
        );
    }

    /// Without extended sRGB (no `VK_EXT_swapchain_colorspace`, no
    /// half-float buffers), and for SDR frames, an 8-bit UNORM sRGB format.
    #[test]
    fn otherwise_an_8_bit_unorm_format() {
        let sdr = (FORMAT_R8G8B8A8_UNORM, COLOR_SPACE_SRGB_NONLINEAR, Kind::Sdr);
        assert_eq!(pick(&android(true), false), Some(sdr));
        let plain = [
            f(FORMAT_R8G8B8A8_UNORM, COLOR_SPACE_SRGB_NONLINEAR),
            f(FORMAT_R16G16B16A16_SFLOAT, COLOR_SPACE_SRGB_NONLINEAR),
        ];
        assert_eq!(pick(&plain, true), Some(sdr));
        // B8G8R8A8 first, where both are (Mesa on X11).
        let mesa = [
            f(FORMAT_R8G8B8A8_UNORM, COLOR_SPACE_SRGB_NONLINEAR),
            f(FORMAT_B8G8R8A8_UNORM, COLOR_SPACE_SRGB_NONLINEAR),
        ];
        assert_eq!(pick(&mesa, true).map(|p| p.0), Some(FORMAT_B8G8R8A8_UNORM));
        // Extended sRGB in an 8-bit format isn't taken.
        let narrow = [f(
            FORMAT_R8G8B8A8_UNORM,
            COLOR_SPACE_EXTENDED_SRGB_NONLINEAR,
        )];
        assert_eq!(pick(&narrow, true), None);
        assert_eq!(pick(&[], false), None);
    }

    #[test]
    fn only_opaque_android_windows_extend() {
        let android = |alpha| crate::platform::GpuLayer::Android {
            window: std::ptr::null_mut(),
            size: (10, 10),
            content: [0, 0, 10, 10],
            margin: [0; 4],
            alpha,
        };
        assert!(may_extend(&android(false)));
        assert!(!may_extend(&android(true)));
        assert!(!may_extend(&crate::platform::GpuLayer::Web));
        assert!(Kind::Extended.extended() && Kind::ExtendedLinear.extended());
        assert!(!Kind::Sdr.extended());
    }
}
