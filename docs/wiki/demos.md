# Demos and limits: how far Hyperpane goes

[← Wiki home](README.md)

Two kinds of proof. **Demos** are small, neutral apps with very different UIs: each one
exercises something the others do not. **Limits** push one thing at a time (rows, nodes,
text, points, pixels) until Hyperpane misses its budget, so we know where it stops and what to
improve. All of them are single native exes with nothing to install: they load only Windows'
own DLLs (checked from their import tables).

## Demos

The first four are business screens (InvoiceApp's world): the same fonts, sizes and structure.
They prove the basics, not the range. The rest come from other sectors, each with its own
**visual language** (type scale, density, colour, motion) and its own **technical demand**.

### Done

| Demo | Sector | What it proves |
|---|---|---|
| Order form (`hyperpane-bench`) | business | fields, live totals, a keystroke on screen in 0.6 ms |
| Settings (`hyperpane-settings`) | any app | every control, light and dark |
| Live dashboard (`hyperpane-dashboard`) | operations | charts redrawn 30 times a second |
| Ledger (`hyperpane-ledger`) | accounting | a million rows in 143 nodes |
| Patient monitor (`hyperpane-monitor`) | healthcare | a 60 Hz sweep repainting a sliver; kiosk mode |
| Mail (`hyperpane-mail`) | office | three panes, wrapped text, multi-line reply |
| Motion lab (`hyperpane-motion`) | data visualisation | six animated panels: where the CPU stops (29 fps); with GPU layers (feature `gpu`) its two heaviest panels move to Direct2D on their own: 56–58 fps |
| Car dashboard (`hyperpane-car`) | automotive | two gauges on springs at 60 Hz: 1.8 ms a frame at 1366x768, 5.3 ms at 1080p, thanks to cached faces |
| Trading terminal (`hyperpane-trading`) | finance | 400 price updates a second, flashing cells, a live book and tape: 2.2 ms a frame at 1366x768, 2.7–3.0 ms at 1080p, the chart repainting only its last candle and price-line strips |

### On a phone

Six small Android apps in `examples/phone`, each packaged with its own name and icon
(`android/demos.sh`). `tests/android_e2e.rs` uses each of them on a device. On the Android
emulator each holds 45 to 53 MB, and the weather app takes no processor time while it is still.

| Demo | What it proves |
|---|---|
| Tasks | ticking and adding, saved when the app is left |
| Chat | bubbles that wrap, a field that stands on the keyboard, words being composed |
| Weather | leaving with Back and coming back; text at twice the size |
| Calculator | large keys in a grid |
| Contacts | a long list that goes on after a flick, a page for one person |
| Settings | switches, a drop-down, a dialog that Back closes |

### Other sectors, other looks

| Demo | Sector | Visual language | Technical demand |
|---|---|---|---|
| **Patient monitor** | healthcare | black, huge coloured numerals, sweeping waveforms, flashing alarms | real-time drawing at 60 Hz, repainting only a sweep strip |
| **Smart thermostat** | home / IoT | one big circular dial, soft gradients, very large type | circular sliders, drag on a ring |
| **Restaurant kiosk** | retail | photo tiles, big buttons, a cart, colourful | image grids, touch-sized targets, a checkout flow |
| **Code editor** | developer tools | monospace, syntax colours, line numbers, minimap | very long text, many styled runs per line |
| **Music player** | media | album art, large titles, a waveform scrubber, blurred backdrop | images, blur, Media Foundation audio |
| **Weather** | consumer | large type, sky gradients, icons, hourly strip | gradients, vector icons, horizontal scrolling |
| **Kids' drawing app** | education | bright colours, chunky rounded buttons, a canvas | freehand ink, undo, saving a PNG |
| **SCADA panel** | industry | tanks, pipes and valves as a diagram, live levels | diagrams, hit-testing on shapes, alarms |
| **Map / logistics** | transport | a vector map, routes, pins, pan and zoom | thousands of paths, the first GPU-layer candidate |
| **Chat** | consumer messaging | bubbles, avatars, a composer at the bottom | variable-height rows, multi-line input |
| **Mail** | office | three panes, a reading pane | multi-line wrapped text, splitters |
| **Kanban** | project tools | cards in columns | drag and drop, animated reflow |

Every demo gets the same checks: approved pictures (light and dark where it applies),
behaviour tests for its input, the partial-repaint test over its updates, and its own numbers.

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
