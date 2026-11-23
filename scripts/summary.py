# Gathers every measurement in out/ into one file, out/summary.json, for the site and the
# docs: the latest start-up benchmark, every demo's latest run (and its first, for
# before/after), the A/B pairs' medians, GPU device costs, the competitors measured on the
# same PC, and the screen-reader probe. Every figure keeps the file it came from.
#
#   python -I scripts/summary.py            (from the repository root)
#
# Numbers are never edited here by hand: rerun the benchmark that wrote them, then this.
import json, os, statistics, datetime, csv

OUT = "out"


def rows(name):
    path = os.path.join(OUT, name)
    if not os.path.exists(path):
        return []
    out = []
    with open(path, encoding="utf-8-sig") as f:
        for line in f:
            line = line.strip()
            if line:
                try:
                    out.append(json.loads(line))
                except json.JSONDecodeError:
                    pass
    return out


def median_of(rs, key):
    v = [r[key] for r in rs if isinstance(r.get(key), (int, float))]
    return round(statistics.median(v), 3) if v else None


def with_source(obj, source, note=None):
    d = {"source": source}
    if note:
        d["note"] = note
    d.update(obj)
    return d


# Rows taken at 144 Hz by a binary too old to record it: the "before" builds (b1de129) Fable
# ran interleaved with the new ones after the switch, as the stories below say.
AT_144_HZ = {"motion.jsonl": {11, 13}, "car.jsonl": {7}, "trading.jsonl": {8}}


def with_hz(r, at_144=False):
    """A row with the display's refresh rate as display_refresh_hz (asked by hyperpane-site, so
    a frame budget is never guessed): the row's own refresh_hz when it recorded one, else 60,
    the rate every run had before the display was switched to 143 Hz on 2026-11-17."""
    if not isinstance(r, dict):
        return r
    return dict(r, display_refresh_hz=r.get("display_refresh_hz", r.get("refresh_hz", 144.0 if at_144 else 60.0)))


summary = {
    "generated": datetime.datetime.now().isoformat(timespec="seconds"),
    "machine": {"name": "dev PC", "cpu": "Intel Core i5-8600K (6 cores)", "gpu": "NVIDIA GeForce GTX 1070 Ti", "os": "Windows 10 Pro 19045", "display": "one monitor at 100 %"},
    "pending": ["A 2015 laptop with Intel HD 5500 graphics, the low end: not measured yet"],
}

# Start-up, memory, size, keystrokes and repaints: the order form (hyperpane-bench).
bench = rows("bench.jsonl.summary.json")
if bench:
    keys = ["first_frame_ms", "first_render_ms", "idle_private_mb", "idle_working_set_mb", "exe_mb", "key_to_present_median_ms", "key_to_present_p95_ms", "key_render_median_ms", "key_pixels_median", "repaint_1366x768_median_ms", "repaint_1920x1080_median_ms", "repaint_3840x2160_200pct_median_ms", "chart_392x210_median_ms", "chart_3840x2160_200pct_median_ms"]
    b = bench[-1]
    # The whole row: every field the benchmark records (medians of its runs).
    summary["startup"] = with_source(with_hz(b), "out/bench.jsonl.summary.json", "scripts/bench.ps1: medians of the runs")
    # What each start-up time counts from (asked by hyperpane-site, to chart it step by step).
    # Keystrokes: 0d77b0a's runs, kept as history. Round 5 found why later rows read 0.68 ms
    # of render on the same binary: the core's clock (0.8 GHz on a quiet PC between keys);
    # the figure to show is the top-level "keystroke" block, which names both conditions.
    allb = rows("bench.jsonl")
    ref = allb[18:25]
    if len(ref) == 7:
        summary["startup"]["keystroke_reference"] = {
            "label": "keystroke runs of 0d77b0a, 7 runs (medians of the runs), kept as history: they were taken with the cores awake (round 5 found the two speeds are the core's clock: see the top-level keystroke block)",
            "commit": "0d77b0a",
            "source_rows": "out/bench.jsonl rows 18-24",
            "n": len(ref),
            "key_to_present_median_ms": median_of(ref, "key_to_present_median_ms"),
            "key_to_present_p95_ms": median_of(ref, "key_to_present_p95_ms"),
            "key_render_median_ms": median_of(ref, "key_render_median_ms"),
            "key_pixels_median": median_of(ref, "key_pixels_median"),
        }
    summary["startup"]["clocks"] = {
        "main_ms": "process creation (GetProcessTimes) to the first line of main",
        "tree_built_ms": "a duration: building the widget tree in main, before platform::run",
        "run_*_ms": "from entering platform::run (after the tree is built) to each step: class registered, window created, DWM set up, text settings read, first frame rendered into the back buffer, window shown, first frame presented",
        "first_frame_ms": "process creation to the first frame presented (BitBlt + GdiFlush done)",
        "first_render_ms": "a duration: rendering the first frame",
        "timeline": "first_frame_ms ~= main_ms + tree_built_ms + run_presented_ms (+ a little between them)",
    }
    _ = keys

