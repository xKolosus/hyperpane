//! GPU layers in the window (phase 4 of `docs/gpu-layers.md`), feature `gpu`.
//!
//! The window stays CPU-drawn (tiny-skia into the DIB, `BitBlt`). A paint node the policy
//! puts on the GPU gets a DirectComposition visual over the window, holding a composition
//! swap chain the node's device size, offset to its rectangle and clipped to its visible
//! part. The CPU draws only the node's background; Direct2D draws the node into its swap
//! chain when it changes ([`crate::widgets::Ui::take_gpu_pending`]), and one composition
//! commit per frame shows every layer's new position and pixels.
//!
//! The device comes from [`crate::gpu::Devices`]: made on a worker when a node first wants
//! it, released when none has for 10 s, survived when lost (every layer is dropped at once
//! and the CPU draws those nodes in the same frame).

use crate::canvas::{Rect, Transform};
use crate::gpu::d2d::D2dCanvas;
use crate::gpu::d3d11::D3d11Backend;
use crate::gpu::Devices;
use crate::layers::{Device, LayerState};
use crate::widgets::{Id, Ui};
use std::cell::RefCell;
use std::collections::HashMap;
use std::time::Instant;
use windows::core::Interface;
use windows::Win32::Foundation::HWND as WHWND;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{ID2D1Bitmap1, ID2D1Image, D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1};
use windows::Win32::Graphics::DirectComposition::{IDCompositionDevice, IDCompositionTarget, IDCompositionVisual};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_ALPHA_MODE_PREMULTIPLIED, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::Graphics::Dxgi::{IDXGIDevice, IDXGIFactory2, IDXGISurface, IDXGISwapChain1, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, DXGI_USAGE_RENDER_TARGET_OUTPUT};

/// What the GPU layers did, for self-tests and benchmarks (`Ctx::gpu_stats`).
#[derive(Clone, Debug, Default)]
pub struct GpuStats {
    /// The device: "none", "creating", "ready" or why it is unavailable.
    pub device: String,
    pub adapter: String,
    pub create_ms: f64,
    /// Each layer: node, device-pixel position and size of its swap chain.
    pub layers: Vec<(Id, i32, i32, u32, u32)>,
    pub presents: u64,
    /// Milliseconds of the last frame's GPU work on the window's thread (drawing calls,
    /// presents, the commit; the GPU itself runs after).
    pub last_gpu_ms: f64,
    /// Solid rectangles drawn as sprites, and the sprite batches (one call each), so far.
    pub sprites: u64,
    pub sprite_batches: u64,
}

thread_local! {
    pub static STATS: RefCell<GpuStats> = RefCell::new(GpuStats::default());
}

struct Comp {
    dev: IDCompositionDevice,
    _target: IDCompositionTarget,
    root: IDCompositionVisual,
    factory: IDXGIFactory2,
}

struct Layer {
    visual: IDCompositionVisual,
    swap: IDXGISwapChain1,
    size: (u32, u32),
    at: (i32, i32),
    /// The Direct2D target on the swap chain's back buffer (flip model: buffer 0 is always
    /// the one to draw), made once and again after `ResizeBuffers`.
    target: Option<ID2D1Bitmap1>,
}

pub struct GpuLayers {
    hwnd: WHWND,
    devices: Devices<D3d11Backend>,
    comp: Option<Comp>,
    layers: HashMap<Id, Layer>,
    presents: u64,
}

impl GpuLayers {
    pub fn new(hwnd: windows_sys::Win32::Foundation::HWND) -> GpuLayers {
        GpuLayers { hwnd: WHWND(hwnd), devices: Devices::new(D3d11Backend::default()), comp: None, layers: HashMap::new(), presents: 0 }
    }

    fn drop_layers(&mut self) {
        // The brushes and styles belonged to the device that is going.
        crate::gpu::d2d::clear_resources();
        if let Some(c) = &self.comp {
            for l in self.layers.values() {
                unsafe {
                    let _ = c.root.RemoveVisual(&l.visual);
                }
            }
            unsafe {
                let _ = c.dev.Commit();
            }
        }
        self.layers.clear();
    }

    fn make_comp(&mut self) -> windows::core::Result<()> {
        let Some(d) = self.devices.device() else { return Ok(()) };
        let dxgi: IDXGIDevice = d.d3d.cast()?;
        let dev: IDCompositionDevice = unsafe { crate::gpu::dll_dcomp(&dxgi) }?;
        let target = unsafe { dev.CreateTargetForHwnd(self.hwnd, true) }?;
        let root = unsafe { dev.CreateVisual() }?;
        unsafe { target.SetRoot(&root) }?;
        let factory: IDXGIFactory2 = unsafe { d.adapter.GetParent() }?;
        self.comp = Some(Comp { dev, _target: target, root, factory });
        Ok(())
    }

    /// Once a frame, after the CPU frame and `Ui::end_frame`: the device's life, the layers'
    /// places, and the GPU nodes' drawing.
    /// A simulated device loss (`Ctx::gpu_simulate_loss`, for self-tests).
    pub fn simulate_loss(&mut self) {
        self.devices.simulate_loss(Instant::now());
        self.drop_layers();
        self.comp = None;
    }

