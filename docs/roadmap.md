# Roadmap: rich visuals without paying for them at start-up

Hyperpane draws on the CPU by default, so a window starts like an empty Win32 window and
stays at a few MB. Everything below is added **only when a view that needs it appears**, and
each part says what it costs. "Measured" numbers come from this repository's tools on the
dev PC (i5-8600K, GeForce GTX 1070 Ti, Windows 10 19045, 96 dpi); every one of them must
also be taken on the ASUS F555L (Intel HD 5500) before a decision rests on it.

## What we start from (measured)

`scripts/bench.ps1`, median of 7 runs of `hyperpane-bench` (the sample screen, 24 lines), at
59d592f on 2026-11-18 (`out/bench.jsonl.summary.json`, `startup` in `out/summary.json`);
the keystroke with the cores awake is from `keystroke` there (`out/bench-keys.jsonl`):

| | Dev PC |
|---|---|
| First frame on screen, from process creation | 99 ms (94-99 in round 5's medians; 86 when this table was first taken) |
| First paint seen from outside / a bare window's (`scripts/compare.ps1`) | 367 / 352 ms |
| Private memory / working set, idle | 6.9 MB / 15.5 MB (7.1 MB with a field focused, its caret blinking; 7.0 / 14.2 when this table was first taken, 7.4 / 16.0 before the sample photo was kept once) |
| .exe | 3.5 MB (screen readers and GPU layers built in; 2.0 without them) |
| Key to screen (posted to our window → presented), quiet PC on the balanced power plan | 2.05 ms (p95 3.1): the core at 0.9 GHz when the key comes |
| The same with the cores awake | 0.57 ms |
| Rendering a keystroke's damage (about 20,000 px), quiet PC / cores awake | 0.65 / 0.15 ms |
| Full repaint 1366×768 / 1920×1080 / 3840×2160 at 200 % | 2.4 / 3.1 / 10.6 ms |
| Bar chart 392×210 (first / warm) | 0.85 / 0.23 ms |
| The same chart stretched over 4K at 200 % | 5.6 ms |

`probes/gpu-cost` (`run.ps1`), one step per fresh process, median of 5 after a cold round:

| Step | Time | Private memory | Working set |
|---|---|---|---|
| D3D11 hardware device | 201 ms | +54 MB | +20 MB |
| D3D11 device + 1366×768 composition swap chain (2 buffers) | 210 ms | +55 MB | +20 MB |
| D3D11 device + Direct2D factory, device and context | 215 ms | +55 MB | +21 MB |
| wgpu 30 instance + adapter + device, DX12 | 331 ms | +322 MB | +133 MB |
| wgpu 30, Vulkan | 696 ms (271 at best) | +258 MB | +41 MB |
| `MFStartup` (Media Foundation) | 0.5 ms | +0 MB | +0.2 MB |

What these say:

- **The GPU device is the price**, not what is drawn with it. Direct2D and a swap chain add
  almost nothing on top of the D3D11 device. On this NVIDIA driver a D3D11 device costs as
  much time as two whole Hyperpane start-ups and seven times its memory.
- **wgpu on DX12 costs six times the memory of a D3D11 device** (322 MB private) and half
  as much again in time. Much of the private memory is the NVIDIA user-mode driver's heaps
  (DX12 reserves more); the Intel HD 5500 driver will differ, so this must be measured there.
  vello sits on wgpu, so it pays this plus compiling its compute pipelines (not measured: the
  crate is not in the local cache yet).
- **Media Foundation itself is free to start**; the cost of video is the decoder and,
  for hardware decoding, the D3D device above.
- **The CPU limit is large areas redrawn every frame**: 12–14 ms for a full 4K frame on this
  PC is most of a 60 Hz budget; the F555L will be 2–2.5× slower. Anything that only changes
  a part of the window stays on the CPU comfortably.

## The rule for every feature below

1. The CPU path first, through `Canvas`, so the same code also draws to PDF.
2. A GPU path only for a view that redraws a large area every frame (smooth pan and zoom over
   a big diagram, full-screen animation, video at 4K).
3. The GPU device is created **when such a view is about to appear**, on a background
   thread, while the CPU draws that view's first frames. It is dropped again a while after
   the last such view closes. Screens without such a view never load a GPU driver.

## How Hyperpane chooses the CPU or the GPU

Today it does not choose: everything is drawn on the CPU. This is the rule it will follow,
precise enough to test.

**The unit is a layer, never the whole window.** The window's tree is one CPU layer. A
`Kind::Paint` node (a chart, a diagram, a video, a scene) can become its own layer. Text,
forms, lists and dialogs always stay on the CPU: they change a few thousand pixels at a time,
which the CPU does in well under a millisecond.

**Each such node declares what it needs:**

| Hint | Meaning |
|---|---|
| `Render::Cpu` | Always the CPU (still pictures, anything that must look identical in PDF). |
| `Render::Auto` (default) | The CPU until the measurements below say otherwise. |
| `Render::Gpu` | Needs the GPU to work at all (hardware video above 720p, shaders, 3D). Drawn on the CPU only as a still fallback. |

**`Auto` is decided from measured frame times, not guesses.** The renderer already times
every frame (`FrameStats::render_ms`); it will time each layer too and keep, per layer, the
CPU milliseconds of its last 30 frames. With the display's frame budget `B` (16.7 ms at
60 Hz, read from DWM):

