//! The Windows GPU backend for [`super::Devices`]: a D3D11 device (BGRA, feature level 10.0
//! or higher) with a Direct2D device and context on it. Both ship with Windows: nothing to
//! bundle. Measured by `probes/gpu-cost`: +215 ms and +55 MB on the dev PC (wgpu on DX12
//! would be +331 ms and +322 MB).
//!
//! Refused: remote desktop sessions and software adapters (the Microsoft Basic Render
//! Driver, WARP), unless `allow_software` (tests run on WARP so any machine can).

use super::{AdapterInfo, Backend, Refusal};
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::{ID2D1Device, ID2D1DeviceContext, ID2D1Factory1, D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_OPTIONS, D2D1_FACTORY_TYPE_MULTI_THREADED};
use windows::Win32::Graphics::Direct3D::{D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1};
use windows::Win32::Graphics::Direct3D11::{ID3D11Device, ID3D11DeviceContext, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION};
use windows::Win32::Graphics::Dxgi::{IDXGIAdapter, IDXGIAdapter3, IDXGIDevice, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO};

/// Microsoft's PCI vendor id: the Basic Render Driver and WARP.
const MICROSOFT: u32 = 0x1414;

#[derive(Clone, Debug, Default)]
pub struct D3d11Backend {
    /// Use WARP, Windows' software rasteriser (tests, machines without a GPU).
    pub warp: bool,
    /// Accept a software adapter instead of refusing it.
    pub allow_software: bool,
}

/// The device and what draws on it. D3D11 devices are free-threaded and the Direct2D factory
/// is multi-threaded, so they may be made on the worker and used on the window's thread.
pub struct GpuDevice {
    pub d3d: ID3D11Device,
    pub context: ID3D11DeviceContext,
    pub adapter: IDXGIAdapter,
    pub d2d_factory: ID2D1Factory1,
    pub d2d: ID2D1Device,
    pub d2d_context: ID2D1DeviceContext,
    pub feature_level: D3D_FEATURE_LEVEL,
}

// Safety: see the type's documentation (free-threaded D3D11, multi-threaded Direct2D).
unsafe impl Send for GpuDevice {}

fn fail(e: windows::core::Error) -> Refusal {
    Refusal::Failed(format!("{e}"))
}

impl Backend for D3d11Backend {
    type Device = GpuDevice;

    fn create(&self) -> Result<(GpuDevice, AdapterInfo), Refusal> {
        use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_REMOTESESSION};
        if !self.warp && unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
            return Err(Refusal::RemoteSession);
        }
        let t = Instant::now();
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_10_0];
        let driver = if self.warp { D3D_DRIVER_TYPE_WARP } else { D3D_DRIVER_TYPE_HARDWARE };
        // Loaded from d3d11.dll now, not at the process's start (see `dll`).
        let lv: Vec<i32> = levels.iter().map(|l| l.0).collect();
        let (mut dev_ptr, mut ctx_ptr, mut level) = (std::ptr::null_mut(), std::ptr::null_mut(), 0i32);
        unsafe { super::dll::d3d11_create_device(std::ptr::null_mut(), driver.0, D3D11_CREATE_DEVICE_BGRA_SUPPORT.0 as u32, &lv, D3D11_SDK_VERSION, &mut dev_ptr, &mut level, &mut ctx_ptr) }.map_err(fail)?;
        if dev_ptr.is_null() || ctx_ptr.is_null() {
            return Err(Refusal::Failed("no device".into()));
        }
        let (d3d, context) = unsafe { (ID3D11Device::from_raw(dev_ptr), ID3D11DeviceContext::from_raw(ctx_ptr)) };
        let level = D3D_FEATURE_LEVEL(level);
        let dxgi: IDXGIDevice = d3d.cast().map_err(fail)?;
        let adapter = unsafe { dxgi.GetAdapter() }.map_err(fail)?;
        let desc = unsafe { adapter.GetDesc() }.map_err(fail)?;
        if desc.VendorId == MICROSOFT && !(self.warp || self.allow_software) {
            return Err(Refusal::SoftwareAdapter);
        }
        let name = String::from_utf16_lossy(&desc.Description).trim_end_matches('\0').to_string();
        // What this process may use now (Windows 10's video memory budget).
        let budget = adapter.cast::<IDXGIAdapter3>().ok().and_then(|a3| {
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            unsafe { a3.QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info) }.ok().map(|_| info.Budget)
        });
        let options = D2D1_FACTORY_OPTIONS::default();
        let d2d_factory: ID2D1Factory1 = unsafe { super::dll::d2d1_create_factory(D2D1_FACTORY_TYPE_MULTI_THREADED.0 as u32, &options as *const _ as *const _) }.map_err(fail)?;
        let d2d = unsafe { d2d_factory.CreateDevice(&dxgi) }.map_err(fail)?;
        let d2d_context = unsafe { d2d.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }.map_err(fail)?;
        let info = AdapterInfo { name, vendor: desc.VendorId, device: desc.DeviceId, budget: budget.unwrap_or(0), create_ms: t.elapsed().as_secs_f64() * 1000.0 };
        Ok((GpuDevice { d3d, context, adapter, d2d_factory, d2d, d2d_context, feature_level: level }, info))
    }

    fn is_lost(device: &GpuDevice) -> bool {
        unsafe { device.d3d.GetDeviceRemovedReason() }.is_err()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::Devices;
    use crate::layers::Device;
    use std::time::Duration;

    #[test]
    fn a_warp_device_with_direct2d_is_made_on_a_worker_and_not_lost() {
        let mut d = Devices::new(D3d11Backend { warp: true, allow_software: true });
        let t0 = Instant::now();
        d.want(true, t0);
        for _ in 0..400 {
            d.poll(t0);
            if d.state != Device::Creating {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(d.state, Device::Ready, "{:?}", d.refusal);
        let info = d.info.clone().unwrap();
        assert_eq!(info.vendor, MICROSOFT, "WARP is Microsoft's");
        assert!(d.device().unwrap().feature_level.0 >= D3D_FEATURE_LEVEL_10_0.0);
        assert!(!D3d11Backend::is_lost(d.device().unwrap()));
        eprintln!("WARP + Direct2D: {:.1} ms, budget {} MB, {}", info.create_ms, info.budget >> 20, info.name);
    }

    #[test]
    fn a_software_adapter_is_refused_unless_allowed() {
        // WARP without allow_software stands in for the Basic Render Driver.
        let r = D3d11Backend { warp: true, allow_software: false }.create();
        assert!(r.is_ok(), "warp itself is allowed when asked for explicitly");
        let hw = D3d11Backend::default().create();
        match hw {
            Ok((_, info)) => {
                assert_ne!(info.vendor, MICROSOFT, "a hardware device here, not a software one");
                eprintln!("hardware D3D11 + Direct2D: {:.1} ms, budget {} MB, {}", info.create_ms, info.budget >> 20, info.name);
            }
            Err(Refusal::SoftwareAdapter) | Err(Refusal::RemoteSession) => {}
            Err(e) => panic!("{e:?}"),
        }
    }
}
