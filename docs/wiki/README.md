# Hyperpane

**A light, fast UI toolkit in Rust.** Windows first. The CPU draws by default; the GPU is
used only for the views that need it.

A Hyperpane window starts within a few milliseconds of an empty Win32 window, runs in under
7 MB, ships as a 3.5 MB exe (screen readers and GPU layers included), and puts a keystroke on
screen in 0.6 ms with the cores awake, 2 ms on a quiet PC whose cores have idled down.
The same drawing code also writes PDF. Hyperpane uses only permissively licensed crates and asks apps for no
attribution.

| On the dev PC (i5-8600K) | Bare Win32 window | Slint 1.18 (software) | GPUI (InvoiceApp's prototype) | **Hyperpane** |
|---|---|---|---|---|
| First paint, seen from outside (`scripts/compare.ps1`) | 352 ms | 417 ms | 742 ms | **367 ms** |
| First frame on screen, in-process | — | — | — | **99 ms** |
| Private memory | 1.56 MB | 10.3 MB | 100 MB | **6.9 MB** |
| .exe | 0.12 MB | 25.8 MB (a whole app) | 15.3 MB (the prototype) | **3.5 MB** |
| Key to pixels on screen | — | ≈5 ms per frame | — | **0.6 ms (cores awake), 2.0 ms (quiet PC)** |

Sources: `out/summary.json` at 59d592f (2026-11-18, round 5): `competitors.startup_compare`
for the first paint from outside and memory (11 rounds, the programs alternated; GPUI is
InvoiceApp's prototype of the same order form, not the same screen; the hand figures in
[`first-measurements.md`](../first-measurements.md) were 558 ms for Slint and 582 ms and
about 104 MB for GPUI), `startup` for the in-process figures (`scripts/bench.ps1`, median
of 7 runs; the first frame read 94-99 ms in round 5's medians) and `keystroke` for the two
keystroke figures: on Windows' balanced power plan a core idles down to 0.8 GHz between keys,
and the same frame then takes four times as long ([CPU and GPU](cpu-and-gpu.md), round 5).
Memory is the order form left alone (6.92 MB; 7.37 before the sample photo was kept once,
8.7 before round 4). The exe holds screen-reader support and the GPU layers' code (2.0 MB
without them). The ASUS
F555L (Intel HD 5500) numbers are still to be taken.

## Read on

| Page | What it explains |
|---|---|
| [How it works](how-it-works.md) | The parts, the retained tree, layout, damage, a frame from key press to pixels, text and input. |
| [CPU and GPU](cpu-and-gpu.md) | Why the CPU is the default, what the CPU path costs, how GPU layers plug in, and the exact rule that decides which draws what. |
| [Compared with GPUI and Slint](compared.md) | Their architectures next to ours, with diagrams, numbers and where each one wins. |
| [Demos and limits](demos.md) | Fourteen demo apps with different UIs, and the limits tests that find where Hyperpane stops. |
| [Testing and measuring](testing-and-measuring.md) | Picture tests, behaviour tests, the partial-repaint test, the benchmarks, and how to read them. |
| [Building an app](../guide.md) | The practical guide: set up, layout, widgets, events, drawing, animation, PDF, testing, shipping. |
| [Widgets](../widgets.md) | Every widget and its API, as it lands. |
| [Roadmap](../roadmap.md) | GPU layers, animation, video, diagrams, 2D scenes, sample apps, each with its measured cost. |

## In one picture

```mermaid
flowchart LR
    App["Your app<br/>(builds the tree, handles events)"] --> Ui
    subgraph Hyperpane
        Ui["Ui: retained tree<br/>layout · damage · focus · input"]
        Canvas{{"Canvas trait"}}
        Ui --> Canvas
        Canvas --> Skia["tiny-skia<br/>(CPU, default)"]
        Canvas --> Pdf["krilla<br/>(PDF)"]
        Canvas -.-> Gpu["Direct2D / vello<br/>(GPU layers, planned)"]
        Platform["platform/win32<br/>window · DPI · IME · clipboard · present"]
    end
    Skia --> Platform
    Gpu -.-> Platform
    Platform --> Screen[(Screen)]
    Pdf --> File[(PDF file)]
```

## Status (2026-11-15)

- **Done:** window with its own title bar (Snap Layouts, DWM shadow, per-monitor DPI), text
  shaping, fields with selection, clipboard, IME and undo, lists, rows and columns, buttons,
  choice (drop-down), toggle, swatch, dialogs and popups, shortcuts, light and dark themes,
  bar, line and sparkline charts, images, PDF output, damage-only repainting; from InvoiceApp's
  editor: tables with cell navigation, placeholders, clickable rows, inserting and removing
  nodes, app-level keys.
- **Tested:** 70 tests: 13 approved pictures (with the partial-repaint test), 36 behaviour
  tests, 21 unit tests; benchmarks.
- **Samples:** an order form, a settings page and a live dashboard (`examples/`).
- **Screen readers:** AccessKit on by default (Narrator, NVDA, JAWS through UI
  Automation), with text runs for fields; trees approved like pictures.
- **Next:** ellipsis, GPU layers, then other operating systems. See the [roadmap](../roadmap.md).
- **Users:** InvoiceApp, an invoicing app (its document editor is being ported).
