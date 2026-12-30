# Widgets on main: names and APIs

Kept current as widgets land, so branches (InvoiceApp's `stage1-editor`) merge them instead of
rebuilding them. All additions are additive; nothing existing changed its signature.

## Overlays and dialogs (629c6fb)

- `Ui::overlay(Overlay, Style) -> Id`: a hidden layer whose root is a column; add children
  to it as usual. `Ui::open(id)`, `Ui::close(id)`, `Ui::is_open(id)`, `Ui::top_overlay()`,
  `Ui::set_overlay(id, Overlay)`, `Ui::layer_of(node)`.
- `Overlay { place, modal, scrim, shadow, close_on_escape, close_on_outside,
  arrows_move_focus }`; `Overlay::dialog()` (centred, modal, scrim, Esc) and
  `Overlay::popup(anchor)` (below the anchor, Esc or a press outside, arrows).
- `Place::Center | Place::Below(Id) | Place::At(x, y)`.
- Opening focuses the layer's first focusable node; Tab is trapped in the top layer;
  closing gives the focus back.
- `UiEvent::Closed(id)` when a layer closes itself (Esc, press outside). A press outside
  arrives through `Ui::take_events()`, which the Win32 window already dispatches; tests
  that call `mouse_down` should collect it.

## Choice (drop-down) (629c6fb)

- `Choice::new(&["21 %", "10 %"], selected, font, size, color)`; colours `hover_fill`,
  `popup_fill`, `popup_border` are public fields.
- `Ui::choice(parent, Choice, Style) -> Id`, `Ui::choice_selected(id)`,
  `Ui::set_choice_selected(id, i)` (no event), `Ui::choice_ref(id)`.
- Click, Enter, Space or `Key::F4` open the popup; Up/Down/Home/End change the selection
  while closed. Picking an option sends `UiEvent::Changed(choice)`.
- `Kind::Choice` is a new variant: exhaustive matches on `Kind` need an arm.

## Keyboard shortcuts (cb7db09)

- `Ui::add_shortcut("Ctrl+S", ShortcutTarget::Click(button))`, `ShortcutTarget::Action(n)`
  sends `UiEvent::Action(n)`; `Ui::remove_shortcut`, `Ui::has_shortcut`, `Shortcut::parse`.
- New keys: `Key::Letter(char)`, `Key::Digit(u8)`, `Key::F(n)` (F4 stays `Key::F4`).
- **Breaking:** `Mods` gains `alt`; use `Mods::NONE`, `SHIFT`, `CTRL`, `CTRL_SHIFT`, `ALT`
  instead of struct literals.
- A focused field keeps its editing keys; a focused button, choice, toggle or swatch keeps
  Enter and Space. A `Click` shortcut fires only in the top layer, an `Action` only
  without a modal overlay. Alt+F4 stays with Windows unless bound.

## Dark theme (f89e163)

- `Theme::dark(font)`, `Theme::is_dark()`. `Theme`'s fields are unchanged.
- `Choice::hover_fill`, `popup_fill`, `popup_border` are now `Option<Color>`; `None` follows
  the theme.

## Toggle and swatch (8a3bba0)

- `Toggle::new(on)`, `Ui::toggle`, `toggle_on`, `set_toggle`; click, Space, Enter flip it:
  `Changed`.
- `Swatch::new(color, group, selected)`, `Ui::swatch`, `swatch_group`, `swatch_selected`,
  `select_swatch`; a group acts like radio buttons (arrows move and pick): `Changed`.
- New `Kind::Toggle`, `Kind::Swatch`; `Kind::List` gains `thumb`.

## Charts (bce9dc2)

- `chart::draw_lines(canvas, rect, &LineChart { series: vec![Series { .. }], .. }, &theme)`,
  `chart::draw_sparkline`.

## From InvoiceApp's stage-1 editor (merged 6ea5b9b)

- **Table** (`src/table.rs`): `table::Column::new(title, width, align)`, `Column::style()`,
  `table::header(ui, parent, &cols, row_style, font, size, color)`, and
  `table::step(key, mods, row, col, rows, cols_in_row) -> Option<Step>` for moving between
  cells with Tab, Enter and the arrows; `table::widest(&runs)`.
- **App sees keys first:** `App::key(ui, key, mods, ctx) -> bool` (return true to take it)
  runs before shortcuts; AltGr stays text, Alt+F4 stays with Windows. `App::text(ui, text,
  ctx)` gets typed text when no input has focus.
- **Posting input to your own window:** `Ctx::post_key_with(key, mods)`, `Ctx::post_text(s)`,
  `Ctx::hwnd()`. New key: `Key::Insert`.
- **Changing the tree:** `Ui::insert(parent, index, kind, style)`, `Ui::remove(id)`,
  `Ui::clear(parent)`, `Ui::move_child(parent, from, to)`, `Ui::index_in_parent(id)`,
  `Ui::live_nodes()`; removed slots are reused. `Ui::shrink()` gives back the node
  list's spare room (a `Vec` doubles as it grows: 0.36 MB unused at 2,563 nodes), keeping
  an eighth; the window calls it once the app has been still for a second, an app without
  a window may call it after building.
- **Styling and fields:** `Style::clickable()` (a row or column reports `Clicked`),
  `Field::placeholder(text, color)`, `Field::focus_ring` (a ring around the field from
  outside), `Ui::set_color`, `Ui::set_border`, `Ui::focused_input()`. Long labels are clipped
  to their box.
- **Choice:** Left and Right change it too; typing an option's first character picks it
  (`Choice::next_starting_with`).
- **Window:** `Options::maximized` (small screens open maximised). **Breaking:** `Options`
  struct literals need `maximized`.
- **Fix:** a field focused before its first layout no longer scrolls its text out of view.

## Virtual lists (135fb1d)

- `Ui::virtual_list(parent, count, row_h, make, bind, style)`: only visible rows have nodes
  (a pool). `make: RowMake = Rc<dyn Fn(&mut Ui, Id)>` builds a pooled row's children once;
  `bind: RowBind = Rc<dyn Fn(&mut Ui, Id, usize)>` fills it for item `index`, only when the
  row shows another item or after `refresh_virtual`.
- `set_virtual_count`, `refresh_virtual`, `virtual_selected`, `select_row` (scrolls to it),
  `scroll_to_row`, `virtual_rows` (pooled row ids and their items).
- Focusable: Up, Down, Page Up/Down, Home, End select (`Changed(list)`); Enter and a double
  click send `Submit(list)`; a click selects. Rows should not contain focusable widgets.
- Measured (ledger sample, `out/ledger.jsonl` rows 32-37): 143 nodes for a million rows;
  13.3 MB of private memory while scrolling and 10.0 MB left alone (the raster threads and
  their buffers given back); a scroll step 0.89 ms, Page Down 1.0 ms, a jump to the end
  1.1 ms.
- `damage::merge(rects, damage::MAX_RECTS)`: the window's merge, for headless tests.

## Multi-line text (6a230a7)

- `Paragraph::new(text, font, size, color)` with `.align()` and `.leading()`;
  `Ui::paragraph(parent, p, style)`; `Ui::set_text` updates it. It wraps to its width; in a
  column with an `Auto` height it is as tall as its lines at the width it gets (columns and
  rows holding it too; lists measure their content at their width).
- `Field::new(...).multiline()`: wraps; Enter inserts a line break (its own undo step),
  Ctrl+Enter sends `Submit`; Up/Down/Page Up/Page Down by visual line keeping the x; Home/End
  to the line's ends, Ctrl+Home/End to the text's; paste keeps line breaks; mouse and
  selection across lines; scrolls to its caret with a fixed height, grows with `Auto`.
- `text::wrap(font, size, text, width) -> Vec<WrappedLine>`, `text::line_of`.

## Window modes (a06e32b)

- `platform::run_mode(options, WindowMode, ui, bar, app)`; `run` is `WindowMode::Normal`.
- `WindowMode::Fullscreen` (borderless over its monitor) and `WindowMode::Kiosk(Kiosk {
  allow_close, keep_awake })` (fullscreen, on top, fixed; Alt+F4, the close button and the
  system menu ignored unless `allow_close`; display kept on). `Ctx::set_mode` switches while
  running; `Ctx::close` always closes. Windows' Assigned Access is what locks a device down.

## Font fallback (5a29439)

- Automatic: characters a run's font lacks are drawn from the app's fallbacks
  (`text::add_fallback(font)`) or Windows' own fonts by script (Segoe UI, Segoe UI Symbol,
  Microsoft YaHei, Yu Gothic, Malgun Gothic, Nirmala UI, Ebrima, Segoe UI Emoji), memory-mapped on first need
  (+0.58 MB private for CJK, 62 ms once). PDF output embeds the fallback fonts too.
