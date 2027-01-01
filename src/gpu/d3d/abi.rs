//! The Direct3D 11 / DXGI ABI Stipple calls by hand: the `#[repr(C)]`
//! descriptors, the enum values, the COM vtable slots, and the pure helpers
//! around them (packing shader constants, reading HRESULTs, converting the
//! read-back pixels).
//!
//! It holds no FFI calls, so it is compiled on every platform when testing:
//! the descriptor sizes and the helpers are unit-tested on any host, while
//! the calls through these slots run only on Windows (CI's `visual-windows`
//! job, on WARP).
//!
//! Every vtable slot is the method's index in its interface's vtable, counted
//! from the headers' declaration order with the inherited methods first
//! (`IUnknown`: `QueryInterface` 0, `AddRef` 1, `Release` 2).
#![cfg_attr(not(all(target_os = "windows", feature = "d3d")), allow(dead_code))]
#![allow(non_snake_case)]

use core::ffi::c_void;

pub(crate) type Hresult = i32;
pub(crate) const S_OK: Hresult = 0;
pub(crate) const S_FALSE: Hresult = 1;

// --- d3dcommon.h ---
pub(crate) const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
/// The software rasterizer shipped with Windows (no GPU required).
pub(crate) const D3D_DRIVER_TYPE_WARP: u32 = 5;
pub(crate) const D3D_FEATURE_LEVEL_10_0: u32 = 0xa000;
pub(crate) const D3D_FEATURE_LEVEL_10_1: u32 = 0xa100;
pub(crate) const D3D_FEATURE_LEVEL_11_0: u32 = 0xb000;
pub(crate) const D3D11_SDK_VERSION: u32 = 7;

// --- d3dcompiler.h ---
pub(crate) const D3DCOMPILE_ENABLE_STRICTNESS: u32 = 1 << 11;
pub(crate) const D3DCOMPILE_OPTIMIZATION_LEVEL3: u32 = 1 << 15;

// --- dxgiformat.h ---
pub(crate) const DXGI_FORMAT_UNKNOWN: u32 = 0;
pub(crate) const DXGI_FORMAT_R32G32B32A32_FLOAT: u32 = 2;
/// Half floats: an HDR window's swap chain (scRGB) and the frame it keeps.
pub(crate) const DXGI_FORMAT_R16G16B16A16_FLOAT: u32 = 10;
pub(crate) const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
pub(crate) const DXGI_FORMAT_D24_UNORM_S8_UINT: u32 = 45;
pub(crate) const DXGI_FORMAT_R8G8_UNORM: u32 = 49;
pub(crate) const DXGI_FORMAT_R8_UNORM: u32 = 61;
pub(crate) const DXGI_FORMAT_R16G16_FLOAT: u32 = 34;
pub(crate) const DXGI_FORMAT_R16_FLOAT: u32 = 54;
pub(crate) const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;

// --- d3d11.h: resources ---
pub(crate) const D3D11_USAGE_DEFAULT: u32 = 0;
pub(crate) const D3D11_USAGE_DYNAMIC: u32 = 2;
pub(crate) const D3D11_USAGE_STAGING: u32 = 3;
pub(crate) const D3D11_BIND_VERTEX_BUFFER: u32 = 0x1;
pub(crate) const D3D11_BIND_CONSTANT_BUFFER: u32 = 0x4;
pub(crate) const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
pub(crate) const D3D11_BIND_RENDER_TARGET: u32 = 0x20;
pub(crate) const D3D11_BIND_DEPTH_STENCIL: u32 = 0x40;
pub(crate) const D3D11_CPU_ACCESS_WRITE: u32 = 0x1_0000;
pub(crate) const D3D11_CPU_ACCESS_READ: u32 = 0x2_0000;
/// Texture `MiscFlags`: shareable across processes (the `dma-buf` analog).
pub(crate) const D3D11_RESOURCE_MISC_SHARED: u32 = 0x2;
pub(crate) const D3D11_MAP_READ: u32 = 1;
pub(crate) const D3D11_MAP_WRITE_DISCARD: u32 = 4;
pub(crate) const D3D11_MAP_WRITE_NO_OVERWRITE: u32 = 5;
pub(crate) const D3D11_CLEAR_STENCIL: u32 = 0x2;
pub(crate) const D3D11_INPUT_PER_VERTEX_DATA: u32 = 0;
pub(crate) const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
/// The largest texture side at feature level 11 (10.x: 8192).
pub(crate) const D3D11_MAX_TEXTURE_SIZE_11: i32 = 16384;
pub(crate) const D3D10_MAX_TEXTURE_SIZE: i32 = 8192;

// --- d3d11.h: pipeline state ---
pub(crate) const D3D11_BLEND_ONE: u32 = 2;
pub(crate) const D3D11_BLEND_INV_SRC_COLOR: u32 = 4;
pub(crate) const D3D11_BLEND_INV_SRC_ALPHA: u32 = 6;
pub(crate) const D3D11_BLEND_DEST_ALPHA: u32 = 7;
pub(crate) const D3D11_BLEND_DEST_COLOR: u32 = 9;
pub(crate) const D3D11_BLEND_OP_ADD: u32 = 1;
pub(crate) const D3D11_COLOR_WRITE_ENABLE_ALL: u8 = 0xf;
pub(crate) const D3D11_FILL_SOLID: u32 = 3;
pub(crate) const D3D11_CULL_NONE: u32 = 1;
pub(crate) const D3D11_FILTER_MIN_MAG_MIP_POINT: u32 = 0;
pub(crate) const D3D11_FILTER_MIN_MAG_MIP_LINEAR: u32 = 0x15;
pub(crate) const D3D11_TEXTURE_ADDRESS_CLAMP: u32 = 3;
pub(crate) const D3D11_FLOAT32_MAX: f32 = 3.402_823_5e38;
pub(crate) const D3D11_DEPTH_WRITE_MASK_ZERO: u32 = 0;
// D3D11_COMPARISON_FUNC
pub(crate) const D3D11_COMPARISON_NEVER: u32 = 1;
pub(crate) const D3D11_COMPARISON_EQUAL: u32 = 3;
pub(crate) const D3D11_COMPARISON_NOT_EQUAL: u32 = 6;
pub(crate) const D3D11_COMPARISON_ALWAYS: u32 = 8;
// D3D11_STENCIL_OP
pub(crate) const D3D11_STENCIL_OP_KEEP: u32 = 1;
pub(crate) const D3D11_STENCIL_OP_INCR_SAT: u32 = 4;
pub(crate) const D3D11_STENCIL_OP_DECR_SAT: u32 = 5;
pub(crate) const D3D11_STENCIL_OP_INVERT: u32 = 6;
pub(crate) const D3D11_STENCIL_OP_INCR: u32 = 7;
pub(crate) const D3D11_STENCIL_OP_DECR: u32 = 8;

// --- dxgi.h / dxgi1_2.h ---
pub(crate) const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
pub(crate) const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
/// Windows 10 and later.
pub(crate) const DXGI_SWAP_EFFECT_FLIP_DISCARD: u32 = 4;
pub(crate) const DXGI_SCALING_STRETCH: u32 = 0;
pub(crate) const DXGI_ALPHA_MODE_IGNORE: u32 = 3;
/// Windows 8.1 and later (`IDXGISwapChain2`).
pub(crate) const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 0x40;
pub(crate) const DXGI_MWA_NO_ALT_ENTER: u32 = 0x2;
/// `Present` succeeded but the window isn't visible.
pub(crate) const DXGI_STATUS_OCCLUDED: Hresult = 0x087a_0001;
pub(crate) const DXGI_ERROR_DEVICE_REMOVED: Hresult = 0x887a_0005_u32 as i32;
pub(crate) const DXGI_ERROR_DEVICE_HUNG: Hresult = 0x887a_0006_u32 as i32;
pub(crate) const DXGI_ERROR_DEVICE_RESET: Hresult = 0x887a_0007_u32 as i32;
pub(crate) const DXGI_ERROR_DRIVER_INTERNAL_ERROR: Hresult = 0x887a_0020_u32 as i32;

