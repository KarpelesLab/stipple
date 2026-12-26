//! External images on Direct3D 11: a DXGI shared handle opened as a
//! texture on the executor's device (`ID3D11Device1::OpenSharedResource1`
//! for an NT handle, `ID3D11Device::OpenSharedResource` for a legacy one)
//! and sampled through a shader resource view in the texture's own format.
//! A YUV texture is sampled through two views, which `quad_yuv_ps`
//! converts with the image's color space (and tone maps where it says
//! it's PQ or HLG): NV12 (`DXGI_FORMAT_NV12`), its luma plane as
//! `R8_UNORM` and its chroma plane as `R8G8_UNORM`; P010
//! (`DXGI_FORMAT_P010`, a 10-bit stream's), as `R16_UNORM` and
//! `R16G16_UNORM`, read at 10 bits (the matrix scaled for a code times 64
//! over 65535). No pixel is copied. P010 is said to be imported only where
//! the device samples it (`CheckFormatSupport`).
//!
//! Imports are cached by the image's identity, and the images the last
//! frame drew are held until the next one begins.

use super::*;
use crate::platform::external::YuvConvert;
use crate::render::{ExternalFormat, ExternalImage};

/// `ID3D11Device::OpenSharedResource`.
const VT_DEVICE_OPEN_SHARED_RESOURCE: usize = 28;
/// `ID3D11Device::CheckFormatSupport`.
const VT_DEVICE_CHECK_FORMAT_SUPPORT: usize = 29;
/// `ID3D11Device1::OpenSharedResource1`.
const VT_DEVICE1_OPEN_SHARED_RESOURCE1: usize = 48;
/// `ID3D11Device1`.
const IID_ID3D11_DEVICE1: Guid = Guid {
    data1: 0xa04b_fb29,
    data2: 0x08ef,
    data3: 0x43d6,
    data4: [0xa4, 0x9c, 0xa9, 0xbd, 0xbd, 0xcb, 0xe6, 0x86],
};
#[cfg(test)]
const DXGI_FORMAT_NV12: u32 = 103;
/// A 10-bit stream's two planes, and the views they're sampled through.
const DXGI_FORMAT_P010: u32 = 104;
const DXGI_FORMAT_R16_UNORM: u32 = 56;
const DXGI_FORMAT_R16G16_UNORM: u32 = 35;
const D3D11_SRV_DIMENSION_TEXTURE2D: u32 = 4;
/// `D3D11_FORMAT_SUPPORT_TEXTURE2D` and `_SHADER_SAMPLE`.
const FORMAT_SUPPORT_TEXTURE2D: u32 = 0x20;
const FORMAT_SUPPORT_SHADER_SAMPLE: u32 = 0x200;

/// `D3D11_SHADER_RESOURCE_VIEW_DESC` for a 2D texture (the union's other
/// members are at most 16 bytes, as `Texture2D` and the padding).
#[repr(C)]
struct SrvDesc {
    format: u32,
    dimension: u32,
    most_detailed_mip: u32,
    mip_levels: u32,
    _rest: [u32; 2],
}

/// An external image's texture and its views.
struct Opened {
    _tex: Com,
    srv: Com,
    /// A YUV texture's chroma view.
    chroma: Option<Com>,
}

struct Import {
    image: Weak<ExternalImage>,
    /// `None` if it couldn't be opened.
    opened: Option<Opened>,
    used: u64,
}

/// The views an external image is drawn from: one, or a YUV texture's
/// luma and chroma and how they're converted.
#[derive(Clone, Copy, Debug)]
pub(super) struct Views {
    pub srv: *mut c_void,
    pub chroma: Option<(*mut c_void, YuvConvert)>,
}

/// The executor's imports.
#[derive(Default)]
pub(super) struct Imports {
    map: HashMap<usize, Import>,
    held: Vec<Arc<ExternalImage>>,
    /// The device samples P010 textures (asked the first frame).
    p010: Option<bool>,
}

/// The formats of the planes' views of a two-plane YUV texture in
/// `format`, luma's then chroma's; `None` for one viewed whole.
fn plane_formats(format: ExternalFormat) -> Option<[u32; 2]> {
    match format {
        ExternalFormat::Nv12 => Some([DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM]),
        ExternalFormat::P010 => Some([DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM]),
        _ => None,
    }
}

