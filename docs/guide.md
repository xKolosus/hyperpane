# Building an app with Hyperpane

A practical guide: how to put Hyperpane in your project, build screens, handle input, draw
your own things, test them without a window and ship one small exe. Every code block here is
compiled: the app is [`examples/hello.rs`](../examples/hello.rs) and the snippets are in
[`tests/guide.rs`](../tests/guide.rs). For how Hyperpane works inside, read the
[wiki](wiki/README.md); for every widget's API, [`widgets.md`](widgets.md).

**Contents:** [Is it the right tool?](#is-it-the-right-tool) ·
[Set up](#set-up) · [Your first window](#your-first-window) · [Layout](#layout) ·
[Widgets](#widgets) · [Events](#events-and-the-app-trait) ·
[Changing the screen](#changing-the-screen) · [Dialogs and popups](#dialogs-and-popups) ·
[Keyboard](#keyboard) · [Long lists](#long-lists) · [Your own drawing](#your-own-drawing) ·
[Charts](#charts) · [Animation](#animation) · [Themes](#themes) ·
[Window modes and kiosks](#window-modes-and-kiosks) · [Screen readers](#screen-readers) ·
[PDF](#pdf-from-the-same-drawing) ·
[Testing](#testing-your-screens) · [Measuring](#measuring) · [Shipping](#shipping) ·
[Limits and pitfalls](#limits-and-pitfalls-today) · [Where to copy from](#where-to-copy-from)

## Is it the right tool?

Choose Hyperpane when the app must **open instantly, stay small and feel immediate**: business
apps, forms, tables, dashboards, monitors, kiosks, tools that live all day on modest
laptops. On the dev PC (i5-8600K) a Hyperpane window shows its first frame in 86 ms, runs in
about 7 MB, ships as a 1.4–2 MB exe with no runtime to install, and puts a keystroke on
screen in 0.6 ms. The same drawing code writes PDF.

Not yet, if you need: **macOS, Linux or iOS** (windows on Windows, and apps on Android, today), **rich text editing** (styled runs, bidirectional text), or a whole window that
redraws every frame at 4K (GPU layers move the heaviest views to the GPU one by one, while a GPU toolkit draws everything there). The
[limits](#limits-and-pitfalls-today) section lists the rest.

## Set up

Hyperpane is not on crates.io; depend on it by git commit:

```toml
[dependencies]
hyperpane = { git = "https://github.com/xKolosus/hyperpane", rev = "<commit>" }
# With PDF output:
# hyperpane = { git = "https://github.com/xKolosus/hyperpane", rev = "<commit>", features = ["pdf"] }
```

Only committed states reach your app; bump `rev` to take a new one. Then:

```powershell
cargo run --release
```

Build in release: debug builds of tiny-skia and rustybuzz are many times slower and say
nothing about real speed. Copy Hyperpane's release profile and its `.cargo/config.toml` (the
static C runtime) into your app; see [Shipping](#shipping).

## Your first window

The whole app is [`examples/hello.rs`](../examples/hello.rs): a to-do list with a title
bar, a field, an Add button, a growing list, a toggle and a count. Run it with
`cargo run --release --example hyperpane-hello`. The shape of every Hyperpane app is the same:

1. **Register a font.** Hyperpane draws only with fonts you give it.
2. **Build the tree once** into a `Ui`, and keep the ids you will read or change later.
3. **Implement `App`**: Hyperpane calls it with events; you change the tree through `Ui`.
4. **Run** the window: `platform::run(options, ui, title_bar, app)`.

```rust
fn main() {
    let font = register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).expect("font");
    let (ui, ids) = build(font);
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Todo { ids, font, items: 0 };
    let opts = Options { title: "To do".into(), width: 520.0, height: 640.0, min_width: 360.0, min_height: 400.0, maximized: false };
    std::process::exit(platform::run(opts, ui, bar, Box::new(app)));
}
```

### Fonts

`text::register_font(bytes)` takes `&'static [u8]`: bundle a font with `include_bytes!`
(the samples use the OFL fonts in `assets/fonts`), or read one at run time and leak it once:

```rust
let bytes: &'static [u8] = Vec::leak(std::fs::read(r"C:\Windows\Fonts\segoeui.ttf")?);
let font = register_font(bytes).expect("font");
```

Register each weight you use (regular, medium, semibold) as its own `Font`; a `Font` is a
small copyable handle. Characters a font lacks (Chinese, Arabic, symbols, emoji in one colour) are drawn from
Windows' own fonts by script, mapped on first need; `text::add_fallback(font)` puts your
own fallbacks first. For `.ttc` collections use `text::register_font_face(bytes, index)`.

### The title bar

Hyperpane windows draw their own title bar. It is ordinary widgets: a row with your title and
three caption buttons. You tell the window which buttons they are (`TitleBar`), and it makes
them minimise, maximise (with Windows 11 Snap Layouts on hover) and close, and makes the
rest of the row drag the window:

```rust
let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center));
ui.text(bar, Label::new("To do", font, 13.0, MUTED), Style::new().w(Len::Fill(1.0)));
let caption = |icon| Button { label: Label::new("", font, 12.0, INK), icon: Some(icon), hover_fill: HOVER, press_fill: LINE, hover_ink: None, focusable: false };
let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));
```

## Layout

A screen is a tree of **rows** (children left to right) and **columns** (top to bottom).
`ui.root` is a column the size of the window. Each node gets a `Style`:

| Style call | What it does |
|---|---|
| `.w(len)`, `.h(len)`, `.size(w, h)` | Width and height: `Len::Px(n)` fixed, `Len::Fill(weight)` a share of the free space along the parent's axis (all of it across), `Len::Auto` the content's size (the default). |
| `.pad(l, t, r, b)`, `.pad_all(n)` | Padding inside the node. |
| `.gap(n)` | Space between children. |
| `.cross(Align)` | Where children sit across the axis (in a row: `Start` top, `Center`, `End` bottom). |
| `.main(Align)` | Where children sit along the axis when nothing fills (`End` right-aligns a row of buttons). |
| `.fill(color)`, `.radius(r)`, `.border(w, color)` | Background, rounded corners, border. |
| `.clickable()` | A row or column reports `Clicked` like a button, without taking the keyboard (table rows). |

All sizes are **logical pixels**; the window scales them to the monitor's DPI (100 % to
200 % and above, per monitor). Three patterns cover most screens:

```rust
// A form row: label on the left, control on the right.
let r = ui.row(section, Style::new().w(Len::Fill(1.0)).h(Len::Px(52.0)).cross(Align::Center).gap(16.0));
ui.text(r, Label::new("Name", font, 14.0, INK), Style::new().w(Len::Fill(1.0)));
ui.field(r, Field::new("", font, 14.0, INK), Style::new().w(Len::Px(280.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0));

// A sidebar and a content pane: fixed, then the rest.
let body = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
let side = ui.column(body, Style::new().w(Len::Px(220.0)).h(Len::Fill(1.0)));
let main = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

// Buttons pushed to the right.
let actions = ui.row(page, Style::new().w(Len::Fill(1.0)).main(Align::End).gap(8.0));
```

A **list** (`ui.list`) is a column that scrolls (wheel, scrollbar, keyboard focus moving
into view) and clips its children. Give it a `Fill` or `Px` height. Layout is one pass down
the tree and costs about 0.1 ms for a full form.

## Widgets

| Widget | Build it | It sends | Read or change it |
|---|---|---|---|
| Text label | `ui.text(p, Label::new(text, font, size, color).align(a), style)` | — | `set_text`, `set_color` |
| Paragraph (wraps) | `ui.paragraph(p, Paragraph::new(text, font, size, color).leading(1.4), style)` | — | `set_text` |
| Button | `ui.button(p, Button { label, icon, hover_fill, press_fill, hover_ink, focusable }, style)` | `Clicked(id)` | `set_text`, `set_fill` |
| Field | `ui.field(p, Field::new(text, font, size, color), style)` | `Changed`, `Submit` (Enter), `Cancel` (Esc) | `field_text`, `set_field_text`, `set_invalid` |
| Multi-line field | `Field::new(..).multiline()` | `Changed`, `Submit` (Ctrl+Enter) | as above |
| Password field | `Field::new(..).password()` | `Changed`, `Submit` | `field_text` (the real text; copy is off) |
| Placeholder | `Field::new(..).placeholder("Search", muted)` | | |
| Choice (drop-down) | `ui.choice(p, Choice::new(&["A", "B"], 0, font, size, color), style)` | `Changed(id)` | `choice_selected`, `set_choice_selected` |
| Toggle | `ui.toggle(p, Toggle::new(on), style)` | `Changed(id)` | `toggle_on`, `set_toggle` |
| Swatch (radio group) | `ui.swatch(p, Swatch::new(color, group, selected), style)` | `Changed(id)` | `swatch_selected(group)`, `select_swatch` |
| List (scrolls) | `ui.list(p, style)` | — | `scroll_into_view(child)` |
| Virtual list | `ui.virtual_list(p, count, row_h, make, bind, style)` | `Changed` (selection), `Submit` (Enter, double click) | `virtual_selected`, `select_row`, `set_virtual_count`, `refresh_virtual` |
| Your own drawing | `ui.custom(p, Rc::new(\|canvas, rect\| ..), style)` | — | `mark_dirty(id)` |
| Overlay (dialog, popup) | `ui.overlay(Overlay::dialog(), style)` | `Closed(id)` (Esc, press outside) | `open`, `close`, `is_open` |
| Table helpers | `table::header`, `table::Column`, `table::step` | | moving between cells |

Fields come with everything a Windows user expects: selection by mouse and keyboard, word
jumps, double-click selects a word and triple-click the line, clipboard, undo and redo, IME composition for Chinese,
Japanese and Korean, and the caret blinking. Every interactive widget takes the keyboard
with Tab and Shift+Tab, in tree order, and shows a focus ring when focused from the keyboard.

## Events and the `App` trait

Your app implements `App`; only `event` is required:

| Method | When |
|---|---|
| `event(ui, ev, ctx)` | A widget did something: `Clicked`, `Changed`, `Submit`, `Cancel`, `Closed`, `Action(n)`. |
| `key(ui, key, mods, ctx) -> bool` | Every key press, **before** the focused widget and shortcuts; return `true` to take it. |
| `text(ui, text, ctx)` | Typed text while no field has the keyboard (start editing a selected row). |
| `modifiers(ui, mods, ctx)` | Ctrl, Shift or Alt went down or up (show hints while Ctrl is held). |
| `timer(ui, id, ctx)` | A timer you set with `ctx.set_timer(id, ms)` fired. |
| `frame(ui, t, dt, ctx)` | Once per display refresh while `ctx.animate(true)`. |
| `presented(ui, stats, ctx)` | A frame reached the screen, with its timings. |

Events carry the node's id; match it against the ids you kept:

```rust
impl App for Todo {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        match ev {
            UiEvent::Clicked(id) if id == self.ids.add => self.add_item(ui),
            UiEvent::Submit(id) if id == self.ids.input => self.add_item(ui),
            UiEvent::Changed(id) if id == self.ids.compact => { /* read ui.toggle_on(id) */ }
            _ => {}
        }
    }
}
```

Everything runs on the window's thread. For work that takes longer than a frame (a file, a
network call), run it on your own thread, send the result over a channel, and read the
channel from a timer (`ctx.set_timer`) or the frame clock; never touch `Ui` from another
thread. (A wake-up the worker can send to the window is not in the API yet.)

## Changing the screen

The tree is **retained**: you change nodes, and Hyperpane repaints only the rectangles that
changed. Nothing is rebuilt per frame.

- **Content:** `set_text`, `set_field_text`, `set_color`, `set_fill`, `set_border`,
  `set_visible`, `set_invalid` (a field's error border), `set_toggle`, `set_choice_selected`.
- **Structure:** `ui.row/column/text/..(parent, ..)` append; `insert(parent, index, kind,
  style)`, `remove(id)`, `clear(parent)`, `move_child(parent, from, to)`. Removed slots are
  reused.
- **Style:** `ui.nodes[id].style` is public; change it, then `ui.mark_dirty(id)`.
- **Focus and scrolling:** `focus(Some(id), from_keyboard)`, `scroll_into_view(id)`.

Two strategies, both fine:

- **Update in place** (the dashboard, the monitor): keep ids, call setters. Cheapest; best
  for live data.
- **Rebuild** (the settings page on a theme change): build a fresh `Ui` from your state.
  Building a full screen takes a few milliseconds, so rebuilding on a rare change is simpler
  than teaching every widget about it.

## Dialogs and popups

An overlay is a hidden layer drawn above the window. Build its contents once, then open and
close it:

```rust
let dialog = ui.overlay(Overlay::dialog(), Style::new().w(Len::Px(380.0)).pad_all(20.0).gap(12.0).radius(12.0).fill(Color::WHITE));
ui.text(dialog, Label::new("Delete this item?", font, 15.0, INK), Style::new());
let row = ui.row(dialog, Style::new().w(Len::Fill(1.0)).main(Align::End).gap(8.0));
let cancel = ui.button(row, button("Cancel", font), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));
let delete = ui.button(row, button("Delete", font), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));
// later: ui.open(dialog); on Clicked(cancel) or Clicked(delete): ui.close(dialog);
```

`Overlay::dialog()` is centred and modal, with a scrim, closing on Esc. `Overlay::popup(anchor)`
opens below a node and closes on Esc or a press outside; arrows move between its items. Opening
focuses the first focusable node inside, Tab stays inside the top layer, and closing gives the
focus back. When a layer closes itself you get `UiEvent::Closed(id)`.

## Keyboard

- **Shortcuts:** `ui.add_shortcut("Ctrl+S", ShortcutTarget::Click(save_button))` presses a
  button; `ShortcutTarget::Action(n)` sends `UiEvent::Action(n)`. A focused field keeps its
  own editing keys (Ctrl+C, Ctrl+Z…).
- **Everything else:** `App::key` sees each key first. Return `true` to take it (F keys,
  moving between table cells with `table::step`).
- **Typing into a selected row:** `App::text` receives text typed while no field has focus.

## Long lists

A virtual list draws a million rows with only the rows on screen as nodes (143 nodes and 9.7
MB for a million rows in the ledger sample; a scroll step takes 1.2–1.6 ms). You give it two
functions: `make` builds a pooled row's children once, `bind` fills a row for item `index`:

```rust
let data: Rc<Vec<String>> = Rc::new((0..1_000_000).map(|i| format!("Invoice {i:07}")).collect());
let make: RowMake = Rc::new(move |ui: &mut Ui, row: Id| {
    ui.text(row, Label::new("", font, 14.0, INK), Style::new().w(Len::Fill(1.0)));
});
let d = data.clone();
let bind: RowBind = Rc::new(move |ui: &mut Ui, row: Id, index: usize| {
    let label = ui.nodes[row].children[0];
    ui.set_text(label, &d[index]);
});
let list = ui.virtual_list(page, data.len(), 32.0, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
```

Arrows, Page Up/Down, Home and End move the selection (`Changed(list)`); Enter and a double
click send `Submit(list)`. After the data changes, call `set_virtual_count` or
`refresh_virtual`. Rows should not contain focusable widgets.

## Your own drawing

A custom node calls your closure with a `Canvas` and its rectangle whenever it is repainted:
paths, rounded rectangles, gradients, text runs, images, clips and transforms. The same
closure draws to the screen (tiny-skia) and to PDF (krilla).

```rust
let level = Rc::new(Cell::new(0.62_f32));
let l = level.clone();
let gauge = ui.custom(page, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
    c.fill_path(&Path::round_rect(r, 6.0), Color::hex(0xE6E8EB));
    let filled = Rect::new(r.x, r.y, r.w * l.get(), r.h);
    c.fill_path_with(&Path::round_rect(filled, 6.0), &Fill::Linear { from: (r.x, 0.0), to: (r.right(), 0.0), stops: vec![(0.0, Color::hex(0x2E8B57)), (1.0, Color::hex(0xC98A12))] });
    let run = text::shape(font, 13.0, &format!("{:.0} %", l.get() * 100.0));
    c.draw_text(&run, r.x + 10.0, r.y + (r.h - font.line_height(13.0)) / 2.0 + font.ascent(13.0), Color::WHITE);
}), Style::new().w(Len::Fill(1.0)).h(Len::Px(28.0)));
// When the value changes: level.set(0.75); ui.mark_dirty(gauge);
```

Keep the data the closure reads in an `Rc<Cell<..>>` or `Rc<RefCell<..>>` you share with
your app, and call `mark_dirty(id)` after changing it: only that node's rectangle is
repainted. Images: `image::decode_png(bytes)`, `image::thumbnail(&img, w, h)`, then
`c.draw_image(&img, rect)`.

## A web page inside the window

Hyperpane has no HTML in it. When an app must show a page someone else made (a report, an
interactive artifact), the separate crate `hyperpane-web` puts one over a node, run by the
engine Windows already has (WebView2). Apps that do not depend on it carry none of it.

- **Nothing from the network.** Your app answers every request of the page (`Host`), anything
  else is refused. Links are reported (`WebEvent::Link`), not followed.
- **Only while it is open.** `WebPage::open` starts the engine and dropping the page ends it.
- **It may not start.** `WebEvent::Failed` says whether WebView2 is missing, broken, too old
  (a fresh Windows can have one that has not updated itself yet) or failed for another reason.
- **Placed after layout.** Implement `App::placed` and call `WebPage::place` there. The page is
  a window of its own above all you draw: hide it while a menu or a dialog is open over it.

A website is another kind of page, `OnlinePage`; neither kind can become the other.

- **The internet, not your home.** All its traffic goes through a relay inside your app, which
  refuses this PC and the home network, also when a public name or a redirect leads there. The
  relay ends with the page and asks for a password, so other programs cannot use it. It cannot
  tell your router's own public address from any other.
- **Leaves nothing, takes nothing.** It runs in private mode. Downloads, file choosers (so
  uploads too), permissions, dialogs and server sign-in prompts are refused. A window opened by a
  click opens in the same page.
- **Rests when hidden.** It falls asleep after a second and closes after five minutes; shown
  again, it opens its address again.
- **You draw the rest.** The address bar and buttons are yours: `OnlineEvent` tells the address,
  title and state, and `go`, `back`, `forward`, `reload` and `stop` act. Show the address it
  tells: a page's title can say anything.
- **`bad_site_check`** is Microsoft's check for known bad sites (SmartScreen). Leave it on unless
  the person turns it off; it may tell Microsoft which addresses are opened.

## Charts

Bar, line, area and sparkline charts are drawing functions you call inside a custom node:

```rust
let series = Rc::new(RefCell::new(vec![12.0, 18.0, 15.0, 22.0, 30.0, 27.0]));
let s = series.clone();
let theme = Theme::neutral(font);
let chart = ui.custom(page, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
    let lines = LineChart { series: vec![Series { values: s.borrow().clone(), color: Color::hex(0x2F5BD3), area_alpha: 40 }], axis_label: |v| format!("{v:.0}"), from_zero: true };
    chart::draw_lines(c, r, &lines, &theme);
}), Style::new().w(Len::Fill(1.0)).h(Len::Px(220.0)));
```

`chart::draw` takes a `BarChart`; `chart::draw_sparkline(c, rect, &values, color)` draws a
small trend line in a table cell. The dashboard sample redraws its charts 30 times a second
for about 5 ms of CPU an update at 1366×768.

## Animation

Turn the frame clock on with `ctx.animate(true)`; Hyperpane then calls `App::frame(ui, t,
dt, ctx)` once per display refresh, paced by the compositor (not a timer). Change the tree
or mark custom nodes dirty in it; only what changed is repainted. Turn it off with
`ctx.animate(false)` when nothing moves, so an idle app uses no CPU.

```rust
fn frame(&mut self, ui: &mut Ui, t: f64, _dt: f64, ctx: &Ctx) {
    self.level.set(self.tween.at(t));          // anim::Tween::new(from, to, start, dur, Ease::OutCubic)
    ui.mark_dirty(self.ids.gauge);
    if self.tween.done(t) { ctx.animate(false); }
}
```

`anim::Ease` has linear, cubic, back, elastic, bounce and spring curves; `anim::mix(a, b, k)`
blends colours. When a frame costs more than the refresh interval, the clock settles at a
steady lower rate (30 fps) instead of stuttering.

## Themes

`Theme` holds only the colours and fonts the library draws itself: focus rings, caret,
selection, scrollbars, chart grid and labels. `Theme::neutral(font)` and `Theme::dark(font)`
are ready-made; set its fields for your brand. Every other colour is yours, passed to each
widget, so keep a palette struct (the samples' `Palette` in
[`examples/common/screen.rs`](../examples/common/screen.rs)) and build the screen from
it. To switch light and dark at run time, rebuild the screen from the other palette.

## Window modes and kiosks

`platform::run_mode(options, mode, ui, bar, app)` opens the window as `WindowMode::Normal`,
`Fullscreen` (borderless over its monitor), or `Kiosk(Kiosk { allow_close, keep_awake })`:
fullscreen, on top, and fixed, with Alt+F4, the close button and the system menu ignored,
and the display kept on. `ctx.set_mode(mode)` switches while running; `ctx.close()` always
closes. To lock a device down for real, run the app under Windows' Assigned Access, which
the kiosk mode complements.

## Android

The same app runs on a phone. It is a shared library (`crate-type = ["cdylib"]` in
`Cargo.toml`) instead of a program; one line names the function that builds the screen and
calls `platform::run`, which on Android returns at once:

```rust,ignore
#[cfg(target_os = "android")]
hyperpane::android_main!(start_app);
```

`android/build.sh` builds an example as installable `.apk` files with the Android SDK's own
tools (NDK, build tools, a JDK), without Gradle or Kotlin, each with its name and icon.
[`examples/phone`](../examples/phone) has six small apps to start from (`android/demos.sh`
packages them); on Windows `cargo run --release --example phone -- --app tasks` opens one in
a window of a phone's size where the mouse is a finger (`Ui::mouse_is_finger`).

- **Fingers.** Taps, long presses (the context menu), and lists that follow the finger and go
  on with its speed work by themselves. Make what is tapped at least 48 x 48.
- **The edges.** The app draws behind the system's bars. By default the whole tree stays clear
  of them and of the keyboard; override `App::insets_changed` to colour the space behind.
- **The keyboard** opens for a focused field and goes with it. It suggests and corrects words,
  starts sentences with a capital (never in a password), and hears it when the app changes the
  text, as after a message is sent.
- **Back** closes an open menu or dialog, then calls `App::back`; return true when you went a
  page back, else the app leaves the screen.
- **Saving.** `App::left_screen` is the last call that is sure to come: save there.
  `platform::data_dir()` is where, `platform::package()` the app's own name. Timers stop while
  the app is off the screen.
- **Not yet:** screen readers (TalkBack), GPU layers and two fingers.

## Screen readers

Hyperpane windows work with Narrator, NVDA and JAWS out of the box (AccessKit and UI
Automation, feature `access`, on by default). Every widget gets a role, a name, its value
and state; a screen reader can click, focus, type, select text, open a choice and pick a
row. Password fields expose only dots.

Names are guessed from what is on screen: a button's label, and for a field, choice or
toggle the first text just before it (a "Name" label left of or above its field). Name
what has no such text:

```rust
ui.set_name(list, "Invoices");                        // a virtual list
ui.set_name(gauge, "Tank level");                     // a custom node: now an Image
ui.set_name(chart, "Revenue by month, rising from 12 to 27 thousand");
```

The title bar's caption buttons are named from their icons (Minimize, Maximize, Close).

Announce what changes without the user moving to it (a toast, the save state, a total)
with `ui.set_live(id, Live::Polite)`. A search field that drives a list keeps the keyboard
while the arrows change the chosen row: `ui.set_controls(field, list)` makes readers
announce that row. The title-bar buttons are named in the system's language.

A custom node (chart, picture) is left out of the tree unless it has a name. Check a
screen with `hyperpane::access::dump(&ui, title)` in a test (see
[`tests/access.rs`](../tests/access.rs)), or run `scripts/uia-probe.ps1`, which reads and
drives a running window through UI Automation as a screen reader would.

## PDF from the same drawing

With the `pdf` feature, the drawing code you wrote for a custom node (or a whole `Ui`'s
`paint`) also draws a PDF page through krilla, with real text and embedded fonts:

```rust
let mut doc = krilla::Document::new();
let mut page = doc.start_page_with(PageSettings::from_wh(w * 0.75, h * 0.75).unwrap());
let mut surface = page.surface();
{
    let mut c = PdfCanvas::new(&mut surface);
    c.concat(&Transform::scale(0.75, 0.75)); // logical pixels to points
    draw_invoice(&mut c);                    // the same fn the screen calls
    c.finish();
}
surface.finish();
page.finish();
let bytes = doc.finish().unwrap();
```

See [`examples/chart_pdf.rs`](../examples/chart_pdf.rs) (`--features pdf`).

## Testing your screens

A `Ui` runs without a window: build it, set its size, send it the same calls the window
makes for keys and the mouse, and draw it to a picture. No real mouse or keyboard is used,
so tests are fast and run anywhere.

```rust
ui.size = (400.0, 200.0);
let (_ms, first) = render_offscreen(&mut ui, 400, 200, 1.0);   // a tiny_skia::Pixmap

ui.focus(Some(name), true);
ui.layout();
ui.take_damage();
let typed = ui.insert_text("Ada");                  // what WM_CHAR does
assert!(typed.contains(&UiEvent::Changed(name)));

ui.layout();
let damage = ui.take_damage();                      // only the field's box changed
let ev = ui.key(Key::Enter, Mods::NONE, &mut NoClip);   // what WM_KEYDOWN does
assert!(ev.contains(&UiEvent::Submit(name)));
```

The input calls are `insert_text`, `key(key, mods, clipboard)`, `mouse_down(x, y, shift,
double)`, `mouse_up`, `mouse_move`, `wheel`; pass a `Clipboard` of your own. Hyperpane's own
tests add two habits worth copying:

- **Approved pictures:** render a screen, compare it with a PNG in `tests/golden/`; when a
  change is intended, look at the new picture and approve it
  (`UPDATE_GOLDEN=1 cargo test --release --test golden`). See [`tests/golden.rs`](../tests/golden.rs).
- **Partial repaint equals full repaint:** after each update, repaint only the damage, then
  compare with a full repaint. It catches pixels left behind (a border outside its node).

To test the real window, an app can post keys to its own window (`ctx.post_key_with`,
`ctx.post_text`) and write what it saw to a file: the samples' `--selftest` flags.

## Measuring

`App::presented` gets a `FrameStats` for every frame: rectangles and pixels repainted, the
render time, when the input arrived and when the pixels reached the window. Key-to-screen is
`presented_at - input_at`. `scripts/bench.ps1` measures start-up, memory and size from
outside; `--bench` flags on the samples write JSON lines to `out/`.

## Shipping

Copy these into your app's `Cargo.toml` and `.cargo/config.toml`:

```toml
[profile.release]
opt-level = 3
lto = "thin"
codegen-units = 1
panic = "abort"
strip = true
```

```toml
# .cargo/config.toml: the C runtime linked in, so no Visual C++ Redistributable is needed.
[target.x86_64-pc-windows-msvc]
rustflags = ["-C", "target-feature=+crt-static"]
```

Add `#![windows_subsystem = "windows"]` at the top of `main.rs` so no console opens. The
result is one exe (the hello app is 1.4 MB, the larger samples about 2 MB) that loads only
Windows' own DLLs: copy it and run it. Hyperpane's dependencies are BSD-3, MIT and
Apache-2.0 and ask nothing of your app. Hyperpane itself is MIT or
Apache-2.0, whichever you prefer.

## Limits and pitfalls today

| You may hit | What to do now | Coming |
|---|---|---|
| Screen readers guess names from nearby text | Name icon buttons, lists, charts with `set_name` | — |
| Windows (10 and 11) and Android (11 and later) only. On Linux everything but the window builds and passes the same tests, pictures included, but the system's fonts are not searched for characters yours lacks | On Linux: `render_offscreen`, with your own fonts and `add_fallback` | macOS and Linux windows behind the same `run` and `Ctx` |
| One font, size and colour per label | Put several labels in a row | styled text runs |
| No drag and drop or tree view yet | Build from rows and custom nodes | as demos need them |
| The whole window redrawing every frame at 4K costs 12+ ms on the CPU | Keep animation to the parts that move | GPU layers for heavy panels |
| `Kind` is matched exhaustively | Add a `_ =>` arm if you match on node kinds | — |
| Fonts must be `'static` | `include_bytes!` or `Vec::leak` once at start | — |
| Rows of a virtual list hold no focusable widgets | Edit in a field outside the list, or an overlay | — |

## Where to copy from

| You are building | Start from |
|---|---|
| A form with live totals | [`examples/bench.rs`](../examples/bench.rs), `common/screen.rs` |
| A settings page, light and dark | [`examples/settings.rs`](../examples/settings.rs), `common/settings.rs` |
| A live dashboard with charts | [`examples/dashboard.rs`](../examples/dashboard.rs), `common/dashboard.rs` |
| A big table with search and sort | [`examples/ledger.rs`](../examples/ledger.rs), `common/ledger.rs` |
| A real-time monitor, kiosk mode | [`examples/monitor.rs`](../examples/monitor.rs), `common/monitor.rs` |
| Three panes and wrapped text | [`examples/mail.rs`](../examples/mail.rs), `common/mail.rs` |
| Animation and custom drawing | [`examples/motion.rs`](../examples/motion.rs), `common/motion.rs` |
| A PDF of a screen | [`examples/chart_pdf.rs`](../examples/chart_pdf.rs) |
