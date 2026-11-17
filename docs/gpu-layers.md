# GPU layers: design

Status: **agreed; phases 1 to 4 built, on by default** (2026-11-16). The `gpu` feature is in the default features: the GPU DLLs (d3d11, dxgi, d2d1, dwrite, dcomp) are loaded the first time a view needs a device (`gpu/dll.rs`), so a screen that never needs one pays nothing (order form first frame 92.0 ms without the feature, 91.4 ms with it, interleaved; importing the DLLs normally had made it 204 ms). Phase 4: GPU layers live in the window (`platform/win32_gpu.rs`, feature `gpu`): in the motion lab the policy promotes the flow field and interference panels to Direct2D layers placed by DirectComposition, exactly on their panels; 29 → 56–58 fps on the dev PC (`out/gpu-selftest.json`). Also checked in the real window by `--gpu-selftest`: a dialog over the flow field freezes it to the CPU (the uncovered panel stays on the GPU) and gives it back when it closes; a (simulated) device loss drops every layer at once, the device reports none, and both panels return to the GPU on the new device 2.15 s after the loss (the 2 s retry plus 141 ms of creation; each step of the self-test waits for its condition and records the frames and milliseconds it took, 5 of 5 runs clean on 2026-11-17). Not yet: a real driver reset (the loss is simulated through `Ctx::gpu_simulate_loss`), the F555L. Phase 3: Phase 3: `gpu::d2d::D2dCanvas` and `gpu::d2d::render_offscreen`; on WARP it matches the CPU's pictures (order form 1.32 % of pixels differ by more than 48, all at letter edges; car 0.13 %; monitor 0.47 %), `tests/gpu.rs`. Phase 2: `gpu::Devices` and the D3D11 + Direct2D backend (feature `gpu`). Phase 1: `layers` (the policy, tested on traces), per-node timing in `Ui`, `Ui::set_render`, `Ui::layer_report`, and the verdicts in `--bench` output. It replaces the sketch in
[`wiki/cpu-and-gpu.md`](wiki/cpu-and-gpu.md) and the GPU sections of [`roadmap.md`](roadmap.md)
where they differ. Numbers are from the dev PC (i5-8600K, GTX-class NVIDIA); the ASUS F555L
(Intel HD 5500) is still to be measured, and the thresholds below are written so that
machine's numbers tune them without changing the design.

## What "the best" means here

Every other toolkit picks one answer for the whole app:

| Toolkit | Where pixels are made | What it costs a screen that does not need a GPU |
|---|---|---|
| GPUI, egui, iced (wgpu), Qt Quick (RHI), WinUI 3 | the GPU, every frame, the whole window | the device from the first frame: 582 ms and ≈104 MB here for GPUI |
| Slint, Qt Widgets | chosen at build time (software or GPU renderer) | nothing, but no GPU when one screen needs it |
| Web views (Tauri) | the browser decides per layer, heuristically | the browser's processes |
| **Hyperpane** | **per layer, decided from measured frame times on the machine itself, reversible** | **nothing: no device until a view needs one, released when none does** |

Hyperpane aims to beat each of them where they are strong, without paying where they are
weak:

1. **Zero cost when unused.** Forms, tables, mail, settings never load a GPU driver.
2. **The cheapest fix first.** Before any GPU, the CPU path shrinks the work (below).
3. **Never block.** Creating a device takes 200–700 ms: it happens on a worker thread while
   the CPU keeps drawing the view.
4. **Always correct.** The CPU path is complete. Any GPU failure falls back to it within one
   frame, without losing state.
5. **The same picture.** One `Canvas` for CPU, GPU and PDF; GPU output is compared with the
   CPU's in tests.
6. **Portable.** The policy, the layer model and the canvas are platform-free; only the
   surface that shows a layer is per operating system.

## The ladder: the cheapest fix first

Measured this week: the cheapest fixes are not GPU ones.