- Emoji are drawn in one colour, the text's own.
- `Glyph` gains `font`; `text::register_font_face(bytes, index)` for .ttc collections.

## Motion (bca446e)

- `Ctx::animate(true)`: `App::frame(ui, t, dt, ctx)` once per display refresh (DwmFlush);
  idle again with `false`. `anim::Ease`, `anim::Tween`, `anim::mix`.
- `Canvas::fill_path_with` / `stroke_path_with` take `Fill::Solid`, `Fill::Linear`,
  `Fill::Radial`.

## Password fields (merged in dc6d503)

- `Field::new(text, …).password()`: draws a dot per character (`Field::mask`, `Option<char>`);
  the field keeps the real text (`field_text`), the caret and clicks map through the dots,
  and Ctrl C / Ctrl X do nothing. InvoiceApp's Ajustes → Correo uses it for the SMTP password
  and the Google client secret.

## Screen readers: AccessKit (133f80f, bd0f620, e47045d)

- On by default (feature `access`; `--no-default-features` builds without it). Narrator,
  NVDA, JAWS and any UI Automation client read the window and act on it; nothing to call.
- `Ui::set_name(id, "…")`, `Ui::name(id)`: what a screen reader announces. Needed for icon
  buttons, swatches (else their hex colour), virtual lists, choices and fields with no text
  just before them, and charts or pictures (a `custom` node is left out unless named).
  Otherwise names are derived: a button's label or icon, a field's or choice's or toggle's
  label from the first text in the nearest earlier sibling, then a field's placeholder.