# Memory at checkpoints: hyperpane-bench rows written by the memory rounds (interleaved
# runs; `threads` is the pool's size, `threads_peak` what the frames used, `*_heap_mb` the
# heap alone, `mem_run_*_private_mb` private bytes at the start-up marks).
MEMORY_STORIES = [
    {"label": "06047d5, six raster threads (the default): the window and first frame cost +7.6 MB, idle 8.6", "rows": [0, 2, 4, 6, 8], "commit": "06047d5"},
    {"label": "06047d5, HYPERPANE_THREADS=1, alternated with the rows above: +5.0 MB, idle 7.3", "rows": [1, 3, 5, 7, 9], "commit": "06047d5"},
    {"label": "round 4, first pass, before: main (799665b), interleaved with the next rows", "rows": [10, 12, 14, 16, 18], "commit": "799665b"},
    {"label": "round 4, first pass, after: the first policy (a thread per 2 ms of estimated work, the first large frame on the window thread: no worker started for the form), the window thread's buffers freed when idle; idle 7.3 MB, first render 4.6 -> 10.7 ms", "rows": [11, 13, 15, 17, 19], "commit": "7121d03"},
    {"label": "round 4, first pass, the tree at 500 lines (2,563 nodes), before: main, interleaved with the next rows", "rows": [20, 22, 24], "commit": "799665b"},
    {"label": "round 4, first pass, the tree at 500 lines after Node 336 -> 248 bytes (a label's fitted run boxed)", "rows": [21, 23, 25], "commit": "ed8bfc8"},
    {"label": "round 4, first pass, the tree at 24 lines (183 nodes), before: main, interleaved with the next rows", "rows": [26, 28, 30], "commit": "799665b"},
    {"label": "round 4, first pass, the tree at 24 lines after Node 336 -> 248 bytes", "rows": [27, 29, 31], "commit": "ed8bfc8"},
    {"label": "round 4, end of the first pass, before: main, interleaved with the next rows", "rows": [32, 34, 36], "commit": "799665b"},
    {"label": "round 4, end of the first pass, after: one thread draws the same bands (the rows say +dirty: the docs were being edited, the code was 3f0e517)", "rows": [33, 35, 37], "commit": "3f0e517"},
    {"label": "round 4, second pass, before: main (799665b), interleaved with the next rows", "rows": [38, 40, 42, 44, 46], "commit": "799665b"},
    {"label": "round 4, second pass, after: every large frame on every thread (a thread per 0.1 ms of estimated work), the first one too; workers gone 1.25 s after a single frame and the heap trimmed when idle, so idle stays at 7.35 MB with the first render back at 4.6 ms", "rows": [39, 41, 43, 45, 47], "commit": "19006b5"},
    {"label": "the first round-4 policy (ba5bbaf, the first pass as merged), interleaved with the next rows", "rows": [48, 50, 52], "commit": "ba5bbaf"},
    {"label": "the second pass (19006b5), interleaved with the first policy", "rows": [49, 51, 53], "commit": "19006b5"},
    {"label": "second pass, 500 lines, before: main, interleaved with the next rows", "rows": [54, 56, 58], "commit": "799665b"},
    {"label": "second pass, 500 lines, after: the node list's spare room given back when idle (Ui::shrink)", "rows": [55, 57, 59], "commit": "19006b5"},
    {"label": "500 lines, the first round-4 policy (ba5bbaf), interleaved with the next rows", "rows": [60, 62, 64], "commit": "ba5bbaf"},
    {"label": "500 lines, the second pass (19006b5), interleaved with the first policy", "rows": [61, 63, 65], "commit": "19006b5"},
    {"label": "round 4, final, before: main (799665b), interleaved with the next rows", "rows": [66, 68, 70, 72, 74], "commit": "799665b"},
    {"label": "round 4, final, after (a33c9d8): as the second pass, plus idle trimming that a blinking caret does not put off; idle_caret_private_mb is 1.5 s after typing with the field focused", "rows": [67, 69, 71, 73, 75], "commit": "a33c9d8"},
    {"label": "round 4, final, 500 lines, before: main, interleaved with the next rows", "rows": [76, 78], "commit": "799665b"},
    {"label": "round 4, final, 500 lines, after (a33c9d8)", "rows": [77, 79], "commit": "a33c9d8"},
    {"label": "round 4, final, with --heap (the heap counted: live blocks at each checkpoint, the heaps' committed and live bytes at idle; times not for quoting)", "rows": [80, 81], "commit": "a33c9d8"},
    {"label": "round 4, final, with --heap at 500 lines", "rows": [82, 83], "commit": "a33c9d8"},
    {"label": "round 5, C2, before: 6c69a92 (main after round 4), interleaved with the next rows (--pauses 0)", "rows": [84, 86, 88, 90, 92], "commit": "6c69a92"},
    {"label": "round 5, C2, after (6f08e1b): the sample photo kept once, premultiplied (Image::premultiplied): idle 7.36 -> 6.91 MB; the premultiplying moved from the first frame to the tree", "rows": [85, 87, 89, 91, 93], "commit": "6f08e1b"},
    {"label": "round 5, C2, before: d71a75e (round 5 before C2), interleaved with the next rows", "rows": [94, 96, 98, 100, 102], "commit": "d71a75e"},
    {"label": "round 5, C2, after (6f08e1b), interleaved with d71a75e", "rows": [95, 97, 99, 101, 103], "commit": "6f08e1b"},
]
MEMORY_KEYS = ["key_clock_ghz_median", "nodes", "mem_main_private_mb", "mem_fonts_private_mb", "mem_tree_private_mb", "mem_first_frame_private_mb", "idle_private_mb", "idle_caret_private_mb", "mem_tree_heap_mb", "mem_first_frame_heap_mb", "mem_first_frame_heap_peak_mb", "idle_heap_mb", "idle_heaps_committed_mb", "idle_heaps_busy_mb", "idle_private_outside_heaps_mb", "mem_run_dib_private_mb", "threads", "threads_peak", "workers_spawned", "idle_workers_live", "tree_built_ms", "first_frame_ms", "run_first_render_ms", "first_render_ms", "repaint_1366x768_median_ms", "repaint_1920x1080_median_ms", "repaint_3840x2160_200pct_median_ms", "window_repaint_median_ms", "window_repaint_threads", "key_to_present_median_ms", "key_render_median_ms", "load_pct"]
# What a node costs: the difference between the form at 500 lines and at 24, per node added,
# from rows taken together (each entry: label, rows at 24 lines, rows at 500 lines).
PER_NODE = [
    ("main (799665b): Node 336 bytes", [66, 68, 70, 72, 74], [76, 78]),
    ("the first round-4 policy (ba5bbaf): Node 248 bytes", [48, 50, 52], [60, 62, 64]),
    ("round 4, final (a33c9d8): Node 248 bytes, the node list's spare room given back when idle", [67, 69, 71, 73, 75], [77, 79]),
    ("round 4, final, the heap counted (--heap rows)", [80, 81], [82, 83]),
]
mem = rows("bench-memory.jsonl")
if mem:
    stories = []
    for st in MEMORY_STORIES:
        chosen = [mem[i] for i in st["rows"] if i < len(mem)]
        if chosen:
            stories.append(dict(st, n=len(chosen), medians={k: median_of(chosen, k) for k in MEMORY_KEYS if median_of(chosen, k) is not None}))
    per_node = []
    for label, small, big in PER_NODE:
        a, b = [mem[i] for i in small if i < len(mem)], [mem[i] for i in big if i < len(mem)]
        if a and b:
            nodes = median_of(b, "nodes") - median_of(a, "nodes")
            d = {"label": label, "rows_24_lines": small, "rows_500_lines": big, "nodes_added": nodes}
            for key, name in [("mem_tree_private_mb", "bytes_per_node_private_tree_built"), ("idle_private_mb", "bytes_per_node_private_idle"), ("mem_tree_heap_mb", "bytes_per_node_live_heap_tree_built"), ("idle_heap_mb", "bytes_per_node_live_heap_idle")]:
                if median_of(a, key) is not None and median_of(b, key) is not None:
                    d[name] = round((median_of(b, key) - median_of(a, key)) * 1048576 / nodes)
            per_node.append(d)
    summary["memory"] = with_source({"rows": [dict(with_hz(r), row=i) for i, r in enumerate(mem)], "stories": stories, "per_node": per_node}, "out/bench-memory.jsonl", "hyperpane-bench --out out/bench-memory.jsonl: private bytes at checkpoints (started, fonts, tree, first frame, idle), medians per story; compare within a story's pair only. per_node: (the form at 500 lines - the form at 24) / the nodes added, in bytes, private and (with --heap) live heap")

