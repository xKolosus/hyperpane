//! The test from `docs/guide.md` ("Testing your screens"): a screen built, typed into and
//! drawn without a window, the same way the window drives it. Kept here so it compiles.

use hyperpane::skia::render_offscreen;
use hyperpane::text::register_font;
use hyperpane::widgets::{Clipboard, Field, Key, Label, Len, Mods, Style, Ui, UiEvent};
use hyperpane::{Color, Theme};

/// Tests pass a clipboard; this one forgets everything.
struct NoClip;
impl Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

#[test]
fn typing_then_enter_submits_and_only_the_field_repaints() {
    let font = register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).unwrap();
    let ink = Color::hex(0x1B1D22);
    let mut ui = Ui::new(Theme::neutral(font));
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(16.0).gap(8.0));
    let name = ui.field(col, Field::new("", font, 14.0, ink), Style::new().w(Len::Px(240.0)).h(Len::Px(32.0)).pad(8.0, 0.0, 8.0, 0.0));
    ui.text(col, Label::new("Type a name and press Enter", font, 13.0, ink), Style::new());

    // Lay out at a size, as the window does on WM_SIZE, and draw once.
    ui.size = (400.0, 200.0);
    let (_ms, first) = render_offscreen(&mut ui, 400, 200, 1.0);
    assert_eq!((first.width(), first.height()), (400, 200));

    // Focus and type: the same calls WM_CHAR and WM_KEYDOWN make.
    ui.focus(Some(name), true);
    ui.layout();
    ui.take_damage();
    let typed = ui.insert_text("Ada");
    assert!(typed.contains(&UiEvent::Changed(name)));
    assert_eq!(ui.field_text(name), "Ada");

    // Only the field changed, so only its box (and its focus ring) is damaged.
    ui.layout();
    let damage = ui.take_damage();
    let field = ui.nodes[name].rect;
    assert!(!damage.is_empty());
    assert!(damage.iter().all(|d| d.x >= field.x - 4.0 && d.right() <= field.right() + 4.0), "{damage:?} vs {field:?}");

    let ev = ui.key(Key::Enter, Mods::NONE, &mut NoClip);
    assert!(ev.contains(&UiEvent::Submit(name)));
}

