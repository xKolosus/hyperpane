//! A neutral sample screen, shared by the demo, the benchmark and the tests (picture and
//! behaviour). It uses every widget the library has: the title bar, a side menu, text in
//! several fonts, single-line fields, buttons, a scrolling list, the bar chart and an
//! image. One field (quantity) drives the line amount and the totals, so typing into it
//! changes text in several places, like a real form.
//!
//! Included with `#[path]` from `examples/` and `tests/`; it is not part of the library.
#![allow(dead_code)]

use hyperpane::canvas::{Canvas, Color, Image, Rect};
use hyperpane::chart::{self, BarChart};
use hyperpane::platform::TitleBar;
use hyperpane::text::{register_font, Font};
use hyperpane::widgets::{Align, Button, Choice, Field, Icon, Id, Label, Len, Overlay, ShortcutTarget, Style, Ui};
use hyperpane::Theme;
use std::rc::Rc;
use std::sync::OnceLock;

pub const INK: Color = Color::hex(0x1B1D22);
pub const BODY: Color = Color::hex(0x3A3F47);
pub const MUTED: Color = Color::hex(0x6B717C);
pub const LINE: Color = Color::hex(0xDADDE2);
pub const CHIP: Color = Color::hex(0xF1F2F4);
pub const CHIP_HOVER: Color = Color::hex(0xE6E8EB);
pub const ACCENT: Color = Color::hex(0x2F5BD3);
pub const SOFT: Color = Color::hex(0xE3EAFB);
pub const BAR: Color = Color::hex(0x16181D);

#[derive(Clone, Copy)]
pub struct Fonts {
    pub sans: Font,
    pub sans_med: Font,
    pub sans_semi: Font,
    pub tab: Font,
    pub tab_med: Font,
    pub tab_bold: Font,
    pub serif: Font,
}

/// Registers the OFL fonts in `assets/fonts` once per process.
pub fn fonts() -> Fonts {
    static F: OnceLock<Fonts> = OnceLock::new();
    *F.get_or_init(|| {
        let r = |b: &'static [u8]| register_font(b).expect("font");
        Fonts {
            sans: r(include_bytes!("../../assets/fonts/figtree/Figtree-Regular.ttf")),
            sans_med: r(include_bytes!("../../assets/fonts/figtree/Figtree-Medium.ttf")),
            sans_semi: r(include_bytes!("../../assets/fonts/figtree/Figtree-SemiBold.ttf")),
            tab: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Regular.ttf")),
            tab_med: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Medium.ttf")),
            tab_bold: r(include_bytes!("../../assets/fonts/figtree-tab/FigtreeTab-Bold.ttf")),
            serif: r(include_bytes!("../../assets/fonts/source-serif-4/SourceSerif4Display-Semibold.ttf")),
        }
    })
}

pub fn theme() -> Theme {
    let f = fonts();
    Theme {
        bg: Color::WHITE,
        ink: INK,
        muted: MUTED,
        accent: ACCENT,
        selection: SOFT,
        error: Color::hex(0xB3261E),
        scrollbar: MUTED.alpha(110),
        grid: Color::hex(0xE2E4E8),
        axis: LINE,
        font: f.sans,
        font_numeric: f.tab,
        font_numeric_strong: f.tab_med,
    }
}

pub fn chart_data() -> BarChart {
    let v = [18_420.0, 24_310.5, 21_870.0, 15_330.05];
    BarChart {
        labels: ["Q1", "Q2", "Q3", "Q4"].map(String::from).to_vec(),
        values: v.to_vec(),
        value_labels: v.iter().map(|x| format!("{:.1} k", x / 1000.0)).collect(),
        axis_label: |v| format!("{} k", (v / 1000.0).round()),
    }
}

/// The sample photo, decoded and reduced to the size it is shown at.
pub fn thumb() -> Rc<Image> {
    let photo = hyperpane::image::decode_png(include_bytes!("../../assets/obra.png")).expect("sample photo");
    Rc::new(hyperpane::image::thumbnail(&photo, 600, 260))
}

pub fn button(label: &str, font: Font, size: f32, ink: Color, hover: Color) -> Button {
    Button { label: Label::new(label, font, size, ink).align(Align::Center), icon: None, hover_fill: hover, press_fill: hover, hover_ink: None, focusable: true }
}

/// One line of the order: description, quantity, unit price in cents.
pub struct Line {
    pub name: String,
    pub qty: f64,
    pub price: i64,
}