| Step | What it does | Measured |
|---|---|---|
| 1. Damage only what changed | repaint changed rectangles, merged | trading terminal: 69 % → 28 % of the window, 4.5 → 2.2 ms a frame |
| 2. Cache what does not change | `Canvas::draw_cached`: draw once into a bitmap, copy it | car dashboard: 7.0 → 1.8 ms at 1366x768, 15.8 → 5.3 ms at 1080p |
| 2b. Draw on every core | large damage (160,000 px or more) is recorded once as a display list and rasterised in bands on a lazily started pool, with the pixels of a direct repaint (`skia::render_rects`, `record.rs`, `pool.rs`); small damage is drawn directly as before. Round 3: a rounded rectangle cut through its straight sides is drawn band by band (a cut there is exact), the band edges move off its corners, whole paths start in order of cost, and a band waiting for one is parked, not spinning | motion lab, same machine, interleaved: 9.0 → 6.7 ms at 1366x768, 12.3 → 8.1 ms at 1080p, 52.9 → 31.3 ms at 4K 200 % (6 cores, 30 % other load); car 2.2 → 0.7 ms, trading 2.1 → 1.6 ms at 1366x768. Round 3 (quiet, interleaved with main): 4K 200 % 20.0 → 8.6 ms, 1080p 6.6 → 4.1, 1366x768 5.2 → 3.7 |
| 2c. Fast paths for what is drawn most | solid rectangles, and straight strokes up to 8 device pixels (segments, grids, needles), are blended straight into the pixels with analytic coverage, not through tiny-skia's pipeline and stroker; polylines (chart lines, traces, curves, arcs: moves and lines, up to 24 device pixels wide, solid or gradient) get tiny-skia's joins and caps on their own outline and a scanline filler whose coverage is exact along x and 16 steps along y (`stroke.rs`), so they are exact under any cut and bands replay them | interference panel 5.6 → 1.4 ms; flow field 5.1 → 1.5 ms at 1366x768 and 17.2 → (see `out/motion.jsonl`, `3840x2160_200pct_panel_flow_ms`) at 4K; the curves panel's 1,200-point gradient stroke at 4K 4.5 → 5.10 ms on one core, 5.3 → 1.46 ms as the window draws it |
| 3. A GPU layer | the node draws through a GPU canvas into its own surface | for what is still over budget after 1, 2 and the cores |

Steps 1 and 2 are the app's and Hyperpane's; 2b, 2c and 3 are automatic. The policy below
only promotes a node that is still expensive **after** caching and the cores, so the GPU is
reserved for what truly needs it: large areas that really change every frame (a map panning,
a 4K animated chart, video, a diagram zooming). A node's measured cost is its recording time
(on the window's thread) plus its rasterising time summed over the cores and divided by the
cores: its share of the frame's wall time, which is what the budget is about and what a layer
would save. (Summing over the cores without dividing promoted the curves panel at 144 Hz,
2.0 ms of CPU for 0.4 ms of frame, and the layer cost more than it saved: see below.)

**What the measurements say about the rule (2026-11-17, dev PC, display at 144 Hz, budget
6.9 ms):** drawing the whole motion lab on the CPU in bands takes 3.6 ms of the window's
thread a frame and runs at 137 frames a second; with the flow field, interference and
curves panels as Direct2D layers the thread spends 2.1 ms on the CPU frame plus 3.4 ms
issuing and presenting the layers, and runs at 96 a second (`out/gpu-selftest.json`:
`render_ms_median_cpu_only`, `render_ms_median_with_gpu_layers`, `gpu_layers_ms_median`,
`fps_*`). Per-primitive Direct2D issue (one call per line, path, glyph run) costs the window
thread more than six cores of tiny-skia cost it, even with rectangles batched. So on this
machine the GPU layer only pays where the CPU bands cannot keep up at all, or where a node
needs the GPU to exist (video, 3D), and the policy's threshold (a quarter of the budget, in
wall time) is right only because it is high. After round 3 even 4K at 200 % fits a 60 Hz
budget on the CPU here (8.6 ms a frame, from 20.0), and the self-test's two app-placed
layers run at 140.1 frames a second against 141.4 on the CPU alone (the thread:
1.8 + 2.6 ms against 3.1). The tier that would change this is an instanced
D3D11 path (one draw for all segments, one for all quads, a glyph atlas), which is the
whole-window GPU prototype: not built.

