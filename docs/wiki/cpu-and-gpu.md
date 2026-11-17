# The CPU and the GPU

[← Wiki home](README.md)

> The full design of GPU layers (the ladder of fixes, the policy, device safety, other operating systems, tests and phases) is now in [`gpu-layers.md`](../gpu-layers.md); this page keeps the background.

**Today everything is drawn on the CPU.** This page explains why that is the default, what
it costs, where it stops being enough, and the exact rule by which parts of a window will be
moved to the GPU.

## Why the CPU by default

A GPU device is the most expensive thing a desktop app can create, and most screens do not
need one. Measured on the dev PC (`probes/gpu-cost`, one step per fresh process):

| What the process creates | Time | Private memory |
|---|---|---|
| A whole Hyperpane window, first frame on screen | 86 ms | 7.0 MB in total |
| A D3D11 device | +201 ms | +54 MB |
| D3D11 + a swap chain, or + Direct2D | +210–215 ms | +55 MB |
| A wgpu device (DX12) | +331 ms | +322 MB |
| A wgpu device (Vulkan) | +696 ms | +258 MB |

Forms, lists, text and dialogs change a few thousand pixels at a time. The CPU does that in
well under a millisecond, with no device, no driver and no shader compilation. That is how
Hyperpane starts at the floor of a bare window and stays at 7 MB.

## What the CPU path costs

```mermaid
flowchart LR
    subgraph cpu["One frame on the CPU"]
        L["layout<br/>≈0.1 ms"] --> D["damage + merge"]
        D --> P["paint the damaged rectangles<br/>with tiny-skia into the DIB"]
        P --> B["BitBlt them<br/>to the window"]
    end
```

| Work | Dev PC | F555L, estimated (2–2.5× slower) |
|---|---|---|
| A keystroke in a form (≈20,000 px) | 0.15 ms render, 0.58 ms to screen | ≈0.4 ms |
| Full repaint 1366×768 | 2.7 ms | ≈6 ms |
| Full repaint 1920×1080 | 3.9 ms | ≈9 ms |
| Full repaint 3840×2160 at 200 % | 12.4 ms | ≈28 ms |
| Live dashboard update (charts, 625k px) at 1366×768 | 5.1–5.2 ms | ≈12 ms |
| Live dashboard update at 1920×1040 | 7.9–8.3 ms | ≈18 ms |
| The same dashboard, full 4K frame | 31 ms | ≈70 ms |

Cost grows with the pixels covered and the anti-aliased edges drawn, not with the number of
widgets. A 60 Hz frame has 16.7 ms, a 144 Hz frame 6.9 (the window reads its display's rate
and follows it when it changes; every bench row records `refresh_hz`). **Static or partly
changing screens are always fine on the CPU. Large areas redrawn on every frame are not**,
at 4K first, and on the F555L already at 1080p.

Since the banded renderer (2026-11-17), damage of 160,000 device pixels or more is recorded
once and rasterised in bands on every core, with the pixels of a direct repaint
(`docs/gpu-layers.md`, step 2b): on the six-core dev PC the motion lab's frame went
9.0 → 6.7 ms at 1366x768, 12.3 → 8.1 ms at 1080p and 52.9 → 31.3 ms at 4K 200 %, the car
2.2 → 0.7 ms. At 144 Hz (budget 6.9 ms) the lab's 1080p frame is 6.4 ms headless and the
window runs at 112 frames a second with a 2.0 ms median render (71.8 and 7.9 ms before).
Round 3 (2026-11-17, quiet machine, main and the new build interleaved): the cards'
rounded rectangles are drawn band by band instead of whole, polylines have their own
rasteriser, and a band waiting for a whole path sleeps instead of spinning. The lab's
frame headless: 4K 200 % 20.0 → 8.6 ms, 1080p 6.6 → 4.1, 1366x768 5.2 → 3.7; the
window at 1366x768 runs at 143.0/143.7/143.8 frames a second against the display's 143 (main on the
same quiet machine: 141.4/139.7/138.7; the 112 above was measured under 18 % load), median render
3.7 → 3.2 ms, p95 5.5 → 3.9. The GPU layers' frame rate in the self-test is
140.1 against 141.4 on the CPU alone. With two raster threads
(`HYPERPANE_THREADS=2`, a stand-in for the two-core F555L until it is measured; the dev
PC's cores are faster than its): 4K 200 % 33.8 → 18.2 ms, 1080p 10.9 → 7.7,
1366x768 8.9 → 6.5, and the window 75.2 → 88.5 frames a second with a
8.0 → 6.2 ms render. The figures in the table above are one-core figures. The policy
judges a node by its share of the frame's wall time (its recording, plus its rasterising
summed over the cores and divided by them).

Round 4 (2026-11-17, memory): a frame is drawn on as many threads as its cost asks for,
not on every core. The recording's painted pixels times the rasterising time per pixel
learned from the frames before (glyph making left out, since it happens once per glyph)
give the frame's work, and each 2 ms of it is a thread (`skia::THREAD_SLICE_MS`): the
first large frame and any frame under the slice stay on the window's thread, which starts
no worker; workers are started when a frame first wants them, woken one by one, and exit
after 11 s idle. The window's thread also frees its own buffers after 1 s still. Measured on
the order form alternated with main (`out/bench-memory.jsonl`): private memory at the first
frame 10.3 → 7.3 MB and idle 8.7 → 7.3 MB (the one-thread figure; no worker started), the
first frame rendered cold on one thread 4.6 → 10.3 ms (glyph making once, on one core
instead of six), the first frame on screen 95 → 94 ms from process start; the form's warm
full repaint, as the window draws it, asks for two threads and takes 1.5 ms. The motion
lab is on every core from its second frame: headless 1366x768 3.8 → 3.8 ms, 1080p 4.1 → 3.9,
4K 200 % 8.6 → 8.7 (one pair; the other pairs the same within 0.2 ms), the window 143.3 →
143.3 frames a second (render median 3.2 → 3.4 ms). A single panel's repaint at 1080p (2 ms
of work) now stays on one thread: 0.6 → 1.4 ms for that panel alone, under the budget either
way. What a worker costs while it lives: about 240 KB private (its stack's committed pages,
thread-locals, heap slack), measured as 1.2 MB for five at fb72f22.