pub fn lines(n: usize) -> Vec<Line> {
    const NAMES: [&str; 8] = ["Ceramic floor tiles, 60×60", "Tile adhesive C2TE, 25 kg", "Grout, anthracite", "Levelling compound", "Skirting board, oak", "Labour: tiling, m²", "Waterproofing membrane", "Corner trims, aluminium"];
    (0..n).map(|i| Line { name: format!("{}{}", NAMES[i % NAMES.len()], if i >= NAMES.len() { format!(" ({})", i / NAMES.len() + 1) } else { String::new() }), qty: 1.0 + (i * 7 % 23) as f64, price: 450 + (i as i64 * 1_337) % 9_000 }).collect()
}

pub fn money(cents: i64) -> String {
    let neg = cents < 0;
    let c = cents.abs();
    let units = (c / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in units.chars().enumerate() {
        if i > 0 && (units.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!("{}{grouped}.{:02}", if neg { "−" } else { "" }, c % 100)
}

pub fn amount(l: &Line) -> i64 {
    (l.qty * l.price as f64).round() as i64
}

pub struct Ids {
    pub bar: TitleBar,
    pub menu: Vec<Id>,
    pub customer: Id,
    pub reference: Id,
    pub qty: Id,
    /// The tax rate: a choice of `TAX_RATES`.
    pub tax: Id,
    pub list: Id,
    pub first_amount: Id,
    pub subtotal: Id,
    pub total: Id,
    pub save: Id,
    pub cancel: Id,
    pub chart: Id,
    /// "Discard this order?": opened by Cancel.
    pub dialog: Id,
    pub dialog_keep: Id,
    pub dialog_discard: Id,
}

pub const ACTION_SEARCH: u32 = 1;

pub const TAX_RATES: [(&str, f64); 4] = [("21 %", 0.21), ("10 %", 0.10), ("4 %", 0.04), ("Exempt", 0.0)];

/// Builds the screen with `n` order lines.
pub fn build(n: usize) -> (Ui, Ids, Vec<Line>) {
    let f = fonts();
    let data = lines(n);
    let thumb = thumb();
    let mut ui = Ui::new(theme());
    let root = ui.root;

    // Title bar.
    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(12.0));
    ui.text(bar, Label::new("Hyperpane · Sample workspace", f.sans, 13.0, BODY), Style::new());
    ui.column(bar, Style::new().w(Len::Fill(1.0)));
    ui.button(bar, button("Search or run a command   Ctrl K", f.sans, 13.0, BODY, CHIP_HOVER), Style::new().h(Len::Px(30.0)).pad(10.0, 0.0, 10.0, 0.0).radius(8.0).fill(CHIP));
    let gap = ui.column(bar, Style::new().w(Len::Px(8.0)));
    let _ = gap;
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, INK), icon: Some(icon), hover_fill: Color::hex(0xE9EAEC), press_fill: Color::hex(0xDCDEE1), hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));
    ui.column(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(LINE));

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Side menu.
    let side = ui.column(body, Style::new().w(Len::Px(188.0)).h(Len::Fill(1.0)).pad(10.0, 14.0, 10.0, 14.0).gap(2.0).fill(Color::hex(0xFAFAFB)));
    let mut menu = Vec::new();
    for (i, m) in ["Home", "Projects", "Quotes", "Orders", "Customers", "Payments", "Expenses"].iter().enumerate() {
        let b = ui.button(side, Button { label: Label::new(m, f.sans_med, 13.5, BODY), ..button(m, f.sans_med, 13.5, BODY, CHIP_HOVER) }, Style::new().w(Len::Fill(1.0)).h(Len::Px(32.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0));
        if i == 3 {
            ui.set_fill(b, Some(CHIP));
        }
        menu.push(b);
    }
    ui.column(body, Style::new().w(Len::Px(1.0)).h(Len::Fill(1.0)).fill(LINE));

    // Main column.
    let main = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let head = ui.column(main, Style::new().w(Len::Fill(1.0)).pad(28.0, 20.0, 28.0, 14.0).gap(12.0));
    let title = ui.row(head, Style::new().w(Len::Fill(1.0)).cross(Align::Center).gap(10.0));
    ui.text(title, Label::new("Order 2026-0142", f.serif, 26.0, INK), Style::new());
    ui.text(title, Label::new("Draft", f.sans_med, 12.0, ACCENT), Style::new().pad(8.0, 3.0, 8.0, 3.0).radius(10.0).fill(SOFT));
    let form = ui.row(head, Style::new().w(Len::Fill(1.0)).gap(14.0).cross(Align::End));
    let labelled = |ui: &mut Ui, label: &str, text: &str, w: Len, numeric: bool| {
        let col = ui.column(form, Style::new().w(w).gap(5.0));
        ui.text(col, Label::new(label, f.sans_med, 12.0, MUTED), Style::new());
        let mut fld = Field::new(text, if numeric { f.tab } else { f.sans }, 14.0, INK);
        if numeric {
            fld.align = Align::End;
        }
        ui.field(col, fld, Style::new().w(Len::Fill(1.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, LINE))
    };
    let customer = labelled(&mut ui, "Customer", "Northwind Renovations Ltd.", Len::Fill(2.0), false);
    let reference = labelled(&mut ui, "Reference", "Kitchen, 2nd floor", Len::Fill(1.5), false);
    let tax_col = ui.column(form, Style::new().w(Len::Px(120.0)).gap(5.0));
    ui.text(tax_col, Label::new("Tax", f.sans_med, 12.0, MUTED), Style::new());
    let names: Vec<&str> = TAX_RATES.iter().map(|t| t.0).collect();
    let tax = ui.choice(tax_col, Choice::new(&names, 0, f.sans, 14.0, INK), Style::new().w(Len::Fill(1.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, LINE));
    let qty = labelled(&mut ui, "Quantity, line 1", &fmt_qty(data.first().map_or(1.0, |l| l.qty)), Len::Px(130.0), true);

    // Header of the list.
    let lh = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)).pad(28.0, 0.0, 28.0, 0.0).cross(Align::Center).gap(12.0));
    ui.text(lh, Label::new("Description", f.sans_med, 12.0, MUTED), Style::new().w(Len::Fill(1.0)));
    for (t, w) in [("Qty", 60.0), ("Price", 90.0), ("Amount", 100.0)] {
        ui.text(lh, Label::new(t, f.sans_med, 12.0, MUTED).align(Align::End), Style::new().w(Len::Px(w)));
    }
    ui.column(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(LINE));

    let content = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let list = ui.list(content, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(28.0, 4.0, 28.0, 4.0));
    let mut first_amount = 0;
    for (i, l) in data.iter().enumerate() {
        let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(31.0)).cross(Align::Center).gap(12.0));
        ui.text(row, Label::new(&l.name, f.sans, 13.5, INK), Style::new().w(Len::Fill(1.0)));
        ui.text(row, Label::new(&fmt_qty(l.qty), f.tab, 13.5, BODY).align(Align::End), Style::new().w(Len::Px(60.0)));
        ui.text(row, Label::new(&money(l.price), f.tab, 13.5, BODY).align(Align::End), Style::new().w(Len::Px(90.0)));
        let a = ui.text(row, Label::new(&money(amount(l)), f.tab_med, 13.5, INK).align(Align::End), Style::new().w(Len::Px(100.0)));
        if i == 0 {
            first_amount = a;
        }
    }

    // Right panel: the chart and the photo.
    let side2 = ui.column(content, Style::new().w(Len::Px(340.0)).h(Len::Fill(1.0)).pad(0.0, 14.0, 24.0, 14.0).gap(12.0));
    ui.text(side2, Label::new("Invoiced per quarter", f.sans_semi, 13.0, INK), Style::new());
    let th = theme();
    let cd = Rc::new(chart_data());
    let chart = ui.custom(side2, Rc::new(move |c: &mut dyn Canvas, r: Rect| chart::draw(c, r, &cd, &th)), Style::new().w(Len::Fill(1.0)).h(Len::Px(190.0)));
    ui.text(side2, Label::new("Site photo", f.sans_semi, 13.0, INK), Style::new());
    let img = thumb.clone();
    ui.custom(
        side2,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let s = (r.w / img.width as f32).min(r.h / img.height as f32);
            let (w, h) = (img.width as f32 * s, img.height as f32 * s);
            c.draw_image(&img, Rect::new(r.x, r.y, w, h));
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Px(140.0)),
    );

    // Totals bar.
    let tb = ui.row(main, Style::new().w(Len::Fill(1.0)).h(Len::Px(64.0)).pad(28.0, 0.0, 28.0, 0.0).cross(Align::Center).gap(14.0).fill(BAR));
    let cancel = ui.button(tb, button("Cancel", f.sans_med, 13.5, Color::hex(0xE8EAED), Color::hex(0x2A2D33)), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0));
    let save = ui.button(tb, button("Save order", f.sans_semi, 13.5, Color::WHITE, Color::hex(0x3B67DF)), Style::new().h(Len::Px(34.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(ACCENT));
    ui.column(tb, Style::new().w(Len::Fill(1.0)));
    let subtotal = ui.text(tb, Label::new("", f.tab, 13.0, Color::hex(0xB8BDC6)), Style::new());
    let total = ui.text(tb, Label::new("", f.tab_bold, 22.0, Color::WHITE), Style::new());

    // The confirm dialog.
    let dialog = ui.overlay(Overlay::dialog(), Style::new().w(Len::Px(380.0)).pad(22.0, 20.0, 22.0, 18.0).gap(10.0).radius(12.0).fill(Color::WHITE));
    ui.text(dialog, Label::new("Discard this order?", f.sans_semi, 17.0, INK), Style::new());
    ui.text(dialog, Label::new("The changes since it was saved will be lost.", f.sans, 13.5, BODY), Style::new());
    let actions = ui.row(dialog, Style::new().w(Len::Fill(1.0)).pad(0.0, 10.0, 0.0, 0.0).gap(10.0).main(Align::End));
    let dialog_keep = ui.button(actions, button("Keep editing", f.sans_med, 13.5, INK, CHIP_HOVER), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0).fill(CHIP));
    let dialog_discard = ui.button(actions, button("Discard", f.sans_semi, 13.5, Color::WHITE, Color::hex(0xC42B1C)), Style::new().h(Len::Px(34.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(Color::hex(0xB3261E)));

    // Shortcuts: Ctrl+S clicks Save; Ctrl+K is the app's search action; Ctrl+Enter
    // discards in the dialog (only while it is open); Esc there is the overlay's own.
    ui.add_shortcut("Ctrl+S", ShortcutTarget::Click(save));
    ui.add_shortcut("Ctrl+K", ShortcutTarget::Action(ACTION_SEARCH));
    ui.add_shortcut("Ctrl+Enter", ShortcutTarget::Click(dialog_discard));

    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, menu, customer, reference, qty, tax, list, first_amount, subtotal, total, save, cancel, chart, dialog, dialog_keep, dialog_discard };
    refresh(&mut ui, &ids, &data);
    (ui, ids, data)
}

pub fn fmt_qty(q: f64) -> String {
    let s = format!("{q:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// Recomputes the first line's amount and the totals.
pub fn refresh(ui: &mut Ui, ids: &Ids, data: &[Line]) {
    let sum: i64 = data.iter().map(amount).sum();
    let (name, rate) = TAX_RATES[ui.choice_selected(ids.tax).min(TAX_RATES.len() - 1)];
    let tax = (sum as f64 * rate).round() as i64;
    ui.set_text(ids.subtotal, &format!("Subtotal {}  ·  Tax {name} {}  ·  {} lines", money(sum), money(tax), data.len()));
    ui.set_text(ids.total, &format!("{}", money(sum + tax)));
    if let Some(l) = data.first() {
        ui.set_text(ids.first_amount, &money(amount(l)));
    }
}

/// Applies the quantity field: returns false (and marks the field invalid) if it is not a
/// number.
pub fn apply_qty(ui: &mut Ui, ids: &Ids, data: &mut [Line]) -> bool {
    match ui.field_text(ids.qty).trim().replace(',', ".").parse::<f64>() {
        Ok(v) if v.is_finite() && v >= 0.0 => {
            ui.set_invalid(ids.qty, false);
            if let Some(l) = data.first_mut() {
                l.qty = v;
            }
            refresh(ui, ids, data);
            true
        }
        _ => {
            ui.set_invalid(ids.qty, true);
            false
        }
    }
}

/// What the sample app does with the screen's events.
pub fn handle(ui: &mut Ui, ids: &Ids, data: &mut [Line], ev: hyperpane::widgets::UiEvent) {
    use hyperpane::widgets::UiEvent::*;
    match ev {
        Changed(id) if id == ids.qty => {
            apply_qty(ui, ids, data);
        }
        Changed(id) if id == ids.tax => refresh(ui, ids, data),
        Clicked(id) if id == ids.cancel => ui.open(ids.dialog),
        Clicked(id) if id == ids.dialog_keep || id == ids.dialog_discard => ui.close(ids.dialog),
        _ => {}
    }
}
