//! The dashboard sample: four live numbers, two line charts, a bar chart and a table of
//! services with sparklines, all updated by `tick` (30 times a second in the window). The
//! data comes from a seeded generator, so every run and every test sees the same frames.
//!
//! It measures what continuous redraws cost on the CPU: the input of the CPU/GPU rule in
//! `docs/roadmap.md`. Needs `screen.rs` included next to it as `crate::screen`.
#![allow(dead_code)]

use crate::screen::{fonts, theme_for, Palette};
use hyperpane::canvas::{Canvas, Color, Rect};
use hyperpane::chart::{self, BarChart, LineChart, Series};
use hyperpane::platform::TitleBar;
use hyperpane::widgets::{Align, Button, Icon, Id, Label, Len, Style, Ui};
use std::cell::RefCell;
use std::rc::Rc;

/// Samples kept per line.
pub const HISTORY: usize = 120;
pub const SERVICES: [&str; 8] = ["api", "auth", "billing", "search", "storage", "mailer", "reports", "webhooks"];

/// A small deterministic generator (xorshift), so frames are reproducible.
#[derive(Clone)]
pub struct Rng(u64);
impl Rng {
    pub fn next(&mut self) -> f64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 11) as f64 / (1u64 << 53) as f64
    }
}

pub struct Data {
    pub rng: Rng,
    pub ticks: u64,
    pub requests: Vec<f64>,
    pub errors: Vec<f64>,
    pub p50: Vec<f64>,
    pub p99: Vec<f64>,
    pub per_service: Vec<Vec<f64>>,
    pub regions: [f64; 5],
}

impl Data {
    pub fn new() -> Data {
        let mut d = Data { rng: Rng(0x9E37_79B9_7F4A_7C15), ticks: 0, requests: Vec::new(), errors: Vec::new(), p50: Vec::new(), p99: Vec::new(), per_service: vec![Vec::new(); SERVICES.len()], regions: [0.0; 5] };
        for _ in 0..HISTORY {
            d.step();
        }
        d
    }

