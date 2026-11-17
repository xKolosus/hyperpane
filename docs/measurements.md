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
| `demos.<name>.rows` | every benchmark row, with `row` (the order written) | `hyperpane-<demo> --bench` → `out/<demo>.jsonl` |
| `demos.<name>.stories` | explicit before/after: rows chosen by number, each with a `label` and the `commit` that made the difference (car: faces redrawn vs cached; trading: whole chart vs damage strips) | the script (`STORIES`) |
| `demos.<name>.by_setup` | the last two rows of each setup where a demo has several (ledger: rows; dashboard: window size) | the script |
| `demos.<name>.latest` / `.first` / `.runs` | the last and first rows and their count (different setups possible: prefer `stories` or `by_setup`) | |
| `demos.*.latest.*_layers` | the GPU layer policy's verdict per view: `Cpu` or `Wanting` (would move to the GPU), median CPU ms, frames drawn of 60 | the same benches, since 41c16da |
| `ab.pairs` | medians of A/B runs: screen readers off/on, text rendering before/unhinted/hinted/sub-pixel | `out/ab/*.jsonl` (see `out/ab/README.md`) |
| `gpu.device_costs` | what a GPU device costs before drawing (D3D11, Direct2D, wgpu DX12/Vulkan, Media Foundation), medians of the warm rounds (the cold first round dropped) | `probes/gpu-cost/run.ps1` → `out/gpu-cost.jsonl` |
| `gpu.device_manager` | Hyperpane's own device manager making D3D11 + Direct2D on a worker | device tests → `out/gpu-device.jsonl` |
| `competitors` | Slint and a bare Win32 window measured on the same PC, same method (GPUI's 582 ms / ≈104 MB are in `docs/first-measurements.md`) | `scripts/compare.ps1` → `out/startup.csv`; InvoiceApp's Slint `--bench` → `out/slint-metrics.jsonl` |
| `documented` | figures that exist only in `docs/first-measurements.md`: GPUI (582 ms, ≈104 MB), Slint software (558 ms, 10.1 MB, 19 MB exe), the bare window (1.5 MB, 0.12 MB exe) | the doc |
| `kiosk` | the kiosk self-test in a real window | `hyperpane-monitor --kiosk --selftest` → `out/kiosk-selftest.json` |
| `accessibility` | the settings sample read and driven through UI Automation | `scripts/uia-probe.ps1` → `out/uia-probe.json` |

Every block carries `source` (the file) and often `note` (the conditions).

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
- **Tracing a frame:** `HYPERPANE_TRACE=1` prints one line per banded frame on stderr
  (pixels, commands, whole paths, bands, threads, record and raster time) and the phases of
  a headless repaint; `HYPERPANE_TRACE=jobs` adds every pool job with its thread, start, end
  and the time it waited for a whole path, and the thread time spent in paths and bands.
  That is how the cards' rounded rectangles were found to be the 4K frame's cost.
- **The GPU self-test's checks** (`out/gpu-selftest.json`, `checks[]`) each carry
  `waited_ms` and `frames`: how long the step took to see its condition (a dialog freezing
  a layer: 1 frame; a new device after a loss: the 2 s retry plus creation), not whether a
  fixed moment happened to be late.
- **A window row's lost frames:** `frames_lost` counts intervals over one and a half
  refreshes, `frames_lost_after_render_over_budget` those that followed a render longer
  than the budget; the difference was lost to pacing, presenting or the machine.
- **`out/startup.csv`** writes numbers with a decimal comma (`"1,5"`): parse accordingly.
- Medians are the headline; p95 and max are in the rows for the tail.