- Roles: text and paragraph → Label, button → Button, field → TextInput /
  MultilineTextInput / PasswordInput (value and text runs are dots), choice → ComboBox
  (expanded while its popup is open; the popup a ListBox of options), toggle → Switch,
  swatch → RadioButton, list → ScrollView, virtual list → ListBox of its visible rows
  (position in set, selected), clickable row → Button, open dialog → Dialog (modal).
  Plain rows and columns are flattened.
- `Ui::set_live(id, Live::Polite | Live::Assertive)`: changes are announced. A live text
  announces its new text; a live row or column (a toast, the save state) is named by its
  texts, so a change in any of them is announced. `Live::Off` stops it.
- Current item: a virtual list's selected row is its active descendant, so moving the
  selection is announced. `Ui::set_controls(input, list)`: a field driving a list (a
  search over results, Ctrl K) announces the list's selected row while the field keeps the
  keyboard. `Ui::set_active_descendant(input, Some(row))` for pickers made of plain rows.
- A modal overlay with nothing focusable in it (a history panel), opened while the focus
  stays behind it, gets the focus in the tree, so it is announced. Popups leave it alone.
- Title-bar buttons are named in the system's language (en, es, ca, fr, de, it, pt, nl, ro,
  pl; English otherwise), picked by the window from Windows' UI language;
  `Ui::set_caption_names(CaptionNames { .. })` or `CaptionNames::for_language("es")` to
  choose. (Asked for by InvoiceApp, 2026-11-16.)
- Actions run as the matching click or key: Click, Focus, SetValue, ReplaceSelectedText,
  SetTextSelection, Expand, Collapse, ScrollIntoView; their events reach `App::event`.
- `hyperpane::access::{tree_update, apply, dump}` for tests: `dump(&ui, title)` is the tree
  as text; `tests/golden/*.access.txt` are approved like pictures.
- Cost (dev PC): first frame +4 ms, +0.1 MB private, exe +0.32 MB with no screen reader;
  once one listens, +2.9 MB and 0.02 ms per update to rebuild the tree of a normal screen
  (1.06 ms for 2,000 plain nodes).

## Ellipsis and password words

- Labels (text and button labels) too long for their box end with "…" by default, cut after
  whole characters with the space before the dots dropped. `Label::ellipsis(Ellipsis::Middle)`
  keeps both ends (paths, references); `Ellipsis::None` cuts at the edge as before.
  `Label::shown(width)` is the run as drawn; `Label::text()` stays the full text (screen
  readers read it). New: `widgets::Ellipsis`, `widgets::Shown`, `Label::ellipsis` (a pub
  field and a builder). The shortened run is cached per width and text.
- Password fields treat their whole text as one word: Ctrl+Left/Right go to the start or
  end, a double-click selects everything, Ctrl+Backspace/Delete clear to the start or end,
  so word lengths and spaces are not revealed. `TextEdit::one_word`, set by
  `Field::password()`.

