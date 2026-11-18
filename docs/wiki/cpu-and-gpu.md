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
| A whole Hyperpane window, first frame on screen | 99 ms (86 when first measured) | 6.9 MB in total (round 5) |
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
| A keystroke in a form (≈20,000 px), cores at full clock | 0.15 ms render, 0.57 ms to screen | ≈0.4 ms |
| The same keystroke on a quiet PC (balanced power plan: the core idles down to 0.8 GHz between keys) | 0.68 ms render, 2.06 ms to screen | not measured |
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

Round 4 (2026-11-17, memory without giving up speed): raster threads are started when a
frame first wants them and given back when the app is still, and every large frame uses as
many as make it quicker. The pixels repainted times the rasterising time per pixel learned
from the large frames before (glyph making left out: it happens once per glyph) give the
frame's work, and each tenth of a millisecond of it is a thread (`skia::THREAD_SLICE_MS`:
what a sleeping thread takes to wake and start drawing, 0.07 to 0.11 ms measured), so all
but a nearly flat repaint take every core. The first large frame, with no cost to go by,
takes every thread too: it makes the glyphs and is the frame the user waits for. A worker
idle for 1 s frees its buffers, then exits: 0.25 s later when all it drew was one burst (a
form's first frame, a resize), up to 10 s later when it had been drawing for a while (ten
times the span of its frames: scrolling, an animation), because five threads started
afresh arrive over 0.5 to 1.7 ms, against 0.09 ms when woken. The window's thread gives
back its own buffers and the node list's spare room after 1 s still (a blinking caret does
not count as activity), and tells the heap the process is quiet (`HeapOptimizeResources`):
that is what returns the memory the threads' small blocks had spread over. Without it the
form sat at 7.9 MB after a first frame on six threads; with it at 7.4.

Measured alternated with main (`out/bench-memory.jsonl` rows 66-79, `out/ledger.jsonl`
32-37, `out/motion.jsonl` 30-37, `out/motion-window.jsonl` 39-48; medians):

| | main (c6137a5) | round 4 (1a28617) |
|---|---|---|
| Order form, private memory idle | 8.9 MB | **7.4 MB** (7.5 with a field focused, its caret blinking) |
| Order form, private memory at the first frame | 10.5 MB | 10.3 MB |
| Order form, first frame rendered / on screen from process start | 4.4 / 98 ms | 4.5 / 94 ms (runs spread over 8 ms) |
| Order form, key to screen / full repaint at 4K 200 % | 2.13 / 10.4 ms | 2.10 / 10.5 ms |
| Order form at 500 lines, private memory idle | 10.4 MB | 8.6 MB |
| Ledger, a million rows: scroll step / Page Down / jump to the end | 0.91 / 1.01 / 1.01 ms | 0.89 / 1.01 / 1.05 ms |
| Ledger, private memory scrolling / left alone | 13.1 MB / not measured | 13.3 / 10.0 MB |
| Motion lab headless: 1366x768 / 1080p / 4K 200 % | 3.70 / 3.78 / 8.39 ms | 3.67 / 3.82 / 8.41 ms |
| Motion lab, one panel alone at 1080p (bars) | 0.62 ms | 0.61 ms |
| Motion lab window: frames a second / render median / p95 | 143.1 / 3.18 / 3.93 ms | 143.2 / 3.13 / 3.84 ms |

A first version of the policy (one thread per 2 ms of work, the first large frame on the
window's thread; `a2fd274`) reached the same idle figure by not using threads, and paid in
time: the form's first frame rendered in 10.3 ms, a ledger scroll step 1.36 ms and a Page
Down 2.10, a panel alone at 1080p 1.40 ms, the mail sample's repaint 1.08 ms against 0.67
(the same files, the rows between; `HYPERPANE_SLICE_MS=2` brings it back to compare).
Pictures did not change: the goldens regenerate byte for byte.

What the memory is (the form at 1366x768, idle; `hyperpane-bench --heap`, rows 80-81):
7.35 MB of private bytes, of which 4.19 are pages outside the heaps (the window's DIB 4.0,
one copy: tiny-skia draws into it and `BitBlt` presents it; the rest stacks and the like),
2.06 are committed by the heaps for 1.36 MB of the app's live blocks (the sample's photo
twice, 0.46 MB each: decoded, and premultiplied for drawing; the tree; the glyph cache, a
table and 32 KB slabs) plus Windows' own, and 1.1 are data pages of the exe and DLLs and
mapped sections (the process as started is 1.2 MB). At the first frame it is 10.3 MB: six
threads' stacks and band buffers (0.28 MB each at this size), gone 1.25 s later.

