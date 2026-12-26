//! How far past SDR white a window's display shows light, for a window that
//! asked for HDR output (`WindowAttributes::hdr`) drawn with Direct3D 11.
//!
//! A monitor's display shows light past SDR white while its DXGI output is
//! in HDR mode (`IDXGIOutput6::GetDesc1` says it sends HDR10's signal,
//! `DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`): up to its peak
//! (`MaxLuminance`), SDR white being where the user put it (the SDR white
//! level, `DISPLAYCONFIG_SDR_WHITE_LEVEL`, of the display the output's GDI
//! device is shown on). Its headroom is the one over the other
//! (`DisplayLight` in `gpu/d3d/abi.rs`); the executor takes SDR white from
//! here too, to decode an extended-range frame into an scRGB swap chain
//! (`gpu/d3d/scene.rs`).
//!
//! What a monitor shows is read once and kept until the displays change:
//! `WM_DISPLAYCHANGE` (a mode, HDR turned on or off), `WM_SETTINGCHANGE`,
//! or the DXGI factory it was read through no longer current
//! (`IDXGIFactory1::IsCurrent`, asked before each of such a window's
//! frames). Such a window redraws on those messages and when it moves to
//! another monitor (`WM_WINDOWPOSCHANGED`, `WM_DPICHANGED`), its next frame
//! reading the headroom again. A window that didn't ask reads nothing.

use super::{
    Hwnd, InvalidateRect, MONITOR_DEFAULTTONEAREST, MonitorFromWindow, read_win, with_win,
};
use crate::gpu::d3d_abi::{
    DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DeviceInfoHeader, DisplayLight,
    ERROR_INSUFFICIENT_BUFFER, Guid, Hresult, IID_IDXGI_FACTORY1, IID_IDXGI_OUTPUT6, ModeInfo,
    OutputDesc, OutputDesc1, PathInfo, QDC_ONLY_ACTIVE_PATHS, SdrWhiteLevel, SourceDeviceName,
    VT_DXGI_ADAPTER_ENUM_OUTPUTS, VT_FACTORY1_ENUM_ADAPTERS1, VT_FACTORY1_IS_CURRENT,
    VT_OUTPUT_GET_DESC, VT_OUTPUT6_GET_DESC1, VT_QUERY_INTERFACE, VT_RELEASE,
};
use crate::platform::Headroom;
use std::cell::RefCell;
use std::ffi::c_void;

#[link(name = "dxgi")]
unsafe extern "system" {
    fn CreateDXGIFactory1(riid: *const Guid, factory: *mut *mut c_void) -> Hresult;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetDisplayConfigBufferSizes(flags: u32, paths: *mut u32, modes: *mut u32) -> i32;
    fn QueryDisplayConfig(
        flags: u32,
        path_count: *mut u32,
        paths: *mut PathInfo,
        mode_count: *mut u32,
        modes: *mut ModeInfo,
        topology: *mut u32,
    ) -> i32;
    fn DisplayConfigGetDeviceInfo(packet: *mut DeviceInfoHeader) -> i32;
}

/// What has been read of the displays: the factory it was read through
/// and each monitor's light, by `HMONITOR`.
#[derive(Default)]
struct Displays {
    /// An `IDXGIFactory1`, or 0. Released when the displays change; at
    /// the thread's end it is left to the OS, as the renderer's objects
    /// are at the process's.
    factory: usize,
    seen: Vec<(usize, DisplayLight)>,
}

impl Displays {
    /// Forget all of it (the displays changed).
    fn forget(&mut self) {
        if self.factory != 0 {
            unsafe { release(self.factory as *mut c_void) };
        }
        self.factory = 0;
        self.seen.clear();
    }
}

thread_local! {
    static DISPLAYS: RefCell<Displays> = RefCell::new(Displays::default());
}

/// Slot `n` of the COM object `p`'s vtable, as `F`.
unsafe fn slot<F: Copy>(p: *mut c_void, n: usize) -> F {
    unsafe {
        let vtbl = *(p as *const *const usize);
        std::mem::transmute_copy::<usize, F>(&*vtbl.add(n))
    }
}