## Text quality: hinting and sub-pixel text

- Platform-free, in `skia`: glyph outlines are hinted by skrifa's automatic hinter
  (vertical fitting only, as FreeType's light mode and DirectWrite's natural mode: baselines,
  x-height and horizontal stems on whole pixels; advances and layout unchanged), and drawn
  as grayscale or as sub-pixel (LCD) coverage per colour channel with FreeType's default
  LCD filter, blended channel by channel.
- `skia::TextRendering { hinting: Hinting::{None, Light}, subpixel: Subpixel::{None, Rgb,
  Bgr}, contrast, hint_max_px }`, `set_text_rendering`, `text_rendering`; a change clears
  the glyph cache. The default (light hinting, grayscale, contrast 0.25, hinting up to
  48 px) is fixed, so picture tests are the same on every machine.
- The platform only says what the screen wants: on Windows, ClearType on or off, the stripe
  order and the contrast from `SystemParametersInfo`, read on a thread while the window is
  created (the first query costs up to 90 ms), again on `WM_SETTINGCHANGE`; no sub-pixel
  over Remote Desktop. A macOS or Linux backend fills the same struct.
- Cost on the dev PC (interleaved runs): hinting none measurable; sub-pixel about +4 ms on
  the first render (each glyph drawn three times wider and filtered), nothing after (cached).
  exe +0.6 MB (skrifa, already used by the PDF feature).
- Not yet: sub-pixel text on a transparent layer (none exists yet; it will use grayscale).

## Renderer: clips, Direct2D resources, caps, refresh rate, policy estimates, cache keys

Measured on the dev PC with interleaved A/B runs of snapshot binaries at 03:33–03:35
(no compiler running; Docker idle in the background), `out/` rows and the scratch A/B files
quoted in the commits. Rows taken 02:10–02:37, while other sessions compiled, were dropped.

- **Clip without a full-target mask** (review R2): a path or image crossing the current clip
  is drawn into a transparent scratch the size of its clipped bounds and copied in, instead
  of through a tiny-skia mask the size of the whole target (1 MB at 1366x768, 8 MB at 4K,
  rebuilt on every clip change). Order form (`hyperpane-bench`, medians of 3 runs, item 1
  → item 2): the 392x210 chart 0.43 → 0.25 ms, the 4K chart at 200 % 15.4 → 8.3 ms, full
  repaints 3.17 → 2.37 ms at 1366x768, 4.27 → 3.17 at 1080p, 14.1 → 10.7 at 4K; idle
  private memory 7.24 → 7.33 MB (the scratch). No picture changed.
- **Direct2D resources outlive the frame** (review R5 tier 1): one solid brush recoloured
  with `SetColor`, the stroke style once per device, a gradient brush per stop list (moved
  per draw, a bounded cache), an image's bitmap kept in `Image::backend` per device next to
  the CPU's pixmap, and each layer's Direct2D target made once (again after
  `ResizeBuffers`). Resources are keyed by the device context and dropped with the device.
  Measured by `--gpu-selftest` (window-thread Direct2D milliseconds for the same two
  panels, `out/gpu-selftest.json`, load 4–34 %): 5.26 → 4.91 ms; the window's render with
  layers 5.54 → 5.29 ms. The per-primitive `FillRectangle`/`DrawLine` calls remain (review
  R5 tiers 2–3, not done).
- **Round caps everywhere** (review §4): `Canvas::stroke_path` and `Canvas::line` now use
  round caps on the CPU (they were butt), as Direct2D, gradient strokes and now the PDF
  backend do, so a node's picture does not change when it moves to a GPU layer. Pictures
  re-approved for the slightly longer line ends: listed in the commit.
- **The frame budget follows the display** (review §2): `platform::display_refresh_hz`
  reads the window's monitor mode (`EnumDisplaySettings`), else the compositor's rate
  (`DwmGetCompositionTimingInfo`), else 60; read again when the window moves to another
  monitor, on `WM_DISPLAYCHANGE` and `WM_DPICHANGED`. The layer policy's budget and
  `Ctx::frame_budget_ms()` / `Ctx::refresh_hz()` use it; `--bench-window` and
  `--gpu-selftest` record `refresh_hz`. The hard-coded 1000/60 is gone.