A node costs 541 bytes of private memory at idle, 475 of them live (the form at 500 lines
against 24 lines, 2,380 nodes more; `memory.per_node` in `out/summary.json`): the node
itself, 248 bytes (336 before a label's fitted run was boxed), an eighth of spare room in
the node list, its shaped glyphs at 20 bytes each, its text and its list of children. On
main it was 670, and 1,133 against 712 with the tree just built: the node list doubles as
it grows, and `Ui::shrink` gives the spare room back once the app is still.

### Round 5: what the figures mean (2026-11-18)

**A keystroke has two speeds, and the power plan picks one.** The form's key-to-screen read
0.6 ms in some runs and 2.1 in others, on the same binary, with the render 0.15 or 0.68 ms:
four times the work time for the same 20,354 pixels. `hyperpane-bench` now times 40,000
dependent adds just before posting each key (`key_clock_ghz_*`): in the slow runs the core
is at **0.8 GHz** when the key arrives, the i5-8600K's lowest clock. Windows' balanced plan
lets the cores idle down in the 30 ms between the bench's keys, and a 0.6 ms frame is over
before they climb. One process spinning on one core at idle priority (it takes no time from
anything; `interleave.ps1 -BusyB`) holds the cores at 4.1 GHz, and the same binary switches
mode in 10 runs of 10 (`out/bench-keys.jsonl` rows 1-10, alternated, medians): key to screen
2.06 → 0.57 ms, render 0.68 → 0.15, the wait before the window reads the key 0.23 → 0.06.
The refresh rate does not decide it (the 60 Hz rows of `out/bench.jsonl`, 19-31, show both
modes), nor the caret (each key restarts its blink), nor threads (a keystroke is under
`PARALLEL_MIN_PX` and is drawn on the window's thread); the old rows' fast mode was a busy
machine (row 60 of `out/bench-memory.jsonl`, 20 % other load: 1.01 ms). So the honest
keystroke figure has its conditions: **2.1 ms on a quiet PC on the balanced plan, 0.6 ms
with the cores awake**; both are a third of a 144 Hz frame or less. (No row ever read
0.2 ms to screen: that was the render.)

**The frame after a pause.** Ten keys, each after 3 s with nothing typed (the caret
blinking, the window trimmed): 1.81 ms to screen on a quiet PC (the core between 0.8 and
3.6 GHz when the key came) and 0.62 with the cores awake, against 2.06 and 0.57 for keys
30 ms apart. A keystroke uses no worker, so the workers having exited costs it nothing.
A ledger wheel step does: after 3 s still with every worker gone (`hyperpane-ledger
--bench`, rows 39-50 of `out/ledger.jsonl`, alternated), the step is **1.57 ms with the
cores awake against 0.88 warm**, its last thread in 0.28 ms after the recording against
0.08 when woken; on one thread (`HYPERPANE_SLICE_MS=1000`) it is 1.62 against 1.31 warm. On
a quiet PC the same step is 5.4-6.2 ms on six threads and 5.5-5.7 on one: the clock again,
which threads kept alive would not change. So the frame after a pause costs about 0.7 ms
more than a warm one with the cores awake (0.3 of it on one thread too: cold caches and
buffers given back); under the 1 ms at which keeping a worker longer was to be tried, and
idle memory (7.4 MB) stays as it is.

**A slow first frame is the machine.** 40 runs of each of main (c6137a5) and c1e48cb had
none over 8 ms (medians 4.62 and 4.61), nor 200 runs of the first frame alone (`--first`,
`out/bench-first-frame.jsonl`). The three over 1.5 times the median ran under 42-78 % load
from other processes, their last thread late (3.4 ms at worst). Six spinners at normal
priority make it happen every time: 4.5 → 11.7 ms, the frame drawn by the window's thread
alone because no worker got a core in time, which is what one thread takes, no worse.

**The sample photo is kept once.** `Image::premultiplied` (round 5) premultiplies an image's
pixels in place into the window's channel order and keeps no straight copy beside them; the
other order is made by a swap when wanted, Direct2D uploads it as it is, the PDF writer reads
`Image::straight_rgba`. The order form's photo uses it: idle 7.36 → 6.91 MB, first frame
10.32 → 9.86 MB, first render 4.84 → 4.27 ms (the premultiplying moved to building the tree,
4.45 → 4.82 ms), against c1e48cb alternated (`out/bench-memory.jsonl` rows 85-94).

**The motion window's lost frames are its dearest frames.** It loses 3-7 frames in 860 at
143 Hz. A trace of every frame (`HYPERPANE_TRACE=present`, 14 runs, 11,886 frames) puts the
line exactly: a frame is lost when its own work and the next present reach 6.55 ms (all 52
lost frames), and kept below 6.44 ms (all 11,834 others), since `DwmFlush` returns about
0.45 ms after the vblank. The message pump (0.39 ms, the present included) and the workers'
arrival are not the cause. The long frames rasterise in 4.5-7 ms instead of 2.1, at the
same moments of the animation in every run, or record in 5-15 ms on the window's thread now
and then. So they are lost to the lab's own cost at its peaks, which is where the speed
work goes.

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