/// `IUnknown::Release` of `p` (not null).
unsafe fn release(p: *mut c_void) {
    unsafe { slot::<unsafe extern "system" fn(*mut c_void) -> u32>(p, VT_RELEASE)(p) };
}

/// A COM reference, released when dropped.
struct Owned(*mut c_void);

impl Drop for Owned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { release(self.0) };
        }
    }
}

/// How far past SDR white `hwnd`'s display shows light
/// ([`Window::headroom`](crate::platform::Window::headroom)).
pub(super) fn headroom(hwnd: Hwnd) -> Headroom {
    light(hwnd).headroom
}

/// SDR white on `hwnd`'s display, in scRGB (1 being 80 cd/m²): where an
/// extended-range frame's white goes in the window's scRGB swap chain.
pub(crate) fn white(hwnd: *mut c_void) -> f32 {
    light(hwnd).white
}

/// What `hwnd`'s monitor shows: as read before, unless the displays have
/// changed since; else read now.
fn light(hwnd: Hwnd) -> DisplayLight {
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } as usize;
    DISPLAYS.with(|d| {
        let Ok(mut d) = d.try_borrow_mut() else {
            return DisplayLight::SDR;
        };
        // The adapters or their outputs changed since the factory was made
        // (HDR turned on or off among what that covers): read them anew.
        if d.factory != 0 && !unsafe { is_current(d.factory as *mut c_void) } {
            d.forget();
        }
        if let Some(&(_, light)) = d.seen.iter().find(|(m, _)| *m == monitor) {
            return light;
        }
        if d.factory == 0 {
            let mut factory = std::ptr::null_mut();
            let hr = unsafe { CreateDXGIFactory1(&IID_IDXGI_FACTORY1, &mut factory) };
            d.factory = if hr < 0 { 0 } else { factory as usize };
        }
        let light = match d.factory {
            0 => DisplayLight::SDR,
            f => unsafe { read(f as *mut c_void, monitor) },
        };
        d.seen.push((monitor, light));
        light
    })
}

/// Whether `factory` (an `IDXGIFactory1`) still says what the adapters and
/// outputs are.
unsafe fn is_current(factory: *mut c_void) -> bool {
    unsafe {
        slot::<unsafe extern "system" fn(*mut c_void) -> i32>(factory, VT_FACTORY1_IS_CURRENT)(
            factory,
        ) != 0
    }
}

/// What `monitor` shows, from its output among `factory`'s adapters': an
/// SDR display's where it has none, or where the output can't say
/// (`IDXGIOutput6`, Windows 10 1703).
unsafe fn read(factory: *mut c_void, monitor: usize) -> DisplayLight {
    type Enum = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> Hresult;
    unsafe {
        for a in 0u32.. {
            let mut adapter = std::ptr::null_mut();
            let enum_adapters = slot::<Enum>(factory, VT_FACTORY1_ENUM_ADAPTERS1);
            if enum_adapters(factory, a, &mut adapter) < 0 || adapter.is_null() {
                break;
            }
            let adapter = Owned(adapter);
            for o in 0u32.. {
                let mut output = std::ptr::null_mut();
                let enum_outputs = slot::<Enum>(adapter.0, VT_DXGI_ADAPTER_ENUM_OUTPUTS);
                if enum_outputs(adapter.0, o, &mut output) < 0 || output.is_null() {
                    break;
                }
                let output = Owned(output);
                let mut desc = std::mem::zeroed::<OutputDesc>();
                let get = slot::<unsafe extern "system" fn(*mut c_void, *mut OutputDesc) -> Hresult>(
                    output.0,
                    VT_OUTPUT_GET_DESC,
                );
                if get(output.0, &mut desc) >= 0 && desc.Monitor as usize == monitor {
                    return light_of(output.0);
                }
            }
        }
        DisplayLight::SDR
    }
}