- **Demotion by cost works again** (review R6): a GPU node's CPU cost was frozen at
  promotion. Every `layers::ESTIMATE_EVERY` (60) drawn GPU frames, `Ui::estimate_gpu_costs`
  draws the node once on the CPU into a scratch bitmap of its size and records that; a
  frozen frame (drawn on the CPU under a dialog) counts too. A node that got cheaper comes
  back to the CPU within one window after the first estimate, one between the thresholds
  stays (`layers` tests). Cost: one CPU draw of the node a second while it is on the GPU.
- **Cached pictures are per paint node** (review bug 8): `Canvas::draw_cached` keys are
  scoped by the node's id (`Canvas::cache_scope`, called by the toolkit; a default no-op for
  other backends), so two panels using key 1 keep separate pictures, and a removed node's
  pictures go with it (`skia::forget_cache_scope`). No app change: keys stay app-chosen
  `u64`s. Test: `cached_pictures_are_per_node_and_go_with_the_node`.
- **The motion lab on the CPU alone** on the finished branch (`--gpu-selftest` at 06:47,
  load 15–34 %, before the device arrives): render 8.2 ms a frame at 58.7 fps, against
  17.2 ms and 29.9 fps before (`out/gpu-selftest.json`); with the two layers 5.3 ms and
  57.9 fps. The policy no longer promotes the lab's panels here (1.4–1.5 ms each), so the
  self-test asks for the GPU with `Render::Gpu` on two panels to keep checking the GPU path
  (all six checks pass). Headless `--bench` at the same time: the lab's frame 9.0 ms at
  1366x768, 12.5 ms at 1080p, 51 ms at 4K (200 %).
- **Order form** (`scripts/bench.ps1 -Runs 7` at 06:47, load 4 %): first frame 90.7 ms
  (92.3 before), idle private 7.31 MB (7.25), full repaints 2.33 / 3.05 / 10.3 ms at
  1366x768 / 1080p / 4K (2.92 / 3.88 / 12.4), the 392x210 chart 0.23 ms (0.30), the 4K
  chart 5.6 ms (13.7). The keystroke figures (render 0.68 ms, key to present 2.0 ms) read
  bimodal on this machine in the morning: an interleaved A/B of the item-2 snapshot against
  the finished build gave 0.20 and 0.68 ms for the same snapshot binary, so they are not
  the code's; the 00:30 baseline measured 0.17 and 0.62 ms.

## Renderer: CPU fast paths for solid rectangles and thin lines

- `SkiaCanvas::fill_rect` with an axis-aligned transform writes the pixels itself: whole
  rows of an opaque colour are plain stores, fractional edges get the same 8.8 fixed-point
  coverage tiny-skia's own rectangle fill gives them (unit-tested against it), so pictures
  did not change. No `Paint`, no pipeline per call.
- Straight strokes up to 2 device pixels wide (`Canvas::line`, and `stroke_path` on a path
  made only of `Move`/`Line` pairs: a flow field, a grid, tick marks) are drawn by an
  analytic line rasteriser straight into the pixels: 256 coverage levels instead of
  tiny-skia's 4 sub-scanlines, no stroker, no edge list. Each segment is blended on its own,
  so where two segments of one path cross, the ink adds up (tiny-skia merged them).
- Measured (`hyperpane-motion --bench`, dev PC, per panel at 1366x768, medians of 60;
  interleaved A/B of snapshot binaries on a quiet machine at 03:34, two runs each): flow
  field 4.67 → 1.58 ms, interference 5.20 → 1.52 ms; the whole lab's frame 16.9 → 9.5 ms
  at 1366x768, 21.4 → 13.3 ms at 1080p, 49.7 → 41.5 ms at 4K (200 %, where the 2.8 px
  segments are above the thin-line limit and only the rectangles gain).
- Pictures re-approved: `motion.png` (the flow field's segments: analytic coverage and
  per-segment blending) and `easing_out_back_peak.png` (two tracks whose 2 px line lands
  on fractional rows). Everything else, the partial-repaint checks and the Direct2D
  comparison are unchanged.

## GPU layers live in the window, phase 4 (feature `gpu`, on by default)

- On by default since the GPU DLLs are loaded on first use (`gpu/dll.rs`): with them in the
  import table a screen that never used the GPU started in 204 ms instead of 102; now 91.4
  vs 92.0 ms (`out/ab/gpu-feature-*.jsonl`). Build with `--no-default-features --features
  access` to leave GPU layers out.

