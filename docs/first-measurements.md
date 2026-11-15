# Our own UI layer: a measured test

Can InvoiceApp leave Slint (which asks for attribution) for a UI layer of its own, built only
from permissively licensed parts, and stay as light as it is now? This is a test of that:
a new crate, `crates/hyperpane`, and an example that draws InvoiceApp's Factura screen with it,
measured on this PC against the current Slint app and against a bare Win32 window.

## What was built

`crates/hyperpane` is a library with no app in it: it depends on no `invoiceapp-*` crate and
has no InvoiceApp names, colours or fonts. The app registers its fonts and passes a `Theme`.

| Part | File | What it does |
|---|---|---|
| Canvas | `src/canvas.rs` | The drawing seam: `Canvas` trait (fill/stroke paths, rounded rectangles, shaped text runs, images, rectangular clips, affine transforms, save/restore), backend-neutral `Path`, `Rect`, `Transform`, `Color`, `Image`. |
| CPU backend | `src/skia.rs` | `Canvas` on tiny-skia; glyph cache (outline from ttf-parser filled once per font, glyph, pixel size and quarter-pixel offset, then blended as a coverage mask); offscreen full render. |
| PDF backend | `src/pdf.rs` (feature `pdf`) | `Canvas` on krilla, as `invoiceapp-document` uses. Real PDF text, embedded fonts. |
| Text | `src/text.rs` | Font registry (`register_font`), shaping with rustybuzz, caret mapping. |
| Theme | `src/theme.rs` | Colours and fonts the library's own drawing uses (focus ring, caret, selection, error border, scrollbar, chart). |
| Widgets | `src/widgets.rs` | Retained arena of nodes: rectangle (any node with a fill/border/radius), text, button, single-line field, scrolling list, custom paint; row/column layout with fixed, fill and auto sizes; damage tracking; hit-testing; hover, press, focus and Tab order; keyboard editing. |
| Field model | `src/textedit.rs` | Caret, selection (mouse and Shift+arrows, Ctrl for words), clipboard cut/copy/paste, IME pre-edit, undo/redo with typing runs coalesced. |
| Platform | `src/platform/mod.rs`, `src/platform/win32.rs` | Only place that knows the OS. Win32 backend: frameless window with our title bar (`WM_NCCALCSIZE`, `WM_NCHITTEST` with `HTCAPTION`, resize edges and `HTMAXBUTTON` for Snap Layouts, `DwmExtendFrameIntoClientArea` for the shadow — the rules of `invoiceapp-app/src/app/titlebar.rs`), DIB-section back buffer, dirty-rectangle presenting with `BitBlt`, per-monitor DPI v2 with `WM_DPICHANGED`, `WM_CHAR` with surrogates (dead keys arrive composed), IMM composition drawn inline at the caret with the candidate window placed there, clipboard, caret blink. |
| Chart, images | `src/chart.rs`, `src/image.rs` | A bar chart drawn only through `Canvas`; PNG decoding (`png` crate) and box-filtered thumbnails. |
| Example | `examples/factura.rs` | The Factura screen: title bar, slim menu, title and tags, the line list of `Draft::sample()` (or `--stress N`), the dark totals bar (#16181D), a quantity field on the first partida that updates the line, the chapter and the totals live, a quarterly bar chart and a PNG thumbnail where the PDF preview goes. `--bench` times it. Only this example uses `invoiceapp-core` (a dev-dependency). |
| Seam proof | `examples/chart_pdf.rs` | Draws the same chart, the thumbnail and a rotated label into `out/chart.pdf` (krilla) and `out/chart.png` (tiny-skia) from one function written against `Canvas`. |
| Script | `scripts/compare.ps1` | The measurements below. |

Every dependency is permissive: tiny-skia (BSD-3-Clause), rustybuzz (MIT), ttf-parser
(MIT OR Apache-2.0), png (MIT OR Apache-2.0), windows-sys (MIT OR Apache-2.0), krilla
(MIT OR Apache-2.0, only with feature `pdf`). All were already in `Cargo.lock`, so nothing
new was downloaded. The fonts are OFL, as before.

Build and run:

```
cargo build --release -p hyperpane --examples          # the Factura example
cargo build --release -p hyperpane --features pdf --examples   # plus the PDF proof
target\release\examples\hyperpane-factura.exe [--stress 500] [--bench]
target\release\examples\hyperpane-chart-pdf.exe
cargo test -p hyperpane
```

![The Factura screen on hyperpane, captured from the screen](../crates/hyperpane/out/factura.png)

![The seam proof: the chart and photo drawn by one function, here through tiny-skia](../crates/hyperpane/out/chart.png)

`crates/hyperpane/out/chart.pdf` is the same drawing as a PDF page (47 KB, real text,
embedded font subsets, the photo). The thumbnail is a reduced screenshot of InvoiceApp's Obras
list (there is no real site photo in the repository); a JPG would go through WIC, as
`logo_file.rs` does, or a JPEG crate.

## Results

PC: Intel i5-8600K (6 cores), Windows 10 Pro 19045, one monitor at 100 % (96 dpi).
Release builds of this worktree. While these runs happened, four other agents were
compiling on the same PC, so start-up times are higher and noisier than the earlier
figures (the bare window took 397 ms today against about 110 ms before). The runs alternate
the programs, so they share the same noise; compare the columns, not the absolute values.

| | Floor (bare Win32) | Slint 1.18, software | hyperpane | hyperpane, 500 lines |
|---|---|---|---|---|
| First paint, from outside (median of 11) | 397 ms | 558 ms | **387 ms** | 403 ms |
| … above the floor | — | +161 ms | −10 ms (noise: at the floor) | +6 ms |
| First frame on screen, in-process (median of 5) | — | 145–805 ms (`ready_ms`, two sessions) | **82 ms** | 262 ms (148–443, noisy) |
| Private memory after 2.5 s (median of 11) | 1.5 MB | 10.1 MB | **7.5 MB** | 9.2 MB |
| … above the floor | — | +8.6 MB | +6.0 MB | +7.7 MB |
| Working set after 2.5 s (median of 11) | 8.5 MB | 26.3 MB | **14.8 MB** | 16.2 MB |
| .exe size | 0.12 MB | 19.0 MB | **2.08 MB** | (same exe) |
| Typing: key event → damaged rect presented, in-process (median / p95 of 50 keys, median of 5 runs) | — | not measurable (no presented hook in Slint's software renderer) | **0.81 / 1.1 ms** | 1.25 / 1.5 ms |
| Slint: key event → totals updated (`keystroke_to_total`, 40 keys) | — | 1.43 / 1.72 ms (500 lines: 1.70 ms) | — | — |
| Slint: offscreen render of the frame after a keystroke (`--bench-render`) | — | 5.0 ms (earlier session 4.3; 500 lines: 6.2 ms) | — | — |
| Rendering of the damaged region per key | — | (whole frame, above) | 0.23 ms, 40,807 px | 0.43 ms, 23,836 px |
| Full repaint 1366×768 (layout + every pixel) | — | 4.5 ms (Slint offscreen full frame; earlier 3.4) | **3.3 ms** | 4.1 ms |
| Full repaint 1920×1080 | — | — | 4.1 ms | 5.5 ms |
| Full repaint 3840×2160 at 200 % | — | — | 15 ms | 14 ms |
| Bar chart, 392×210 (warm / first draw at that size) | — | — | 0.32 / 0.65 ms | |
| Same chart stretched over 3840×2160 at 200 % | — | — | 14 ms | |

Totals followed the field on every one of the 50 keystrokes in every run
(`total_followed: 50`). The PDF seam proof writes `chart.pdf` in 9.5 ms and draws the same
page as a 2× PNG in 7.1 ms.

Where hyperpane's start-up goes (in-process, sample job, median run): process start to
`main` 8 ms, widget tree built (fonts registered, PNG decoded and reduced, 22 rows) 13 ms,
then from `run`: window created +23 ms, first frame rendered into the DIB +11 ms (10 ms of
it drawing, glyph cache cold), `ShowWindow` +32 ms, first `WM_PAINT` presented +14 ms:
about 82 ms. Building the 525-row tree adds about 20 ms.

Where the 7.5 MB private memory goes: the back buffer, a DIB section the size of the
window (1366×768×4 = 4.2 MB), the parsed fonts and glyph cache, the widget arena; the rest
is the process baseline the floor also has (1.5 MB).

### How each number was measured

- **First paint, memory, working set** — `crates/hyperpane/scripts/compare.ps1`. It starts
  each program with `Start-Process`, polls the window every 2 ms and stops the clock when
  both pixels read from the screen are right: the totals bar #16181D at (96, h−48) and the
  white page at (300, 180) — the same test as `scripts/floor-compare.ps1` and
  `scripts/measure.ps1`. Then it waits 2.5 s and reads `PrivateMemorySize64` and
  `WorkingSet64`. Floor, Slint (`--bench`, `SLINT_BACKEND=winit-software`), hyperpane and
  hyperpane `--stress 500` alternate, 11 rounds; medians. Raw rows: `out/startup.csv`.
- **First frame, in-process** — `hyperpane-factura --bench` reads the process creation time
  (`GetProcessTimes`) when the first `WM_PAINT` has been `BitBlt`-ed and `GdiFlush`-ed.
  Slint's `ready_ms` is its own `--bench` field (process start to the app opened).
- **Typing** — hyperpane: after 3 s idle the example focuses the quantity field of the first
  partida and, every 40 ms, posts `WM_CHAR '7'` or `WM_KEYDOWN VK_BACK` to its own window
  (never through the OS input queue; the real keyboard and mouse are untouched), 50 keys.
  The clock starts just before `PostMessageW` and stops after the `BitBlt` + `GdiFlush`
  of the resulting `WM_PAINT`: queueing, `WM_CHAR` handling, the field edit, parsing the
  quantity, recomputing the line, chapter and totals, layout, rendering the damaged
  rectangles and presenting. Slint has no "frame presented" signal with its software
  renderer, so its row is its own `--bench` `keystroke_to_total` (key dispatched into
  Slint's event queue until the totals property changed, which includes 0.96 ms of
  InvoiceApp's own edit handler and PDF-preview refresh that the example does not do) plus,
  separately, its `--bench-render` offscreen frame after a keystroke. Raw lines:
  `out/ui-metrics.jsonl`, `out/ui-metrics-4k.jsonl`, `out/slint-metrics.jsonl`.
- **Full repaint, chart** — offscreen in the same `--bench` run: layout plus painting every
  pixel of the whole tree into a new pixmap at 1366×768, 1920×1080 (scale 1) and 3840×2160
  (scale 2), median of 14 (7 for 4K); the chart drawn 51 times into 392×210 (first draw
  reported apart) and 8 times stretched over 3840×2160.
- **.exe size** — the files in `target\release` (hyperpane built without the `pdf` feature;
  `strip = true`, thin LTO, as the workspace profile says).

### What was checked, and what was not

Checked: the window on screen (frameless, our title bar, no Windows caption, shadow kept;
see the capture above), the external pixel test, typing through the real message path
(`WM_CHAR`, `WM_KEYDOWN`) with the totals following every key, unit tests for layout,
damage, scrolling, Tab order, the field model (accents, selection, undo, cut and paste,
pre-edit) and shaping (11 tests, `cargo test -p hyperpane`).

Not checked here, because the real mouse and keyboard were not to be driven and this PC
has one 100 % monitor on Windows 10: hover and clicks by hand, Snap Layouts (Windows 11
only; `HTMAXBUTTON` is answered as in `titlebar.rs`), a real IME session (Japanese or
Chinese) and Spanish dead keys typed on a keyboard (the code path is `WM_CHAR` after
`TranslateMessage`, which composes them), the Windows clipboard (the unit test uses a
fake), and `WM_DPICHANGED` when moving between monitors. These need a manual pass.

## Line counts

Without tests (tests in brackets):

| Part | Lines |
|---|---|
| `canvas.rs` (drawing seam) | 295 (+22) |
| `skia.rs` (tiny-skia backend, glyph cache) | 400 |
| `pdf.rs` (krilla backend) | 138 |
| `text.rs` (fonts, shaping) | 118 (+33) |
| `theme.rs` | 50 |
| `widgets.rs` (tree, layout, damage, focus, input) | 1,087 (+60) |
| `textedit.rs` (field model) | 255 (+57) |
| `platform/mod.rs` + `platform/win32.rs` | 51 + 735 |
| `chart.rs`, `image.rs`, `lib.rs` | 69 + 46 + 28 |
| **Library** | **3,272 (+181 tests, 11 tests)** |
| `examples/factura.rs` (the screen and its bench) | 512 |
| `examples/chart_pdf.rs` | 119 |
| `scripts/compare.ps1` | 113 |

For scale: the Slint app's UI is 1,853 lines of `.slint` plus about 4,800 lines of Rust
around it (`crates/invoiceapp-app/src/app`).

## Where the CPU renderer stops being enough

Today's screens are far from it. A full 1366×768 repaint is 3.3 ms, 1080p 4.1 ms, and a
keystroke repaints only about 40,000 pixels (0.23 ms). On the F555L (Core i3/i5 of 2015,
roughly 2–2.5× slower per core than this i5-8600K) that is about 8 ms for a full frame and
under 1 ms per keystroke; the HD 5500 is not involved at all, which is the point.

The limit is large areas redrawn every frame:

- A full 4K frame at 200 % is 15 ms here, the same chart stretched over 4K 14 ms. That is
  a 60 Hz budget (16.7 ms) already spent on a simple picture, on a fast desktop CPU.
  On the F555L it would be 30–40 ms, so ~25–30 fps.
- Cost grows with covered pixels and anti-aliased edges, not with widget count. A
  diagram with thousands of shapes, gradients, blurs or shadows, animated full-screen at
  1080p and above (obra timelines that pan and zoom smoothly, animated quarterly charts),
  is where the CPU stops being enough, at 4K first and on the old laptop even at 1080p.
- Static charts, thumbnails and site photos are fine on the CPU: they are drawn once and
  then only their damaged parts are repainted.

How a GPU backend plugs in, without touching widgets:

1. **The canvas.** A new `Canvas` implementation records into the GPU renderer's scene:
   for vello, `fill_path`/`stroke_path` → `Scene::fill/stroke` with a kurbo path converted
   from our `Path`; `draw_text` → `draw_glyphs` with the same glyph ids and positions from
   our `TextRun` (the font bytes come from the registry); `draw_image` → a peniko image
   (the backend caches it in `Image::backend`, as tiny-skia does); `clip_rect` and
   `concat` → `push_layer` and transforms. The PDF backend already shows the trait is
   enough for a second, very different target.
2. **The platform.** `platform/win32.rs` swaps the DIB section for a DXGI flip-model swap
   chain on the same HWND (wgpu surface), and presents with the damaged rectangles
   (`Present1` dirty rects) instead of `BitBlt`. Damage tracking, layout and input stay.
3. **Mixed mode**, probably the right first step: keep the CPU for the whole window and give
   only a heavy `Kind::Paint` widget (a big diagram) its own GPU child surface, so the
   start-up and memory of the normal screens do not pay for a GPU device. GPUI's numbers
   on this PC (582 ms, ~104 MB) are roughly what a GPU device and its driver cost at start.
4. On Windows only, Direct2D is a lighter GPU option than vello/wgpu: part of the OS (no
   licence question, nothing to ship), hardware accelerated on the HD 5500, and it maps
   one-to-one to this `Canvas` (geometry, `DrawGlyphRun` with our glyph ids via
   DirectWrite font faces from the same bytes, bitmaps, layers).

## What's left for the full app

The test covers one screen and the hard core underneath (frameless window, text, editing,
IME, damage, DPI). InvoiceApp also needs:

- **Forms** (Mi empresa, cliente, datos de factura, setup): multi-line text fields with
  word wrap, labels and hints, validation messages, toggles, choices (a drop-down or
  segmented control), colour swatches, a locked/read-only style, scrolling forms.
- **Dialogs and overlays**: the picker (search + list), the confirm dialog, toasts, the
  search palette (Ctrl K); a layer above the screen with a scrim, a focus trap, Esc.
- **The PDF preview image**: the easiest part. `invoiceapp-document` already lays a page out
  as a display list (`Op::Rect/Text/Image`); a 40-line loop turns it into `Canvas` calls,
  exactly as `examples/chart_pdf.rs` does for the chart, so the screen preview and the PDF
  come from the same ops.
- **The line-editor grid**: editable cells per row (description, quantity, unit, price,
  cost), arrow/Tab/Enter navigation between cells, the composer with its suggestion list,
  F5–F8 add-as buttons, selection of rows, keeping the edited row in view. The field
  widget exists; the grid is its coordination plus virtualisation for very long documents.
- **Lists** for Obras, Presupuestos, Facturas, Clientes, Cobros, Gastos: column headers,
  chips, tones, keyboard selection, search field; virtualised rows past a few thousand.
- **Text**: wrapping, eliding with "…", selection by double/triple click, right-to-left
  is not needed.
- **Dark theme** (the `Theme` struct is the start), global shortcuts (Ctrl 1–8, F-keys,
  Ctrl+K), the Ctrl-held menu hints, tooltips if wanted.
- **Diagnostics**: `--bench`, `--self-test`, the walkthrough and the headless renders in
  `crates/invoiceapp-app/src/diagnostics` drive Slint's API; they move to this tree (simpler:
  the tree is plain data, and `skia::render_offscreen` already renders headless).
- **invoiceapp-setup** uses Slint too and would move with it.

### Accessibility with AccessKit (plan)

AccessKit (`accesskit` + `accesskit_windows`, MIT OR Apache-2.0) exposes a tree to UI
Automation (Narrator, NVDA, JAWS). The retained arena maps onto it directly:

1. Give `Node` an optional accessibility role and name (buttons: their label; fields: the
   label beside them). Each node id becomes an `accesskit::NodeId`.
2. After each layout, build or update the `TreeUpdate` for the changed nodes: role
   (`Button`, `TextInput`, `Label`, `List`, `ListItem`, `Group`, `Window`), bounds (the
   laid-out rect × scale), value and text selection for fields, focus = `Ui::focused`.
   The damage pass already knows which nodes changed.
3. In `platform/win32.rs`, create the `accesskit_windows::Adapter` for the HWND and answer
   `WM_GETOBJECT` through it; forward focus changes; handle action requests
   (`Click` → `UiEvent::Clicked`, `Focus`, `SetValue` and `ReplaceSelectedText` on fields,
   `ScrollIntoView` → `Ui::scroll_into_view`).
4. Text fields: publish `TextRun` children with character lengths and positions from our
   shaped runs, so screen readers can move by character and word and read the caret.
5. Test with Narrator and NVDA on each screen; add an "accessibility tree" dump to the
   self-test so regressions show up in CI.

Estimated 600–900 lines and 1.5–2 weeks including testing. Slint gives a basic version
of this today, so it is required before switching, not after.

## Effort to port all screens (honest estimate)

One experienced Rust developer, full time, with an AI pair:

| Work | Estimate |
|---|---|
| Toolkit gaps: multi-line text and wrapping, eliding, overlays/modal layer, choice/toggle/swatch widgets, scrolling polish, list virtualisation, shortcuts, dark theme | 4–6 weeks |
| Line-editor grid and composer with suggestions | 1.5–2 weeks |
| Porting the screens (Inicio, 6 lists, the forms, editor, recovery, splash, picker, confirm) and the Rust glue now talking to Slint globals | 4–5 weeks |
| PDF preview through `Canvas` | 2–3 days |
| AccessKit | 1.5–2 weeks |
| Diagnostics (bench, self-test, walkthrough, headless renders) and invoiceapp-setup | 1.5–2 weeks |
| IME testing (Japanese/Chinese IMEs, Spanish dead keys), multi-monitor DPI, Windows 11 Snap Layouts, the F555L, polish and bugs | 2–3 weeks |
| **Total** | **about 15–21 weeks, i.e. 3.5–5 months** |

The risky parts are not drawing (that is done and fast) but the long tail of text input
behaviour, focus rules, accessibility and the grid. 1,853 lines of declarative `.slint`
typically become 2–3× as many lines of Rust builder code.

## Recommendation

The measurements back the idea: on the same noisy PC hyperpane paints its first frame at
the floor (387 ms against 397 ms for a bare window, Slint 558 ms), uses 2.6 MB less
private memory and 11.5 MB less working set than Slint, ships a 2.1 MB exe instead of 19 MB,
and presents a keystroke with the totals updated in under 1 ms (1.25 ms with 500 lines),
where Slint's software renderer spends about 5 ms on the frame alone. All with permissive
licences and no attribution, and the same drawing code goes to PDF.

But the absolute gains are small for a user (tens of milliseconds, a few megabytes) and
the cost is large (3.5–5 months). So:

- **If the only problem is Slint's attribution**, the cheapest fix is Slint's paid
  licence, which removes it; worth pricing before committing months.
- **If the goal is also a light toolkit InvoiceApp and Lore own**, go ahead, staged:
  1. Port the hardest screen first — the document editor with the line grid, composer and
     PDF preview — plus AccessKit, behind a `--new-ui` flag in a branch (6–8 weeks).
     Go/no-go then, on the F555L, with the same script.
  2. Then the lists and forms (they reuse the editor's widgets), diagnostics and setup.
  3. Keep the CPU renderer as the default; add a GPU canvas only for a heavy diagram
     widget when one exists, in mixed mode, so normal screens never pay for a GPU device.

My recommendation is the staged port, with the go/no-go after the editor, because the
library already beats Slint on every measured axis and the remaining risk is concentrated
in work the first stage would surface.

## Publishing it as its own crate

The library is already app-neutral (no `invoiceapp-*` dependency, fonts and colours passed in,
OS code behind `platform`). Before publishing (for Lore and others):

- **Name and home**: a neutral crate name (not `hyperpane`), its own repository or a
  workspace path with `publish = true`; `license = "MIT OR Apache-2.0"` with both licence
  files; README, `repository`, `keywords`, `categories`.
- **Examples**: move the Factura example and its `invoiceapp-core` dev-dependency to InvoiceApp;
  ship neutral examples (a form, a list, the chart) with an OFL font in the repository.
- **API review for semver**: `Ui::nodes` and `Node` fields are public for the test; hide
  them behind accessors; builder methods instead of `Style` fields; `Result` errors
  instead of `expect`; document the `Canvas` contract (coordinates, clip semantics, what a
  backend must cache).
- **Platforms**: the crate compiles only on Windows today (`platform::App` uses the Win32
  `Ctx`); add a stub or `compile_error!` for others, `[package.metadata.docs.rs]` with
  the Windows target, and CI on Windows.
- **Fonts**: `register_font` takes `&'static [u8]` and keeps faces for the whole process;
  document it, or add an owned variant.
- **Hygiene**: MSRV (uses `LazyLock`/const-array `OnceLock`, Rust 1.80+), feature flags
  (`pdf`, later `gpu`, `accesskit`), `cargo deny` with a permissive-only licence list, a
  changelog, and the measurement script kept as a benchmark.
