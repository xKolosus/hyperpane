# How Hyperpane works

[← Wiki home](README.md)

## The parts

Every part has one job, and only `platform/` knows the operating system.

```mermaid
flowchart TB
    subgraph app["Your app"]
        Build["builds the tree once"]
        Handle["handles UiEvents"]
    end
    subgraph core["Hyperpane, platform-free"]
        Widgets["widgets.rs<br/>the retained tree: nodes, layout,<br/>damage, focus, Tab, overlays, input"]
        TextEdit["textedit.rs<br/>a field's text, caret, selection,<br/>pre-edit, undo"]
        Text["text.rs<br/>fonts, rustybuzz shaping"]
        Theme["theme.rs<br/>colours the library draws with"]
        Chart["chart.rs, image.rs<br/>charts, PNG, thumbnails"]
        Canvas{{"canvas.rs: the Canvas trait<br/>paths, rounded rects, text runs,<br/>images, clips, transforms"}}
    end
    subgraph backends["Backends of Canvas"]
        Skia["skia.rs: tiny-skia + glyph cache<br/>(the screen, on the CPU)"]
        Pdf["pdf.rs: krilla<br/>(PDF, feature 'pdf')"]
        GpuB["GPU canvas<br/>(planned)"]
    end
    subgraph os["platform/win32.rs"]
        Win["window, title bar, DPI,<br/>keyboard, mouse, IME, clipboard,<br/>DIB back buffer, BitBlt"]
    end
    Build --> Widgets
    Widgets --> Handle
    Widgets --> TextEdit
    Widgets --> Text
    Widgets --> Canvas
    Chart --> Canvas
    Theme --> Widgets
    Canvas --> Skia
    Canvas --> Pdf
    Canvas -.-> GpuB
    Win <--> Widgets
    Skia --> Win
```

| Part | Built on (all permissive) | Ours |
|---|---|---|
| Rasterising | tiny-skia (BSD-3) | the glyph cache, the damage loop |
| Shaping | rustybuzz (MIT), ttf-parser | caret mapping, the font registry |
| PDF | krilla (MIT/Apache) | the `Canvas` mapping |
| Windows | windows-sys (MIT/Apache) | everything in `platform/win32.rs` |
| Layout, widgets, input | none | `widgets.rs`, `textedit.rs` |

## The retained tree

An app builds its screen once, as a tree of nodes in one arena (`Ui::nodes`), and keeps their
ids. It changes nodes through `Ui` (`set_text`, `set_fill`, `set_visible`, `open`…), and
each change marks the node dirty. Nothing is rebuilt per frame.

```rust
let mut ui = Ui::new(Theme::neutral(font));
let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).gap(12.0));
let qty = ui.field(row, Field::new("1", font, 14.0, ink), Style::new().w(Len::Px(120.0)));
let total = ui.text(row, Label::new("0.00", font, 14.0, ink), Style::new());
// later, when the app's data changes:
ui.set_text(total, "17,028.18");
```

Node kinds: column, row, list (scrolls and clips), text, button, field, choice, toggle,
swatch, and paint (custom drawing through `Canvas`: charts, images, diagrams). Overlays
(dialogs, popups) are extra roots drawn above the window's tree.

## Layout

