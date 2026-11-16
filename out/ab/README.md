# A/B runs

Each file is `scripts/bench.ps1`-style rows of `hyperpane-bench` (the order form, 24 lines),
one JSON line per run, on the dev PC (i5-8600K, GTX 1070 Ti, Windows 10 19045), 2026-11-16.
Compare the medians of two files of the same pair, never with other days.

| Pair | Files | What differs | Runs |
|---|---|---|---|
| Screen readers | `access-off.jsonl`, `access-on.jsonl` | the `access` feature (AccessKit) off and on, no screen reader running; 7 runs each, in two blocks | 7 + 7 |
| GPU layers built in | `gpu-feature-off.jsonl`, `gpu-feature-on.jsonl` | the `gpu` feature off and on, on the order form (which never promotes a view); with the GPU DLLs loaded on first use. An earlier build that imported d3d11, dxgi, d2d1, dwrite and dcomp at start-up measured 102 vs 204 ms first frame (rows not kept); loading them on first use made it 92.0 vs 91.4 ms | 9 + 9, interleaved |
| Text rendering | `text-before-bfc43de.jsonl`, `text-unhinted-gray.jsonl`, `text-hinted-gray.jsonl`, `text-hinted-subpixel.jsonl` | before hinting and sub-pixel text (bfc43de), then the new build without hinting, with light hinting in grayscale, and with hinting and ClearType-style sub-pixel; interleaved run by run so they share the machine's load | 9 each |