- The window keeps a `gpu::Devices` and, once a frame after the CPU frame, gives every paint
  node the policy puts on the GPU a DirectComposition visual holding a composition swap
  chain (flip model, premultiplied, two buffers) the node's device size, offset to it and
  clipped to its visible part; the CPU draws only the node's background; Direct2D draws it
  when it changes; one commit a frame. A lost or released device drops every layer at once.
- `Ui::on_gpu`, `Ui::gpu_nodes`, `Ui::take_gpu_pending`, `Ui::paint_gpu(id, canvas)`;
  `Ctx::gpu_stats()` (device, adapter, layers with their device rectangles, presents,
  the window thread's GPU ms). The policy keeps a GPU node's last CPU cost
  (`Track::cpu_ms`) and falls back when the device is not ready.
- The Direct2D canvas draws lines, rectangles and rounded rectangles directly and reuses
  brushes within a frame (a geometry per line had made the GPU path no faster).
- `hyperpane-motion --gpu-selftest`: the flow field and interference panels promoted, each
  layer exactly on its panel; window-thread render 18.5 → 6.0–6.2 ms, plus 5.7 ms of
  Direct2D calls; **29 → 56–58 fps** (GTX 1070 Ti). `out/gpu-selftest.json`.

## Direct2D canvas, phase 3 of GPU layers (feature `gpu`)

- `gpu::d2d::D2dCanvas::new(&GpuDevice, base)`: a `Canvas` on the device's Direct2D
  context: path geometries (winding), strokes with round caps and miter joins, linear and
  radial gradients, axis-aligned clips with save/restore, images, and text through
  DirectWrite font faces made from our font bytes (fallback fonts included), placed glyph
  by glyph where our shaping put them, grayscale.
- `gpu::d2d::render_offscreen(&dev, &mut ui, w, h, scale) -> (ms, rgba)` draws a whole `Ui`
  and reads it back. `tests/gpu.rs` compares the order form, the car dashboard and the
  patient monitor with the CPU's pictures on WARP: 1.32 %, 0.13 % and 0.47 % of pixels
  differ by more than 48 (letter edges: DirectWrite's anti-aliasing); diffs in `target/gpu/`.
- Not yet: `draw_cached` draws directly on Direct2D (no bitmap cache), brushes and
  geometries are made per call (to cache in phase 4), timings on real hardware.

## GPU device manager, phase 2 of GPU layers

- `hyperpane::gpu::Devices<B: Backend>`: `want(bool, now)`, `poll(now)` once a frame,
  `state` (a `layers::Device`), `device()`, `info: Option<AdapterInfo>` (name, vendor,
  budget, creation ms), `refusal`, `fits(w, h)` (two buffers within half the budget),
  `turn_off()`. The device is made on a worker thread when first wanted, refused for
  software adapters and remote sessions, released after 10 s unwanted; a lost device drops
  the layers to the CPU at once, one retry after 2 s, a second loss turns the GPU off.
- Feature `gpu` (off by default): `gpu::d3d11::D3d11Backend { warp, allow_software }` and
  `GpuDevice` (D3D11 device and context, adapter, Direct2D factory, device and context),
  with the `windows` crate (MIT/Apache, already used by AccessKit).
- Measured: hardware D3D11 + Direct2D 180-213 ms on the worker (GTX 1070 Ti, 7.3 GB
  budget); WARP about 380 ms. Tests: the state machine with a fake backend (made when
  wanted, idle release, refusal, loss and retry, budget) and real WARP and hardware devices.

## Layer policy, phase 1 of GPU layers (`docs/gpu-layers.md`)

- `hyperpane::layers`: `Render::{Auto, Cpu, Gpu}`, `LayerState::{Cpu, Wanting, Gpu, Frozen}`,
  `Device`, `Track`, `decide(track, hint, context)`, the constants (60-frame window, drawn on
  40, promote over a quarter of the frame budget for a sustained second, demote under a
  tenth or after 2 s still, release the device after 10 s).
- `Ui`: every paint node is timed while it draws; `Ui::end_frame()` (the window and
  `skia::repaint_damage` call it) records the frame and runs the policy;
  `Ui::set_render(id, Render)`, `Ui::set_layer_context(budget_ms, device)`,
  `Ui::layer_report() -> Vec<LayerInfo>`.
- First verdicts (dev PC, `--bench`): the motion lab's flow field (5.9 ms) and interference
  (5.6 ms) would move to the GPU at 1366x768 and 1080p, four of its six panels at 4K; the
  car's cached gauges (0.8-1.7 ms) and every trading panel stay on the CPU.
- Not yet: nothing draws on a GPU (phases 2 to 4); history advances per drawn frame, so the
  window will feed wall-clock time for the 2 s and 10 s waits when GPU layers exist.

## System accessibility settings (EN 301 549 / WCAG 2.1 AA work, asked for by InvoiceApp)

- `platform::SystemSettings { high_contrast: Option<SystemColors>, text_scale, animations }`,
  `platform::system_settings()` (read it when building a screen), `Ctx::system()`, and
  `App::system_changed(ui, &settings, ctx)`, called once before the first frame and on every
  change (`WM_SETTINGCHANGE`, `WM_THEMECHANGED`, `WM_SYSCOLORCHANGE`). Windows sources:
  `SPI_GETHIGHCONTRAST` + `GetSysColor` (window, window text, highlight, highlight text,
  button face and text, gray text, hot light), the registry's `TextScaleFactor` (Settings,
  Accessibility, Text size; 100 to 225 %), `SPI_GETCLIENTAREAANIMATION`.
- **Hand cursor:** `Ui::hand_cursor = true` shows the hand over buttons, choices, toggles, clickable nodes and list
  rows. Off by default, as Windows' own programs keep the arrow.
- **Splitter:** `ui.splitter(parent, Split::Vertical, line_colour)` between two panes of a row (`Horizontal` in a
  column). The app gets `Dragged { id, by }` (from where it was grabbed), `DragEnded(id)` to save the size, and
  `Clicked(id)` on a double click or Enter to put the default back. It sets the pane's `style.w` or `style.h` itself, so the
  limits are the app's. Keyboard: Tab to it, arrow keys 8 px, 32 with Shift; Esc undoes a drag.
  If a resize costs more than a millisecond (wrapped text), note `by`, call `ctx.animate(true)` and set the size in
  `App::frame`: a mouse sends up to a thousand moves a second, and the window does not paint while moves are waiting.
- **High contrast:** `hyperpane::SystemColors` (with `high_contrast_black()` and
  `high_contrast_white()` for tests), `Theme::system_contrast(&colors, font)`; the window
  sets `Ui::set_high_contrast(true)`: focus rings show for mouse focus too, every control
  without a border gets a 1 px ink outline, toggles draw in system colours. The settings
  sample maps its palette (`screen::contrast`) and rebuilds.
- **Text size:** `text::set_text_scale(f)` / `text_scale()` (thread-wide; `shape`,
  `Font::line_height` and `Font::ascent` apply it; `line_height_exact` for an already
  scaled run), `Ui::text_scale_changed()` reshapes everything; the window does both.
  `Auto` heights grow with the text; fixed `Px` heights do not, so use `Auto` with padding
  for rows and controls (the settings sample now does). Tests: set the scale, call
  `text_scale_changed`, render at any `render_offscreen` scale.
- **Per-monitor DPI v2** was already in place (`WM_DPICHANGED`: new scale, glyph cache
  cleared, new buffer, the window resized to the suggested rectangle).
- **Current item with nothing focused:** `ui.set_active_descendant(ui.root, Some(line))`;
  the window announces that line while no widget has focus. Rows used as a current item
  (or live) stay in the tree, named by their texts.
- **Repeated announcements:** `ui.announce(id)` says a live node again even with the same
  text (it becomes live, polite, if it was not).
- `Ui::keep_system_from(&old)`: for apps that rebuild into a fresh `Ui`, keeps the
  high-contrast flag and the title-bar names the window applied (a rebuilt settings page
  went back to English caption names before this).
- Follow-ups from InvoiceApp (2026-11-16): `Ui::set_selection_ink(Option<Color>)` (the window
  sets the system's highlight text in high contrast): selected text in fields, the chosen
  drop-down option and labels in selected rows are drawn in it, not white on cyan (≈1.5:1);
  clickable rows are outlined in high contrast only while hovered, `Ui::set_outline(id,
  bool)` overrides per node; a drop-down's text ends with "…" in a fixed width; the title
  bar's drag area follows its laid-out height (the buttons' bottom), and
  `Ctx::set_title_bar_height(h)`, `Ctx::set_size(w, h)` (logical) change it and the
  window.
- Second round from InvoiceApp (2026-11-17):
  - **Language:** `Ui::set_language(Some("es-ES"))` (BCP 47) puts the app's language on the
    window; `Ui::set_node_language(id, Some("en-GB"))` marks a node in another one. UI
    Automation's Culture property carries it, so readers pick the right voice.
  - **Tables:** `Ui::set_columns(list, &header_ids)` shows a virtual list as a table: the
    list becomes `Grid` with row and column counts, rows `Row` (index, position in set,
    selected) named "Number: F-1, Date: …", each row's children `GridCell` (row and column
    index), and the header nodes `ColumnHeader` (clickable when they are buttons or
    clickable rows: a sort header). Clicking or focusing a cell acts on its row. An empty
    slice makes it a plain list again. The ledger sample uses it. AccessKit's Windows
    adapter has no Grid/Table pattern yet, so on Windows the row names carry the headers.
  - **Text cursor thickness:** `SystemSettings::caret_width` (device pixels, from
    `SPI_GETCARETWIDTH`); the window sets `Ui::set_caret_width(px / scale)` on start, on
    a change and on a DPI change, and fields draw the caret that wide. Carets now start
    on a whole pixel: a 1 px caret was drawn at x − 0.5, two half-grey columns.
  - **App mode:** `SystemSettings::dark_apps` (registry `AppsUseLightTheme` = 0); a change
    sends `WM_SETTINGCHANGE` ("ImmersiveColorSet"), so `App::system_changed` gets it. The
    palette stays the app's choice.
  - System font preference: not done (Windows has no single setting for it; apps pick).