/// What the executor imports without a copy: P010 too where the device
/// samples it (`p010`).
fn native_formats(p010: bool) -> &'static [ExternalFormat] {
    const BASE: [ExternalFormat; 5] = [
        ExternalFormat::Rgba8,
        ExternalFormat::Bgra8,
        ExternalFormat::Rgbx8,
        ExternalFormat::Bgrx8,
        ExternalFormat::Nv12,
    ];
    const WITH_P010: [ExternalFormat; 6] = [
        ExternalFormat::Rgba8,
        ExternalFormat::Bgra8,
        ExternalFormat::Rgbx8,
        ExternalFormat::Bgrx8,
        ExternalFormat::Nv12,
        ExternalFormat::P010,
    ];
    if p010 { &WITH_P010 } else { &BASE }
}

/// Whether `device` makes 2D textures of `format` and samples them.
unsafe fn samples(device: *mut c_void, format: u32) -> bool {
    let mut support = 0u32;
    let hr = unsafe {
        com!(device, VT_DEVICE_CHECK_FORMAT_SUPPORT, (u32, *mut u32) -> Hresult,
            format, &mut support)
    };
    let want = FORMAT_SUPPORT_TEXTURE2D | FORMAT_SUPPORT_SHADER_SAMPLE;
    hr >= 0 && support & want == want
}

impl Imports {
    /// A frame begins on `device`: let go of the last frame's images, and
    /// free the imports of images gone or not drawn lately.
    pub(super) fn begin(&mut self, device: *mut c_void, count: u64) {
        self.held.clear();
        self.map.retain(|_, i| {
            i.image.strong_count() > 0 && count.saturating_sub(i.used) < TEXTURE_KEEP_FRAMES
        });
        let p010 = *self
            .p010
            .get_or_insert_with(|| unsafe { samples(device, DXGI_FORMAT_P010) });
        crate::platform::external::note_native(native_formats(p010));
    }

    /// The shader resource views of `image`'s texture, opened on `device`
    /// unless it's cached; `None` if it isn't a shared handle or can't be
    /// opened here.
    pub(super) unsafe fn get(
        &mut self,
        device: *mut c_void,
        image: &Arc<ExternalImage>,
        count: u64,
    ) -> Option<Views> {
        let key = Arc::as_ptr(image) as usize;
        if self
            .map
            .get(&key)
            .is_some_and(|i| !i.image.upgrade().is_some_and(|i| Arc::ptr_eq(&i, image)))
        {
            self.map.remove(&key);
        }
        let i = self.map.entry(key).or_insert_with(|| Import {
            image: Arc::downgrade(image),
            opened: unsafe { open(device, image) },
            used: count,
        });
        i.used = count;
        if !self.held.iter().any(|h| Arc::ptr_eq(h, image)) {
            self.held.push(image.clone());
        }
        let scale = image.format().sample_scale();
        i.opened.as_ref().map(|o| Views {
            srv: o.srv.ptr(),
            chroma: o
                .chroma
                .as_ref()
                .map(|c| (c.ptr(), image.yuv_color().convert(scale))),
        })
    }
}

/// A view of the 2D texture `tex` in `format` (a YUV texture's plane).
unsafe fn plane_view(device: *mut c_void, tex: *mut c_void, format: u32) -> Option<Com> {
    let desc = SrvDesc {
        format,
        dimension: D3D11_SRV_DIMENSION_TEXTURE2D,
        most_detailed_mip: 0,
        mip_levels: 1,
        _rest: [0; 2],
    };
    let mut v = std::ptr::null_mut();
    let hr = unsafe {
        com!(device, VT_DEVICE_CREATE_SRV,
            (*mut c_void, *const SrvDesc, *mut *mut c_void) -> Hresult,
            tex, &desc, &mut v)
    };
    (hr >= 0 && !v.is_null()).then(|| Com(v))
}