What the rest of the memory is (the form at 1366x768, `mem_*` checkpoints): the process
as started 1.2 MB; fonts +0.2; the tree +0.9 (183 nodes), of which the sample's decoded
photo is 0.48 MB (462×260 RGBA, sized for a 2x display), decoding slack 0.3 and the nodes
themselves about 0.1 (each 248 bytes, down from 336 with a label's fitted run boxed, plus
its shaped glyphs at 20 bytes each: 714 bytes a node marginal, measured at 500 lines); the
window's DIB +4.0 (one copy: tiny-skia draws into it and `BitBlt` presents it); the first
frame +0.6 of glyph cache and hinting state; the heap at idle 1.4 MB of the 7.3.

**Where the GPU stands after this:** with per-primitive Direct2D issue, a GPU layer costs
the window's thread more than the banded CPU path does. Measured at 144 Hz: the whole lab
on the CPU, 3.6 ms a frame and 137 frames a second; three panels as Direct2D layers,
2.1 + 3.4 ms and 96 a second (`docs/gpu-layers.md`, "What the measurements say"). The rule
stays per layer and measured, but on a six-core machine the CPU wins every case the lab
has except 4K at 200 %; the GPU is for what cannot be drawn without it, until the renderer
has an instanced path that issues a frame in a few calls.

## How GPU layers plug in (planned)

The unit is a **layer**, not the window. The window's tree stays on the CPU; one heavy node (a
chart that animates, a diagram that pans, a video) can get its own GPU surface placed over its
rectangle.

```mermaid
flowchart TB
    subgraph window["One window"]
        direction TB
        CPUL["CPU layer: the whole tree<br/>tiny-skia → DIB → BitBlt<br/>(text, forms, lists, dialogs)"]
        GPUL["GPU layer: one heavy node<br/>Direct2D or vello → swap chain"]
    end
    DComp["DirectComposition<br/>stacks the layers, clips the GPU one<br/>to the node's rectangle"]
    CPUL --> DComp
    GPUL --> DComp
    DComp --> Screen[(Screen)]
```

- The node draws through the same `Canvas` trait. Only its backend changes: tiny-skia, or a
  GPU canvas (Direct2D on the D3D11 device on Windows, or vello on wgpu). Widget code, layout,
  input, focus and damage are unchanged.
- The GPU device is created **in the background** when the first layer is promoted. Until it
  is ready, the CPU keeps drawing that node.
- If no device can be had (remote desktop, the Basic Render Driver, a failed driver), the CPU
  path keeps working; it is always complete.
- Recommendation, pending the F555L: Direct2D first on Windows (ships with Windows, about
  1/6 of wgpu's memory here); vello on wgpu when another OS arrives.

## The rule: who draws what

Each paint node says what it needs:

| Hint | Meaning |
|---|---|
| `Render::Cpu` | Always the CPU: stills, anything that must match its PDF exactly. |
| `Render::Auto` (default) | The CPU until the measurements say otherwise. |
| `Render::Gpu` | Needs the GPU to work at all: hardware video above 720p, shaders, 3D. |

For `Auto`, the renderer times each layer on every frame and keeps the last 30 frames. With
`B` the display's frame budget (16.7 ms at 60 Hz):

```mermaid
stateDiagram-v2
    [*] --> CPU
    CPU --> Waiting: redrawn on ≥20 of the last 30 frames<br/>and median CPU time > B/4 (≈4 ms)
    Waiting --> GPU: device ready (created in the background)
    Waiting --> CPU: device failed, or no hardware adapter
    GPU --> CPU: 2 s without a redraw,<br/>or median time < B/10
    CPU --> DropDevice: 10 s with no GPU layer left
    DropDevice --> CPU: device and its memory released
```

Why this is safe and precise:

- **It is measured on the machine itself.** On the dev PC a dashboard update (5 ms) is just
  over the line, while a 1080p animation that costs 4 ms stays on the CPU. On the F555L both
  are promoted. The same app does the right thing on both.
- **Static views never qualify**, however large: they do not redraw on 20 of 30 frames.
- **The gap between B/4 and B/10, and the 2 s wait,** stop a layer from flapping.
- **The device goes away** when nothing needs it, so the memory comes back.
- **It is testable:** the rule is a pure function from (hint, last 30 frame times, redraw
  count, device state) to CPU or GPU. It is unit-tested on frame-time traces recorded on both
  devices; `hyperpane-bench` records every promotion and demotion; a debug overlay tints GPU
  layers.

## Animation and video on this model

- **Animation** (planned): a timeline in `Ui` advances only the animated nodes and damages
  only them, paced by `DwmFlush`. The dashboard showed that `SetTimer` is not a frame clock:
  a 33 ms timer fires on the 15.6 ms system tick, so it delivered about 21 updates a second
  instead of 30.
- **Video** (planned): small videos decode on the CPU (Media Foundation's source reader into
  an image); large ones play through `IMFMediaEngine` into a GPU layer. Starting Media
  Foundation costs 0.5 ms and no memory (measured).

See the [roadmap](../roadmap.md) for each part's cost and order.