    pub fn frame(&mut self, ui: &mut Ui, scale: f32) {
        let now = Instant::now();
        let wanted = ui.layer_report().iter().any(|l| matches!(l.state, LayerState::Wanting | LayerState::Gpu | LayerState::Frozen));
        self.devices.want(wanted, now);
        if self.devices.poll(now) && self.devices.state != Device::Ready {
            // Lost or released: every layer goes; the policy moves the nodes back to the CPU.
            self.drop_layers();
            self.comp = None;
        }
        // The budget is the window's (one refresh of its display); only the device is ours.
        ui.set_layer_context(ui.layer_cx.budget_ms, self.devices.state);
        let t = Instant::now();
        if self.devices.state == Device::Ready && self.comp.is_none() && self.make_comp().is_err() {
            self.devices.turn_off();
        }
        let nodes = ui.gpu_nodes();
        // Layers whose node left the GPU (or vanished) go; the CPU repaints the node.
        let keep: Vec<Id> = nodes.iter().map(|n| n.0).collect();
        let gone: Vec<Id> = self.layers.keys().copied().filter(|id| !keep.contains(id)).collect();
        if let Some(c) = &self.comp {
            for id in gone {
                if let Some(l) = self.layers.remove(&id) {
                    unsafe {
                        let _ = c.root.RemoveVisual(&l.visual);
                    }
                }
            }
        }
        let pending = ui.take_gpu_pending();
        let mut changed = false;
        if let (Some(c), Some(dev)) = (&self.comp, self.devices.device()) {
            for (id, rect, vis) in nodes {
                let (x0, y0) = ((rect.x * scale).floor() as i32, (rect.y * scale).floor() as i32);
                let w = (((rect.right() * scale).ceil() as i32) - x0).max(1) as u32;
                let h = (((rect.bottom() * scale).ceil() as i32) - y0).max(1) as u32;
                if !self.devices.fits(w, h) {
                    continue;
                }
                let fresh = !self.layers.contains_key(&id);
                if fresh {
                    let desc = DXGI_SWAP_CHAIN_DESC1 { Width: w, Height: h, Format: DXGI_FORMAT_B8G8R8A8_UNORM, SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 }, BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT, BufferCount: 2, Scaling: DXGI_SCALING_STRETCH, SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED, ..Default::default() };
                    let Ok(swap) = (unsafe { c.factory.CreateSwapChainForComposition(&dev.d3d, &desc, None) }) else { continue };
                    let Ok(visual) = (unsafe { c.dev.CreateVisual() }) else { continue };
                    unsafe {
                        let _ = visual.SetContent(&swap);
                        let _ = c.root.AddVisual(&visual, true, None);
                    }
                    self.layers.insert(id, Layer { visual, swap, size: (w, h), at: (x0, y0), target: None });
                }
                let l = self.layers.get_mut(&id).unwrap();
                if l.size != (w, h) {
                    // The target must not hold the old buffer while they are resized.
                    l.target = None;
                    if unsafe { l.swap.ResizeBuffers(2, w, h, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SWAP_CHAIN_FLAG(0)) }.is_err() {
                        continue;
                    }
                    l.size = (w, h);
                }
                l.at = (x0, y0);
                // Placed on the node, clipped to what its scrolling ancestors show.
                let clip = D2D_RECT_F { left: vis.x * scale - x0 as f32, top: vis.y * scale - y0 as f32, right: vis.right() * scale - x0 as f32, bottom: vis.bottom() * scale - y0 as f32 };
                unsafe {
                    let _ = l.visual.SetOffsetX2(x0 as f32);
                    let _ = l.visual.SetOffsetY2(y0 as f32);
                    let _ = l.visual.SetClip2(&clip);
                }
                if fresh || pending.contains(&id) {
                    if draw(dev, ui, id, l, scale, x0, y0).is_ok() {
                        unsafe {
                            let _ = l.swap.Present(0, DXGI_PRESENT(0));
                        }
                        self.presents += 1;
                    }
                }
                changed = true;
            }
            if changed || !self.layers.is_empty() {
                unsafe {
                    let _ = c.dev.Commit();
                }
            }
        }
        STATS.with(|s| {
            let mut s = s.borrow_mut();
            s.device = match (&self.devices.state, &self.devices.refusal) {
                (Device::Unavailable, Some(r)) => format!("unavailable: {r:?}"),
                (d, _) => format!("{d:?}").to_lowercase(),
            };
            if let Some(i) = &self.devices.info {
                s.adapter = i.name.clone();
                s.create_ms = i.create_ms;
            }
            s.layers = self.layers.iter().map(|(&id, l)| (id, l.at.0, l.at.1, l.size.0, l.size.1)).collect();
            s.presents = self.presents;
            s.last_gpu_ms = t.elapsed().as_secs_f64() * 1000.0;
            (s.sprites, s.sprite_batches) = crate::gpu::d2d::sprite_stats();
        });
    }
}

/// Draws one node into its layer's back buffer.
fn draw(dev: &crate::gpu::d3d11::GpuDevice, ui: &Ui, id: Id, layer: &mut Layer, scale: f32, x0: i32, y0: i32) -> windows::core::Result<()> {
    if layer.target.is_none() {
        let surface: IDXGISurface = unsafe { layer.swap.GetBuffer(0) }?;
        let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, colorContext: std::mem::ManuallyDrop::new(None) };
        layer.target = Some(unsafe { dev.d2d_context.CreateBitmapFromDxgiSurface(&surface, Some(&props)) }?);
    }
    let target = layer.target.as_ref().unwrap();
    let dc = &dev.d2d_context;
    unsafe {
        dc.SetTarget(target);
        dc.BeginDraw();
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
    }
    {
        let base = Transform { sx: scale, ky: 0.0, kx: 0.0, sy: scale, tx: -(x0 as f32), ty: -(y0 as f32) };
        let mut c = D2dCanvas::new(dev, base)?;
        ui.paint_gpu(id, &mut c);
    }
    let r = unsafe { dc.EndDraw(None, None) };
    unsafe { dc.SetTarget(None::<&ID2D1Image>) };
    let _ = Rect::default();
    r
}
