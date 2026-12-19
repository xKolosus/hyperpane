//! The ledger sample: up to a million invoices in a virtual list, with a header, filter as
//! you type, sorting and keyboard selection. Each invoice is computed from its number, so
//! the only memory per row is one `u32` in the current order: what grows with the row count
//! is that vector, not the widget tree.
//!
//! Needs `screen.rs` included next to it as `crate::screen`.
#![allow(dead_code)]

use crate::screen::{fonts, money, theme_for, Palette};
use hyperpane::canvas::Color;
use hyperpane::platform::TitleBar;
use hyperpane::table::{self, Column};
use hyperpane::widgets::{Align, Button, Choice, Field, Icon, Id, Label, Len, Style, Ui, UiEvent};
use std::cell::RefCell;
use std::rc::Rc;

pub const ROW_H: f32 = 36.0;
const CLIENTS: [&str; 24] = [
    "Northwind Renovations", "Contoso Builders", "Fabrikam Homes", "Adatum Interiors", "Litware Roofing", "Proseware Kitchens", "Tailspin Tiling", "Wingtip Carpentry",
    "Alpine Stoneworks", "Blue Yonder Plumbing", "Coho Electrics", "Datum Glazing", "Fourth Coffee Fitouts", "Graphic Design Studio", "Humongous Insurance", "Lucerne Painting",
    "Margie's Travel Lofts", "Nod Publishers", "Relecloud Offices", "Southridge Video", "Trey Research Labs", "VanArsdel Apartments", "Wide World Importers", "Woodgrove Bank",
];
pub const STATUSES: [&str; 4] = ["Paid", "Sent", "Draft", "Overdue"];
pub const SORTS: [&str; 4] = ["Newest first", "Oldest first", "Largest amount", "Client A–Z"];