Why bands are exact (and why the first attempt was not): a band makes the same drawing
calls into a smaller target, which is what a partial repaint already is, and rectangles,
thin lines, glyphs and cached pictures give the same pixels under any cut. tiny-skia's
path anti-aliasing does not: its 4x4 supersampler quantises an edge's x to a quarter pixel
*after* clipping the path to the target, so an edge cut by the target lands a 256th of a
pixel away and flips a sample now and then (1/16 of the colour per edge, up to 3/16 on a
2-px stroke). A path command that crosses a band boundary is therefore rasterised whole,
once, in its own job, into exactly the scratch region direct drawing uses for it, and the
bands copy it. Two exceptions, both exact (round 3): a rounded rectangle whose cut rows all
fall on its straight sides (`record::exact_cut`; only a cut *sloped* edge shifts), so the
band edges are moved off large cards' corners (`band_cuts`) and the cards are drawn
clipped, band by band, instead of being rasterised whole (1248x1012 device pixels each at
4K, copied into 36 bands: that was 28 ms of thread time a frame); and polylines, whose
own filler gives a pixel the same coverage in any target (`stroke.rs`). What is left whole
starts in order of estimated cost, and the bands over the dearest paths come last, so a
band rarely waits for one; when it must, it is parked (`OnceLock::get_or_init`), not
spinning. `HYPERPANE_TRACE=jobs` prints every job of a frame with its thread, start, end
and time waited. The partial-repaint tests (order form, dashboard, ledger, monitor, car,
trading, motion) hold at zero leftover pixels, and a banded render of the monitor equals a
direct one bit for bit.

What the GPU canvas batches: a run of 16 or more solid rectangles (a grid of cells) is one
`DrawSpriteBatch` call instead of one `FillRectangle` each (`gpu/d2d.rs`,
`SPRITE_BATCH_MIN`); lines, paths, text and images are still one call each. Realised
geometry and an instanced D3D11 path (one draw for every segment, SDF rounded rects, a
glyph atlas: the whole-window GPU path) are the next tiers and are not built.

## The model

- **A layer is a paint node** (`Ui::custom`) and what it draws. The window's tree is always
  one CPU layer. Text, forms, lists and dialogs never leave the CPU: they change a few
  thousand pixels at a time.
- Each paint node carries a hint, `Render::{Auto, Cpu, Gpu}` (`Ui::set_render(id, ..)`,
  default `Auto`):
  - `Cpu`: always the CPU (stills; anything that must match its PDF exactly);
  - `Auto`: the policy decides;
  - `Gpu`: the app knows it needs one (video above 720p, 3D, shaders); drawn on the CPU as a
    still until the device is ready, and if none can be had.
- The renderer measures each paint node: the CPU milliseconds it took on each frame it was
  drawn, and whether it was drawn. Cached pictures count as cheap, as they are.

```mermaid
flowchart TB
    subgraph core["Hyperpane core (any OS)"]
        Ui["Ui: tree, layout, damage"]
        Pol["Policy: pure function<br/>frame times → CPU or GPU per node"]
        Canvas{{"Canvas"}}
        Ui --> Pol
        Ui --> Canvas
    end
    subgraph back["Backends of Canvas"]
        Skia["tiny-skia (CPU)"]
        D2D["Direct2D (Windows GPU)"]
        Vello["vello on wgpu (macOS, Linux GPU)"]
        Pdf["krilla (PDF)"]
    end
    subgraph host["LayerHost (per OS)"]
        Win["Windows: DirectComposition visuals,<br/>one composition swap chain per GPU layer"]
        Mac["macOS: CALayer per GPU layer"]
        Lin["Linux: Wayland subsurface per GPU layer"]
    end
    Canvas --> Skia
    Canvas --> D2D
    Canvas --> Vello
    Canvas --> Pdf
    Pol --> host
    D2D --> Win
    Vello --> Mac
    Vello --> Lin
```

