# Hyperpane compared with GPUI and Slint

[← Wiki home](README.md)

All three are Rust UI toolkits; they make different trade-offs. The numbers are from the same
PC and the same method ([`first-measurements.md`](../first-measurements.md)). The descriptions
of GPUI and Slint come from their public sources and docs as of late 2026; check them against
the versions you use.

## Three pipelines

### GPUI (Zed)

GPU first: every frame is drawn by the GPU.

```mermaid
flowchart LR
    V["Views (retained entities)<br/>render() each frame"] --> E["Element tree<br/>(rebuilt every frame)"]
    E --> L["Layout: Taffy<br/>(flexbox)"]
    L --> S["Scene: quads, shadows,<br/>paths, glyph sprites"]
    S --> R["GPU renderer<br/>Metal · Vulkan (Blade) · DirectX 11"]
    T["Text: the OS's text system<br/>(DirectWrite on Windows),<br/>glyphs in a GPU atlas"] --> S
    R --> Screen[(Screen)]
```

- **Model:** hybrid. Views and their state are retained; the element tree under them is
  rebuilt by `render()` whenever a view is notified. This is easy to write and reason about.
- **Drawing:** a whole frame becomes a scene of primitives, batched to the GPU. Any change
  redraws the window on the GPU, which is cheap there.
- **Windows:** first ran on the Vulkan backend shared with Linux; Zed then wrote a DirectX 11
  renderer so Windows needs no Vulkan.
- **Licence:** Apache-2.0.
- **Cost:** a GPU device and its driver from the first frame: InvoiceApp's GPUI prototype paints
  in 742 ms seen from outside and holds 100 MB on this PC (`scripts/compare.ps1`, ddb7483,
  11 rounds; 582 ms and about 104 MB by hand earlier). Our probe shows why: a D3D11 device alone is +201 ms and +54 MB here.

### Slint

Declarative: a `.slint` language compiled to Rust or C++, with a choice of renderers.

```mermaid
flowchart LR
    D[".slint markup<br/>(compiled to Rust/C++)"] --> I["Item tree (retained)<br/>with reactive property bindings"]
    I --> L["Layout from the language<br/>(bindings re-evaluate)"]
    L --> Ren{"Renderer"}
    Ren --> SW["software (CPU)<br/>partial rendering"]
    Ren --> FV["FemtoVG<br/>(OpenGL ES 2)"]
    Ren --> SK["Skia<br/>(GPU or CPU)"]
    SW --> W["winit / Qt / linuxkms backend"]
    FV --> W
    SK --> W
    W --> Screen[(Screen)]
```

- **Model:** retained items whose properties are bindings; change a property and what
  depends on it updates. A designer-friendly language, live preview, many platforms
  including microcontrollers.
- **Drawing:** picked at build time. InvoiceApp used the software renderer.
- **Licence:** GPLv3, a royalty-free licence for desktop apps with conditions (older READMEs
  list attribution among them), or a paid licence. InvoiceApp is moving away from Slint because of
  the attribution.
- **Cost on this PC (software renderer):** 417 ms to first paint seen from outside (558 by
  hand earlier), 10.3 MB private memory, a 19 MB exe, and about 5 ms to render the frame after a keystroke (its renderer has no
  "presented" signal to time key-to-screen exactly).

### Hyperpane

Retained, CPU first, GPU per layer.

```mermaid
flowchart LR
    B["The app builds the tree once<br/>(Rust builder API)"] --> U["Ui: retained arena<br/>changes mark nodes dirty"]
    U --> L["Layout: rows and columns<br/>(Px, Fill, Auto)"]
    L --> D["Damage: only changed<br/>rectangles, merged"]
    D --> C{{"Canvas"}}
    C --> SK["tiny-skia (CPU)<br/>into a DIB"]
    C -.-> G["GPU layer for a heavy node<br/>(planned)"]
    C --> P["krilla → PDF"]
    SK --> Bl["BitBlt the damage"]
    Bl --> Screen[(Screen)]
    G -.-> Screen
```

- **Model:** a retained tree the app changes through ids. Less declarative than either; no
  per-frame rebuild, no binding engine.
- **Drawing:** only damaged rectangles, on the CPU; GPU layers only for nodes that redraw
  large areas every frame ([the rule](cpu-and-gpu.md#the-rule-who-draws-what)).
- **Licence of its parts:** BSD-3, MIT, Apache-2.0 only. No attribution asked of apps.
  (Hyperpane's own licence is not chosen yet.)

## Side by side

| | GPUI | Slint (software) | Hyperpane |
|---|---|---|---|
| How you write UI | Rust, `render()` per view | `.slint` language + Rust/C++ | Rust builder calls, ids |
| Tree | Elements rebuilt per frame | Retained items, bindings | Retained arena |
| Layout | Taffy (flexbox, grid) | Slint's layouts | Rows/columns, Px/Fill/Auto |
| What is redrawn | The window, on the GPU | Changed regions (partial rendering) | Damaged rectangles only |
| GPU | Always | Optional (FemtoVG, Skia) | Only for heavy layers, created when needed |
| Text | OS text system, GPU atlas | Its own or Skia's | rustybuzz + our CPU glyph cache |
| PDF from the same drawing | No | No | Yes (`Canvas` → krilla) |
| Platforms | macOS, Linux, Windows | Desktop, mobile, web, embedded | Windows (others planned) |
| First paint, this PC, from outside (`scripts/compare.ps1`, ddb7483; a bare window: 352 ms) | 742 ms (InvoiceApp's prototype; 582 by hand) | 417 ms (558 by hand) | **367 ms; 99 ms in-process** |
| Private memory | 100 MB | 10.3 MB | **6.9 MB** |
| .exe | 15.3 MB (the prototype) | 19 MB | **3.5 MB** (2.0 without screen readers and GPU layers) |
| Licence | Apache-2.0 | GPLv3 / royalty-free with conditions / paid | parts permissive; own licence to choose |

## Where each one wins

- **GPUI** wins when the whole window changes all the time (an editor scrolling thousands of
  lines at 120 Hz) and a GPU is always there. It pays for that at start-up and in memory.
- **Slint** wins on reach (embedded to desktop), on its designer tooling and declarative
  language, and on maturity: years of widgets, accessibility and platform polish.
- **Hyperpane** wins on start-up, memory, binary size, keystroke latency, one drawing path for
  screen and PDF, and licence freedom. It is young: multi-line text, virtualised lists, font
  fallback, accessibility and other operating systems are still to come ([roadmap](../roadmap.md)).

## Sources

- Zed, [Windows progress report](https://zed.dev/blog/windows-progress-report) (the DirectX 11
  renderer); GPUI source, `crates/gpui` (Taffy layout, the scene, `platform/windows/directx_renderer.rs`).
- Slint's README and repository (renderers: software, FemtoVG, Skia; licence options).
- Our measurements: [`first-measurements.md`](../first-measurements.md), `out/bench.jsonl`,
  `out/gpu-cost.jsonl`.