fn hash(i: u32) -> u64 {
    let mut x = i as u64 ^ 0x9E37_79B9_7F4A_7C15;
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// One invoice, computed from its index.
pub struct Invoice {
    pub number: String,
    pub date: String,
    pub client: usize,
    pub cents: i64,
    pub status: usize,
}

pub fn client_of(i: u32) -> usize {
    (hash(i) % CLIENTS.len() as u64) as usize
}
pub fn cents_of(i: u32) -> i64 {
    (hash(i) >> 8) as i64 % 4_800_000 + 2_500
}
/// Days since 2020-01-01; later invoices are newer.
pub fn day_of(i: u32, n: u32) -> u32 {
    (i as u64 * 2_500 / n.max(1) as u64) as u32
}

pub fn invoice(i: u32, n: u32) -> Invoice {
    let d = day_of(i, n);
    let (y, rest) = (2020 + d / 365, d % 365);
    let (m, day) = (rest / 31 + 1, rest % 31 % 28 + 1);
    Invoice { number: format!("F-{:07}", i + 1), date: format!("{y}-{m:02}-{day:02}"), client: client_of(i), cents: cents_of(i), status: ((hash(i) >> 40) % 4) as usize }
}

pub struct Data {
    pub n: u32,
    /// The rows shown, in order: indices of invoices.
    pub order: Vec<u32>,
    pub query: String,
    pub sort: usize,
}

impl Data {
    pub fn new(n: u32) -> Data {
        let mut d = Data { n, order: Vec::new(), query: String::new(), sort: 0 };
        d.apply();
        d
    }

    /// Recomputes the shown rows from the query and the sort. Returns milliseconds.
    pub fn apply(&mut self) -> f64 {
        let t = std::time::Instant::now();
        let q = self.query.trim().to_lowercase();
        let wanted: Vec<bool> = CLIENTS.iter().map(|c| q.is_empty() || c.to_lowercase().contains(&q)).collect();
        let by_number = !q.is_empty() && q.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'f');
        let digits: String = q.chars().filter(|c| c.is_ascii_digit()).collect();
        self.order = (0..self.n)
            .filter(|&i| wanted[client_of(i)] || (by_number && !digits.is_empty() && format!("{:07}", i + 1).contains(&digits)))
            .collect();
        let n = self.n;
        match self.sort {
            0 => self.order.reverse(),
            1 => {}
            2 => self.order.sort_unstable_by_key(|&i| std::cmp::Reverse(cents_of(i))),
            _ => {}
        }
        // By client name (sorted names, not their indices), newest first within a client.
        if self.sort == 3 {
            let mut rank: Vec<usize> = (0..CLIENTS.len()).collect();
            rank.sort_by_key(|&c| CLIENTS[c]);
            let mut pos = vec![0; CLIENTS.len()];
            for (r, &c) in rank.iter().enumerate() {
                pos[c] = r;
            }
            self.order.sort_by_key(|&i| (pos[client_of(i)], std::cmp::Reverse(day_of(i, n))));
        }
        t.elapsed().as_secs_f64() * 1000.0
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub search: Id,
    pub sort: Id,
    pub count: Id,
    pub list: Id,
    pub detail: Id,
}

pub fn columns() -> Vec<Column> {
    vec![
        Column::new("Number", 110.0, Align::Start),
        Column::new("Date", 100.0, Align::Start),
        Column::new("Client", 0.0, Align::Start),
        Column::new("Status", 90.0, Align::Start),
        Column::new("Amount", 130.0, Align::End),
    ]
}

fn status_colors(p: &Palette, s: usize) -> (Color, Color) {
    let dark = p.bg.r < 128;
    match (s, dark) {
        (0, false) => (Color::hex(0x1E7A46), Color::hex(0xE3F4EA)),
        (0, true) => (Color::hex(0x7FD6A2), Color::hex(0x1C3327)),
        (1, false) => (Color::hex(0x2F5BD3), Color::hex(0xE3EAFB)),
        (1, true) => (Color::hex(0x9DB6FF), Color::hex(0x22304F)),
        (2, _) => (p.muted, p.chip),
        (_, false) => (Color::hex(0xB3261E), Color::hex(0xFBE5E3)),
        (_, true) => (Color::hex(0xFF9B93), Color::hex(0x43201E)),
    }
}

pub fn build(n: u32, pal: &Palette) -> (Ui, Ids, Rc<RefCell<Data>>) {
    let f = fonts();
    let p = *pal;
    let data = Rc::new(RefCell::new(Data::new(n)));
    let mut ui = Ui::new(theme_for(&p));

    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center));
    ui.text(bar, Label::new("Hyperpane · Ledger sample", f.sans, 13.0, p.body), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    let head = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad(28.0, 14.0, 28.0, 12.0).gap(12.0));
    let title = ui.row(head, Style::new().w(Len::Fill(1.0)).cross(Align::Center).gap(14.0));
    ui.text(title, Label::new("Invoices", f.serif, 26.0, p.ink), Style::new());
    let count = ui.text(title, Label::new("", f.tab, 13.0, p.muted), Style::new().w(Len::Fill(1.0)));
    let tools = ui.row(head, Style::new().w(Len::Fill(1.0)).gap(12.0).cross(Align::Center));
    let search = ui.field(tools, Field::new("", f.sans, 14.0, p.ink).placeholder("Filter by client or number", p.muted), Style::new().w(Len::Px(340.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, p.line).fill(p.bg));
    ui.column(tools, Style::new().w(Len::Fill(1.0)));
    let sort = ui.choice(tools, Choice::new(&SORTS, 0, f.sans, 14.0, p.ink), Style::new().w(Len::Px(180.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, p.line).fill(p.bg));

    let cols = columns();
    let row_style = Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)).pad(28.0, 0.0, 28.0, 0.0).gap(16.0).cross(Align::Center);
    let root = ui.root;
    let header = table::header(&mut ui, root, &cols, row_style, f.sans_med, 12.0, p.muted);
    ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(p.line));

    // The rows: five cells built once per pooled row, filled by `bind`.
    let make_cols = cols.clone();
    let make = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.nodes[row].style = Style::new().w(Len::Fill(1.0)).h(Len::Px(ROW_H)).pad(28.0, 0.0, 28.0, 0.0).gap(16.0).cross(Align::Center);
        for (k, c) in make_cols.iter().enumerate() {
            let font = match k {
                0 | 1 | 4 => f.tab,
                _ => f.sans,
            };
            if k == 3 {
                let cell = ui.row(row, c.style());
                ui.text(cell, Label::new("", f.sans_med, 12.0, p.ink), Style::new().pad(8.0, 2.0, 8.0, 2.0).radius(9.0));
            } else {
                ui.text(row, Label::new("", font, 13.5, if k == 4 { p.ink } else { p.body }).align(c.align), c.style());
            }
        }
    });
    let bind_data = data.clone();
    let bind = Rc::new(move |ui: &mut Ui, row: Id, i: usize| {
        let d = bind_data.borrow();
        let Some(&inv) = d.order.get(i) else { return };
        let inv = invoice(inv, d.n);
        let cells = ui.nodes[row].children.clone();
        ui.set_text(cells[0], &inv.number);
        ui.set_text(cells[1], &inv.date);
        ui.set_text(cells[2], CLIENTS[inv.client]);
        let chip = ui.nodes[cells[3]].children[0];
        ui.set_text(chip, STATUSES[inv.status]);
        let (ink, bg) = status_colors(&p, inv.status);
        ui.set_color(chip, ink);
        ui.set_fill(chip, Some(bg));
        ui.set_text(cells[4], &money(inv.cents));
    });
    let list = ui.virtual_list(ui.root, data.borrow().order.len(), ROW_H, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    // Screen readers get a table: the header row's texts name the columns of each row's cells.
    let titles = ui.nodes[header].children.clone();
    ui.set_columns(list, &titles);
    ui.set_name(list, "Invoices");
    ui.set_name(sort, "Sort");

    let foot = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(44.0)).pad(28.0, 0.0, 28.0, 0.0).cross(Align::Center).fill(p.side));
    let detail = ui.text(foot, Label::new("", f.sans, 13.0, p.body), Style::new().w(Len::Fill(1.0)));

    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, search, sort, count, list, detail };
    refresh(&mut ui, &ids, &data.borrow(), None);
    (ui, ids, data)
}