## Type-ahead in virtual lists

- `Ui::set_row_text(list, Rc::new(|i| text_of(i)))` (`widgets::RowText`): typing in a
  focused virtual list selects the next item whose text starts with the letters typed within
  `widgets::TYPE_AHEAD_S` (1 s) of each other, case-insensitive, as Windows' lists do: one
  letter again and again cycles through the items starting with it; a longer prefix keeps
  the selected item while it still matches ("car", then "t": Carol, then Carter); a space
  counts only inside a search. Sends `UiEvent::Changed(list)` like the arrow keys.
- `Ui::focused_takes_text()`: the window gives typed text to the focused list then, instead
  of `App::text`. Lists without item texts behave as before. The mail sample uses it.

## Cached pictures: `Canvas::draw_cached`

- `c.draw_cached(key, rect, &|c, r| draw_face(c, r))` inside a custom node: the screen
  backend draws the picture once into a bitmap at the exact device size, position and
  scale, keeps it under `key`, and copies it (clipped to the repaint) on later frames; PDF
  just draws it. Change `key` when the picture changes. Text in a cached picture is
  grayscale (sub-pixel needs the background). `skia::clear_layer_cache`,
  `skia::layer_cache_size`.
- **Breaking for `Canvas` implementors:** a required `fn as_dyn(&mut self) -> &mut dyn
  Canvas { self }`. (No implementor outside Hyperpane today.)