// --- dxgicommon.h / dxgi1_4.h: color spaces ---
/// sRGB (`DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709`): what an 8-bit swap
/// chain shows, as it is made.
pub(crate) const DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709: u32 = 0;
/// scRGB (`DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709`): linear light in
/// BT.709's primaries, 1 being 80 cd/m², brighter past 1.
pub(crate) const DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709: u32 = 1;
/// HDR10's signal (`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`: PQ in
/// BT.2020's primaries): what an output in HDR mode sends its display.
pub(crate) const DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020: u32 = 12;
/// `DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT`.
pub(crate) const DXGI_SWAP_CHAIN_COLOR_SPACE_SUPPORT_FLAG_PRESENT: u32 = 0x1;

// --- vtable slots ---

/// `IUnknown`.
pub(crate) const VT_QUERY_INTERFACE: usize = 0;
pub(crate) const VT_RELEASE: usize = 2;

/// `ID3D11Device` (`IUnknown` 0-2, then its own methods in d3d11.h order).
pub(crate) const VT_DEVICE_CREATE_BUFFER: usize = 3;
// 4 CreateTexture1D
pub(crate) const VT_DEVICE_CREATE_TEXTURE2D: usize = 5;
// 6 CreateTexture3D
pub(crate) const VT_DEVICE_CREATE_SRV: usize = 7;
// 8 CreateUnorderedAccessView
pub(crate) const VT_DEVICE_CREATE_RTV: usize = 9;
pub(crate) const VT_DEVICE_CREATE_DSV: usize = 10;
pub(crate) const VT_DEVICE_CREATE_INPUT_LAYOUT: usize = 11;
pub(crate) const VT_DEVICE_CREATE_VERTEX_SHADER: usize = 12;
// 13 CreateGeometryShader, 14 CreateGeometryShaderWithStreamOutput
pub(crate) const VT_DEVICE_CREATE_PIXEL_SHADER: usize = 15;
// 16 CreateHullShader, 17 CreateDomainShader, 18 CreateComputeShader,
// 19 CreateClassLinkage
pub(crate) const VT_DEVICE_CREATE_BLEND_STATE: usize = 20;
pub(crate) const VT_DEVICE_CREATE_DEPTH_STENCIL_STATE: usize = 21;
pub(crate) const VT_DEVICE_CREATE_RASTERIZER_STATE: usize = 22;
pub(crate) const VT_DEVICE_CREATE_SAMPLER_STATE: usize = 23;
pub(crate) const VT_DEVICE_CREATE_QUERY: usize = 24;
// 25 CreatePredicate, 26 CreateCounter,
// 27 CreateDeferredContext, 28 OpenSharedResource, 29 CheckFormatSupport,
// 30 CheckMultisampleQualityLevels, 31 CheckCounterInfo, 32 CheckCounter,
// 33 CheckFeatureSupport, 34 GetPrivateData, 35 SetPrivateData,
// 36 SetPrivateDataInterface, 37 GetFeatureLevel, 38 GetCreationFlags
pub(crate) const VT_DEVICE_GET_DEVICE_REMOVED_REASON: usize = 39;

/// `ID3D11DeviceContext` (`IUnknown` 0-2, `ID3D11DeviceChild` 3-6:
/// GetDevice, GetPrivateData, SetPrivateData, SetPrivateDataInterface).
pub(crate) const VT_CTX_VS_SET_CONSTANT_BUFFERS: usize = 7;
pub(crate) const VT_CTX_PS_SET_SHADER_RESOURCES: usize = 8;
pub(crate) const VT_CTX_PS_SET_SHADER: usize = 9;
pub(crate) const VT_CTX_PS_SET_SAMPLERS: usize = 10;
pub(crate) const VT_CTX_VS_SET_SHADER: usize = 11;
// 12 DrawIndexed
pub(crate) const VT_CTX_DRAW: usize = 13;
pub(crate) const VT_CTX_MAP: usize = 14;
pub(crate) const VT_CTX_UNMAP: usize = 15;
pub(crate) const VT_CTX_PS_SET_CONSTANT_BUFFERS: usize = 16;
pub(crate) const VT_CTX_IA_SET_INPUT_LAYOUT: usize = 17;
pub(crate) const VT_CTX_IA_SET_VERTEX_BUFFERS: usize = 18;
// 19 IASetIndexBuffer, 20 DrawIndexedInstanced, 21 DrawInstanced,
// 22 GSSetConstantBuffers, 23 GSSetShader
pub(crate) const VT_CTX_IA_SET_PRIMITIVE_TOPOLOGY: usize = 24;
// 25 VSSetShaderResources, 26 VSSetSamplers, 27 Begin
pub(crate) const VT_CTX_END: usize = 28;
pub(crate) const VT_CTX_GET_DATA: usize = 29;
// 30 SetPredication, 31 GSSetShaderResources, 32 GSSetSamplers
pub(crate) const VT_CTX_OM_SET_RENDER_TARGETS: usize = 33;
// 34 OMSetRenderTargetsAndUnorderedAccessViews
pub(crate) const VT_CTX_OM_SET_BLEND_STATE: usize = 35;
pub(crate) const VT_CTX_OM_SET_DEPTH_STENCIL_STATE: usize = 36;
// 37 SOSetTargets, 38 DrawAuto, 39 DrawIndexedInstancedIndirect,
// 40 DrawInstancedIndirect, 41 Dispatch, 42 DispatchIndirect
pub(crate) const VT_CTX_RS_SET_STATE: usize = 43;
pub(crate) const VT_CTX_RS_SET_VIEWPORTS: usize = 44;
pub(crate) const VT_CTX_RS_SET_SCISSOR_RECTS: usize = 45;
// 46 CopySubresourceRegion
pub(crate) const VT_CTX_COPY_RESOURCE: usize = 47;
pub(crate) const VT_CTX_UPDATE_SUBRESOURCE: usize = 48;
// 49 CopyStructureCount
pub(crate) const VT_CTX_CLEAR_RTV: usize = 50;
// 51 ClearUnorderedAccessViewUint, 52 ClearUnorderedAccessViewFloat
pub(crate) const VT_CTX_CLEAR_DSV: usize = 53;
// 54 GenerateMips … 109 CSGetConstantBuffers (the HS/DS/CS setters at
// 59-71, then the getters from VSGetConstantBuffers at 72)
pub(crate) const VT_CTX_CLEAR_STATE: usize = 110;
pub(crate) const VT_CTX_FLUSH: usize = 111;

/// `ID3DBlob` (`IUnknown` 0-2).
pub(crate) const VT_BLOB_GET_BUFFER_POINTER: usize = 3;
pub(crate) const VT_BLOB_GET_BUFFER_SIZE: usize = 4;

