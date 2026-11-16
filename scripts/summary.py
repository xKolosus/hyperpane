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


summary = {
    "generated": datetime.datetime.now().isoformat(timespec="seconds"),
    "machine": {"name": "dev PC", "cpu": "Intel Core i5-8600K (6 cores)", "gpu": "NVIDIA GeForce GTX 1070 Ti", "os": "Windows 10 Pro 19045", "display": "one monitor at 100 %"},
    "pending": ["ASUS F555L (Intel HD 5500), the low end: not measured yet"],
}

# Start-up, memory, size, keystrokes and repaints: the order form (hyperpane-bench).
bench = rows("bench.jsonl.summary.json")
if bench:
    keys = ["first_frame_ms", "first_render_ms", "idle_private_mb", "idle_working_set_mb", "exe_mb", "key_to_present_median_ms", "key_to_present_p95_ms", "key_render_median_ms", "key_pixels_median", "repaint_1366x768_median_ms", "repaint_1920x1080_median_ms", "repaint_3840x2160_200pct_median_ms", "chart_392x210_median_ms", "chart_3840x2160_200pct_median_ms"]
    b = bench[-1]
    # The whole row: every field the benchmark records (medians of its runs).
    summary["startup"] = with_source(dict(b), "out/bench.jsonl.summary.json", "scripts/bench.ps1: medians of the runs")
    _ = keys

# Each demo: every row (index = order written), its latest, and explicit before/after
# stories chosen by row, each with a label and the commit that made the difference.
STORIES = {
    "car": [
        {"label": "before: gauge faces redrawn every frame", "rows": [0, 1], "commit": "5ecee3b (first runs)"},
        {"label": "after: gauge faces cached (Canvas::draw_cached)", "rows": [2, 3], "commit": "5ecee3b"},
    ],
    "trading": [
        {"label": "before: the busiest symbol charted, the whole chart repainted on every tick", "rows": [1, 2], "commit": "9674acf (development runs)"},
        {"label": "after: only the last candle and the price line's strips repainted", "rows": [3, 4, 5], "commit": "9674acf"},
    ],
}
STORIES["motion"] = [
    {"label": "reference: CPU only, a quiet PC", "rows": [0, 1], "commit": "2ff7b96 (motion lab)"},
    {"label": "taken while other builds ran: not a reference", "rows": [2, 3], "commit": "41c16da"},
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
    ("dashboard", "dashboard.jsonl", "hyperpane-dashboard --bench: charts updated 30 times a second"),
]:
    rs = rows(file)
    if rs:
        d = {"latest": rs[-1], "first": rs[0], "runs": len(rs), "rows": [dict(r, row=i) for i, r in enumerate(rs)]}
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

# A/B pairs (out/ab/README.md).
ab_keys = ["first_frame_ms", "first_render_ms", "run_first_render_ms", "idle_private_mb", "exe_mb", "key_to_present_median_ms", "key_render_median_ms", "repaint_1366x768_median_ms"]
ab = {}
for f in sorted(os.listdir(os.path.join(OUT, "ab"))) if os.path.isdir(os.path.join(OUT, "ab")) else []:
    if f.endswith(".jsonl"):
        rs = rows(os.path.join("ab", f))
        ab[f[:-6]] = with_source({k: median_of(rs, k) for k in ab_keys} | {"runs": len(rs)}, "out/ab/" + f)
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
    "window_selftest": with_source({"latest": (rows("gpu-selftest.json") or [{}])[-1]}, "out/gpu-selftest.json", "hyperpane-motion --gpu-selftest (feature gpu): a real window; the policy promotes panels to Direct2D layers placed by DirectComposition; frame rate and window-thread costs before and after"),
}

# Competitors measured on the same PC (docs/first-measurements.md has the method).
comp = {}
start = os.path.join(OUT, "startup.csv")
if os.path.exists(start):
    with open(start, encoding="utf-8-sig") as f:
        table = list(csv.DictReader(f))
    if table:
        comp["startup_csv"] = with_source({"rows": table}, "out/startup.csv", "scripts/compare.ps1: first paint from outside and memory, programs alternated")
slint = rows("slint-metrics.jsonl")
if slint:
    comp["slint"] = with_source({"latest": slint[-1]}, "out/slint-metrics.jsonl", "Slint 1.18, software renderer, InvoiceApp's --bench")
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

# Screen readers: the UI Automation probe on the settings sample.
uia = rows("uia-probe.json")
if uia:
    summary["accessibility"] = with_source(uia[-1], "out/uia-probe.json", "scripts/uia-probe.ps1: read and driven through UI Automation")

with open(os.path.join(OUT, "summary.json"), "w", encoding="utf-8") as f:
    json.dump(summary, f, ensure_ascii=False, indent=1)
print("out/summary.json:", ", ".join(k for k in summary if k not in ("generated",)))