# Each demo: every row (index = order written), its latest, and explicit before/after
# stories chosen by row, each with a label and the commit that made the difference.
STORIES = {
    "car": [
        {"label": "before: gauge faces redrawn every frame", "rows": [0, 1], "commit": "3bfbe15 (first runs)"},
        {"label": "after: gauge faces cached (Canvas::draw_cached)", "rows": [2, 3], "commit": "3bfbe15"},
    ],
    "trading": [
        {"label": "before: the busiest symbol charted, the whole chart repainted on every tick", "rows": [1, 2], "commit": "b5e1287 (development runs)"},
        {"label": "after: only the last candle and the price line's strips repainted", "rows": [3, 4, 5], "commit": "b5e1287"},
    ],
}
STORIES["motion"] = [
    {"label": "before the renderer's fast paths: CPU only, a quiet PC", "rows": [0, 1], "commit": "bca446e (motion lab)"},
    {"label": "taken while other builds ran: not a reference", "rows": [2, 3], "commit": "4c0e5d2"},
    {"label": "baseline before the fast paths, measured again (quiet)", "rows": [4], "commit": "0d77b0a"},
    {"label": "after the renderer's fast paths (rectangles, thin lines, clip scratch): reference", "rows": [10], "commit": "db38a9e (CPU 12-14 %)"},
    {"label": "before bands, measured again at 143 Hz, interleaved with the next rows (the same machine, the same minute)", "rows": [11, 13], "commit": "b1de129"},
    {"label": "after bands on every core, straight strokes up to 8 px on the fast path, whole paths and bands in one pool run (load_pct in the row)", "rows": [12, 14], "commit": "16e7ad2"},
    {"label": "round 3, before: main (7716fdb) built from its tree, interleaved with the next rows on a quiet machine", "rows": [15, 17], "commit": "7716fdb"},
    {"label": "round 3, after: band cuts that keep rounded rectangles exact, whole paths by cost, the polyline fast path (4K at 200 % under 10 ms)", "rows": [16, 18], "commit": "6e33872"},
    {"label": "two raster threads (HYPERPANE_THREADS=2, a stand-in for a two-core laptop): main, then round 3", "rows": [19, 20], "commit": "7716fdb, 6e33872"},
    {"label": "round 3, final (the polyline scan's ordered edges and touched blocks): 4K 200 % 8.4 ms, 1080p 3.9, 1366x768 3.8", "rows": [21], "commit": "bfa1112"},
    {"label": "round 4, first pass, before: main (799665b), interleaved with the next rows", "rows": [22, 24, 26, 28], "commit": "799665b"},
    {"label": "round 4, first pass: the first policy (a thread per 2 ms of estimated work); a panel alone at 1080p stays on one thread (panel_*_bands_ms 0.6 -> 1.4)", "rows": [23, 25, 27, 29], "commit": "7121d03, 3f0e517"},
    {"label": "round 4, second pass, before: main (799665b), interleaved with the next rows", "rows": [30, 32, 34, 36], "commit": "799665b"},
    {"label": "round 4, second pass, after: a thread per 0.1 ms of estimated work, so a panel alone takes every core again", "rows": [31, 33, 35, 37], "commit": "bd91a9c"},
    {"label": "the first round-4 policy (ba5bbaf), then the second pass, interleaved", "rows": [38, 39, 40, 41], "commit": "ba5bbaf, bd91a9c"},
]
STORIES["ledger"] = [
    {"label": "round 4, first pass, before: main (799665b), a million rows, interleaved with the next rows", "rows": [8, 10, 12, 14], "commit": "799665b"},
    {"label": "round 4, first pass: the first policy keeps a scroll step on one thread (wheel 0.9 -> 1.35 ms, private memory while scrolling 13.1 -> 11.0 MB)", "rows": [9, 11, 13, 15], "commit": "ed8bfc8, 3f0e517"},
    {"label": "round 4, second pass, before: main (799665b), interleaved with the next rows", "rows": [16, 18, 20, 22, 24], "commit": "799665b"},
    {"label": "round 4, second pass, after: a scroll step on every thread again, text blitted under one lock per run", "rows": [17, 19, 21, 23, 25], "commit": "bd91a9c"},
    {"label": "the first round-4 policy (ba5bbaf), then the second pass, interleaved", "rows": [26, 27, 28, 29, 30, 31], "commit": "ba5bbaf, bd91a9c"},
    {"label": "round 4, final, before: main (799665b), interleaved with the next rows", "rows": [32, 34, 36], "commit": "799665b"},
    {"label": "round 4, final, after (a33c9d8): idle_private_mb is the ledger left alone (the raster threads gone idle_after_ms later, the window's idle trimming done)", "rows": [33, 35, 37], "commit": "a33c9d8"},
    {"label": "round 5, A2: a wheel step after 3 s still with every worker gone (wheel_after_pause_*), on a quiet PC (the cores idle down to 0.8 GHz)", "rows": [38, 40, 42, 44], "commit": "9fa7e27"},
    {"label": "round 5, A2: the same with one core spinning at idle priority (the cores awake), interleaved with the rows above: 1.57 ms after a pause against 0.88 warm", "rows": [39, 41, 43, 45], "commit": "9fa7e27"},
    {"label": "round 5, A2: on one thread (HYPERPANE_SLICE_MS=1000), quiet PC then cores awake, interleaved: 1.62 ms after a pause against 1.31 warm", "rows": [46, 47, 48, 49], "commit": "9fa7e27"},
    {"label": "round 5, C3: where the idle memory is (idle_heaps_*, idle_private_outside_heaps_mb, allocations of 256 KB or more), a million rows then 1,000 rows", "rows": [50, 51, 52, 53], "commit": "3199af0"},
]
STORIES["mail"] = [
    {"label": "the mail sample's first rows: the first round-4 policy, its full repaint as the window draws it on one thread", "rows": [0, 1, 2, 3], "commit": "ed8bfc8"},
    {"label": "the first round-4 policy (ba5bbaf), then round 4 final (a33c9d8: the window's repaint on every thread, 1.06 -> 0.67 ms), interleaved", "rows": [4, 5, 6, 7], "commit": "ba5bbaf, a33c9d8"},
]
STORIES["car"] += [
    {"label": "before bands, at 143 Hz, interleaved with the next row", "rows": [7], "commit": "b1de129"},
    {"label": "after bands on every core (load_pct in the row)", "rows": [8], "commit": "16e7ad2"},
    {"label": "round 3: main (7716fdb), then the polyline fast path (dial arcs), interleaved", "rows": [9, 10], "commit": "7716fdb, 6e33872"},
]
STORIES["trading"] += [
    {"label": "before bands, at 143 Hz, interleaved with the next row", "rows": [8], "commit": "b1de129"},
    {"label": "after bands on every core (load_pct in the row)", "rows": [9], "commit": "16e7ad2"},
    {"label": "round 3: main (7716fdb), then the polyline fast path (the price line), interleaved", "rows": [10, 11], "commit": "7716fdb, 6e33872"},
]
STORIES["motion_window"] = [
    {"label": "at 60 Hz: CPU only, before the fast paths", "rows": [0, 1, 2], "commit": "bca446e .. db38a9e"},
    {"label": "at 143 Hz, before bands (b1de129) and after (16e7ad2), interleaved: frame rate, interval and render time", "rows": [3, 4], "commit": "16e7ad2"},
    {"label": "round 3, main (7716fdb) on a quiet machine: 139-141 fps (row 4's 112 was taken under 18 % load)", "rows": [6, 8, 10], "commit": "7716fdb"},
    {"label": "round 3, after (no spinning on whole paths, band cuts, the polyline path): 143-144 fps against a 143 Hz display, render p95 5.4 -> 3.9 ms, interleaved with the rows above", "rows": [7, 9, 11], "commit": "24ab504"},
    {"label": "two raster threads (HYPERPANE_THREADS=2): main, then round 3", "rows": [12, 13], "commit": "7716fdb, 6e33872"},
    {"label": "round 3, final: 143.3 fps against 143 Hz, 4 frames lost of 860, none after a render over the budget (frames_lost in the row)", "rows": [14], "commit": "bfa1112"},
    {"label": "round 4, first pass, before: main (799665b), interleaved with the next rows", "rows": [15, 17, 19, 21], "commit": "799665b"},
    {"label": "round 4, first pass: the first policy (five threads of six on this frame: render median 3.2 -> 3.4 ms)", "rows": [16, 18, 20, 22], "commit": "7121d03, 3f0e517"},
    {"label": "round 4, second pass, before: main (799665b), interleaved with the next rows", "rows": [23, 25, 27, 29, 31], "commit": "799665b"},
    {"label": "round 4, second pass, after: every thread on every large frame", "rows": [24, 26, 28, 30, 32], "commit": "bd91a9c"},
    {"label": "the first round-4 policy (ba5bbaf), then the second pass, interleaved", "rows": [33, 34, 35, 36, 37, 38], "commit": "ba5bbaf, bd91a9c"},
    {"label": "round 4, final, before: main (799665b), interleaved with the next rows", "rows": [39, 41, 43, 45, 47], "commit": "799665b"},
    {"label": "round 4, final, after (a33c9d8): the idle timer set once, not by every frame", "rows": [40, 42, 44, 46, 48], "commit": "a33c9d8"},
    {"label": "round 5, B1: 6c69a92, interleaved with the next rows (traced)", "rows": [49, 51, 53, 55], "commit": "6c69a92"},
    {"label": "round 5, B1: 91fb92a with HYPERPANE_TRACE=present (out/present-trace/91fb92a): the trace costs nothing measurable", "rows": [50, 52, 54, 56], "commit": "91fb92a"},
    {"label": "round 5, B1: d71a75e traced with each frame's banded render (out/present-trace/d71a75e): a frame is lost when its work and the next present reach 6.55 ms", "rows": [57, 58, 59, 60, 61, 62], "commit": "d71a75e"},
    {"label": "round 5, B1: six raster threads, interleaved with the next rows", "rows": [63, 65, 67, 69], "commit": "d71a75e"},
    {"label": "round 5, B1: five raster threads (HYPERPANE_THREADS=5): 3.0 frames lost a run against 4.75, render +0.15 ms; not adopted", "rows": [64, 66, 68, 70], "commit": "d71a75e"},
]
SETUP_KEYS = {"ledger": "rows", "dashboard": "window"}
demos = {}
for name, file, note in [
    ("car", "car.jsonl", "hyperpane-car --bench: 600 frames of the scripted drive; first row before cached gauge faces"),
    ("trading", "trading.jsonl", "hyperpane-trading --bench: 600 frames, ~400 price updates a second; early rows before the chart's damage strips"),
    ("motion", "motion.jsonl", "hyperpane-motion --bench: six animated panels, the CPU's limit"),
    ("motion_window", "motion-window.jsonl", "hyperpane-motion --bench-window: a real window on the frame clock"),
    ("monitor", "monitor.jsonl", "hyperpane-monitor --bench: a 60 Hz sweep repainting a sliver"),
    ("ledger", "ledger.jsonl", "hyperpane-ledger --bench: a million rows"),
    ("mail", "mail.jsonl", "hyperpane-mail --bench: the mail sample's tree (nodes, build time and memory) and its full repaints, direct and as the window draws them"),
    ("dashboard", "dashboard.jsonl", "hyperpane-dashboard --bench: charts updated 30 times a second"),
]:
    rs = rows(file)
    if rs:
        rs = [with_hz(r, i in AT_144_HZ.get(file, ())) for i, r in enumerate(rs)]
        d = {"latest": rs[-1], "first": rs[0], "runs": len(rs), "rows": [dict(r, row=i) for i, r in enumerate(rs)], "display_refresh_hz": rs[-1]["display_refresh_hz"]}
        if name in STORIES:
            d["stories"] = [dict(st, values=[rs[i] for i in st["rows"] if i < len(rs)]) for st in STORIES[name]]
        if name in SETUP_KEYS:
            # The latest rows of each setup (rows of the ledger, window size of the dashboard).
            k = SETUP_KEYS[name]
            by = {}
            for i, r in enumerate(rs):
                by.setdefault(str(r.get(k)), []).append(dict(r, row=i))
            d["by_setup"] = {"key": k, "setups": {v: lst[-2:] for v, lst in by.items()}}
        demos[name] = with_source(d, "out/" + file, note)