1. **Promote** a layer to the GPU when it has redrawn on at least 20 of the last 30 frames
   (it is animating, panning or playing) **and** its median CPU time over those frames is
   above `B / 4` (≈4 ms at 60 Hz). Static views never qualify, however large.
2. **Demote** it back to the CPU after 2 s without a redraw, or when its median CPU time
   falls below `B / 10`. The gap between the two thresholds stops it flapping.
3. **Drop the GPU device** 10 s after the last GPU layer is demoted, to give the memory back.
4. **The device is created in the background** when a layer is first promoted (≈200 ms and
   +55 MB on the dev PC). Until it is ready the layer stays on the CPU, at a lower frame
   rate if it must; nothing blocks the window.
5. **Never the GPU** when there is no hardware adapter (remote desktop, the Basic Render
   Driver, WARP), when device creation failed once in this session, or when the app turns it
   off. The CPU path is always complete.

Because the thresholds come from times measured on the machine itself, the same app
behaves right on both devices: on the dev PC the chart stretched over 4K (13.7 ms) is
promoted while it animates; on the F555L a 1080p animation (≈10 ms there) is too, while
on the dev PC (≈4 ms) it may stay on the CPU.

**How we know it works:**
- The policy is a pure function (hint, the last 30 frame times, redraw count, device state →
  CPU or GPU), unit-tested with recorded frame-time traces from both devices.
- `FrameStats` reports which backend drew each layer and how long it took; `hyperpane-bench`
  records promotions, demotions and device creation time in its JSON.
- A debug overlay (a key in debug builds) tints GPU layers and shows their times.

## 1. GPU layers

**What:** a `Kind::Paint` node that asks for a GPU layer gets its own composition surface;
the rest of the window stays CPU-drawn with dirty rectangles and `BitBlt`.

**How (Windows):**

1. Present the CPU window as today. For a GPU node, create a swap chain *for composition*
   (`CreateSwapChainForComposition`, measured above) and place it over the node's rectangle
   with DirectComposition (`IDCompositionVisual`), clipped by its scrolling ancestors. Input,
   layout, focus and damage tracking stay in `Ui`; only that node's pixels come from the GPU.
2. A second `Canvas` implementation records into the GPU renderer. Two candidates:
   - **Direct2D** on the D3D11 device: part of Windows (nothing to ship, no licence
     question), hardware accelerated on the HD 5500, and it maps one-to-one onto `Canvas`
     (geometry, `DrawGlyphRun` with our glyph ids through a DirectWrite face made from the
     same font bytes, bitmaps, layers, clips). Measured cost: the D3D11 device, 55 MB.
   - **vello** on **wgpu** (both MIT OR Apache-2.0): the same code on Windows, macOS and
     Linux, better for very many paths and gradients, but 322 MB and 331 ms here before vello's
     own pipelines.
3. Recommendation, pending the F555L numbers: **Direct2D first on Windows**, behind a
   `gpu-d2d` feature, because it is 1/6 of wgpu's memory here and ships with the OS; **vello
   on wgpu** when a second operating system arrives or a view needs what Direct2D lacks,
   behind a `gpu-vello` feature. Both implement `Canvas`, so widgets never know.
4. Fallback: if the device cannot be created (remote desktop, a broken driver), the node is
   drawn on the CPU as today.