/// Open `image`'s shared handle on `device` and view it.
unsafe fn open(device: *mut c_void, image: &ExternalImage) -> Option<Opened> {
    use crate::platform::external::Handle;
    let Handle::Dxgi { handle, nt } = image.handle() else {
        return None;
    };
    unsafe {
        let mut tex = std::ptr::null_mut();
        let hr = if *nt {
            let mut dev1 = std::ptr::null_mut();
            let hr = com!(device, VT_QUERY_INTERFACE, (*const Guid, *mut *mut c_void) -> Hresult,
                &IID_ID3D11_DEVICE1, &mut dev1);
            if hr < 0 || dev1.is_null() {
                return None;
            }
            let dev1 = Com(dev1);
            com!(dev1.ptr(), VT_DEVICE1_OPEN_SHARED_RESOURCE1,
                (*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
                *handle, &IID_ID3D11_TEXTURE2D, &mut tex)
        } else {
            com!(device, VT_DEVICE_OPEN_SHARED_RESOURCE,
                (*mut c_void, *const Guid, *mut *mut c_void) -> Hresult,
                *handle, &IID_ID3D11_TEXTURE2D, &mut tex)
        };
        if hr < 0 || tex.is_null() {
            return None;
        }
        let tex = Com(tex);
        if let Some([luma, chroma]) = plane_formats(image.format()) {
            let srv = plane_view(device, tex.ptr(), luma)?;
            let chroma = plane_view(device, tex.ptr(), chroma)?;
            return Some(Opened {
                _tex: tex,
                srv,
                chroma: Some(chroma),
            });
        }
        let srv = view(device, VT_DEVICE_CREATE_SRV, tex.ptr()).ok()?;
        Some(Opened {
            _tex: tex,
            srv,
            chroma: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::geometry::{Rect, Size};
    use crate::gpu::renderer::Executor;
    use crate::platform::external::YuvColor;
    use crate::render::external::{CropRect, YuvColorSpace, YuvPrimaries, YuvTransfer};
    use crate::render::{Color, ImageOptions, Scene, SoftwareRenderer};

    /// A shared texture, the device it was made on, its legacy shared
    /// handle, and the bytes it was made of.
    type Shared = Result<(Com, Com, *mut c_void, Vec<u8>), String>;

    /// A shared NV12 texture (luma rising left to right, chroma red on the
    /// left half and blue on the right), made on a device of its own as a
    /// video decoder would, and its legacy shared handle; with the bytes.
    unsafe fn shared_nv12(w: u32, h: u32) -> Shared {
        let mut bytes = vec![0u8; (w * h * 3 / 2) as usize];
        for y in 0..h {
            for x in 0..w {
                bytes[(y * w + x) as usize] = 60 + (x * 160 / w) as u8;
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let (cb, cr) = if x < w / 4 { (90, 220) } else { (220, 100) };
                let at = (w * h + y * w + x * 2) as usize;
                bytes[at] = cb;
                bytes[at + 1] = cr;
            }
        }
        unsafe { shared_of(DXGI_FORMAT_NV12, w, h, w, bytes) }
    }

    /// A shared `w`×`h` P010 texture, as a 10-bit stream's decoder makes
    /// it: its luma's codes `luma(x, y)` and its chroma's `chroma(x, y)`
    /// (per 2×2 block), each 10 bits at the top of a little-endian 16-bit
    /// sample, the low 6 bits zero.
    unsafe fn shared_p010(
        w: u32,
        h: u32,
        luma: impl Fn(u32, u32) -> u16,
        chroma: impl Fn(u32, u32) -> (u16, u16),
    ) -> Shared {
        let pitch = w * 2;
        let mut bytes = vec![0u8; (pitch * h * 3 / 2) as usize];
        let mut put = |at: u32, code: u16| {
            bytes[at as usize..at as usize + 2].copy_from_slice(&(code << 6).to_le_bytes());
        };
        for y in 0..h {
            for x in 0..w {
                put(y * pitch + x * 2, luma(x, y));
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let (cb, cr) = chroma(x, y);
                let at = pitch * h + y * pitch + x * 4;
                put(at, cb);
                put(at + 2, cr);
            }
        }
        unsafe { shared_of(DXGI_FORMAT_P010, w, h, pitch, bytes) }
    }

    /// A shared `w`×`h` texture in the two-plane YUV `format` of `bytes`
    /// (rows `pitch` bytes apart, the chroma after the luma), as
    /// [`shared_nv12`] makes it.
    unsafe fn shared_of(format: u32, w: u32, h: u32, pitch: u32, bytes: Vec<u8>) -> Shared {
        unsafe {
            let (device, ctx, _) = create_device().map_err(|e| e.to_string())?;
            eprintln!(
                "DXGI format {format}: sampled as a 2D texture, by CheckFormatSupport: {}",
                samples(device.ptr(), format)
            );
            let mut desc = Texture2dDesc::new(
                w,
                h,
                format,
                D3D11_USAGE_DEFAULT,
                D3D11_BIND_SHADER_RESOURCE,
                0,
            );
            desc.MiscFlags = D3D11_RESOURCE_MISC_SHARED;
            let data = SubresourceData {
                pSysMem: bytes.as_ptr().cast(),
                SysMemPitch: pitch,
                SysMemSlicePitch: 0,
            };
            let mut tex = std::ptr::null_mut();
            let hr = com!(device.ptr(), VT_DEVICE_CREATE_TEXTURE2D,
                (*const Texture2dDesc, *const SubresourceData, *mut *mut c_void) -> Hresult,
                &desc, &data, &mut tex);
            if hr < 0 || tex.is_null() {
                return Err(format!(
                    "CreateTexture2D (shared, DXGI format {format}) failed ({:#x})",
                    hr as u32
                ));
            }
            let tex = Com(tex);
            let mut res = std::ptr::null_mut();
            let hr = com!(tex.ptr(), VT_QUERY_INTERFACE, (*const Guid, *mut *mut c_void) -> Hresult,
                &IID_IDXGI_RESOURCE, &mut res);
            if hr < 0 || res.is_null() {
                return Err("QueryInterface(IDXGIResource) failed".into());
            }
            let res = Com(res);
            let mut handle = std::ptr::null_mut();
            let hr = com!(res.ptr(), VT_DXGI_RESOURCE_GET_SHARED_HANDLE,
                (*mut *mut c_void) -> Hresult, &mut handle);
            if hr < 0 || handle.is_null() {
                return Err(format!("GetSharedHandle failed ({:#x})", hr as u32));
            }
            com!(ctx.ptr(), VT_CTX_FLUSH, () -> ());
            Ok((device, tex, handle, bytes))
        }
    }

    /// A YUV texture's planes are viewed in the formats its shader reads:
    /// NV12's as 8-bit red and red-green, P010's as 16-bit ones, whose
    /// samples (a 10-bit code times 64, over 65535) the matrix is scaled
    /// for; P010 is said to be imported only where the device samples it.
    #[test]
    fn a_ten_bit_texture_is_viewed_as_sixteen_bit_planes() {
        assert_eq!(
            plane_formats(ExternalFormat::P010),
            Some([DXGI_FORMAT_R16_UNORM, DXGI_FORMAT_R16G16_UNORM])
        );
        assert_eq!(
            plane_formats(ExternalFormat::Nv12),
            Some([DXGI_FORMAT_R8_UNORM, DXGI_FORMAT_R8G8_UNORM])
        );
        assert_eq!(plane_formats(ExternalFormat::Bgra8), None);
        for code in [0u32, 64, 512, 940, 1023] {
            let sample = (code << 6) as f32 / 65535.0;
            let read = sample * ExternalFormat::P010.sample_scale();
            assert!((read - code as f32 / 1020.0).abs() < 1e-6, "{code}");
        }
        assert_eq!(ExternalFormat::Nv12.sample_scale(), 1.0);
        assert!(native_formats(true).contains(&ExternalFormat::P010));
        assert!(!native_formats(false).contains(&ExternalFormat::P010));
        assert!(native_formats(false).contains(&ExternalFormat::Nv12));
        // The constants against dxgiformat.h's enum.
        assert_eq!(
            (
                DXGI_FORMAT_P010,
                DXGI_FORMAT_R16_UNORM,
                DXGI_FORMAT_R16G16_UNORM
            ),
            (104, 56, 35)
        );
    }

    /// An NV12 texture shared by another device is opened, sampled through
    /// its two plane views, converted in the shader, and drawn as the CPU
    /// converts the same bytes; nothing is uploaded.
    #[test]
    fn a_shared_nv12_texture_is_drawn_without_an_upload() {
        let (w, h) = (32u32, 16u32);
        let shared = unsafe { shared_nv12(w, h) };
        let color = YuvColorSpace::default().into();
        draws_as_the_cpu(
            "shared NV12",
            ExternalFormat::Nv12,
            (w, h),
            shared,
            None,
            color,
        );
    }

    /// A shared NV12 texture whose picture is a crop of it (a decoder's
    /// aligned rows and lines), the texture around it white and green: the
    /// crop is sampled alone, scaled up smoothly, as the CPU draws it.
    #[test]
    fn a_cropped_shared_nv12_texture_is_drawn_as_its_crop() {
        let (w, h) = (32u32, 16u32);
        let crop = CropRect::xywh(4, 2, 20, 10);
        let inside = |x: u32, y: u32| {
            (crop.x..crop.x + crop.width).contains(&x)
                && (crop.y..crop.y + crop.height).contains(&y)
        };
        let mut bytes = vec![0u8; (w * h * 3 / 2) as usize];
        for y in 0..h {
            for x in 0..w {
                bytes[(y * w + x) as usize] = if inside(x, y) {
                    50 + (x * 6 + y * 4) as u8
                } else {
                    235
                };
            }
        }
        for y in 0..h / 2 {
            for x in 0..w / 2 {
                let (cb, cr) = if inside(x * 2, y * 2) {
                    (110, 160)
                } else {
                    (16, 16)
                };
                let at = (w * h + y * w + x * 2) as usize;
                bytes[at] = cb;
                bytes[at + 1] = cr;
            }
        }
        let shared = unsafe { shared_of(DXGI_FORMAT_NV12, w, h, w, bytes) };
        let color = YuvColorSpace::default().into();
        let what = "cropped shared NV12";
        draws_as_the_cpu(
            what,
            ExternalFormat::Nv12,
            (w, h),
            shared,
            Some(crop),
            color,
        );
    }

    /// A P010 texture shared by another device (a 10-bit stream's frame,
    /// as Media Foundation hands it over) is opened, sampled through its
    /// two 16-bit plane views, converted at its 10 bits in the shader (codes
    /// a step apart, which 8 bits would merge), and drawn as the CPU
    /// converts the same samples; nothing is uploaded.
    #[test]
    fn a_shared_p010_texture_is_drawn_at_ten_bits_without_an_upload() {
        let (w, h) = (32u32, 16u32);
        let shared = unsafe {
            shared_p010(
                w,
                h,
                |x, y| 64 + (x * 27 + y * 3) as u16,
                |x, _| if x < w / 4 { (360, 880) } else { (880, 400) },
            )
        };
        let color = YuvColorSpace::Bt709Limited.into();
        draws_as_the_cpu(
            "shared P010",
            ExternalFormat::P010,
            (w, h),
            shared,
            None,
            color,
        );
    }

    /// A shared P010 texture of an HDR10 picture (PQ, BT.2020, its peak
    /// said), a crop of it shown: tone mapped in the shader from that peak
    /// as the CPU maps it, the texture around the crop left out.
    #[test]
    fn a_cropped_hdr_p010_texture_is_tone_mapped_as_the_cpu_maps_it() {
        let (w, h) = (32u32, 16u32);
        let crop = CropRect::xywh(2, 2, 26, 12);
        let inside = |x: u32, y: u32| {
            (crop.x..crop.x + crop.width).contains(&x)
                && (crop.y..crop.y + crop.height).contains(&y)
        };
        let shared = unsafe {
            shared_p010(
                w,
                h,
                // From near black past the knee and white, in PQ.
                |x, y| {
                    if inside(x, y) {
                        80 + (x * 26 + y * 4) as u16
                    } else {
                        1000
                    }
                },
                |x, y| {
                    if !inside(x * 2, y * 2) {
                        (64, 64)
                    } else if x < w / 4 {
                        (420, 600)
                    } else {
                        (600, 470)
                    }
                },
            )
        };
        let color = YuvColor {
            space: YuvColorSpace::Bt2020Limited,
            transfer: YuvTransfer::Pq,
            primaries: YuvPrimaries::Bt2020,
            peak: 1500,
        };
        let what = "cropped HDR P010";
        draws_as_the_cpu(
            what,
            ExternalFormat::P010,
            (w, h),
            shared,
            Some(crop),
            color,
        );
    }

    /// Draw the shared `w`×`h` texture `shared` in `format` (with `crop`,
    /// if given), its picture in `color`, on Direct3D 11 and on the CPU
    /// (its bytes converted), and check they agree and nothing was
    /// uploaded.
    fn draws_as_the_cpu(
        what: &str,
        format: ExternalFormat,
        (w, h): (u32, u32),
        shared: Shared,
        crop: Option<CropRect>,
        color: YuvColor,
    ) {
        let (_device, _tex, handle, bytes) = match shared {
            Ok(t) => t,
            Err(e) => {
                eprintln!("skipping: no shared {format:?} texture: {e}");
                return;
            }
        };
        let size = PhysicalSize::new(w, h);
        let pitch =
            format.plane_extent(0, size).0 as usize * format.plane_extent(0, size).2 as usize;
        let luma = pitch * h as usize;
        let planes = [(&bytes[..luma], pitch), (&bytes[luma..], pitch)];
        let pixels = crate::platform::external::to_rgba(format, size, &planes, color).unwrap();
        let mut image = unsafe { ExternalImage::dxgi_shared_handle(handle, false, size, format) }
            .unwrap()
            .color_space(color.space)
            .transfer(color.transfer)
            .primaries(color.primaries)
            .cpu_pixels(Arc::new(pixels));
        if color.peak > 0 {
            image = image.peak_luminance(color.peak);
        }
        if let Some(crop) = crop {
            image = image.crop(crop);
        }
        let image = Arc::new(image);
        // At its size, nearest; a crop scaled up smoothly beside it too.
        let shown = image.size();
        let (sw, sh) = (shown.width as f64, shown.height as f64);
        let frame = match crop {
            Some(_) => PhysicalSize::new(24 + shown.width * 3, 16 + shown.height * 2),
            None => PhysicalSize::new(16 + shown.width, 16 + shown.height),
        };
        let mut scene = Scene::new(Size::new(frame.width as f64, frame.height as f64));
        let opts = ImageOptions::new().nearest();
        let src = Rect::from_xywh(0.0, 0.0, sw, sh);
        scene.draw_external_region(src, Rect::from_xywh(8.0, 8.0, sw, sh), &image, &opts);
        if crop.is_some() {
            let smooth = Rect::from_xywh(16.0 + sw, 8.0, sw * 2.0, sh * 2.0);
            scene.draw_external(smooth, &image);
        }
        let bg = Color::rgb(20, 30, 40);
        let mut ex = match D3dExecutor::new() {
            Ok(e) => e,
            Err(e) => {
                eprintln!("skipping: no Direct3D 11 executor: {e}");
                return;
            }
        };
        let mut rasters = crate::gpu::ops::RasterCache::default();
        let plan = crate::gpu::ops::plan(&scene, bg, frame, &mut rasters);
        let gpu = ex.read_back(&plan).expect("drawn");
        let uploads = ex.uploads();
        let cpu = SoftwareRenderer::new()
            .background(bg)
            .render(scene.clone(), ScaleFactor::IDENTITY);
        let (mut sum, mut worst) = (0u64, 0u8);
        for (p, q) in gpu.as_bytes().iter().zip(cpu.as_bytes()) {
            let d = p.abs_diff(*q);
            sum += d as u64;
            worst = worst.max(d);
        }
        let mean = sum as f64 / gpu.as_bytes().len() as f64;
        eprintln!(
            "{what} on {}: mean {mean:.3}, worst {worst}, {uploads} uploads",
            ex.device()
        );
        assert!(mean < 1.5, "mean {mean}, worst {worst}");
        assert_eq!(uploads, 0, "imported, not uploaded");
    }
}