summary["demos"] = demos

# Round 5: the keystroke's two speeds (A3), the key after a pause (A2), and the first frame (A1).
KEY_KEYS = ["key_to_present_median_ms", "key_to_present_p95_ms", "key_render_median_ms", "key_queue_median_ms", "key_clock_ghz_median", "key_after_pause_to_present_median_ms", "key_after_pause_render_median_ms", "key_after_pause_clock_ghz_median", "idle_private_mb", "load_pct"]
kr = rows("bench-keys.jsonl")
if kr:
    stories = []
    for label, idx, commit in [
        ("a quiet PC on the balanced power plan: the core idles down to 0.8 GHz between keys 30 ms apart", [0, 2, 4, 6, 8], "9fa7e27"),
        ("the cores awake: one process spinning on one core at idle priority (interleave.ps1 -BusyB), alternated with the rows above", [1, 3, 5, 7, 9], "9fa7e27"),
    ]:
        part = [kr[i] for i in idx if i < len(kr)]
        stories.append({"label": label, "rows": idx, "commit": commit, "n": len(part), "medians": {k: median_of(part, k) for k in KEY_KEYS}})
    q, a = stories[0]["medians"], stories[1]["medians"]
    summary["keystroke"] = with_source({
        "headline": {
            "quiet_pc_key_to_present_ms": q["key_to_present_median_ms"], "quiet_pc_render_ms": q["key_render_median_ms"], "quiet_pc_clock_ghz": q["key_clock_ghz_median"],
            "cores_awake_key_to_present_ms": a["key_to_present_median_ms"], "cores_awake_render_ms": a["key_render_median_ms"], "cores_awake_clock_ghz": a["key_clock_ghz_median"],
            "say": "a keystroke in the order form reaches the screen in about 2.1 ms on a quiet PC (the core at 0.8 GHz when the key comes) and 0.6 ms with the cores awake",
        },
        "stories": stories, "rows": [with_hz(r) for r in kr],
    }, "out/bench-keys.jsonl", "hyperpane-bench (9fa7e27), 60 keys 30 ms apart and 10 keys each after 3 s, alternated; key_clock_ghz_* is the core's clock just before each key")
