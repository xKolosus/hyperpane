# Measurements: where they are and how to read them

Every number Hyperpane quotes (wiki, datasheet, the site) comes from a file in `out/`,
written by a benchmark or probe, never typed by hand. `scripts/summary.py` gathers them
into **`out/summary.json`**, the one file other projects (the site) should read.

```
python -I scripts/summary.py      (from the repository root, after any benchmark)
```

## `out/summary.json`

| Key | What | Written by |
|---|---|---|
| `machine`, `pending` | the PC it was measured on; machines still to measure (the ASUS F555L) | the script |
| `startup` | the whole start-up benchmark row: first frame and its steps, memory, exe size, nodes, key to screen (with n), keystroke repaint, full repaints with p95 at 1366x768, 1080p and 4K, chart costs, memory after 4K (medians) | `scripts/bench.ps1` → `out/bench.jsonl.summary.json` |
| `memory` | private bytes at checkpoints (process started, fonts parsed, tree built, first frame, idle, idle with a caret blinking) and, in `--heap` rows, the heap alone at each; every row range is a labelled `story` with its commit and medians (round 4: main, the first thread policy, the final one; the form at 24 and 500 lines); `per_node`: what a node costs, from the 500-line rows against the 24-line ones | `hyperpane-bench --out out/bench-memory.jsonl` runs alternated by `scripts/interleave.ps1` → `out/bench-memory.jsonl` |
| `demos.<name>.rows` | every benchmark row, with `row` (the order written); `mail` has the sample's tree (nodes, build time, private memory) and its repaints | `hyperpane-<demo> --bench` → `out/<demo>.jsonl` |
| `demos.<name>.stories` | explicit before/after: rows chosen by number, each with a `label` and the `commit` that made the difference (car: faces redrawn vs cached; trading: whole chart vs damage strips) | the script (`STORIES`) |
| `demos.<name>.by_setup` | the last two rows of each setup where a demo has several (ledger: rows; dashboard: window size) | the script |
| `demos.<name>.latest` / `.first` / `.runs` | the last and first rows and their count (different setups possible: prefer `stories` or `by_setup`) | |
| `demos.*.latest.*_layers` | the GPU layer policy's verdict per view: `Cpu` or `Wanting` (would move to the GPU), median CPU ms, frames drawn of 60 | the same benches, since 4c0e5d2 |
| `ab.pairs` | medians of A/B runs: screen readers off/on, text rendering before/unhinted/hinted/sub-pixel | `out/ab/*.jsonl` (see `out/ab/README.md`) |
| `gpu.device_costs` | what a GPU device costs before drawing (D3D11, Direct2D, wgpu DX12/Vulkan, Media Foundation), medians of the warm rounds (the cold first round dropped) | `probes/gpu-cost/run.ps1` → `out/gpu-cost.jsonl` |
| `gpu.device_manager` | Hyperpane's own device manager making D3D11 + Direct2D on a worker | device tests → `out/gpu-device.jsonl` |
| `competitors` | Slint and a bare Win32 window measured on the same PC, same method (GPUI's 582 ms / ≈104 MB are in `docs/first-measurements.md`) | `scripts/compare.ps1` → `out/startup.csv`; InvoiceApp's Slint `--bench` → `out/slint-metrics.jsonl` |
| `documented` | figures that exist only in `docs/first-measurements.md`: GPUI (582 ms, ≈104 MB), Slint software (558 ms, 10.1 MB, 19 MB exe), the bare window (1.5 MB, 0.12 MB exe) | the doc |
| `kiosk` | the kiosk self-test in a real window | `hyperpane-monitor --kiosk --selftest` → `out/kiosk-selftest.json` |
| `accessibility` | the settings sample read and driven through UI Automation | `scripts/uia-probe.ps1` → `out/uia-probe.json` |

Every block carries `source` (the file) and often `note` (the conditions).

Commit ids in these files and in the documents name commits from before the repository was
published. Its history was rewritten then, so those ids are labels of a build, not links.

"InvoiceApp" in the documents, scripts and measurements is a stand-in name for the private
invoicing app that was Hyperpane's first user.

## Reading them honestly

- **One machine so far:** the dev PC (i5-8600K, GTX 1070 Ti). The F555L is pending; say so
  wherever a low-end claim is made.
- **Load matters:** other builds running on the PC slow everything (process start to `main`
  moves too). Compare runs taken together (the A/B files interleave or alternate); compare
  the latest demo row with `first` only for large differences. Since the banded renderer
  every demo row carries `load_pct` (CPU time other processes used during the run, as a share
  of all cores: under 5 is a quiet machine, 30 is another build), `threads` (raster threads
  the library used) and `refresh_hz` (the primary display's rate: the frame budget is one
  refresh). Rows before that were taken at 60 Hz. The car and trading rows 2 and 3 show
  what load does to the tail: p95 12.8 → 40.8 ms (car) and 4.8 → 22.4 ms (trading) with the
  medians improving; rerun quiet, interleaved with the first build, they are 3.1 and 3.7 ms
  (`out/ab/car.jsonl`, `out/ab/trading.jsonl`). A p95 row without a load figure says nothing.
- **Before/after rows are taken alternated:** `scripts/interleave.ps1 -A old.exe -B new.exe
  -RunArgs ... -Pairs 5` runs the two builds in turn (A, B, A, B, ...), waits while cargo or
  rustc run, prints the CPU load before each run and kills a run that outlives its limit.
  Keep the old build's exe aside (`target/before/`) before building the new one; the rows
  carry each build's commit. Commit before building what is measured, so the rows do not
  say `+dirty`. Call it from a PowerShell prompt as
  `& .\scripts\interleave.ps1 -RunArgs @("--bench") ...`, not through a nested
  `powershell -File`.
- **Threads, since round 4 (2026-11-17):** `threads` in a row is the pool's size (the cores,
  at most eight, or `HYPERPANE_THREADS`), not what the frames used. A large frame is drawn
  on as many threads as make it quicker: the pixels it repaints times the rasterising time
  per pixel learned from the large frames before, one thread per 0.1 ms of work
  (`skia::THREAD_SLICE_MS`, what waking a thread costs; `HYPERPANE_SLICE_MS` overrides it:
  a huge value keeps every frame on the window's thread, 2 is the first round-4 policy).
  So all but nearly flat frames take every core, the first large frame too. Workers are
  started when first wanted and exit when idle: 1.25 s after a single burst (a form's
  first frame), up to 11 s after sustained drawing. `threads_peak` (the most any frame
  used), `workers_spawned` (threads the pool ever started) and `idle_workers_live` say what
  threads a run cost; `first_frame_threads` and `window_repaint_threads` what two
  particular frames used. `HYPERPANE_TRACE=1` prints each frame's pixels, the learned cost
  and the threads chosen.
- **Memory checkpoints:** `mem_main_private_mb` (process started), `mem_fonts_private_mb`,
  `mem_tree_private_mb` (the tree built), `mem_first_frame_private_mb`, `idle_private_mb`
  (1.5 s later: the raster threads have exited and the window has trimmed), and
  `idle_caret_private_mb` (1.5 s after the last key, a field focused and its caret
  blinking: how a form usually sits), plus `mem_run_*_private_mb` at the start-up marks
  (`dib`: the window's back buffer just made, 4.0 MB at 1366x768). Private bytes are the
  commit charge the process alone holds; the working set (`idle_working_set_mb`) adds the
  pages of shared DLLs it touched. The ledger's row has `idle_private_mb` too: the memory
  once its raster threads have gone (`idle_after_ms` later).
- **The heap, only with `--heap`:** `hyperpane-bench --heap` counts every allocation
  (`mem_*_heap_mb`: live blocks at each checkpoint, `mem_first_frame_heap_peak_mb`: the most
  between the tree and the first frame) and walks the heaps and the address space at idle
  (`idle_heaps_committed_mb`, `idle_heaps_busy_mb`, `idle_private_outside_heaps_mb`: what
  the heaps hold, how much of it is live, and the private pages that are not heap: the
  DIB, stacks). Counting is an atomic add per allocation shared by every thread, so such a
  row says `"heap_counted":1` and its times are not quoted. The first round-4 builds
  (7121d03 to ba5bbaf) counted always, and their allocator cleared zeroed allocations by
  hand: their
  `repaint_3840x2160_200pct` is 1.2 ms too slow (11.6 for 10.4 ms) and `repaint_1920x1080`
  0.1 ms. `HYPERPANE_MEMMAP=1` (with `--heap`) prints the heaps' segments, the live blocks
  per megabyte of address space and the large blocks the first frame took.
- **Tracing a frame:** `HYPERPANE_TRACE=1` prints one line per banded frame on stderr
  (pixels, commands, painted pixels, whole paths, bands, threads and the learned cost, record
  and raster time) and the phases of a headless repaint; `HYPERPANE_TRACE=jobs` adds every
  pool job with its thread, start, end and the time it waited for a whole path, and the
  thread time spent in paths and bands. That is how the cards' rounded rectangles were found
  to be the 4K frame's cost. Into a file each line costs about 2 ms (stderr is unbuffered),
  so a traced run's times are not for quoting. `HYPERPANE_TRACE=present` (a window on the
  frame clock) keeps the per-frame lines off and writes one CSV at exit: per frame, when
  the message drain (the last frame's present) began and ended, when `DwmFlush` returned,
  when the frame was rendered, and its banded render (record, raster, threads that drew,
  the last one's arrival). `interleave.ps1 -StderrDir DIR` keeps each run's trace.
- **The core's clock** (`key_clock_ghz_*` in `hyperpane-bench` rows): on the balanced
  power plan a core idles down to 0.8 GHz between keystrokes 30 ms apart, and a keystroke
  then takes 2.1 ms to screen instead of 0.6. Compare keystroke rows at the same clock;
  `interleave.ps1 -BusyB` keeps the cores awake on one side (a spinner at idle priority).
- **Rare slow first frames** come from other processes' load at that moment (the workers
  get no core); `hyperpane-bench --first` writes the first frame alone, many runs a minute.
- **The GPU self-test's checks** (`out/gpu-selftest.json`, `checks[]`) each carry
  `waited_ms` and `frames`: how long the step took to see its condition (a dialog freezing
  a layer: 1 frame; a new device after a loss: the 2 s retry plus creation), not whether a
  fixed moment happened to be late.
- **A window row's lost frames:** `frames_lost` counts intervals over one and a half
  refreshes, `frames_lost_after_render_over_budget` those that followed a render longer
  than the budget; the difference was lost to pacing, presenting or the machine.
- **`out/startup.csv`** writes numbers with a decimal comma (`"1,5"`): parse accordingly.
- Medians are the headline; p95 and max are in the rows for the tail.