/// Writes the count and the selected invoice; `ms` is how long the last filter or sort took.
pub fn refresh(ui: &mut Ui, ids: &Ids, d: &Data, ms: Option<f64>) {
    let shown = d.order.len();
    let took = ms.map_or(String::new(), |m| format!("  ·  {m:.1} ms"));
    ui.set_text(ids.count, &format!("{} invoices  ·  {} shown{took}", group(d.n as usize), group(shown)));
    let sel = ui.virtual_selected(ids.list).and_then(|s| d.order.get(s).copied());
    let text = match sel {
        Some(i) => {
            let inv = invoice(i, d.n);
            format!("{}  ·  {}  ·  {}  ·  {}", inv.number, CLIENTS[inv.client], STATUSES[inv.status], money(inv.cents))
        }
        None => "Select an invoice with the arrows or the mouse; Enter opens it.".into(),
    };
    ui.set_text(ids.detail, &text);
}

fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// What the sample does with events. Returns true when the shown rows changed.
pub fn handle(ui: &mut Ui, ids: &Ids, data: &Rc<RefCell<Data>>, ev: UiEvent) -> bool {
    let changed = match ev {
        UiEvent::Changed(id) if id == ids.search => {
            data.borrow_mut().query = ui.field_text(id).to_string();
            true
        }
        UiEvent::Changed(id) if id == ids.sort => {
            data.borrow_mut().sort = ui.choice_selected(id);
            true
        }
        UiEvent::Changed(id) if id == ids.list => {
            refresh(ui, ids, &data.borrow(), None);
            false
        }
        _ => false,
    };
    if changed {
        let ms = data.borrow_mut().apply();
        let shown = data.borrow().order.len();
        ui.set_virtual_count(ids.list, shown);
        ui.select_row(ids.list, None);
        if let hyperpane::widgets::Kind::List { scroll, .. } = &mut ui.nodes[ids.list].kind {
            *scroll = 0.0;
        }
        refresh(ui, ids, &data.borrow(), Some(ms));
    }
    changed
}