## The policy (pure, testable)

Inputs per paint node: its hint; the last 60 frames (drawn or not, CPU ms); the display's
frame budget `B` (one refresh of the monitor the window is on: 16.7 ms at 60 Hz, 6.9 ms at
144 Hz, `platform::display_refresh_hz`, read again when the window changes monitor or the
mode changes); the device state (none, creating, ready, failed); whether an overlay covers
the node; whether the machine is on battery or in a remote session.

While a node is on the GPU its CPU cost is not measured by the frame, so every 60 drawn GPU
frames the window draws it once on the CPU into a scratch bitmap (`Ui::estimate_gpu_costs`)
and the policy judges it by that; a frozen frame (drawn on the CPU under a dialog) counts
too. So "GPU → CPU when its median would now be < B/10" really fires: a node that got
cheaper comes back within about a window after the first estimate.

| From | To | When |
|---|---|---|
| CPU | wanting GPU | drawn on ≥ 40 of the last 60 frames **and** median CPU ms > B/4 (≈4 ms) **and** this has held for 1 s |
| wanting GPU | GPU | the device is ready (until then the CPU keeps drawing it, at a lower rate if it must) |
| wanting GPU | CPU | the device failed, or none is allowed (remote session, software adapter, the app said `Cpu`) |
| GPU | CPU | 2 s without a redraw (it went still: the CPU draws a still once, the surface is released), or its median would now be < B/10 on the CPU (estimated from its last CPU frames) |
| any | CPU, frozen | an overlay (dialog, popup, menu) covers the node: the GPU layer is shown as a CPU snapshot under it, and resumes when the overlay closes |
| device | released | 10 s with no GPU layer: the device and its memory go |

- **Why 1 s, 40 of 60, B/4 and B/10:** a device costs 200 ms of a worker thread and +55 MB
  here, so only a sustained need justifies it; the gap between B/4 and B/10 and the 2 s
  wait stop a node from flapping. These are constants in one place, tuned from the F555L.
- **On the machine itself:** the car's cached gauges at 1080p take 5.3 ms a frame in total,
  split over two nodes (≈2.5 ms each): they stay on the CPU here, and may move on the F555L.
  The motion lab's flow field (5 ms, redrawn every frame) would move here.
- **Battery:** on battery the GPU is often the more efficient choice for big animations; the
  policy does not penalise it. In Windows' battery saver, `Auto` nodes stay on the CPU and
  animations may run at 30 fps (the frame clock already holds a steady lower rate).
- **Testable:** the policy is a function from those inputs to a decision, unit-tested on
  frame-time traces recorded from the samples (`--bench` writes them) on both machines.

## A GPU layer on Windows

- **One device for the process:** D3D11 (feature level 10.0 or higher, BGRA support), with
  a Direct2D device and device context on it. Created on a worker thread; the window thread
  receives it through a channel and only then promotes. Measured: D3D11 + Direct2D +215 ms,
  +55 MB (wgpu on DX12 would be +331 ms, +322 MB).
- **Refused adapters:** the Microsoft Basic Render Driver and WARP (except in tests), and
  remote sessions. An app setting can refuse the GPU entirely.
- **One composition swap chain per GPU layer,** the node's device size, flip model,
  premultiplied alpha, two buffers, presented with dirty rectangles (`Present1`) and paced by
  the swap chain's frame-latency waitable object when animating.
- **Placement with DirectComposition:** a visual per GPU layer over the window
  (`CreateTargetForHwnd(topmost)`), offset to the node's rectangle and clipped by its
  scrolling ancestors. The CPU layer keeps drawing everything else, and draws the node's
  background under it. Layout, scrolling and resizing move the visual; the CPU frame and the
  composition commit happen in the same frame, so they never tear apart.