/// `IDXGIObject` (`IUnknown` 0-2, SetPrivateData 3,
/// SetPrivateDataInterface 4, GetPrivateData 5).
pub(crate) const VT_DXGI_OBJECT_GET_PARENT: usize = 6;
/// `IDXGIDevice` (`IDXGIObject` 0-6).
pub(crate) const VT_DXGI_DEVICE_GET_ADAPTER: usize = 7;
/// `IDXGIResource` (`IDXGIObject` 0-6, `IDXGIDeviceSubObject::GetDevice` 7).
pub(crate) const VT_DXGI_RESOURCE_GET_SHARED_HANDLE: usize = 8;
/// `IDXGIAdapter` (`IDXGIObject` 0-6).
pub(crate) const VT_DXGI_ADAPTER_ENUM_OUTPUTS: usize = 7;
pub(crate) const VT_DXGI_ADAPTER_GET_DESC: usize = 8;
/// `IDXGIFactory` (`IDXGIObject` 0-6, EnumAdapters 7).
pub(crate) const VT_FACTORY_MAKE_WINDOW_ASSOCIATION: usize = 8;
// 9 GetWindowAssociation, 10 CreateSwapChain, 11 CreateSoftwareAdapter
/// `IDXGIFactory1`.
pub(crate) const VT_FACTORY1_ENUM_ADAPTERS1: usize = 12;
pub(crate) const VT_FACTORY1_IS_CURRENT: usize = 13;
// IDXGIFactory2: 14 IsWindowedStereoEnabled
pub(crate) const VT_FACTORY2_CREATE_SWAP_CHAIN_FOR_HWND: usize = 15;
/// `IDXGISwapChain` (`IDXGIObject` 0-6, `IDXGIDeviceSubObject::GetDevice` 7).
pub(crate) const VT_SWAP_PRESENT: usize = 8;
pub(crate) const VT_SWAP_GET_BUFFER: usize = 9;
// 10 SetFullscreenState, 11 GetFullscreenState, 12 GetDesc
pub(crate) const VT_SWAP_RESIZE_BUFFERS: usize = 13;
// 14 ResizeTarget, 15 GetContainingOutput, 16 GetFrameStatistics,
// 17 GetLastPresentCount; IDXGISwapChain1 18-28 (GetDesc1, GetFullscreenDesc,
// GetHwnd, GetCoreWindow, Present1, IsTemporaryMonoSupported,
// GetRestrictToOutput, SetBackgroundColor, GetBackgroundColor, SetRotation,
// GetRotation); IDXGISwapChain2: 29 SetSourceSize, 30 GetSourceSize
/// `IDXGISwapChain1::Present1` (see the list above).
pub(crate) const VT_SWAP1_PRESENT1: usize = 22;
pub(crate) const VT_SWAP2_SET_MAXIMUM_FRAME_LATENCY: usize = 31;
// 32 GetMaximumFrameLatency
pub(crate) const VT_SWAP2_GET_FRAME_LATENCY_WAITABLE_OBJECT: usize = 33;
// 34 SetMatrixTransform, 35 GetMatrixTransform; IDXGISwapChain3 (Windows
// 10): 36 GetCurrentBackBufferIndex
pub(crate) const VT_SWAP3_CHECK_COLOR_SPACE_SUPPORT: usize = 37;
pub(crate) const VT_SWAP3_SET_COLOR_SPACE1: usize = 38;
/// `IDXGIOutput` (`IDXGIObject` 0-6).
pub(crate) const VT_OUTPUT_GET_DESC: usize = 7;
/// `IDXGIOutput6::GetDesc1` (Windows 10 1703): after `IDXGIOutput`'s 7-18
/// (GetDesc … GetFrameStatistics), `IDXGIOutput1`'s 19-22
/// (GetDisplayModeList1, FindClosestMatchingMode1, GetDisplaySurfaceData1,
/// DuplicateOutput), `IDXGIOutput2::SupportsOverlays` 23,
/// `IDXGIOutput3::CheckOverlaySupport` 24,
/// `IDXGIOutput4::CheckOverlayColorSpaceSupport` 25 and
/// `IDXGIOutput5::DuplicateOutput1` 26.
pub(crate) const VT_OUTPUT6_GET_DESC1: usize = 27;

/// A COM interface id.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// {035f3ab4-482e-4e50-b41f-8a7f8bd8960b}
pub(crate) const IID_IDXGI_RESOURCE: Guid = Guid {
    data1: 0x035f_3ab4,
    data2: 0x482e,
    data3: 0x4e50,
    data4: [0xb4, 0x1f, 0x8a, 0x7f, 0x8b, 0xd8, 0x96, 0x0b],
};
/// {54ec77fa-1377-44e6-8c32-88fd5f44c84c}
pub(crate) const IID_IDXGI_DEVICE: Guid = Guid {
    data1: 0x54ec_77fa,
    data2: 0x1377,
    data3: 0x44e6,
    data4: [0x8c, 0x32, 0x88, 0xfd, 0x5f, 0x44, 0xc8, 0x4c],
};
/// {50c83a1c-e072-4c48-87b0-3630fa36a6d0}
pub(crate) const IID_IDXGI_FACTORY2: Guid = Guid {
    data1: 0x50c8_3a1c,
    data2: 0xe072,
    data3: 0x4c48,
    data4: [0x87, 0xb0, 0x36, 0x30, 0xfa, 0x36, 0xa6, 0xd0],
};
/// {a8be2ac4-199f-4946-b331-79599fb98de7}
pub(crate) const IID_IDXGI_SWAP_CHAIN2: Guid = Guid {
    data1: 0xa8be_2ac4,
    data2: 0x199f,
    data3: 0x4946,
    data4: [0xb3, 0x31, 0x79, 0x59, 0x9f, 0xb9, 0x8d, 0xe7],
};
/// {6f15aaf2-d208-4e89-9ab4-489535d34f9c}
pub(crate) const IID_ID3D11_TEXTURE2D: Guid = Guid {
    data1: 0x6f15_aaf2,
    data2: 0xd208,
    data3: 0x4e89,
    data4: [0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c],
};
/// {94d99bdb-f1f8-4ab0-b236-7da0170edab1}
pub(crate) const IID_IDXGI_SWAP_CHAIN3: Guid = Guid {
    data1: 0x94d9_9bdb,
    data2: 0xf1f8,
    data3: 0x4ab0,
    data4: [0xb2, 0x36, 0x7d, 0xa0, 0x17, 0x0e, 0xda, 0xb1],
};
/// {770aae78-f26f-4dba-a829-253c83d1b387}
pub(crate) const IID_IDXGI_FACTORY1: Guid = Guid {
    data1: 0x770a_ae78,
    data2: 0xf26f,
    data3: 0x4dba,
    data4: [0xa8, 0x29, 0x25, 0x3c, 0x83, 0xd1, 0xb3, 0x87],
};
/// {068346e8-aaec-4b84-add7-137f513f77a1}
pub(crate) const IID_IDXGI_OUTPUT6: Guid = Guid {
    data1: 0x0683_46e8,
    data2: 0xaaec,
    data3: 0x4b84,
    data4: [0xad, 0xd7, 0x13, 0x7f, 0x51, 0x3f, 0x77, 0xa1],
};

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct DxgiSampleDesc {
    pub Count: u32,
    pub Quality: u32,
}

/// `D3D11_TEXTURE2D_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct Texture2dDesc {
    pub Width: u32,
    pub Height: u32,
    pub MipLevels: u32,
    pub ArraySize: u32,
    pub Format: u32,
    pub SampleDesc: DxgiSampleDesc,
    pub Usage: u32,
    pub BindFlags: u32,
    pub CPUAccessFlags: u32,
    pub MiscFlags: u32,
}

impl Texture2dDesc {
    /// A single-sampled, single-mip `w`×`h` texture.
    pub(crate) fn new(w: u32, h: u32, format: u32, usage: u32, bind: u32, cpu: u32) -> Self {
        Texture2dDesc {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DxgiSampleDesc {
                Count: 1,
                Quality: 0,
            },
            Usage: usage,
            BindFlags: bind,
            CPUAccessFlags: cpu,
            MiscFlags: 0,
        }
    }
}

/// `D3D11_QUERY_DESC` for an event that signals completion of preceding draws.
#[repr(C)]
pub(crate) struct QueryDesc {
    pub Query: u32,
    pub MiscFlags: u32,
}
pub(crate) const D3D11_QUERY_EVENT: u32 = 0;
pub(crate) const D3D11_ASYNC_GETDATA_DONOTFLUSH: u32 = 1;