ff = rows("bench-first-frame.jsonl")
if ff:
    def ff_story(label, idx, commit):
        part = [ff[i] for i in idx if i < len(ff)]
        v = [r["first_render_ms"] for r in part]
        return {"label": label, "rows": f"{idx[0]}-{idx[-1]}" if len(idx) > 12 else idx, "commit": commit, "n": len(part), "first_render_median_ms": median_of(part, "first_render_ms"),
                "first_render_max_ms": max(v) if v else None, "over_8_ms": sum(1 for x in v if x > 8.0),
                "first_last_thread_in_median_ms": median_of(part, "first_last_thread_in_ms"), "first_threads_drew_median": median_of(part, "first_threads_drew"), "load_pct_median": median_of(part, "load_pct")}
    summary["first_frame"] = with_source({"stories": [
        ff_story("main (799665b), 40 runs alternated with 6c69a92", list(range(0, 80, 2)), "799665b"),
        ff_story("6c69a92 (main after round 4), 40 runs alternated with 799665b", list(range(1, 80, 2)), "6c69a92"),
        ff_story("6c69a92, six fresh copies of the exe (a new hash each: the virus scanner's first look)", list(range(80, 92, 2)), "6c69a92"),
        ff_story("6c69a92 warm, alternated with the fresh copies", list(range(81, 92, 2)), "6c69a92"),
        ff_story("9fa7e27 --first: the first frame alone, 200 runs", list(range(92, 292)), "9fa7e27"),
        ff_story("9fa7e27 --first, quiet, alternated with the next rows", list(range(292, 322, 2)), "9fa7e27"),
        ff_story("9fa7e27 --first with six spinners at normal priority: the workers get no core, the window's thread draws the frame alone", list(range(293, 322, 2)), "9fa7e27"),
    ]}, "out/bench-first-frame.jsonl", "round 5, A1: a slow first frame is other processes' load at that moment")