    /// One new sample of everything.
    pub fn step(&mut self) {
        let t = self.ticks as f64 / 30.0;
        let push = |v: &mut Vec<f64>, x: f64| {
            v.push(x);
            if v.len() > HISTORY {
                v.remove(0);
            }
        };
        let wave = (t * 0.7).sin() * 0.5 + (t * 0.13).sin() * 0.5;
        let req = 1800.0 + 600.0 * wave + 180.0 * self.rng.next();
        push(&mut self.requests, req);
        push(&mut self.errors, (req * (0.004 + 0.01 * self.rng.next().powi(4))).max(0.0));
        let p50 = 42.0 + 6.0 * wave + 4.0 * self.rng.next();
        push(&mut self.p50, p50);
        push(&mut self.p99, p50 * (2.6 + 0.8 * self.rng.next().powi(3)));
        for (i, s) in self.per_service.iter_mut().enumerate() {
            let x = 20.0 + 10.0 * ((t * (0.3 + i as f64 * 0.11)).sin() + 1.0) + 6.0 * self.rng.next();
            s.push(x);
            if s.len() > 40 {
                s.remove(0);
            }
        }
        for (i, r) in self.regions.iter_mut().enumerate() {
            *r = 300.0 + 120.0 * ((t * 0.2 + i as f64).sin() + 1.0) + 40.0 * i as f64;
        }
        self.ticks += 1;
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub kpis: [Id; 4],
    pub requests_chart: Id,
    pub latency_chart: Id,
    pub regions_chart: Id,
    pub service_values: Vec<Id>,
    pub sparklines: Vec<Id>,
}

pub fn build(p: &Palette) -> (Ui, Ids, Rc<RefCell<Data>>) {
    let f = fonts();
    let p = *p;
    let th = theme_for(&p);
    let data = Rc::new(RefCell::new(Data::new()));
    let mut ui = Ui::new(th);

    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center));
    ui.text(bar, Label::new("Hyperpane · Live dashboard", f.sans, 13.0, p.body), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    let page = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(24.0, 12.0, 24.0, 20.0).gap(16.0));
    let card = |ui: &mut Ui, parent: Id, w: Len, h: Len| ui.column(parent, Style::new().w(w).h(h).pad(16.0, 12.0, 16.0, 12.0).gap(6.0).radius(10.0).border(1.0, p.line).fill(p.side));

    // KPI tiles.
    let kpi_row = ui.row(page, Style::new().w(Len::Fill(1.0)).gap(16.0));
    let mut kpis = [0; 4];
    for (i, name) in ["Requests / s", "Error rate", "p50 latency", "p99 latency"].iter().enumerate() {
        let c = card(&mut ui, kpi_row, Len::Fill(1.0), Len::Px(84.0));
        ui.text(c, Label::new(name, f.sans_med, 12.5, p.muted), Style::new());
        kpis[i] = ui.text(c, Label::new("", f.tab_bold, 26.0, p.ink), Style::new());
    }

    // Two line charts.
    let charts = ui.row(page, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(16.0));
    let paint = |d: &Rc<RefCell<Data>>, which: u8| {
        let d = d.clone();
        let (accent, warn) = (p.accent, Color::hex(0xD9822B));
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let d = d.borrow();
            let ch = match which {
                0 => LineChart { series: vec![Series { values: d.requests.clone(), color: accent, area_alpha: 40 }], axis_label: |v| format!("{}", v.round()), from_zero: true },
                _ => LineChart {
                    series: vec![Series { values: d.p99.clone(), color: warn, area_alpha: 0 }, Series { values: d.p50.clone(), color: accent, area_alpha: 30 }],
                    axis_label: |v| format!("{} ms", v.round()),
                    from_zero: true,
                },
            };
            chart::draw_lines(c, r, &ch, &th);
        }) as hyperpane::widgets::PaintFn
    };
    let c1 = card(&mut ui, charts, Len::Fill(1.0), Len::Fill(1.0));
    ui.text(c1, Label::new("Requests per second", f.sans_semi, 13.0, p.ink), Style::new());
    let requests_chart = ui.custom(c1, paint(&data, 0), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let c2 = card(&mut ui, charts, Len::Fill(1.0), Len::Fill(1.0));
    ui.text(c2, Label::new("Latency, p50 and p99", f.sans_semi, 13.0, p.ink), Style::new());
    let latency_chart = ui.custom(c2, paint(&data, 1), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Regions (bars) and the services table with sparklines.
    let lower = ui.row(page, Style::new().w(Len::Fill(1.0)).h(Len::Px(250.0)).gap(16.0));
    let c3 = card(&mut ui, lower, Len::Px(380.0), Len::Fill(1.0));
    ui.text(c3, Label::new("Requests by region", f.sans_semi, 13.0, p.ink), Style::new());
    let d3 = data.clone();
    let regions_chart = ui.custom(
        c3,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let d = d3.borrow();
            let bc = BarChart { labels: ["EU", "US-E", "US-W", "APAC", "LATAM"].map(String::from).to_vec(), values: d.regions.to_vec(), value_labels: d.regions.iter().map(|v| format!("{}", v.round())).collect(), axis_label: |v| format!("{}", v.round()) };
            chart::draw(c, r, &bc, &th);
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)),
    );
    let c4 = card(&mut ui, lower, Len::Fill(1.0), Len::Fill(1.0));
    let table = ui.row(c4, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(24.0));
    let mut service_values = Vec::new();
    let mut sparklines = Vec::new();
    for half in [&SERVICES[..4], &SERVICES[4..]] {
        let col = ui.column(table, Style::new().w(Len::Fill(1.0)).gap(4.0));
        for name in half {
            let i = SERVICES.iter().position(|s| s == name).unwrap();
            let row = ui.row(col, Style::new().w(Len::Fill(1.0)).h(Len::Px(50.0)).cross(Align::Center).gap(10.0));
            ui.text(row, Label::new(name, f.sans_med, 13.5, p.ink), Style::new().w(Len::Px(80.0)));
            let d = data.clone();
            let color = p.accent;
            sparklines.push(ui.custom(row, Rc::new(move |c: &mut dyn Canvas, r: Rect| chart::draw_sparkline(c, r, &d.borrow().per_service[i], color)), Style::new().w(Len::Fill(1.0)).h(Len::Px(26.0))));
            service_values.push(ui.text(row, Label::new("", f.tab_med, 13.5, p.body).align(Align::End), Style::new().w(Len::Px(64.0))));
        }
    }

    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, kpis, requests_chart, latency_chart, regions_chart, service_values, sparklines };
    refresh(&mut ui, &ids, &data.borrow());
    (ui, ids, data)
}

/// Writes the numbers and marks the charts for repainting.
pub fn refresh(ui: &mut Ui, ids: &Ids, d: &Data) {
    let last = |v: &Vec<f64>| v.last().copied().unwrap_or(0.0);
    let req = last(&d.requests);
    ui.set_text(ids.kpis[0], &format!("{}", req.round()));
    ui.set_text(ids.kpis[1], &format!("{:.2} %", 100.0 * last(&d.errors) / req.max(1.0)));
    ui.set_text(ids.kpis[2], &format!("{:.1} ms", last(&d.p50)));
    ui.set_text(ids.kpis[3], &format!("{:.0} ms", last(&d.p99)));
    for (i, &id) in ids.service_values.iter().enumerate() {
        ui.set_text(id, &format!("{:.1} ms", last(&d.per_service[i])));
    }
    for &id in [ids.requests_chart, ids.latency_chart, ids.regions_chart].iter().chain(&ids.sparklines) {
        ui.mark_dirty(id);
    }
}

/// One frame of live data.
pub fn tick(ui: &mut Ui, ids: &Ids, data: &Rc<RefCell<Data>>) {
    data.borrow_mut().step();
    refresh(ui, ids, &data.borrow());
}