/// `D3D11_BUFFER_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct BufferDesc {
    pub ByteWidth: u32,
    pub Usage: u32,
    pub BindFlags: u32,
    pub CPUAccessFlags: u32,
    pub MiscFlags: u32,
    pub StructureByteStride: u32,
}

/// `D3D11_SUBRESOURCE_DATA`
#[repr(C)]
pub(crate) struct SubresourceData {
    pub pSysMem: *const c_void,
    pub SysMemPitch: u32,
    pub SysMemSlicePitch: u32,
}

/// `DXGI_ADAPTER_DESC`
#[repr(C)]
pub(crate) struct AdapterDesc {
    pub Description: [u16; 128],
    pub VendorId: u32,
    pub DeviceId: u32,
    pub SubSysId: u32,
    pub Revision: u32,
    pub DedicatedVideoMemory: usize,
    pub DedicatedSystemMemory: usize,
    pub SharedSystemMemory: usize,
    /// `LUID`: `LowPart`, `HighPart`.
    pub AdapterLuid: [u32; 2],
}

impl AdapterDesc {
    /// The adapter's name.
    pub(crate) fn name(&self) -> String {
        let end = self.Description.iter().position(|&c| c == 0).unwrap_or(128);
        String::from_utf16_lossy(&self.Description[..end])
    }
}

/// `D3D11_BOX`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct D3d11Box {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

/// `D3D11_MAPPED_SUBRESOURCE`
#[repr(C)]
pub(crate) struct MappedSubresource {
    pub pData: *mut c_void,
    pub RowPitch: u32,
    pub DepthPitch: u32,
}

/// `D3D11_VIEWPORT`
#[repr(C)]
pub(crate) struct Viewport {
    pub TopLeftX: f32,
    pub TopLeftY: f32,
    pub Width: f32,
    pub Height: f32,
    pub MinDepth: f32,
    pub MaxDepth: f32,
}

/// `D3D11_RECT` (a `RECT`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct D3dRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

/// `D3D11_BOX`
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct D3dBox {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

impl D3dBox {
    /// The pixels `[x0, y0, x1, y1]` of a 2D texture.
    pub(crate) fn pixels(r: [u32; 4]) -> Self {
        D3dBox {
            left: r[0],
            top: r[1],
            front: 0,
            right: r[2],
            bottom: r[3],
            back: 1,
        }
    }
}

/// `D3D11_INPUT_ELEMENT_DESC`
#[repr(C)]
pub(crate) struct InputElementDesc {
    pub SemanticName: *const u8,
    pub SemanticIndex: u32,
    pub Format: u32,
    pub InputSlot: u32,
    pub AlignedByteOffset: u32,
    pub InputSlotClass: u32,
    pub InstanceDataStepRate: u32,
}

/// `D3D11_RENDER_TARGET_BLEND_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct RenderTargetBlendDesc {
    pub BlendEnable: i32,
    pub SrcBlend: u32,
    pub DestBlend: u32,
    pub BlendOp: u32,
    pub SrcBlendAlpha: u32,
    pub DestBlendAlpha: u32,
    pub BlendOpAlpha: u32,
    pub RenderTargetWriteMask: u8,
}

/// `D3D11_BLEND_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct BlendDesc {
    pub AlphaToCoverageEnable: i32,
    pub IndependentBlendEnable: i32,
    pub RenderTarget: [RenderTargetBlendDesc; 8],
}

/// `D3D11_DEPTH_STENCILOP_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct StencilOpDesc {
    pub StencilFailOp: u32,
    pub StencilDepthFailOp: u32,
    pub StencilPassOp: u32,
    pub StencilFunc: u32,
}

/// `D3D11_DEPTH_STENCIL_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct DepthStencilDesc {
    pub DepthEnable: i32,
    pub DepthWriteMask: u32,
    pub DepthFunc: u32,
    pub StencilEnable: i32,
    pub StencilReadMask: u8,
    pub StencilWriteMask: u8,
    pub FrontFace: StencilOpDesc,
    pub BackFace: StencilOpDesc,
}

/// `D3D11_RASTERIZER_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct RasterizerDesc {
    pub FillMode: u32,
    pub CullMode: u32,
    pub FrontCounterClockwise: i32,
    pub DepthBias: i32,
    pub DepthBiasClamp: f32,
    pub SlopeScaledDepthBias: f32,
    pub DepthClipEnable: i32,
    pub ScissorEnable: i32,
    pub MultisampleEnable: i32,
    pub AntialiasedLineEnable: i32,
}

/// `D3D11_SAMPLER_DESC`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SamplerDesc {
    pub Filter: u32,
    pub AddressU: u32,
    pub AddressV: u32,
    pub AddressW: u32,
    pub MipLODBias: f32,
    pub MaxAnisotropy: u32,
    pub ComparisonFunc: u32,
    pub BorderColor: [f32; 4],
    pub MinLOD: f32,
    pub MaxLOD: f32,
}

/// `DXGI_SWAP_CHAIN_DESC1`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SwapChainDesc1 {
    pub Width: u32,
    pub Height: u32,
    pub Format: u32,
    pub Stereo: i32,
    pub SampleDesc: DxgiSampleDesc,
    pub BufferUsage: u32,
    pub BufferCount: u32,
    pub Scaling: u32,
    pub SwapEffect: u32,
    pub AlphaMode: u32,
    pub Flags: u32,
}

/// The swap chains to try for a window, best first: flip-sequential with a
/// frame-latency waitable object (Windows 8.1), whose buffers keep their
/// frames (so a frame can redraw only what changed, and present only that
/// with `Present1`'s dirty rectangles), then flip-discard (Windows 10, no
/// partial presents) with one, then flip-sequential without.
/// `(swap effect, flags)`.
pub(crate) const SWAP_CHAIN_LADDER: [(u32, u32); 3] = [
    (
        DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    ),
    (
        DXGI_SWAP_EFFECT_FLIP_DISCARD,
        DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT,
    ),
    (DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 0),
];

/// How many frames old buffer 0 of a [`swap_chain_desc`] swap chain is,
/// after `presents` frames presented since it was made or resized: two
/// buffers taking turns, so the one drawn into next holds the frame before
/// last; `0` (unknown) until both have been presented, and always with
/// flip-discard, whose buffers don't keep their frames.
pub(crate) fn back_buffer_age(effect: u32, presents: u64) -> u32 {
    if effect == DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL && presents >= 2 {
        2
    } else {
        0
    }
}

/// `DXGI_PRESENT_PARAMETERS`
#[repr(C)]
pub(crate) struct PresentParameters {
    pub DirtyRectsCount: u32,
    pub pDirtyRects: *const D3dRect,
    pub pScrollRect: *const D3dRect,
    pub pScrollOffset: *const c_void,
}

/// A `w`×`h` flip-model swap chain of two BGRA8 buffers, stretched while
/// the window is resized ahead of its next frame, its alpha ignored (the
/// desktop doesn't blend a window's swap chain).
pub(crate) fn swap_chain_desc(w: u32, h: u32, effect: u32, flags: u32) -> SwapChainDesc1 {
    SwapChainDesc1 {
        Width: w,
        Height: h,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
        Stereo: 0,
        SampleDesc: DxgiSampleDesc {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: 2,
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: effect,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: flags,
    }
}

/// What a window's swap chain shows: 8-bit sRGB, as the CPU's frames do;
/// or, for a window that asked for HDR output on an output in HDR mode,
/// half floats in scRGB.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ChainFormat {
    /// `B8G8R8A8_UNORM` in sRGB: the frame drawn into it as it is, the
    /// desktop compositor taking its values as sRGB.
    Sdr,
    /// `R16G16B16A16_FLOAT` in scRGB (linear, 1 being 80 cd/m², brighter
    /// past 1): the frame drawn into a half-float target of its own, then
    /// decoded into it (`scrgb_ps`), SDR white at the display's SDR white
    /// level.
    Scrgb,
}

