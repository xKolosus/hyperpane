# Hyperpane

A light, retained UI toolkit in Rust. Screens are drawn on the CPU with tiny-skia, partly and
only where something changed, so an app starts as fast as an empty window and stays at a few
megabytes. Heavy views (large animated charts and diagrams) can get GPU layers later through
the same `Canvas` trait, which also draws into PDF (krilla), so a chart looks the same on screen
and in a document.

- Platform: Win32 first (`src/platform/`); the rest is platform-free.
- Text: rustybuzz shaping and ttf-parser outlines, with a glyph cache. Apps register their own
  fonts; `assets/fonts` holds the OFL fonts used by the tests and examples.
- Widgets: text, rectangle, button, a single-line text field (selection, clipboard, IME, undo),
  a scrolling list, rows and columns, a bar chart, images.
- Licences of dependencies: BSD-3-Clause, MIT, Apache-2.0 only.

First measurements against Slint and a bare Win32 window: `docs/first-measurements.md`.
Used by InvoiceApp (`D:\code\invoiceapp-slint\tools\hyperpane-factura`).