# A/B pairs (out/ab/README.md).
ab_keys = ["first_frame_ms", "first_render_ms", "run_first_render_ms", "idle_private_mb", "exe_mb", "key_to_present_median_ms", "key_render_median_ms", "repaint_1366x768_median_ms", "mem_first_frame_private_mb", "first_raster_ms", "1366x768_frame_median_ms", "1920x1080_frame_median_ms", "3840x2160_200pct_frame_median_ms"]
ab = {}
for f in sorted(os.listdir(os.path.join(OUT, "ab"))) if os.path.isdir(os.path.join(OUT, "ab")) else []:
    if f.endswith(".jsonl"):
        rs = rows(os.path.join("ab", f))
        # A file holding both sides of a pair (round 5 on) is split by label, else by commit.
        sides = {}
        if f.startswith(("b2-", "c1-")):
            for key in ("label", "commit"):
                if len({r.get(key) for r in rs}) > 1:
                    for r in rs:
                        sides.setdefault(str(r.get(key)), []).append(r)
                    break
        med = lambda part: {k: v for k in ab_keys if (v := median_of(part, k)) is not None} | {"runs": len(part)}
        if sides:
            ab[f[:-6]] = with_source({"sides": {k: med(v) for k, v in sides.items()}}, "out/ab/" + f)
        else:
            ab[f[:-6]] = with_source({k: median_of(rs, k) for k in ab_keys[:8]} | {"runs": len(rs)}, "out/ab/" + f)