/// What the DXGI output `output` shows.
unsafe fn light_of(output: *mut c_void) -> DisplayLight {
    type Query = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult;
    type Desc1 = unsafe extern "system" fn(*mut c_void, *mut OutputDesc1) -> Hresult;
    unsafe {
        let mut output6 = std::ptr::null_mut();
        let query = slot::<Query>(output, VT_QUERY_INTERFACE);
        if query(output, &IID_IDXGI_OUTPUT6, &mut output6) < 0 || output6.is_null() {
            return DisplayLight::SDR;
        }
        let output6 = Owned(output6);
        let mut desc = std::mem::zeroed::<OutputDesc1>();
        if slot::<Desc1>(output6.0, VT_OUTPUT6_GET_DESC1)(output6.0, &mut desc) < 0 {
            return DisplayLight::SDR;
        }
        // SDR white matters only in HDR mode.
        let level = if desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020 {
            white_level(&desc.DeviceName)
        } else {
            None
        };
        DisplayLight::of(&desc, level)
    }
}

/// The SDR white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`, Windows 10 1709)
/// of the display that shows the GDI device `device` (a DXGI output's
/// `DeviceName`, `\\.\DISPLAY1`): its active path's target's. `None` where
/// it can't be read.
unsafe fn white_level(device: &[u16; 32]) -> Option<u32> {
    let name = |s: &[u16; 32]| -> Vec<u16> { s.iter().copied().take_while(|&c| c != 0).collect() };
    let mut paths: Vec<PathInfo> = Vec::new();
    unsafe {
        // The configuration may change between sizing the buffers and
        // filling them: size them again then.
        for _ in 0..3 {
            let (mut path_count, mut mode_count) = (0u32, 0u32);
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count)
                != 0
            {
                return None;
            }
            paths = vec![PathInfo::default(); path_count as usize];
            let mut modes = vec![ModeInfo::default(); mode_count as usize];
            match QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                std::ptr::null_mut(),
            ) {
                0 => {
                    paths.truncate(path_count as usize);
                    break;
                }
                ERROR_INSUFFICIENT_BUFFER => paths.clear(),
                _ => return None,
            }
        }
        let wanted = name(device);
        let path = paths.iter().find(|p| {
            let mut source = SourceDeviceName {
                header: DeviceInfoHeader {
                    kind: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: size_of::<SourceDeviceName>() as u32,
                    adapterId: p.sourceInfo.adapterId,
                    id: p.sourceInfo.id,
                },
                ..Default::default()
            };
            DisplayConfigGetDeviceInfo(&mut source.header) == 0
                && name(&source.viewGdiDeviceName) == wanted
        })?;
        let mut white = SdrWhiteLevel {
            header: DeviceInfoHeader {
                kind: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                size: size_of::<SdrWhiteLevel>() as u32,
                adapterId: path.targetInfo.adapterId,
                id: path.targetInfo.id,
            },
            SDRWhiteLevel: 0,
        };
        (DisplayConfigGetDeviceInfo(&mut white.header) == 0).then_some(white.SDRWhiteLevel)
    }
}

/// The displays changed (`WM_DISPLAYCHANGE`: a mode, HDR turned on or
/// off), or a setting did (`WM_SETTINGCHANGE`): what was read of them is
/// read again, and `hwnd`, if it asked for HDR output, redraws.
pub(super) fn displays_changed(hwnd: Hwnd) {
    DISPLAYS.with(|d| {
        if let Ok(mut d) = d.try_borrow_mut() {
            d.forget();
        }
    });
    if read_win(hwnd, |w| w.hdr) == Some(true) {
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}

/// `hwnd` moved, or its DPI changed: if it asked for HDR output and is on
/// another monitor now, it redraws, its next frame reading that monitor's
/// headroom.
pub(super) fn moved(hwnd: Hwnd) {
    if read_win(hwnd, |w| w.hdr) != Some(true) {
        return;
    }
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) } as usize;
    if with_win(hwnd, |w| std::mem::replace(&mut w.monitor, monitor)) != monitor {
        unsafe { InvalidateRect(hwnd, std::ptr::null(), 0) };
    }
}
