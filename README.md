<p align="center">
  <img src="docs/images/banner.svg" alt="Hyperpane: a light, retained UI toolkit in Rust" width="100%">
</p>

# Hyperpane

Hyperpane is a light, retained-mode UI toolkit for Rust. You build a tree of widgets once
and change it as the app runs. Hyperpane lays it out, shapes the text and redraws only what
changed, on the CPU with tiny-skia. An app therefore starts about as fast as an empty window
and stays at a few megabytes. Heavy views (large animated charts and diagrams) can move to
GPU layers through the same `Canvas` trait, which also draws into PDF, so a chart looks the
same on screen and on paper. It opens windows on Windows.
Android support is experimental: the demo apps run on an emulator and have not been tried on a
real phone yet. Everything outside `src/platform/` also builds and passes its tests on Linux,
but there is no Linux window yet.

## Screenshots

Every picture below is a golden image from `tests/golden/`. The tests draw it on each run
and compare it pixel for pixel.

| | |
|---|---|
| ![Live dashboard](tests/golden/dashboard_light.png) | ![Ledger, dark](tests/golden/ledger_dark.png) |
| The live dashboard: charts redrawn 30 times a second | The ledger, dark theme |
| ![Settings](tests/golden/settings_light.png) | ![Mail](tests/golden/mail_light.png) |
| Settings: every control on one page | Mail |
| ![Order form](tests/golden/screen_1366x768.png) | ![Car](tests/golden/car_sport.png) |
| The order form at 1366×768 | The car sample |
| <img src="tests/golden/phone_chat.png" alt="Chat on a phone" width="300"> | <img src="tests/golden/phone_weather_dark.png" alt="Weather on a phone, dark" width="300"> |
| The chat demo for Android | The weather demo for Android, dark |

## Features

- **Partial repaints.** Damage tracking redraws only the rectangles that changed. Large
  frames are split across up to eight threads, but only when that is quicker.
- **Text.** rustybuzz shaping and ttf-parser outlines with a glyph cache. Grayscale or
  ClearType-style sub-pixel rendering, light hinting, fallback fonts by script (CJK,
  Devanagari, Greek, Cyrillic, symbols), IME pre-edit and ellipsis.
- **Widgets.** Text (selectable, with links, where you want it), buttons, fields of one or
  many lines (selection, clipboard, IME, undo, placeholder), choices with pop-ups, toggles,
  scrolling lists, tables with cell navigation, splitters, context menus, charts, images and
  dialogs. Nodes can be inserted, moved and removed while the app runs.
- **Layout.** Rows and columns with fixed, fill and fit sizes, padding, gaps, alignment, and
  text that wraps to the width it gets.
- **Keyboard first.** Shortcuts, Tab order, focus rings that scroll into view, and an
  `App::key` hook that sees every key before the focused widget.
- **Accessibility.** Screen readers (Narrator, NVDA, JAWS) through AccessKit and UI
  Automation. High-contrast themes and the system text size are followed.
- **One canvas, three targets.** The same `Canvas` draws to the screen (tiny-skia), to GPU
  layers (Direct2D, feature `gpu`) and to PDF (krilla, feature `pdf`).
- **Animation.** Frames paced by the compositor, with easing curves. Only what moved is
  repainted.
- **Permissive dependencies only.** MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Zlib and
  Unicode-3.0.

## Quick start

Hyperpane is not on crates.io yet. Add it from Git:

```toml
[dependencies]
hyperpane = { git = "https://github.com/xKolosus/hyperpane" }
# With PDF output:
# hyperpane = { git = "https://github.com/xKolosus/hyperpane", features = ["pdf"] }
```

Every app has the same shape. Register a font, build the tree once, implement `App` to
answer events, then run the window. This is abridged from
[`examples/hello.rs`](examples/hello.rs), a to-do list
(`cargo run --release --example hyperpane-hello`):

```rust
use hyperpane::platform::{self, App, Ctx, Options, TitleBar};
use hyperpane::text::register_font;
use hyperpane::widgets::{Ui, UiEvent};

impl App for Todo {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        match ev {
            UiEvent::Clicked(id) if id == self.ids.add => self.add_item(ui),
            UiEvent::Submit(id) if id == self.ids.input => self.add_item(ui),
            _ => {}
        }
    }
}

fn main() {
    let font = register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).expect("font");
    // `build` makes the rows, columns, field, button and list, and keeps their ids.
    let (ui, ids) = build(font);
    // The title bar is ordinary widgets; the window makes them drag, snap and close.
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Todo { ids, font, items: 0 };
    let opts = Options { title: "To do".into(), width: 520.0, height: 640.0, min_width: 360.0, min_height: 400.0, maximized: false };
    std::process::exit(platform::run(opts, ui, bar, Box::new(app)));
}
```

Two documents go further:
- **[`docs/guide.md`](docs/guide.md)** covers set-up, layout, widgets, events, dialogs, the
  keyboard, long lists, your own drawing, charts, animation, testing and shipping.
- **[`docs/wiki`](docs/wiki/README.md)** explains how it works inside, how it uses the CPU and
  GPU, and how it compares with GPUI and Slint.

## Layout of the code