Rows and columns with three kinds of size per axis: `Px` (fixed), `Fill(weight)` (a share of
the free space) and `Auto` (the content's size), plus padding, gaps and alignment. It is a
small subset of flexbox, done in one pass down the tree: about 0.1 ms for the sample screen.
Layout runs before every paint, but only nodes whose rectangle changed, or that are dirty,
produce damage.

## Damage: repaint only what changed

```mermaid
flowchart LR
    A["A change<br/>(set_text, focus, hover,<br/>scroll, open a dialog)"] --> B["node.dirty = true"]
    B --> C["layout()<br/>compares every node's rect<br/>with the last one"]
    C --> D["damage: the old and new<br/>rectangles of changed nodes,<br/>grown by what they draw outside<br/>(focus rings, borders, shadows)"]
    D --> E["merge: neighbours and<br/>overlaps into few rectangles<br/>(at most 16)"]
    E --> F["paint each rectangle:<br/>background, then every node<br/>that intersects it, clipped"]
    F --> G["BitBlt only those<br/>rectangles to the window"]
```

A keystroke in the sample form damages about 20,000 pixels (the field, the line amount and
the totals) out of a million and renders them in 0.15 ms. A full 1366×768 repaint is 2.7 ms.

## One keystroke, start to finish

```mermaid
sequenceDiagram
    participant K as Keyboard
    participant W as Windows
    participant P as platform/win32
    participant U as Ui
    participant A as App
    participant S as tiny-skia
    K->>W: key '7'
    W->>P: WM_KEYDOWN, then WM_CHAR '7'
    P->>U: insert_text("7")
    U->>U: TextEdit inserts, reshapes the field's text
    U-->>P: [UiEvent::Changed(qty)]
    P->>A: event(Changed(qty))
    A->>U: set_text(line amount), set_text(total)
    P->>U: layout()
    U-->>P: damage: 3 small rectangles
    P->>S: paint those rectangles into the back buffer (DIB)
    P->>W: InvalidateRect
    W->>P: WM_PAINT
    P->>W: BitBlt the damaged pixels, GdiFlush
    Note over K,S: measured 0.57 ms from the posted key to pixels in the window with the cores awake, 2.05 ms on a quiet PC (round 5)
```

## Text

- **Fonts** are registered by the app (`register_font`) from bytes it embeds; the library has
  none of its own.
- **Shaping** is rustybuzz: ligatures, kerning, accents, any script it supports. A `TextRun`
  holds glyph ids and positions in logical pixels, so any backend can draw it.
- **Rasterising** on the CPU: each glyph's outline is filled once per font, size and
  quarter-pixel position, cached as a coverage mask, then blended. Text is the bulk of most
  frames, and the cache makes it cheap.
- **Editing** (`textedit.rs`): caret and selection on character boundaries, word moves,
  clipboard, undo in typing runs, and the IME pre-edit drawn inline at the caret.
- **Missing:** multi-line wrapping and font fallback (a character missing from the app's
  fonts shows as a box). Both are next.

## Input and focus

- The window turns Windows messages into `Ui` calls: `mouse_move`, `mouse_down`, `mouse_up`,
  `wheel`, `key`, `insert_text`, `set_preedit`. Tests make the same calls, so behaviour is
  tested without the real mouse or keyboard.
- Hit-testing walks the tree from the top overlay down; a modal overlay stops the pointer.
- Tab follows the tree order of focusable nodes in the top layer. Keyboard focus shows a
  ring; mouse focus does not.
- Keys go first to what owns them: an open popup or dialog (Esc, arrows), then a focused
  field's editing keys, a focused button's Enter and Space, then shortcuts
  (`Ui::add_shortcut`).

## The window

`platform/win32.rs` draws its own title bar but keeps Windows' behaviour: resize edges, the
DWM shadow, Snap Layouts on the maximise button (answered as `HTMAXBUTTON`), per-monitor
DPI with `WM_DPICHANGED`. The back buffer is a DIB section the size of the window: tiny-skia
draws into it directly, and presenting is a `BitBlt` of the damaged rectangles. There is no
GPU device and no driver load, which is why it starts like an empty window.

Other operating systems would supply the same few items (`run`, `Ctx`, clipboard, IME, DPI)
from `platform/`: AppKit with a CoreGraphics blit on macOS, a Wayland shared-memory buffer on
Linux. Nothing else changes: on Linux the rest already builds and passes the same tests, and its
pictures match the ones approved on Windows.

## Further reading

- [CPU and GPU](cpu-and-gpu.md): what happens when the CPU is not enough.
- [Widgets](../widgets.md): every widget's API.
- Source: `src/widgets.rs` (tree, layout, damage, input), `src/skia.rs` (CPU drawing),
  `src/platform/win32.rs` (the window).
