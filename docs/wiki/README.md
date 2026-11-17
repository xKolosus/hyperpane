# Hyperpane

**A light, fast UI toolkit in Rust.** Windows first. The CPU draws by default; the GPU is
used only for the views that need it.

A Hyperpane window starts as fast as an empty Win32 window, runs in about 7 MB, ships as a
2 MB exe, and puts a keystroke on screen in under a millisecond. The same drawing code also
writes PDF. Hyperpane uses only permissively licensed crates and asks apps for no
attribution.

| On the dev PC (i5-8600K) | Bare Win32 window | Slint 1.18 (software) | GPUI | **Hyperpane** |
|---|---|---|---|---|
| First frame on screen | ≈110–400 ms (load) | 558 ms | 582 ms | **86 ms in-process, at the floor from outside** |
| Private memory | 1.5 MB | 10.1 MB | ≈104 MB | **7.4 MB** |
| .exe | 0.12 MB | 19 MB | — | **2.0 MB** |
| Key to pixels on screen | — | ≈5 ms per frame | — | **0.58 ms** |

Sources: [`first-measurements.md`](../first-measurements.md) for Slint and GPUI (the same PC,
same method), [`roadmap.md`](../roadmap.md) and `out/bench.jsonl` for Hyperpane (memory:
the order form idle, 7.37 MB, median of 7 runs at 1a28617; this table read 7.0 MB when it
was first taken, and main read 8.7 before round 4, with five raster threads kept asleep). The ASUS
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
- **Users:** InvoiceApp (its document editor is being ported); Lore may follow.
