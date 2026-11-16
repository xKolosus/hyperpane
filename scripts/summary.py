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
    summary["startup"] = with_source({k: b.get(k) for k in keys if k in b} | {"runs": b.get("runs"), "label": b.get("label")}, "out/bench.jsonl.summary.json", "scripts/bench.ps1: medians of the runs")

# Each demo: its latest run, and its first one (before later optimisations).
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
        demos[name] = with_source({"latest": rs[-1], "first": rs[0], "runs": len(rs)}, "out/" + file, note)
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
by_what = {}
for r in gpu:
    by_what.setdefault(r.get("what"), []).append(r)
summary["gpu"] = {
    "device_costs": with_source({w: {"ms": median_of(rs, "ms"), "private_mb": median_of(rs, "private_mb"), "runs": len(rs)} for w, rs in by_what.items()}, "out/gpu-cost.jsonl", "probes/gpu-cost: one step per fresh process"),
    "device_manager": with_source({"rows": rows("gpu-device.jsonl")}, "out/gpu-device.jsonl", "gpu::Devices with the D3D11 + Direct2D backend, made on a worker thread"),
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

# Screen readers: the UI Automation probe on the settings sample.
uia = rows("uia-probe.json")
if uia:
    summary["accessibility"] = with_source(uia[-1], "out/uia-probe.json", "scripts/uia-probe.ps1: read and driven through UI Automation")

with open(os.path.join(OUT, "summary.json"), "w", encoding="utf-8") as f:
    json.dump(summary, f, ensure_ascii=False, indent=1)
print("out/summary.json:", ", ".join(k for k in summary if k not in ("generated",)))
