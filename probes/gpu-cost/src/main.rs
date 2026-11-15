//! One measurement per process start: `gpu-cost <what>` prints a JSON line with the time
//! the step took and the private memory and working set it added.
//!
//! what: `wgpu-dx12`, `wgpu-vulkan` (instance, adapter, device), `d3d11` (hardware device),
//! `d3d11-swapchain` (device + a 1366×768 BGRA composition swap chain, two buffers),
//! `d2d` (D3D11 device + Direct2D factory, device and device context), `mf`
//! (Media Foundation started), `none` (the process alone).

use std::time::Instant;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Direct3D::*;
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::Win32::Graphics::Dxgi::*;
use windows::Win32::Media::MediaFoundation::*;
use windows::Win32::System::ProcessStatus::*;
use windows::Win32::System::Threading::GetCurrentProcess;
use windows::core::Interface;

fn mem() -> (f64, f64) {
    let mut c = PROCESS_MEMORY_COUNTERS_EX::default();
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { let _ = K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb); }
    (c.PrivateUsage as f64 / 1048576.0, c.WorkingSetSize as f64 / 1048576.0)
}

fn d3d11() -> ID3D11Device {
    let mut dev = None;
    unsafe {
        D3D11CreateDevice(None, D3D_DRIVER_TYPE_HARDWARE, Default::default(), D3D11_CREATE_DEVICE_BGRA_SUPPORT, None, D3D11_SDK_VERSION, Some(&mut dev), None, None).expect("D3D11CreateDevice");
    }
    dev.unwrap()
}

fn wgpu_device(backends: wgpu::Backends) -> String {
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    desc.backends = backends;
    let instance = wgpu::Instance::new(desc);
    let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default())).expect("adapter");
    let info = adapter.get_info();
    let (_device, _queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor::default())).expect("device");
    std::mem::forget((_device, _queue, adapter, instance));
    format!("{} ({:?})", info.name, info.backend)
}

fn main() {
    let what = std::env::args().nth(1).unwrap_or_else(|| "none".into());
    let (p0, w0) = mem();
    let t = Instant::now();
    let detail: String = match what.as_str() {
        "none" => String::new(),
        "wgpu-dx12" => wgpu_device(wgpu::Backends::DX12),
        "wgpu-vulkan" => wgpu_device(wgpu::Backends::VULKAN),
        "d3d11" => {
            let d = d3d11();
            let fl = unsafe { d.GetFeatureLevel() };
            std::mem::forget(d);
            format!("feature level {:x}", fl.0)
        }
        "d3d11-swapchain" => unsafe {
            let d = d3d11();
            let dxgi: IDXGIDevice = d.cast().unwrap();
            let adapter = dxgi.GetAdapter().unwrap();
            let factory: IDXGIFactory2 = adapter.GetParent().unwrap();
            let desc = DXGI_SWAP_CHAIN_DESC1 {
                Width: 1366,
                Height: 768,
                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                BufferCount: 2,
                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                ..Default::default()
            };
            let sc = factory.CreateSwapChainForComposition(&d, &desc, None).expect("swap chain");
            std::mem::forget((sc, factory, adapter, dxgi, d));
            "1366x768 BGRA, 2 buffers".into()
        },
        "d2d" => unsafe {
            let d = d3d11();
            let dxgi: IDXGIDevice = d.cast().unwrap();
            let factory: ID2D1Factory1 = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None).unwrap();
            let dev = factory.CreateDevice(&dxgi).unwrap();
            let ctx = dev.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE).unwrap();
            std::mem::forget((ctx, dev, factory, dxgi, d));
            String::new()
        },
        "mf" => unsafe {
            MFStartup(MF_VERSION, MFSTARTUP_FULL).expect("MFStartup");
            String::new()
        },
        other => panic!("unknown: {other}"),
    };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    let (p1, w1) = mem();
    println!("{{\"what\":\"{what}\",\"ms\":{ms:.2},\"private_mb\":{:.2},\"working_set_mb\":{:.2},\"private_after_mb\":{p1:.2},\"detail\":\"{}\"}}", p1 - p0, w1 - w0, detail.replace('"', "'"));
}