summary["ab"] = with_source({"pairs": ab}, "out/ab/README.md", "compare within a pair only")

# The GPU: what a device costs before it draws (probes/gpu-cost) and the device manager.
gpu = rows("gpu-cost.jsonl")
# The probe runs every step once per round, each round starting with "none"; the first
# round is cold (driver files not cached) and dropped, as probes/gpu-cost/run.ps1 does.
rounds, cur = [], []
for r in gpu:
    if r.get("what") == "none" and cur:
        rounds.append(cur)
        cur = []
    cur.append(r)
if cur:
    rounds.append(cur)
by_what = {}
for rnd in rounds[1:]:
    for r in rnd:
        by_what.setdefault(r.get("what"), []).append(r)
summary["gpu"] = {
    "device_costs": with_source({w: {"ms": median_of(rs, "ms"), "private_mb": median_of(rs, "private_mb"), "runs": len(rs)} for w, rs in by_what.items()}, "out/gpu-cost.jsonl", "probes/gpu-cost: one step per fresh process; medians of the warm rounds, the cold first round dropped"),
    "device_manager": with_source({"rows": rows("gpu-device.jsonl")}, "out/gpu-device.jsonl", "gpu::Devices with the D3D11 + Direct2D backend, made on a worker thread"),
    "window_selftest": with_source({"latest": with_hz((rows("gpu-selftest.json") or [{}])[-1]), "display_refresh_hz": with_hz((rows("gpu-selftest.json") or [{}])[-1])["display_refresh_hz"]}, "out/gpu-selftest.json", "hyperpane-motion --gpu-selftest (feature gpu): a real window; the policy promotes panels to Direct2D layers placed by DirectComposition; frame rate and window-thread costs before and after"),
}

# Competitors measured on the same PC (docs/first-measurements.md has the method).
comp = {}
start = os.path.join(OUT, "startup.csv")
if os.path.exists(start):
    with open(start, encoding="utf-8-sig") as f:
        table = list(csv.DictReader(f))
    if table:
        comp["startup_csv"] = with_source({"rows": table}, "out/startup.csv", "scripts/compare.ps1: first paint from outside and memory, programs alternated")
        # The raw file names programs as InvoiceApp's compare script did; never rewritten.
        comp["startup_csv"]["apps"] = {
            "floor": "a bare Win32 window (the floor)",
            "slint": "Slint 1.18, software renderer",
            "invoiceapp-ui": "Hyperpane: the order form (hyperpane-factura.exe; 'invoiceapp-ui' was the crate's name then)",
            "invoiceapp-ui-500": "Hyperpane: the same order form with 500 lines (--stress 500)",
        }