impl ChainFormat {
    /// For a frame showing `output` (the window's [`Plan`]'s) on a swap
    /// chain of swap effect `effect`, the half-float one having been
    /// refused before (`refused`): scRGB where the frame is extended-range
    /// and the swap chain is flip-model (half floats take the flip model),
    /// sRGB otherwise.
    ///
    /// [`Plan`]: crate::gpu::ops::Plan
    pub(crate) fn of(output: crate::gpu::ops::Output, effect: u32, refused: bool) -> ChainFormat {
        let flip = matches!(
            effect,
            DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL | DXGI_SWAP_EFFECT_FLIP_DISCARD
        );
        if output.extended && flip && !refused {
            ChainFormat::Scrgb
        } else {
            ChainFormat::Sdr
        }
    }

    /// Its buffers' format.
    pub(crate) fn dxgi(self) -> u32 {
        match self {
            ChainFormat::Sdr => DXGI_FORMAT_B8G8R8A8_UNORM,
            ChainFormat::Scrgb => DXGI_FORMAT_R16G16B16A16_FLOAT,
        }
    }

    /// The color space its buffers are in (`IDXGISwapChain3::SetColorSpace1`).
    pub(crate) fn color_space(self) -> u32 {
        match self {
            ChainFormat::Sdr => DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709,
            ChainFormat::Scrgb => DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
        }
    }
}

/// `DXGI_OUTPUT_DESC`
#[repr(C)]
pub(crate) struct OutputDesc {
    pub DeviceName: [u16; 32],
    pub DesktopCoordinates: D3dRect,
    pub AttachedToDesktop: i32,
    pub Rotation: u32,
    /// The `HMONITOR`.
    pub Monitor: *mut c_void,
}

/// `DXGI_OUTPUT_DESC1` (`IDXGIOutput6::GetDesc1`)
#[repr(C)]
pub(crate) struct OutputDesc1 {
    pub DeviceName: [u16; 32],
    pub DesktopCoordinates: D3dRect,
    pub AttachedToDesktop: i32,
    pub Rotation: u32,
    pub Monitor: *mut c_void,
    pub BitsPerColor: u32,
    /// What the output sends its display: HDR10's signal
    /// ([`DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020`]) in HDR mode.
    pub ColorSpace: u32,
    pub RedPrimary: [f32; 2],
    pub GreenPrimary: [f32; 2],
    pub BluePrimary: [f32; 2],
    pub WhitePoint: [f32; 2],
    /// In cd/m², as the display says (its EDID): the least, the most in a
    /// small part of the screen, and the most over all of it.
    pub MinLuminance: f32,
    pub MaxLuminance: f32,
    pub MaxFullFrameLuminance: f32,
}

// --- wingdi.h: the display configuration, for the SDR white level ---
/// `QueryDisplayConfig`'s `QDC_ONLY_ACTIVE_PATHS`.
pub(crate) const QDC_ONLY_ACTIVE_PATHS: u32 = 0x2;
/// `DISPLAYCONFIG_DEVICE_INFO_TYPE`s.
pub(crate) const DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME: u32 = 1;
/// Windows 10 1709 and later.
pub(crate) const DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL: u32 = 11;
/// The buffers `QueryDisplayConfig` was given are too small (the
/// configuration changed since they were sized).
pub(crate) const ERROR_INSUFFICIENT_BUFFER: i32 = 122;

/// `LUID`
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Luid {
    pub LowPart: u32,
    pub HighPart: i32,
}

/// `DISPLAYCONFIG_PATH_SOURCE_INFO`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct PathSourceInfo {
    pub adapterId: Luid,
    pub id: u32,
    pub modeInfoIdx: u32,
    pub statusFlags: u32,
}

/// `DISPLAYCONFIG_PATH_TARGET_INFO`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct PathTargetInfo {
    pub adapterId: Luid,
    pub id: u32,
    pub modeInfoIdx: u32,
    pub outputTechnology: u32,
    pub rotation: u32,
    pub scaling: u32,
    /// `DISPLAYCONFIG_RATIONAL`: numerator, denominator.
    pub refreshRate: [u32; 2],
    pub scanLineOrdering: u32,
    pub targetAvailable: i32,
    pub statusFlags: u32,
}

/// `DISPLAYCONFIG_PATH_INFO`: a source (a desktop's GDI device) shown on a
/// target (a display).
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct PathInfo {
    pub sourceInfo: PathSourceInfo,
    pub targetInfo: PathTargetInfo,
    pub flags: u32,
}

/// `DISPLAYCONFIG_MODE_INFO`, which `QueryDisplayConfig` fills beside the
/// paths; its union (a target's, a source's or a desktop image's mode) is
/// left unread.
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct ModeInfo {
    pub infoType: u32,
    pub id: u32,
    pub adapterId: Luid,
    pub mode: [u64; 6],
}

/// `DISPLAYCONFIG_DEVICE_INFO_HEADER`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct DeviceInfoHeader {
    /// `type`: a `DISPLAYCONFIG_DEVICE_INFO_TYPE`.
    pub kind: u32,
    pub size: u32,
    pub adapterId: Luid,
    pub id: u32,
}

/// `DISPLAYCONFIG_SOURCE_DEVICE_NAME`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SourceDeviceName {
    pub header: DeviceInfoHeader,
    /// The source's GDI device (`\\.\DISPLAY1`), as a DXGI output's
    /// `DeviceName` says it.
    pub viewGdiDeviceName: [u16; 32],
}

/// `DISPLAYCONFIG_SDR_WHITE_LEVEL`
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub(crate) struct SdrWhiteLevel {
    pub header: DeviceInfoHeader,
    /// SDR white on an output in HDR mode, in thousandths of 80 cd/m²
    /// (the "SDR content brightness" setting): 1000 is 80 cd/m².
    pub SDRWhiteLevel: u32,
}

/// scRGB's 1, in cd/m².
pub(crate) const SCRGB_NITS: f32 = 80.0;

/// SDR white in scRGB (multiples of 80 cd/m²) on an output whose SDR white
/// level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`, in thousandths of 80 cd/m²) is
/// `level`; scRGB's own 1 where it isn't known (before Windows 10 1709).
pub(crate) fn sdr_white(level: Option<u32>) -> f32 {
    match level {
        Some(level) if level > 0 => level as f32 / 1000.0,
        _ => 1.0,
    }
}

/// What a display shows, as an HDR window's frames need it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DisplayLight {
    /// How far past SDR white it shows light (`Window::headroom`).
    pub headroom: crate::platform::Headroom,
    /// SDR white, in scRGB: what an scRGB frame takes the app's white to.
    pub white: f32,
}

impl DisplayLight {
    /// An SDR display's (and any display's not read).
    pub(crate) const SDR: DisplayLight = DisplayLight {
        headroom: crate::platform::Headroom::SDR,
        white: 1.0,
    };

    /// The display of the output `desc` says (`IDXGIOutput6::GetDesc1`),
    /// whose SDR white level is `level`: in HDR mode, its peak
    /// (`MaxLuminance`) over its SDR white, both now and at most (Windows
    /// doesn't move it with the brightness); SDR outside HDR mode, or where
    /// it says no peak past SDR white.
    pub(crate) fn of(desc: &OutputDesc1, level: Option<u32>) -> DisplayLight {
        let white = sdr_white(level);
        let peak = desc.MaxLuminance / (white * SCRGB_NITS);
        let hdr = desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
        let headroom = if hdr && peak > 1.0 && peak.is_finite() {
            crate::platform::Headroom {
                potential: peak,
                current: peak,
            }
        } else {
            crate::platform::Headroom::SDR
        };
        DisplayLight { headroom, white }
    }
}

