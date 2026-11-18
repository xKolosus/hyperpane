# Hyperpane

A light, retained UI toolkit in Rust. Screens are drawn on the CPU with tiny-skia, partly and
only where something changed, so an app starts as fast as an empty window and stays at a few
megabytes. Heavy views (large animated charts and diagrams) can get GPU layers later through
the same `Canvas` trait, which also draws into PDF (krilla), so a chart looks the same on screen
and in a document.

- Platform: Win32 first (`src/platform/`); the rest is platform-free.
- Text: rustybuzz shaping and ttf-parser outlines, with a glyph cache. Apps register their own
  fonts; `assets/fonts` holds the OFL fonts used by the tests and examples.
- Widgets: text, rectangle, button, a single-line text field (selection, clipboard, IME, undo,
  placeholder), the drop-down choice from main (here also ← → and typing its first character), a
  scrolling list, rows and columns (clickable rows for tables), a bar chart, images. Nodes can
  be inserted at a position, moved and removed while the app runs (slots are reused), so
  tables of editable rows can change; labels are clipped to their box.
- Keyboard for apps: shortcuts (`Ui::add_shortcut`, from main), and on this branch
  `App::key`, which sees every key before shortcuts and the focused widget (moving between
  table cells; AltGr stays typed text, Alt+F4 stays with Windows), `App::text` for typed text
  while no input has focus, `Key::Insert`, and `Ctx::post_key_with` / `post_text` to script a
  window from inside the process. `table`: columns, header and moving between cells.
- Licences of dependencies: BSD-3-Clause, MIT, Apache-2.0 only.

**How it works, how it uses the CPU and GPU, and how it compares with GPUI and Slint:
[`docs/wiki`](docs/wiki/README.md).**

**Building an app with it (set up, layout, widgets, events, drawing, testing, shipping):
[`docs/guide.md`](docs/guide.md).**

First measurements against Slint and a bare Win32 window: `docs/first-measurements.md`.
Used by InvoiceApp: the measured Factura screen (`tools\hyperpane-factura`) and, from the branch
`stage1-editor`, the document editor (`crates\invoiceapp-ui-hp`, `invoiceapp-slint.exe --ui hyperpane`).

## Tests and measurements

Release builds with the toolchain in `D:\tools` (`RUSTUP_HOME=D:\tools\rustup`,
`CARGO_HOME=D:\tools\cargo`):

```
cargo test --release                          # unit, behaviour and picture tests
UPDATE_GOLDEN=1 cargo test --release --test golden   # approve changed pictures (look first)
powershell -File scripts\bench.ps1 -Runs 7 -Label "dev PC"   # medians of hyperpane-bench
powershell -File probes\gpu-cost\run.ps1      # what a GPU device or Media Foundation costs
```

- `tests/golden.rs`: scenes rendered offscreen and compared with `tests/golden/*.png`; a
  failure writes the actual picture and a diff to `target/golden/`.
- `tests/behaviour.rs`: editing, selection, clipboard, undo, focus, Tab, buttons, scrolling
  and damage, through `Ui`'s input methods; never the real mouse or keyboard.
- `examples/bench.rs` (`hyperpane-bench`): first frame, memory, key to screen, full repaints
  at 1366×768, 1080p and 4K, chart draw time, as one JSON line in `out/bench.jsonl`.
- `examples/common/screen.rs`: the order-form sample all three use, light and dark.
- `examples/common/settings.rs` (`hyperpane-settings`): every control on one page.
- `examples/common/dashboard.rs` (`hyperpane-dashboard`): live charts 30 times a second;
  `--bench 10` writes per-frame costs to `out/dashboard.jsonl`.

What comes next and what it costs: `docs/roadmap.md`.

## Licence

Hyperpane is licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or
[MIT license](LICENSE-MIT), at your option. The grant applies from when the repository is
published with these files.

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion
in Hyperpane by you, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
