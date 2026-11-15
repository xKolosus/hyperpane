# Demos and limits: how far Hyperpane goes

[← Wiki home](README.md)

Two kinds of proof. **Demos** are small, neutral apps with very different UIs: each one
exercises something the others do not. **Limits** push one thing at a time (rows, nodes,
text, points, pixels) until Hyperpane misses its budget, so we know where it stops and what to
improve. All of them are single native exes with nothing to install: they load only Windows'
own DLLs (checked from their import tables).

## Demos

| | Demo | The UI | What it proves | Status |
|---|---|---|---|---|
| 1 | **Order form** (`hyperpane-bench`) | form, line list, totals, dialog, drop-down | fields, live totals, key-to-screen | ✅ |
| 2 | **Settings** (`hyperpane-settings`) | every control on one page, light/dark | toggles, swatches, theme switch | ✅ |
| 3 | **Live dashboard** (`hyperpane-dashboard`) | KPI tiles, line/bar charts, sparklines at 30 Hz | continuous redraws on the CPU | ✅ |
| 4 | **Ledger** | 100,000–1,000,000 invoices, sort, filter as you type | list virtualisation, memory flat with rows | next |
| 5 | **Mail** | three panes: folders, message list, reading pane, compose dialog | multi-line wrapped text, splitters, a multi-line field | planned |
| 6 | **Reader** | a long document with headings, search highlighting, CJK and Greek | wrapping 1 MB of text, font fallback, selection across lines | planned |
| 7 | **Kanban** | columns of cards, drag and drop between them | dragging, drop targets, animated reflow | planned |
| 8 | **Schedule** | a Gantt timeline of a building project, zoom and pan | horizontal scrolling, a custom-drawn time axis, InvoiceApp-relevant | planned |
| 9 | **Node editor** | thousands of boxes and wires, pan, zoom, select | diagrams, hit-testing on shapes, the first GPU-layer candidate | planned |
| 10 | **Photo gallery** | a grid of 2,000 thumbnails and a lightbox | image decoding off the UI thread, memory per image | planned |
| 11 | **Log viewer** | a log tailing at 1,000 lines a second, monospace, filter | throughput, virtualisation under constant appends | planned |
| 12 | **Spreadsheet** | 100 columns × 10,000 editable cells | the table and cell navigation at scale | planned |
| 13 | **Media player** | a video tile, an animated progress bar, a waveform | Media Foundation, the frame clock | planned |
| 14 | **Particles** | thousands of moving sprites | where the CPU stops and a GPU layer must take over | planned |

Every demo gets the same checks: approved pictures in light and dark, behaviour tests for its
input, the partial-repaint test over its updates, and its own numbers in a benchmark.

## Limits: one axis at a time

`hyperpane-limits` (to build) raises N on one axis until the budget breaks, and writes the
largest N that passed to JSON. Run it on the dev PC and the F555L; the wiki gets a chart per
axis.

| Axis | What grows | Budget it must keep | Why it matters |
|---|---|---|---|
| Rows | rows in a virtual list | scrolling a page ≤ 4 ms; memory flat | Facturas, Clientes, logs |
| Nodes | nodes in a plain tree | layout + full repaint ≤ 16.7 ms at 1080p | big forms, dense screens |
| Start-up | nodes built before the first frame | first frame ≤ 100 ms | screens that open full |
| Text | wrapped paragraphs | reflow + repaint on resize ≤ 16.7 ms | documents, mail bodies |
| Glyphs | distinct glyphs drawn (CJK) | first draw ≤ 16.7 ms; cache memory | Asian text, large sizes |
| Chart points | points per line chart | redraw ≤ 4 ms | dense charts, the GPU rule |
| Animated nodes | nodes moving every frame | ≤ 16.7 ms at 60 Hz | animation, the GPU rule |
| Pixels | window size up to 8K | full repaint ≤ 16.7 ms | 4K monitors, the F555L at 1080p |
| Keystrokes | keys per second into a field | every key on screen, no backlog | fast typists, scanners |

The **Rows** and **Nodes** axes come first, with the ledger demo.