/// `scrgb_ps`: `u1.x` SDR white in scRGB (`DisplayLight::white`).
pub(crate) fn scrgb_constants(xf: [f32; 4], white: f32) -> [[f32; 4]; 2] {
    [xf, [white, 0.0, 0.0, 0.0]]
}

/// What `scrgb_ps` makes of a kept frame's pixel `c` (premultiplied,
/// sRGB-encoded, past 1 where it's brighter than SDR white), SDR white
/// being `white` in scRGB: premultiplied linear light, the sRGB curve
/// carried on past 1, times `white`. Alpha past 1 is 1.
#[cfg(test)]
pub(crate) fn scrgb_of(c: [f32; 4], white: f32) -> [f32; 4] {
    use crate::platform::external::hdr::srgb_decode;
    let a = c[3].clamp(0.0, 1.0);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let l = |v: f32| srgb_decode(v / a) * white * a;
    [l(c[0]), l(c[1]), l(c[2]), a]
}

/// What an HRESULT from a frame means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    /// It worked (including `DXGI_STATUS_OCCLUDED`: the window is hidden).
    Ok,
    /// The device was removed or reset: set it up again.
    Lost,
    /// Some other failure.
    Failed,
}

pub(crate) fn outcome(hr: Hresult) -> Outcome {
    match hr {
        S_OK | DXGI_STATUS_OCCLUDED => Outcome::Ok,
        h if h >= 0 => Outcome::Ok,
        DXGI_ERROR_DEVICE_REMOVED
        | DXGI_ERROR_DEVICE_HUNG
        | DXGI_ERROR_DEVICE_RESET
        | DXGI_ERROR_DRIVER_INTERNAL_ERROR => Outcome::Lost,
        _ => Outcome::Failed,
    }
}

/// The shaders' constants: one `cbuffer` of twelve `float4`s, the first
/// always the vertex shader's device-to-clip mapping (`xf`). Each pixel
/// shader reads its own fields from the next seven (see `scene.hlsl`), and
/// those that draw into the frame or a layer the rounded clips in force
/// from the last four, at [`CLIP_CONSTANTS`].
pub(crate) type Constants = [[f32; 4]; 12];
/// Where the rounded clips in force (`crate::gpu::ops::RoundSet`) are in
/// the [`Constants`]: `rclip` in `scene.hlsl`.
pub(crate) const CLIP_CONSTANTS: usize = 8;
/// The constant buffer's size in bytes.
pub(crate) const CONSTANTS_BYTES: usize = std::mem::size_of::<Constants>();

/// The batched quads' vertices (`crate::gpu::batch`): five `float4`s, the
/// semantics `QUAD0`..`QUAD4` of `quad_vs`.
pub(crate) const QUAD_STRIDE: u32 = 80;

/// The input layout of `quad_vs`: `QUAD0`..`QUAD4`, a `float4` each, one
/// after the other in one vertex buffer.
pub(crate) fn quad_elements() -> [InputElementDesc; 5] {
    std::array::from_fn(|i| InputElementDesc {
        SemanticName: c"QUAD".as_ptr().cast::<u8>(),
        SemanticIndex: i as u32,
        Format: DXGI_FORMAT_R32G32B32A32_FLOAT,
        InputSlot: 0,
        AlignedByteOffset: i as u32 * 16,
        InputSlotClass: D3D11_INPUT_PER_VERTEX_DATA,
        InstanceDataStepRate: 0,
    })
}

/// `quad_ps` and `quadbox_ps`: `u1.x` whether the batch's texture is
/// sampled nearest.
pub(crate) fn quad_constants(xf: [f32; 4], nearest: bool) -> [[f32; 4]; 2] {
    [xf, [if nearest { 1.0 } else { 0.0 }, 0.0, 0.0, 0.0]]
}

/// `quad_yuv_ps`: `u1.x` nearest, `u1.yzw` the HDR parameters (the
/// transfer, the gamut flag and the tone curve's source peak:
/// `YuvColor::hdr`), `u2`..`u4` the YUV matrix's rows (`YuvColor::rows`),
/// `u5.x` the target's headroom (`YuvConvert::headroom`).
pub(crate) fn quad_yuv_constants(
    xf: [f32; 4],
    nearest: bool,
    convert: crate::platform::external::YuvConvert,
) -> [[f32; 4]; 6] {
    let rows = convert.rows;
    let row = |i: usize| {
        [
            rows[i * 4],
            rows[i * 4 + 1],
            rows[i * 4 + 2],
            rows[i * 4 + 3],
        ]
    };
    let [q0, mut q1] = quad_constants(xf, nearest);
    q1[1..].copy_from_slice(&convert.hdr);
    let target = [convert.headroom, 0.0, 0.0, 0.0];
    [q0, q1, row(0), row(1), row(2), target]
}

/// `flat_ps`: `u1` the color.
pub(crate) fn flat_constants(xf: [f32; 4], color: [f32; 4]) -> [[f32; 4]; 2] {
    [xf, color]
}

/// `resolve_ps`: `u1` the color, `u2` the reciprocal scratch size and the
/// tap offset.
pub(crate) fn resolve_constants(
    xf: [f32; 4],
    color: [f32; 4],
    inv: [f32; 2],
    tap: f32,
) -> [[f32; 4]; 3] {
    [xf, color, [inv[0], inv[1], tap, 0.0]]
}

/// Device pixels of a `w`×`h` target to clip space (y up), as
/// `[scale.x, scale.y, offset.x, offset.y]`.
pub(crate) fn device_to_clip(w: i32, h: i32) -> [f32; 4] {
    [2.0 / w as f32, -2.0 / h as f32, -1.0, 1.0]
}