| Path | What it is |
|---|---|
| `src/widgets.rs` | `Ui`: the tree, layout, input, focus and the widget set |
| `src/text.rs`, `src/textedit.rs` | Fonts, fallback, shaping, line breaking; field editing |
| `src/canvas.rs`, `src/skia.rs` | The `Canvas` trait and its CPU backend (tiny-skia, banded and threaded) |
| `src/damage.rs`, `src/record.rs`, `src/layers.rs` | Damage tracking, recorded paint, the GPU layer policy |
| `src/gpu/` | The device manager and the Direct2D canvas (feature `gpu`) |
| `src/pdf.rs` | The krilla backend of `Canvas` (feature `pdf`) |
| `src/access.rs` | The accessibility tree (AccessKit, UI Automation) |
| `src/chart.rs`, `src/table.rs`, `src/anim.rs` | Charts, tables and easing |
| `src/touch.rs` | Fingers: taps, long presses, scrolling with momentum |
| `src/platform/` | Win32: the window, input, IME, clipboard, DPI and the title bar; Android (experimental) |
| `android/` | Android's Java layer and the script that packages an app |
| `hyperpane-web/` | A separate crate: a locked-down web page inside a window: HTML someone else made, or a website (WebView2) |
| `examples/` | `hello`, `settings`, `dashboard`, `ledger`, `mail`, `motion`, `car`, `trading`, `monitor`, `phone`, `bench` |
| `tests/` | `golden.rs` (pictures), `behaviour.rs` (input through `Ui`), `access.rs`, `gpu.rs`, `guide.rs`, `touch.rs`, `phone.rs` (the phone demos), `android_contract.rs`, `android_e2e.rs` (on a device) |
| `assets/fonts/` | The OFL fonts the tests and examples use (Figtree, Figtree Tab, Source Serif 4) |

## Building, tests, benchmarks and CI

```
cargo build --release
cargo test --release                                 # unit, behaviour and picture tests
UPDATE_GOLDEN=1 cargo test --release --test golden   # approve changed pictures (look at them first)
powershell -File scripts\bench.ps1 -Runs 7 -Label "dev PC"   # medians of hyperpane-bench
python -I scripts/summary.py                         # every measurement gathered into out/summary.json
```

- **Picture tests.** `tests/golden.rs` renders scenes offscreen and compares them with
  `tests/golden/*.png`. A failure writes the actual picture and a diff to `target/golden/`.
- **Behaviour tests.** `tests/behaviour.rs` drives editing, selection, the clipboard, undo,
  focus, Tab, buttons, scrolling and damage through `Ui`'s input methods, never the real
  mouse or keyboard.
- **Benchmark.** `examples/bench.rs` (`hyperpane-bench`) measures the first frame, memory,
  key to screen, full repaints and chart draws, and writes one JSON line to `out/bench.jsonl`.
- **CI.** It runs on every pull request (and by hand from the Actions tab), never on a plain
  push. Clippy, tests and docs run as separate cached jobs on Windows, and everything but the
  window also on Linux
  (`.github/workflows/ci.yml`).

## Performance

Measured on the dev PC:
- Intel Core i5-8600K (6 cores) and an NVIDIA GeForce GTX 1070 Ti;
- Windows 10 Pro 19045;
- a 144 Hz display at 100 % scaling.

The figures are medians of 7 runs of `hyperpane-bench` on the 183-node order form, all taken
from `out/summary.json`. A low-end laptop (Intel HD 5500 graphics) has not been measured yet.

| What | Measured |
|---|---|
| Process start to first frame on screen | 99 ms |
| Private memory: first frame / idle | 9.7 MB / 6.9 MB |
| Release executable | 3.5 MB |
| Key press to frame presented (median / p95) | 2.0 / 3.1 ms |
| Full repaint at 1366×768 / 1920×1080 / 3840×2160 at 200 % | 2.4 / 3.1 / 10.6 ms |
| Chart (392×210) redraw | 0.23 ms |

The 99 ms above is timed inside the process. To compare toolkits, `scripts/compare.ps1` times
each program from outside, from its launch until its window shows the first pixels, so these
figures are higher. Medians of 11 runs on the same PC, the programs taking turns
(`competitors.startup_compare` in `out/summary.json`, commit 59d592f):

| | First paint, from outside | Private memory |
|---|---|---|
| A bare Win32 window | 352 ms | 1.6 MB |
| **Hyperpane** | **367 ms** | **6.9 MB** |
| Slint 1.18, software renderer | 417 ms | 10.3 MB |
| GPUI | 742 ms | 100 MB |

The programs are not identical: Hyperpane's is the order form alone, Slint's is a complete app
that opens on a similar form, and GPUI's is a prototype of it. Read the table as a guide to the
size of the difference, not as a benchmark of the toolkits.

`docs/measurements.md` explains how to read the numbers and how much other load each run had.

## Licence

Hyperpane is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option.

The fonts in `assets/fonts/` are under the SIL Open Font License, with their licence files
beside them. The packages Hyperpane builds on keep their own licences, all permissive
(MIT, Apache-2.0, BSD-2-Clause, BSD-3-Clause, Zlib, Unicode-3.0).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in Hyperpane by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
