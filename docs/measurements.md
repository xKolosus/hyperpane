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
| `startup` | first frame, memory, exe size, key to screen, keystroke repaint, full repaints at 1366x768, 1080p and 4K, chart costs (medians) | `scripts/bench.ps1` → `out/bench.jsonl.summary.json` |
| `demos.<name>.latest` / `.first` / `.runs` | each demo's latest benchmark row, its first (before later optimisations: the car's before cached faces, the trading terminal's before damage strips) and how many rows exist | `hyperpane-<demo> --bench` → `out/<demo>.jsonl` |
| `demos.*.latest.*_layers` | the GPU layer policy's verdict per view: `Cpu` or `Wanting` (would move to the GPU), median CPU ms, frames drawn of 60 | the same benches, since 41c16da |
| `ab.pairs` | medians of A/B runs: screen readers off/on, text rendering before/unhinted/hinted/sub-pixel | `out/ab/*.jsonl` (see `out/ab/README.md`) |
| `gpu.device_costs` | what a GPU device costs before drawing (D3D11, Direct2D, wgpu DX12/Vulkan, Media Foundation) | `probes/gpu-cost/run.ps1` → `out/gpu-cost.jsonl` |
| `gpu.device_manager` | Hyperpane's own device manager making D3D11 + Direct2D on a worker | device tests → `out/gpu-device.jsonl` |
| `competitors` | Slint and a bare Win32 window measured on the same PC, same method (GPUI's 582 ms / ≈104 MB are in `docs/first-measurements.md`) | `scripts/compare.ps1` → `out/startup.csv`; InvoiceApp's Slint `--bench` → `out/slint-metrics.jsonl` |
| `accessibility` | the settings sample read and driven through UI Automation | `scripts/uia-probe.ps1` → `out/uia-probe.json` |

Every block carries `source` (the file) and often `note` (the conditions).

## Reading them honestly

- **One machine so far:** the dev PC (i5-8600K, GTX 1070 Ti). The F555L is pending; say so
  wherever a low-end claim is made.
- **Load matters:** other builds running on the PC slow everything (process start to `main`
  moves too). Compare runs taken together (the A/B files interleave or alternate); compare
  the latest demo row with `first` only for large differences.
- **`out/startup.csv`** writes numbers with a decimal comma (`"1,5"`): parse accordingly.
- Medians are the headline; p95 and max are in the rows for the tail.