/// The guide's snippets (layout patterns, a dialog, a virtual list, custom drawing, a chart),
/// built into one screen and drawn, so they keep compiling and drawing as the API moves.
#[test]
fn the_guides_snippets_build_and_draw() {
    use hyperpane::canvas::{Canvas, Fill, Path, Rect};
    use hyperpane::chart::{self, LineChart, Series};
    use hyperpane::text;
    use hyperpane::widgets::{Align, Button, Id, Overlay, RowBind, RowMake};
    use std::cell::{Cell, RefCell};
    use std::rc::Rc;

    const INK: Color = Color::hex(0x1B1D22);
    const HOVER: Color = Color::hex(0xE6E8EB);
    let font = register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).unwrap();
    let button = |t: &str, font| Button { label: Label::new(t, font, 13.5, INK).align(Align::Center), icon: None, hover_fill: HOVER, press_fill: HOVER, hover_ink: None, focusable: true };
    let mut ui = Ui::new(Theme::neutral(font));

    // Layout: a sidebar and a content pane, a form row, buttons pushed to the right.
    let body = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let _side = ui.column(body, Style::new().w(Len::Px(220.0)).h(Len::Fill(1.0)));
    let page = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(8.0));
    let section = page;
    let r = ui.row(section, Style::new().w(Len::Fill(1.0)).h(Len::Px(52.0)).cross(Align::Center).gap(16.0));
    ui.text(r, Label::new("Name", font, 14.0, INK), Style::new().w(Len::Fill(1.0)));
    ui.field(r, Field::new("", font, 14.0, INK), Style::new().w(Len::Px(280.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0));
    let _actions = ui.row(page, Style::new().w(Len::Fill(1.0)).main(Align::End).gap(8.0));

    // Dialog.
    let dialog = ui.overlay(Overlay::dialog(), Style::new().w(Len::Px(380.0)).pad_all(20.0).gap(12.0).radius(12.0).fill(Color::WHITE));
    ui.text(dialog, Label::new("Delete this item?", font, 15.0, INK), Style::new());
    let row = ui.row(dialog, Style::new().w(Len::Fill(1.0)).main(Align::End).gap(8.0));
    let cancel = ui.button(row, button("Cancel", font), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));
    let _delete = ui.button(row, button("Delete", font), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));

    // Custom drawing.
    let level = Rc::new(Cell::new(0.62_f32));
    let l = level.clone();
    let gauge = ui.custom(page, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
        c.fill_path(&Path::round_rect(r, 6.0), Color::hex(0xE6E8EB));
        let filled = Rect::new(r.x, r.y, r.w * l.get(), r.h);
        c.fill_path_with(&Path::round_rect(filled, 6.0), &Fill::Linear { from: (r.x, 0.0), to: (r.right(), 0.0), stops: vec![(0.0, Color::hex(0x2E8B57)), (1.0, Color::hex(0xC98A12))] });
        let run = text::shape(font, 13.0, &format!("{:.0} %", l.get() * 100.0));
        c.draw_text(&run, r.x + 10.0, r.y + (r.h - font.line_height(13.0)) / 2.0 + font.ascent(13.0), Color::WHITE);
    }), Style::new().w(Len::Fill(1.0)).h(Len::Px(28.0)));

    // Chart.
    let series = Rc::new(RefCell::new(vec![12.0, 18.0, 15.0, 22.0, 30.0, 27.0]));
    let s = series.clone();
    let theme = Theme::neutral(font);
    let chart = ui.custom(page, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
        let lines = LineChart { series: vec![Series { values: s.borrow().clone(), color: Color::hex(0x2F5BD3), area_alpha: 40 }], axis_label: |v| format!("{v:.0}"), from_zero: true };
        chart::draw_lines(c, r, &lines, &theme);
    }), Style::new().w(Len::Fill(1.0)).h(Len::Px(220.0)));

    // Virtual list (smaller than the guide's million, same code).
    let data: Rc<Vec<String>> = Rc::new((0..10_000).map(|i| format!("Invoice {i:07}")).collect());
    let make: RowMake = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.text(row, Label::new("", font, 14.0, INK), Style::new().w(Len::Fill(1.0)));
    });
    let d = data.clone();
    let bind: RowBind = Rc::new(move |ui: &mut Ui, row: Id, index: usize| {
        let label = ui.nodes[row].children[0];
        ui.set_text(label, &d[index]);
    });
    let list = ui.virtual_list(page, data.len(), 32.0, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Screen readers: names for what has no text of its own.
    ui.set_name(list, "Invoices");
    ui.set_name(gauge, "Tank level");
    ui.set_name(chart, "Revenue by month, rising from 12 to 27 thousand");
    assert_eq!(ui.name(chart), Some("Revenue by month, rising from 12 to 27 thousand"));

    ui.size = (900.0, 700.0);
    render_offscreen(&mut ui, 900, 700, 1.0);
    let rows = ui.virtual_rows(list);
    assert!(rows.len() < 40, "only visible rows are nodes: {}", rows.len());
    let first = rows.iter().find(|r| r.1 == Some(0)).expect("row 0 is shown");
    let label = ui.nodes[first.0].children[0];
    assert_eq!(ui.nodes[label].text(), "Invoice 0000000");

    // The gauge repaints only itself after a change.
    ui.take_damage();
    level.set(0.75);
    ui.mark_dirty(gauge);
    ui.layout();
    let damage = ui.take_damage();
    let g = ui.nodes[gauge].rect;
    assert!(damage.iter().all(|d| d.y >= g.y - 2.0 && d.bottom() <= g.bottom() + 2.0), "{damage:?} vs {g:?}");

    // The dialog opens over the screen; Esc closes it and says so.
    ui.open(dialog);
    assert!(ui.is_open(dialog));
    ui.layout();
    let ev = ui.key(Key::Escape, Mods::NONE, &mut NoClip);
    assert!(!ui.is_open(dialog));
    assert!(ev.contains(&UiEvent::Closed(dialog)) || ui.take_events().contains(&UiEvent::Closed(dialog)));
    let _ = cancel;
}