slint = rows("slint-metrics.jsonl")
if slint:
    comp["slint"] = with_source({"latest": slint[-1]}, "out/slint-metrics.jsonl", "Slint 1.18, software renderer, InvoiceApp's --bench")
sizes = rows("exe-sizes.jsonl")
if sizes:
    latest = {}
    for r in sizes:
        latest[r["app"]] = r
    comp["exe_sizes"] = with_source({"latest": latest, "rows": sizes}, "out/exe-sizes.jsonl", "scripts/exe_sizes.py: file sizes of the programs compared, with when each was built")
# Start-up from outside on today's build (scripts/compare.ps1): rows of the latest commit
# measured, medians per program. startup_csv above is the older run, kept as history.
sc = rows("startup-compare.jsonl")
if sc:
    last = sc[-1]["hyperpane_commit"]
    cur = [r for r in sc if r["hyperpane_commit"] == last and r.get("paint_ms", -1) >= 0]
    apps = {}
    for app in dict.fromkeys(r["app"] for r in cur):
        rs = [r for r in cur if r["app"] == app]
        apps[app] = {k: median_of(rs, k) for k in ("paint_ms", "private_mb", "ws_mb", "load_pct")} | {"runs": len(rs)}
    comp["startup_compare"] = with_source({
        "hyperpane_commit": last, "display_refresh_hz": sc[-1].get("refresh_hz", 60), "medians": apps, "rows": sc,
        "apps": {
            "floor": "a bare Win32 window (InvoiceApp's floor-probe.exe)",
            "slint": "InvoiceApp's last Slint 1.18 build, software renderer",
            "hyperpane": "Hyperpane's order form, 24 lines (hyperpane-bench --still)",
            "hyperpane-500": "the same order form with 500 lines",
            "gpui": "InvoiceApp's GPUI prototype (D:\\code\\invoiceapp-gpui): a prototype of the order form, not the same screen; measured since round 5",
        },
    }, "out/startup-compare.jsonl", "scripts/compare.ps1: first paint seen from outside (two pixels), memory after 2.5 s, programs alternated; load_pct is the CPU load just before each run")
summary["competitors"] = comp

# Figures that exist only in docs/first-measurements.md (measured by hand on the same PC
# before the scripts above existed): kept here as a labelled block, not recomputed.
summary["documented"] = with_source({
    "gpui": {"first_paint_ms": 582, "private_mb": 104, "approx_private": True},
    "slint_software": {"first_paint_ms": 558, "private_mb": 10.1, "exe_mb": 19.0},
    "bare_win32": {"private_mb": 1.5, "exe_mb": 0.12},
}, "docs/first-measurements.md", "measured on the dev PC with scripts/compare.ps1 and by hand; GPUI's memory is approximate")

# The kiosk self-test (hyperpane-monitor --kiosk --selftest).
kiosk = rows("kiosk-selftest.json")
if kiosk:
    summary["kiosk"] = with_source(kiosk[-1], "out/kiosk-selftest.json", "a real window: covers the monitor, stays on top, survives close/minimise/move")

# Font fallback and PDF: rows of the latest commit measured, medians (each run is a fresh
# process, so a first use is really first).
def latest_commit_medians(name, keys):
    rs = rows(name)
    if not rs:
        return None
    last = rs[-1].get("commit")
    same = [r for r in rs if r.get("commit") == last]
    out = {"commit": last, "runs": len(same)}
    for k in keys:
        out[k] = median_of(same, k)
    return out

tc = latest_commit_medians("text-costs.jsonl", ["latin_first_ms", "fallback_first_ms", "fallback_warm_median_ms", "fallback_private_mb"])
if tc:
    summary["font_fallback"] = with_source(tc, "out/text-costs.jsonl", "hyperpane-text-costs: seven scripts drawn offscreen in a fresh process; first use maps Windows' fonts and rasterises; medians of the runs. The font files were in Windows' file cache (runs back to back): the first use after a reboot reads them from disk and costs more (62 ms was seen once, docs/roadmap.md)")
pdf = latest_commit_medians("pdf.jsonl", ["pdf_ms", "pdf_bytes", "png_2x_ms"])
if pdf:
    summary["pdf"] = with_source(pdf, "out/pdf.jsonl", "chart-pdf (feature pdf): one page with a chart, a photo and text as vector PDF through krilla, and the same page as a 2x picture; medians of the runs")

# Screen readers: the UI Automation probe on the settings sample.
uia = rows("uia-probe.json")
if uia:
    summary["accessibility"] = with_source(uia[-1], "out/uia-probe.json", "scripts/uia-probe.ps1: read and driven through UI Automation")

with open(os.path.join(OUT, "summary.json"), "w", encoding="utf-8") as f:
    json.dump(summary, f, ensure_ascii=False, indent=1)
print("out/summary.json:", ", ".join(k for k in summary if k not in ("generated",)))