- The car dashboard's gauge faces: 7.0 to 1.8 ms a frame at 1366x768, 15.8 to 5.3 ms at
  1920x1080. The same plumbing will hold GPU layers.

## Selecting text outside fields

- `Ui::select_area(list)` and `Ui::set_selectable(paragraph)`: a drag selects across every paragraph inside, a double
  click takes the word, a triple click the line, Shift+click extends, Ctrl+C copies. A focused field with a selection of
  its own keeps Ctrl+C; one without does not get in the way. A press on a field clears the selection, one on a button
  does not (a "Copy" in a menu can still use `Ui::selected_text`).
- Text a `custom` node draws takes part through `Ui::set_selectable_text` and the trait `select::SelectText`: its text,
  the byte at a point and the rectangles of a range. `Ui::set_copied_as` says how a text is copied among others: what
  goes before it ("- ") and between it and the next.
- `UiEvent::Selection` comes when the button goes down and up. While `Ui::selecting_text`, run the frame clock and call
  `Ui::scroll_selection(dt)` in `App::frame`: the list scrolls while the pointer is held past its edge.
- A `SelectText` that answers `link_at` has links: the pointer is a hand over them, `UiEvent::LinkHovered` comes when
  the one under it changes and `UiEvent::LinkClicked` on a click, and `Ui::hovered_link` says where it leads. A drag that
  begins on a link selects its text and does not click it. Where a link may lead is for the app to check.
- The selection belongs to nodes. An app that rebuilds them keeps `Ui::text_selection` in its own terms and puts it back
  with `Ui::select_text`, which also works in the middle of a drag.

## Next on main

GPU layers for the heaviest panels. The editable grid stays on
`stage1-editor`.
