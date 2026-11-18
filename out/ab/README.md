# A/B runs

Each file is `scripts/bench.ps1`-style rows of `hyperpane-bench` (the order form, 24 lines),
one JSON line per run, on the dev PC (i5-8600K, GTX 1070 Ti, Windows 10 19045), 2026-11-16.
Compare the medians of two files of the same pair, never with other days.

| Pair | Files | What differs | Runs |
|---|---|---|---|
| Screen readers | `access-off.jsonl`, `access-on.jsonl` | the `access` feature (AccessKit) off and on, no screen reader running; 7 runs each, in two blocks | 7 + 7 |
| GPU layers built in | `gpu-feature-off.jsonl`, `gpu-feature-on.jsonl` | the `gpu` feature off and on, on the order form (which never promotes a view); with the GPU DLLs loaded on first use. An earlier build that imported d3d11, dxgi, d2d1, dwrite and dcomp at start-up measured 102 vs 204 ms first frame (rows not kept); loading them on first use made it 92.0 vs 91.4 ms | 9 + 9, interleaved |
| Text rendering | `text-before-bfc43de.jsonl`, `text-unhinted-gray.jsonl`, `text-hinted-gray.jsonl`, `text-hinted-subpixel.jsonl` | before hinting and sub-pixel text (bfc43de), then the new build without hinting, with light hinting in grayscale, and with hinting and ClearType-style sub-pixel; interleaved run by run so they share the machine's load | 9 each |
| Banded renderer, 60 Hz | `renderer-60hz-before-{motion,car,trading}.jsonl` (e045256), `renderer-60hz-after-*.jsonl` (a63f77b) | the headless demo benches before and after large damage is rasterised in bands on every core; interleaved run by run on 2026-11-17 while the display was still at 60 Hz; the `after` rows carry `load_pct` (other processes' CPU share, 17–75 %: another session was building; the first and last motion pairs are the quietest) | motion 3 + 3, car and trading 2 + 2 |
| Renderer at 143 Hz | `renderer-143hz-before-*.jsonl` (e045256), `renderer-143hz-after-*.jsonl` (f30730e+) | the same, after the fast path for straight strokes up to 8 px and the overlapped band/path jobs, with the display at 143 Hz (`refresh_hz` in the after rows); see `out/motion.jsonl` and `out/motion-window.jsonl` for the rows that count | see the files |
| Rounded rectangles, the most a fast fill could save (round 5, B2) | `b2-upper-bound.jsonl` | `hyperpane-motion --bench` at c31931b alternated with an experiment build (188f49a+dirty, not kept) that fills every rounded rectangle over 10,000 device pixels as a plain rectangle: the cheapest a rounded fill could ever be, wrong corners and all. 1366x768 3.66 → 3.54 ms, 1080p 3.80 → 3.74, 4K 200 % 8.43 → 8.19 (medians) | 3 + 3, interleaved |
| Band height, first-frame memory (round 5, C1) | `c1-bands-24.jsonl` | `hyperpane-bench --first` at c31931b (bands of 48 rows or more) alternated with an experiment build (fc19939+dirty, not kept) whose bands are 24 rows or more, so each thread's band buffer is 0.15 MB instead of 0.28: first-frame private memory 10.19 → 9.21 MB, first render 4.71 → 4.89 ms (medians) | 30 + 30, interleaved |