**Cost:** start-up of screens without a GPU node: nothing. A screen that has one: the device
(≈200 ms here, in the background) and ≈55 MB private (Direct2D) or ≈320 MB (wgpu DX12),
plus 2 × width × height × 4 bytes of swap chain per GPU node (8 MB at 1366×768).
**Size:** Direct2D adds a few hundred KB of bindings; wgpu + vello add several MB to the exe.
**Work:** 2–3 weeks for Direct2D with mixed mode and tests; 2 more for vello.

## 2. Animation timeline

**What:** animate node properties (position offset, opacity, colour, scroll, a chart's
values) with durations and easing, and drive `Kind::Paint` nodes that need a frame clock.

**How:** a `Timeline` in `Ui` holding active tweens; the platform runs a frame loop only
while one is active (the window is idle otherwise, as now). Pace frames with
`DwmFlush` (or the swap chain's frame-latency waitable for GPU layers) so they meet the
display's refresh. Each frame advances the tweens, marks only the animated nodes dirty and
presents their damage, so an animated button costs its own pixels, not a frame. Opacity
needs a layer in `Canvas` (`push_layer(alpha)`: an offscreen pixmap in tiny-skia, a layer in
Direct2D and krilla). Respect "Show animations in Windows" (`SPI_GETCLIENTAREAANIMATION`).

**Cost:** start-up nothing; memory a few KB per tween, plus a pixmap per active opacity layer
(its area × 4 bytes). Per frame: the damaged area at about 0.15 ms per 20,000 px here, so a
full 1080p cross-fade is ≈4 ms per frame on this PC and ≈10 ms on the F555L — fine at 60 Hz;
a full 4K one needs a GPU layer. **Work:** 1–1.5 weeks.

## 3. Video through Media Foundation

**What:** a video node that plays a file or stream, with pause, seek and position.

**How:** two paths, picked per video:

- **CPU path** for small videos (thumbnails, short clips up to ~720p): `IMFSourceReader`
  with `MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING` decoding to RGB32 in system memory; each
  frame is copied into the node's `Image` and only that node is damaged. No GPU device.
  Cost per frame: the decode (software H.264) plus a copy of width × height × 4 bytes.
- **GPU path** for large videos: `IMFMediaEngine` with a DXGI device manager renders into a
  texture of the node's composition surface (GPU layers above), hardware decoding.

Codecs come with Windows (H.264, AAC, MP3, VP9 on recent builds); HEVC and AV1 need the
Store extensions. Nothing to ship, no codec licences in our binary.
**Cost:** `MFStartup` 0.5 ms and nothing measurable in memory (measured); the decoder and its
frame buffers when a video opens (to measure with a sample clip: next step of the probe); the
GPU path also pays the device (≈200 ms, +55 MB here). Other operating systems: AVFoundation
on macOS; on Linux, GStreamer is LGPL, so it would need the user's decision under our
permissive-only rule. **Work:** 1.5–2 weeks for both paths on Windows.

## 4. Diagrams

**What:** node-and-edge diagrams (site plans, project timelines, flow charts) with pan, zoom,
selection, hit-testing on shapes, and the same drawing in PDF.

**How:** a `Diagram` paint node holding a scene of shapes (paths, text runs, images) with a
spatial index (a uniform grid or an R-tree; `rstar` is MIT OR Apache-2.0) for hit-testing and
culling. Pan and zoom are a transform: on the CPU, cache the static scene in a pixmap at the
current zoom and only re-render when the zoom settles; during a drag, blit the cache shifted
and draw the newly exposed strips. Layout algorithms (layered graphs, timelines) are our own
small code or a permissively licensed crate, checked when chosen.
**Cost:** start-up nothing; memory the scene plus one cache pixmap the size of the node
(1366×768 → 4.2 MB). The CPU path holds until smooth zoom over thousands of anti-aliased
shapes at 1080p and above is needed; then the node takes a GPU layer. **Work:** 2–3 weeks.

## 5. 2D scenes (maybe)

**What:** sprites, tile maps and particles for game-like views.

**How:** always a GPU layer (wgpu, or Direct2D sprite batches on Windows) with its own frame
loop; the CPU path draws a still frame for PDF and thumbnails.
**Cost:** the GPU device as measured above, textures for the sprite atlas. Decide when there is
a use for it.

## Sample apps beyond InvoiceApp

The sample screen used by the tests is an order form, close to InvoiceApp on purpose: InvoiceApp is
the first user. But a toolkit shaped only by one app fits only that app. Each sample below is
a small, neutral app in `examples/`, with approved pictures, behaviour tests and its own
numbers in `hyperpane-bench`. Each stresses something the order form does not:

| Sample | What it proves |
|---|---|
| **Order form** (today) | Fields, choice, dialog, totals following every key, PDF of the same page. |
| **Data table**: 100,000 rows, sort, resizable columns, keyboard selection | List virtualisation; memory and scroll time flat with row count. |
| **Live dashboard**: line, area and bar charts, sparklines, numbers updating 30 times a second | The animation timeline, and the CPU/GPU policy promoting and demoting chart layers. |
| **Reader and notes**: long wrapped text, headings, mixed fonts, CJK, Greek, emoji, selection across lines | Multi-line text, wrapping, font fallback, large text performance. Close to Lore. |
| **Diagram editor**: thousands of nodes and edges, pan, zoom, drag, select | Diagrams, hit-testing on shapes, the cache-then-GPU path. |
| **Media library**: a grid of photo thumbnails, a video tile | Image decoding off the UI thread, thumbnails, Media Foundation. |
| **Settings**: dark and light themes, toggles, swatches, nested dialogs, every control on one page | The whole widget set, the dark theme, AccessKit (the accessibility tree dumped and compared like a picture). |
| **Chat**: messages of varying height, inline images, a composer pinned to the bottom | Variable-height virtualised lists, scroll anchoring, a multi-line field. |

They are added as their widgets land: the table with virtualisation, the dashboard with the
timeline, the reader with wrapping, the settings page with the dark theme.

## What the dashboard sample measured (2026-11-15, dev PC)

`hyperpane-dashboard --bench 10`, live data 30 times a second, median of two runs:

| | 1366×768 | 1920×1040 |
|---|---|---|
| CPU time to render one update's damage | 7.1–7.4 ms (p95 ≈10) | 9.6–9.8 ms |
| Pixels repainted per update | 841,064 (80 % of the window) | 1,703,850 |
| Update to pixels presented | 7.8–8.1 ms | 10.7–10.9 ms |
| Full frame offscreen | 10.3 ms at 1080p | 31 ms at 4K, 200 % |

What it teaches:
- **This is the case the CPU/GPU rule is for.** The chart layers redraw on every frame and
  cost more than a quarter of a 60 Hz frame, so they would be promoted on this PC. The
  F555L will be 2–2.5× slower: 15–25 ms per update, over budget on the CPU.
- **Damage merging was too coarse; fixed.** An update damages 23 rectangles covering 47 % of
  the window, but merging made it 80 %: each merge could add 25 % of waste, and merged
  rectangles merged again, so the waste compounded. Measuring each merge against the area
  that really changed (and merging the cheapest pairs past 16 rectangles) cut an update to
  624,708 px and **5.1–5.2 ms at 1366×768** (from 7.1–7.4), **7.9–8.3 ms at 1920×1040**
  (from 9.6–9.8). Cheaper than any GPU, and it helps every screen.
- **`SetTimer` is not a frame clock.** A 33 ms timer fires on the 15.6 ms system tick (about
  every 47 ms): only about 21 updates a second arrived. The animation timeline must pace
  frames with `DwmFlush` or a waitable timer.

## Gaps found by the test harness

- **Font fallback: done (5a29439).** Missing characters come from Windows' own fonts, mapped
  on first need (+0.58 MB private, 62 ms once).
- **A stray control character deleted the selection** (`TextEdit::insert`). Fixed, with a test.
- **Partial repaints left pixels behind**: borders stroked across a node's edge and focus
  rings outside it were not in its damage, and a scroll left the old scrollbar thumb. Found
  by comparing partial repaints with a full repaint after each step; fixed, and that
  comparison is now a test (it also runs over dashboard updates).

## Order

1. The widgets InvoiceApp's document editor needs (handover, step 3): multi-line text with
   wrapping, overlays and dialogs, choice, toggle and swatch controls, list virtualisation,
   shortcuts, a dark theme, AccessKit. Font fallback with them.
2. The animation timeline (small, and dialogs and overlays want it).
3. Measure on the F555L: `scripts/bench.ps1` and `probes/gpu-cost/run.ps1`. Then decide
   Direct2D or vello for the first GPU layer.
4. GPU layers in mixed mode, then video, then diagrams; 2D scenes only for a real use.

Every step lands with picture tests (`tests/golden`), behaviour tests where there is input,
and its numbers in `hyperpane-bench`.