- **Overlays:** a dialog or popup over a GPU layer would be hidden by it, so while one
  overlaps, the layer is frozen to a CPU snapshot (rule above). Simple and always right.
- **Resources live with the device, not the frame:** one solid brush recoloured per draw,
  the stroke style, a gradient brush per stop list, an image's bitmap in `Image::backend`,
  and each layer's Direct2D target (made once, again after a resize). A new device gets new
  ones (`gpu::d2d::clear_resources` when the device goes).
- **Text in a GPU layer:** Direct2D draws our own glyph runs (our shaping, our positions)
  through a DirectWrite font face made from the same font bytes, so text lands where the CPU
  would put it. Grayscale unless the layer is opaque.
- **Device lost** (driver update, TDR, GPU reset; `DXGI_ERROR_DEVICE_REMOVED` / `RESET`):
  every GPU layer drops to the CPU in that frame, the device is released, one new device is
  tried after 2 s on the worker thread; a second loss in the session turns the GPU off until
  restart. The user sees no gap: the CPU draws the next frame.
- **Memory budget:** before promoting, the layer's two buffers (w × h × 4 × 2) are checked
  against what the adapter reports as available; over budget, the node stays on the CPU.
- **Occluded or minimised:** nothing is presented; a hidden window draws nothing.

## Other operating systems

The layer model and the policy do not change; only the `LayerHost` and the GPU canvas do.

| | Surface for a GPU layer | GPU canvas | Notes |
|---|---|---|---|
| Windows | DirectComposition visual + composition swap chain | Direct2D | ships with Windows; nothing to bundle |
| macOS (later) | `CALayer` (`CAMetalLayer`) per layer | vello on wgpu (Metal) | the CPU layer is a `CALayer` with our pixels |
| Linux (next, in a VM) | Wayland subsurface per layer (X11: a child window) | vello on wgpu (Vulkan), or the CPU only on old drivers | the CPU layer is a shared-memory buffer |

vello on wgpu costs more memory (+258–322 MB here) than Direct2D, which is why Windows uses
Direct2D; the policy's budget check keeps it from being created for a small gain.

## How we will know it works

- **The policy:** unit tests on recorded traces (promote, demote, no flapping, device
  failure, overlay freeze, battery saver).
- **The pictures:** the Direct2D canvas renders the existing scenes offscreen (on WARP, so
  any machine can run them) and is compared with the approved CPU pictures, with a tolerance
  for anti-aliasing differences, and the partial-repaint test runs over GPU layers too.
- **The window:** a self-test promotes the motion lab's flow field, checks the visual sits
  exactly on the node (by reading back the composition), opens a dialog over it (frozen),
  scrolls it (clipped), and simulates a device loss (the CPU takes over in one frame).
- **The numbers:** `--bench` records promotions, demotions, device creation time, frame
  times per layer and memory; run on the dev PC now, on the F555L when it is available, and
  the thresholds updated from both.

## Phases (small tested commits)

1. **Measure per node:** the renderer times every paint node and keeps the last 60 frames;
   `Render` hints; the policy as a pure function with its tests; a debug overlay (a key in
   debug builds) showing each node's cost and decision. No GPU yet, already useful.
2. **The device manager:** D3D11 + Direct2D on a worker thread, refused adapters, budget,
   device loss and retry, release after 10 s; WARP for tests.
3. **The Direct2D canvas:** paths, gradients, text runs, images, clips, transforms; the
   picture comparison against the CPU on WARP.
4. **The layer host on Windows:** DirectComposition visuals and swap chains, placement and
   clipping, overlay freeze, promotion and demotion live in the window; the window self-test.
5. **Measurements:** the samples with GPU layers on the dev PC, the comparison table, and
   the F555L when it is at hand.
6. **Linux in a VM** (WSL2 with WSLg or QEMU): the platform layer (window, input, the CPU
   layer as a shared-memory buffer), then vello for GPU layers.