/// Premultiplied BGRA (what the targets hold) to straight RGBA (a `Pixmap`),
/// in place.
pub(crate) fn bgra_premul_to_rgba(data: &mut [u8]) {
    for px in data.as_chunks_mut::<4>().0 {
        px.swap(0, 2);
        let a = px[3];
        if a != 0 && a != 255 {
            for c in &mut px[..3] {
                *c = ((*c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
            }
        }
    }
}

/// Each polygon as a triangle fan from its first point, flattened to a
/// triangle list of `[x, y, 0, 0]` vertices.
pub(crate) fn fan_triangles<'a>(polys: impl Iterator<Item = &'a [[f32; 2]]>) -> Vec<f32> {
    let mut v = Vec::new();
    for p in polys {
        if p.len() < 3 {
            continue;
        }
        for i in 1..p.len() - 1 {
            for q in [p[0], p[i], p[i + 1]] {
                v.extend_from_slice(&[q[0], q[1], 0.0, 0.0]);
            }
        }
    }
    v
}

/// The pixel box `[x0, y0, x1, y1]` as a scissor rectangle.
pub(crate) fn scissor_rect(s: [i32; 4]) -> D3dRect {
    D3dRect {
        left: s[0],
        top: s[1],
        right: s[2],
        bottom: s[3],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::size_of;

    /// `quad_yuv_ps`'s constants: the HDR parameters beside `nearest` in
    /// `u1`, the matrix's rows in `u2`..`u4`.
    #[test]
    fn the_yuv_constants_carry_the_matrix_and_the_hdr_parameters() {
        use crate::platform::external::YuvConvert;
        let rows: [f32; 12] = std::array::from_fn(|i| i as f32);
        let hdr = YuvConvert {
            rows,
            hdr: [2.0, 1.0, 0.75],
            headroom: 1.0,
        };
        let u = quad_yuv_constants([1.0, 2.0, 3.0, 4.0], true, hdr);
        assert_eq!(u[0], [1.0, 2.0, 3.0, 4.0]);
        assert_eq!(u[1], [1.0, 2.0, 1.0, 0.75]);
        assert_eq!(u[2], [0.0, 1.0, 2.0, 3.0]);
        assert_eq!(u[4], [8.0, 9.0, 10.0, 11.0]);
        assert_eq!(u[5], [1.0, 0.0, 0.0, 0.0], "an SDR target's headroom");
        assert_eq!(quad_yuv_constants([0.0; 4], true, hdr.at(2.5))[5][0], 2.5);
        let sdr = YuvConvert {
            hdr: [0.0; 3],
            ..hdr
        };
        assert_eq!(quad_yuv_constants([0.0; 4], false, sdr)[1], [0.0; 4]);
    }

    /// The descriptors match the sizes the Windows SDK headers give them
    /// (64-bit), so the driver reads every field where it expects it.
    #[test]
    fn descriptors_have_the_sdk_layouts() {
        assert_eq!(size_of::<Guid>(), 16);
        assert_eq!(size_of::<Texture2dDesc>(), 44);
        assert_eq!(size_of::<QueryDesc>(), 8);
        assert_eq!(size_of::<BufferDesc>(), 24);
        assert_eq!(size_of::<D3d11Box>(), 24);
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<AdapterDesc>(), 304);
        let mut desc = AdapterDesc {
            Description: [0; 128],
            VendorId: 0,
            DeviceId: 0,
            SubSysId: 0,
            Revision: 0,
            DedicatedVideoMemory: 0,
            DedicatedSystemMemory: 0,
            SharedSystemMemory: 0,
            AdapterLuid: [0; 2],
        };
        for (d, c) in desc.Description.iter_mut().zip("WARP".encode_utf16()) {
            *d = c;
        }
        assert_eq!(desc.name(), "WARP");
        assert_eq!(size_of::<RenderTargetBlendDesc>(), 32);
        assert_eq!(size_of::<BlendDesc>(), 264);
        assert_eq!(size_of::<StencilOpDesc>(), 16);
        assert_eq!(size_of::<DepthStencilDesc>(), 52);
        assert_eq!(std::mem::offset_of!(DepthStencilDesc, FrontFace), 20);
        assert_eq!(size_of::<RasterizerDesc>(), 40);
        assert_eq!(size_of::<SamplerDesc>(), 52);
        assert_eq!(size_of::<SwapChainDesc1>(), 48);
        assert_eq!(size_of::<Viewport>(), 24);
        assert_eq!(size_of::<D3dRect>(), 16);
        assert_eq!(size_of::<D3dBox>(), 24);
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<PresentParameters>(), 32);
        }
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<InputElementDesc>(), 32);
            assert_eq!(size_of::<SubresourceData>(), 16);
            assert_eq!(size_of::<MappedSubresource>(), 16);
        }
        assert_eq!(CONSTANTS_BYTES, 192);
        assert_eq!(
            CLIP_CONSTANTS + std::mem::size_of::<crate::gpu::ops::RoundSet>() / 16,
            12,
            "the rounded clips are the last of the constants"
        );
        assert_eq!(
            CONSTANTS_BYTES % 16,
            0,
            "constant buffers are whole float4s"
        );
    }

    /// The output and display-configuration descriptors match the sizes
    /// and offsets of the SDK's headers (64-bit), so `GetDesc1` and
    /// `DisplayConfigGetDeviceInfo` fill the fields read.
    #[test]
    fn the_output_descriptors_have_the_sdk_layouts() {
        use std::mem::offset_of;
        if size_of::<usize>() == 8 {
            assert_eq!(size_of::<OutputDesc>(), 96);
            assert_eq!(offset_of!(OutputDesc, Monitor), 88);
            assert_eq!(size_of::<OutputDesc1>(), 152);
            assert_eq!(offset_of!(OutputDesc1, Monitor), 88);
            assert_eq!(offset_of!(OutputDesc1, ColorSpace), 100);
            assert_eq!(offset_of!(OutputDesc1, MaxLuminance), 140);
        }
        assert_eq!(size_of::<Luid>(), 8);
        assert_eq!(size_of::<PathSourceInfo>(), 20);
        assert_eq!(size_of::<PathTargetInfo>(), 48);
        assert_eq!(size_of::<PathInfo>(), 72);
        assert_eq!(offset_of!(PathInfo, targetInfo), 20);
        assert_eq!(size_of::<ModeInfo>(), 64);
        assert_eq!(size_of::<DeviceInfoHeader>(), 20);
        assert_eq!(size_of::<SourceDeviceName>(), 84);
        assert_eq!(size_of::<SdrWhiteLevel>(), 24);
    }

    /// An output desc as `IDXGIOutput6::GetDesc1` gives it, in `color_space`
    /// with the peak `max` cd/m².
    fn output(color_space: u32, max: f32) -> OutputDesc1 {
        OutputDesc1 {
            DeviceName: [0; 32],
            DesktopCoordinates: scissor_rect([0, 0, 3840, 2160]),
            AttachedToDesktop: 1,
            Rotation: 1,
            Monitor: std::ptr::null_mut(),
            BitsPerColor: 10,
            ColorSpace: color_space,
            RedPrimary: [0.68, 0.32],
            GreenPrimary: [0.265, 0.69],
            BluePrimary: [0.15, 0.06],
            WhitePoint: [0.3127, 0.329],
            MinLuminance: 0.05,
            MaxLuminance: max,
            MaxFullFrameLuminance: max / 2.0,
        }
    }

    /// An output in HDR mode shows its peak over its SDR white level past
    /// SDR white; outside HDR mode, or with no peak past SDR white, it is
    /// SDR. SDR white is the white level's thousandths of 80 cd/m², 80
    /// cd/m² where it isn't known.
    #[test]
    fn the_headroom_is_the_peak_over_the_sdr_white_level() {
        use crate::platform::Headroom;
        let hdr = DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
        assert_eq!(sdr_white(Some(1000)), 1.0, "80 cd/m²");
        assert_eq!(sdr_white(Some(2500)), 2.5, "200 cd/m²");
        assert_eq!(sdr_white(None), 1.0);
        assert_eq!(sdr_white(Some(0)), 1.0);

        // 1000 cd/m² at an SDR white of 200: five times SDR white.
        let d = DisplayLight::of(&output(hdr, 1000.0), Some(2500));
        assert_eq!(d.white, 2.5);
        assert_eq!(
            d.headroom,
            Headroom {
                potential: 5.0,
                current: 5.0
            }
        );
        // The white level unknown: 80 cd/m².
        let d = DisplayLight::of(&output(hdr, 600.0), None);
        assert_eq!((d.headroom.current, d.white), (7.5, 1.0));
        // A peak at or under SDR white, none said, or nonsense: SDR.
        for max in [200.0, 150.0, 0.0, f32::NAN, f32::INFINITY] {
            let d = DisplayLight::of(&output(hdr, max), Some(2500));
            assert_eq!(d.headroom, Headroom::SDR, "{max}");
        }
        // Outside HDR mode, whatever the display could show.
        let sdr = DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709;
        let d = DisplayLight::of(&output(sdr, 1000.0), Some(2500));
        assert_eq!(d.headroom, Headroom::SDR);
        assert_eq!(DisplayLight::SDR.headroom, Headroom::SDR);
    }

    /// An extended-range frame (a window that asked, on an output with
    /// headroom) goes to a half-float scRGB swap chain where it's
    /// flip-model and the extended range wasn't refused before; everything
    /// else to the 8-bit sRGB one, as always.
    #[test]
    fn only_an_extended_frame_on_a_flip_model_chain_is_scrgb() {
        use crate::gpu::ops::Output;
        let hdr = Output {
            extended: true,
            headroom: 4.0,
        };
        for (effect, _) in SWAP_CHAIN_LADDER {
            assert_eq!(ChainFormat::of(hdr, effect, false), ChainFormat::Scrgb);
            assert_eq!(ChainFormat::of(hdr, effect, true), ChainFormat::Sdr);
            assert_eq!(
                ChainFormat::of(Output::SDR, effect, false),
                ChainFormat::Sdr
            );
        }
        // `DXGI_SWAP_EFFECT_DISCARD` and `SEQUENTIAL` (bitblt) take no
        // half floats.
        assert_eq!(ChainFormat::of(hdr, 0, false), ChainFormat::Sdr);
        assert_eq!(ChainFormat::of(hdr, 1, false), ChainFormat::Sdr);
        assert_eq!(
            (ChainFormat::Sdr.dxgi(), ChainFormat::Sdr.color_space()),
            (
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_COLOR_SPACE_RGB_FULL_G22_NONE_P709
            ),
            "the swap chain as it is made"
        );
        assert_eq!(
            (ChainFormat::Scrgb.dxgi(), ChainFormat::Scrgb.color_space()),
            (
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709
            )
        );
        // The constants against dxgiformat.h's and dxgicommon.h's enums.
        assert_eq!(
            (
                DXGI_FORMAT_R16G16B16A16_FLOAT,
                DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020
            ),
            (10, 12)
        );
    }

    /// The decode into scRGB: black stays black, the app's white comes out
    /// at SDR white (the white level's thousandths of 80 cd/m²), a value
    /// past 1 (a picture's peak at a headroom of 4) at that many times SDR
    /// white, and a translucent pixel premultiplied in linear light.
    #[test]
    fn the_decode_takes_white_to_the_sdr_white_level() {
        use crate::platform::external::hdr::{srgb_decode, srgb_encode};
        let white = sdr_white(Some(2500));
        assert_eq!(scrgb_of([0.0, 0.0, 0.0, 1.0], white), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(scrgb_of([0.0; 4], white), [0.0; 4]);
        let w = scrgb_of([1.0; 4], white);
        for c in &w[..3] {
            assert!((c - 2.5).abs() < 1e-6, "{w:?}");
        }
        assert_eq!(w[3], 1.0);
        let peak = srgb_encode(4.0);
        assert!(peak > 1.8, "{peak}");
        let p = scrgb_of([peak, peak, peak, 1.0], white);
        assert!((p[0] - 10.0).abs() < 1e-3, "four times SDR white: {p:?}");
        // Half-transparent mid-gray, premultiplied: unpremultiplied, decoded,
        // premultiplied again.
        let half = scrgb_of([0.25, 0.25, 0.25, 0.5], 1.0);
        assert!((half[0] - srgb_decode(0.5) * 0.5).abs() < 1e-6, "{half:?}");
        assert_eq!(half[3], 0.5);
        // An added layer's alpha past 1 is 1, as an 8-bit target holds it.
        assert_eq!(scrgb_of([1.0, 1.0, 1.0, 1.5], 1.0)[3], 1.0);
        let u = scrgb_constants(device_to_clip(4, 2), white);
        assert_eq!(u[1], [2.5, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn the_device_is_lost_only_on_removal_or_reset() {
        assert_eq!(outcome(S_OK), Outcome::Ok);
        assert_eq!(outcome(DXGI_STATUS_OCCLUDED), Outcome::Ok);
        assert_eq!(outcome(DXGI_ERROR_DEVICE_REMOVED), Outcome::Lost);
        assert_eq!(outcome(DXGI_ERROR_DEVICE_RESET), Outcome::Lost);
        assert_eq!(outcome(DXGI_ERROR_DEVICE_HUNG), Outcome::Lost);
        assert_eq!(outcome(0x8007_0057_u32 as i32), Outcome::Failed); // E_INVALIDARG
    }

    #[test]
    fn swap_chains_are_flip_model_best_first() {
        let (effect, flags) = SWAP_CHAIN_LADDER[0];
        // Buffers that keep their frames come first, for partial presents.
        assert_eq!(effect, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL);
        assert_eq!(flags, DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT);
        for (effect, _) in SWAP_CHAIN_LADDER {
            assert!(
                effect >= DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                "flip model only"
            );
        }
        assert_eq!(SWAP_CHAIN_LADDER.last().unwrap().1, 0);
        let d = swap_chain_desc(640, 480, effect, flags);
        assert_eq!((d.Width, d.Height, d.BufferCount), (640, 480, 2));
        // Flip-model swap chains can't be sRGB or multisampled.
        assert_eq!(d.Format, DXGI_FORMAT_B8G8R8A8_UNORM);
        assert_eq!(d.SampleDesc.Count, 1);
        assert_eq!(d.AlphaMode, DXGI_ALPHA_MODE_IGNORE);
    }

    #[test]
    fn the_back_buffer_holds_the_frame_before_last() {
        assert_eq!(back_buffer_age(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 0), 0);
        assert_eq!(back_buffer_age(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 1), 0);
        assert_eq!(back_buffer_age(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 2), 2);
        assert_eq!(back_buffer_age(DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, 9), 2);
        assert_eq!(back_buffer_age(DXGI_SWAP_EFFECT_FLIP_DISCARD, 9), 0);
        assert_eq!(swap_chain_desc(1, 1, 0, 0).BufferCount, 2, "two buffers");
    }

    #[test]
    fn constants_are_laid_out_as_the_shaders_read_them() {
        let xf = device_to_clip(200, 100);
        assert_eq!(xf, [0.01, -0.02, -1.0, 1.0]);
        let q = quad_constants(xf, true);
        assert_eq!(q, [xf, [1.0, 0.0, 0.0, 0.0]]);
        assert_eq!(quad_constants(xf, false)[1][0], 0.0);
        let r = resolve_constants(xf, [1.0; 4], [0.25, 0.5], 1.0);
        assert_eq!(r[2], [0.25, 0.5, 1.0, 0.0]);
        assert_eq!(flat_constants(xf, [0.0; 4])[1], [0.0; 4]);
    }

    #[test]
    fn the_quad_layout_is_the_batch_vertex_format() {
        use crate::gpu::batch::QUAD_FLOATS;
        assert_eq!(QUAD_STRIDE as usize, QUAD_FLOATS * 4);
        let e = quad_elements();
        for (i, e) in e.iter().enumerate() {
            assert_eq!(e.SemanticIndex, i as u32);
            assert_eq!(e.AlignedByteOffset, i as u32 * 16);
            assert_eq!(e.Format, DXGI_FORMAT_R32G32B32A32_FLOAT);
        }
        assert!(e[4].AlignedByteOffset + 16 <= QUAD_STRIDE);
        assert_eq!(
            D3dBox::pixels([1, 2, 5, 9]),
            D3dBox {
                left: 1,
                top: 2,
                front: 0,
                right: 5,
                bottom: 9,
                back: 1
            }
        );
    }

    #[test]
    fn read_back_pixels_are_unpremultiplied_rgba() {
        // Opaque blue, half-transparent premultiplied red, clear.
        let mut px = vec![255, 0, 0, 255, 0, 0, 64, 128, 9, 9, 9, 0];
        bgra_premul_to_rgba(&mut px);
        assert_eq!(&px[0..4], &[0, 0, 255, 255]);
        assert_eq!(&px[4..8], &[128, 0, 0, 128]);
        assert_eq!(&px[8..12], &[9, 9, 9, 0]);
    }

    #[test]
    fn polygons_become_fans() {
        let square = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
        let v = fan_triangles(std::iter::once(&square[..]));
        assert_eq!(v.len(), 2 * 3 * 4);
        let line = [[0.0, 0.0], [1.0, 0.0]];
        assert!(fan_triangles(std::iter::once(&line[..])).is_empty());
        assert_eq!(
            scissor_rect([1, 2, 3, 4]),
            D3dRect {
                left: 1,
                top: 2,
                right: 3,
                bottom: 4
            }
        );
    }
}
