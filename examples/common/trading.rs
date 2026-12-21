//! The trading terminal sample (finance): dark and dense, tabular figures everywhere, a
//! watchlist of 40 symbols taking about 400 price updates a second with every changed cell
//! flashing green or red and fading, a candlestick chart of the chosen symbol (its grid
//! cached), a live order book with depth bars and a scrolling tape of trades.
//!
//! The market is simulated from a fixed seed, so every run and every test sees the same
//! prices at the same frame. What it stresses: hundreds of small changes a second, each
//! repainting only its cell, merged into a few rectangles per frame.
//!
//! Needs `screen.rs` included next to it as `crate::screen` (fonts).
#![allow(dead_code)]

use crate::screen::fonts;
use hyperpane::canvas::{Canvas, Color, Rect};
use hyperpane::platform::TitleBar;
use hyperpane::text::shape;
use hyperpane::widgets::{Align, Button, Icon, Id, Label, Len, Style, Ui};
use hyperpane::Theme;
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

pub const BG: Color = Color::hex(0x0B0E11);
pub const PANEL: Color = Color::hex(0x12161C);
pub const LINE: Color = Color::hex(0x1E242C);
pub const INK: Color = Color::hex(0xD1D4DC);
pub const DIM: Color = Color::hex(0x6E7681);
pub const UP: Color = Color::hex(0x16C784);
pub const DOWN: Color = Color::hex(0xEA3943);
pub const GOLD: Color = Color::hex(0xF0B90B);
pub const ROW_SEL: Color = Color::hex(0x1A2029);

/// Symbols and their opening prices.
const SYMBOLS: [(&str, f64); 40] = [
    ("NWND", 184.20), ("CNTS", 62.75), ("FBRK", 412.10), ("ADTM", 28.44), ("LTSP", 95.60), ("WDGV", 151.33), ("HMNG", 73.18), ("TLSP", 12.05),
    ("NDPB", 233.90), ("BLYD", 47.72), ("CHEL", 318.45), ("FRTH", 21.67), ("MRGT", 88.12), ("LCRN", 140.00), ("STHR", 9.84), ("WWIM", 266.40),
    ("DTMG", 54.91), ("PRSW", 77.03), ("ALPN", 199.99), ("RDGE", 36.28), ("OAKS", 120.55), ("VLTA", 15.42), ("QRTZ", 302.80), ("MPLE", 64.37),
    ("SLTE", 43.06), ("CDAR", 171.24), ("BRCH", 26.90), ("PINE", 58.15), ("ELMW", 112.60), ("ASPN", 84.48), ("WLLW", 31.77), ("SPRC", 205.12),
    ("FIRC", 69.95), ("HZEL", 17.38), ("LRCH", 97.21), ("TEAK", 248.66), ("EBNY", 39.54), ("RWOD", 133.07), ("BALS", 22.83), ("YEWS", 79.40),
];
/// Price updates a second across the watchlist.
pub const UPDATES_PER_SECOND: f64 = 400.0;
/// Seconds a changed cell keeps fading from its flash.
const FLASH: f32 = 0.3;
const BOOK_LEVELS: usize = 12;
const TAPE: usize = 22;
const CANDLES: usize = 64;
/// The sum of 1 / (k + 1)^1.6 over the 40 symbols (the busiest-first shares).
const ZIPF_TOTAL: f64 = 2.1049;

#[derive(Clone, Copy)]
pub struct Candle {
    pub open: f64,
    pub high: f64,
    pub low: f64,
    pub close: f64,
    pub volume: f64,
}

pub struct Sym {
    pub name: &'static str,
    pub open: f64,
    pub price: f64,
    pub volume: u64,
    /// Seconds left of each cell's flash (last, change, volume), and its direction.
    pub flash: f32,
    pub up: bool,
    pub candles: Vec<Candle>,
}

pub struct Trade {
    pub price: f64,
    pub size: u32,
    pub buy: bool,
    pub at: f32,
}

/// One side of the order book: (price, size) by level.
pub type Side = Vec<(f64, u32)>;

pub struct State {
    pub t: f32,
    pub sel: usize,
    pub syms: Vec<Sym>,
    pub tape: VecDeque<Trade>,
    /// Bids, asks.
    pub book: (Side, Side),
    pub updates: u64,
    /// Updates owed from fractions of the last frames.
    owed: f64,
    rng: u64,
    /// The chart's grid key: changes when the symbol or the price range does.
    pub grid_key: u64,
    /// Bumped when the chart's candles change, so it repaints only then.
    pub chart_version: u64,
    /// The whole chart must repaint (a new candle, a new range, another symbol); otherwise
    /// a tick repaints only the last candle and the price line's old and new strips.
    pub chart_full: bool,
    /// Where the price line was last drawn (logical y).
    pub drawn_y: std::cell::Cell<Option<f32>>,
    candle_clock: f32,
}

impl State {
    pub fn new() -> State {
        let mut s = State { t: 0.0, sel: 0, syms: Vec::new(), tape: VecDeque::new(), book: (Vec::new(), Vec::new()), updates: 0, owed: 0.0, rng: 0x9E37_79B9_7F4A_7C15, grid_key: 0, chart_version: 0, chart_full: true, drawn_y: std::cell::Cell::new(None), candle_clock: 0.0 };
        for (name, open) in SYMBOLS {
            // A history of candles walked back from the opening price.
            let mut candles = Vec::with_capacity(CANDLES);
            let mut p = open * (1.0 + (s.rand() - 0.5) * 0.08);
            for _ in 0..CANDLES {
                let o = p;
                let c = o * (1.0 + (s.rand() - 0.5) * 0.02);
                let hi = o.max(c) * (1.0 + s.rand() * 0.006);
                let lo = o.min(c) * (1.0 - s.rand() * 0.006);
                candles.push(Candle { open: o, high: hi, low: lo, close: c, volume: 600.0 + s.rand() * 2400.0 });
                p = c;
            }
            let volume = (s.rand() * 2e6) as u64 + 100_000;
            s.syms.push(Sym { name, open, price: p, volume, flash: 0.0, up: true, candles });
        }
        s.rebuild_book();
        s.grid_key = s.chart_key();
        s
    }

    /// Uniform in [0, 1) (xorshift64*), the same every run.
    fn rand(&mut self) -> f64 {
        self.rng ^= self.rng >> 12;
        self.rng ^= self.rng << 25;
        self.rng ^= self.rng >> 27;
        (self.rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }

    pub fn selected(&self) -> &Sym {
        &self.syms[self.sel]
    }

    /// The order book around the selected symbol's price.
    fn rebuild_book(&mut self) {
        let p = self.syms[self.sel].price;
        let tick = (p * 0.0004).max(0.01);
        let mut bids = Vec::with_capacity(BOOK_LEVELS);
        let mut asks = Vec::with_capacity(BOOK_LEVELS);
        for i in 0..BOOK_LEVELS {
            let size_b = (self.rand() * 900.0 + 50.0 + i as f64 * 60.0) as u32;
            let size_a = (self.rand() * 900.0 + 50.0 + i as f64 * 60.0) as u32;
            bids.push((p - tick * (i as f64 + 0.5), size_b));
            asks.push((p + tick * (i as f64 + 0.5), size_a));
        }
        self.book = (bids, asks);
    }

    /// The grid's key: the symbol and its price range rounded, so new extremes redraw it.
    fn chart_key(&self) -> u64 {
        let c = &self.syms[self.sel].candles;
        let (lo, hi) = c.iter().fold((f64::MAX, f64::MIN), |(l, h), k| (l.min(k.low), h.max(k.high)));
        let (lo, hi) = nice_range(lo, hi);
        0x7_0000_0000 ^ (self.sel as u64) << 40 ^ (lo * 100.0) as u64 ^ ((hi * 100.0) as u64) << 20
    }

    /// The market moves on by `dt` seconds. Returns the symbols whose prices changed.
    pub fn step(&mut self, dt: f32) -> Vec<usize> {
        self.t += dt;
        for s in &mut self.syms {
            s.flash = (s.flash - dt).max(0.0);
        }
        self.owed += UPDATES_PER_SECOND * dt as f64;
        let mut changed = Vec::new();
        while self.owed >= 1.0 {
            self.owed -= 1.0;
            // A few busy symbols and many quiet ones, as in a real market: the k-th busiest
            // takes a share in proportion to 1 / (k + 1)^1.6.
            let u = self.rand() * ZIPF_TOTAL;
            let mut acc = 0.0;
            let mut i = self.syms.len() - 1;
            for k in 0..self.syms.len() {
                acc += 1.0 / ((k + 1) as f64).powf(1.6);
                if u < acc {
                    i = k;
                    break;
                }
            }
            let r = self.rand() - 0.5;
            let size = (self.rand() * 400.0) as u32 + 1;
            let s = &mut self.syms[i];
            let old = s.price;
            s.price = (s.price * (1.0 + r * 0.0016)).max(0.5);
            s.volume += size as u64;
            s.up = s.price >= old;
            s.flash = FLASH;
            if let Some(last) = s.candles.last_mut() {
                last.close = s.price;
                last.high = last.high.max(s.price);
                last.low = last.low.min(s.price);
                last.volume += size as f64 / 25.0;
            }
            self.updates += 1;
            if i == self.sel {
                self.tape.push_front(Trade { price: self.syms[i].price, size, buy: r > 0.0, at: self.t });
                self.tape.truncate(TAPE);
                self.chart_version += 1;
            }
            if !changed.contains(&i) {
                changed.push(i);
            }
        }
        // A new candle every 2 s for every symbol.
        self.candle_clock += dt;
        if self.candle_clock >= 2.0 {
            self.candle_clock -= 2.0;
            for s in &mut self.syms {
                let p = s.price;
                s.candles.remove(0);
                s.candles.push(Candle { open: p, high: p, low: p, close: p, volume: 0.0 });
            }
            self.chart_version += 1;
            self.chart_full = true;
        }
        // The book shifts every frame: sizes change at a few levels.
        let p = self.syms[self.sel].price;
        let tick = (p * 0.0004).max(0.01);
        for i in 0..BOOK_LEVELS {
            let (rb, ra) = (self.rand(), self.rand());
            let b = &mut self.book.0[i];
            b.0 = p - tick * (i as f64 + 0.5);
            if rb < 0.35 {
                b.1 = ((b.1 as f64) * (0.8 + rb)).max(20.0) as u32;
            }
            let a = &mut self.book.1[i];
            a.0 = p + tick * (i as f64 + 0.5);
            if ra < 0.35 {
                a.1 = ((a.1 as f64) * (0.8 + ra)).max(20.0) as u32;
            }
        }
        let key = self.chart_key();
        if key != self.grid_key {
            self.grid_key = key;
            self.chart_version += 1;
            self.chart_full = true;
        }
        changed
    }

    pub fn select(&mut self, i: usize) {
        if i < self.syms.len() && i != self.sel {
            self.sel = i;
            self.tape.clear();
            self.rebuild_book();
            self.grid_key = self.chart_key();
            self.chart_version += 1;
            self.chart_full = true;
        }
    }
}

/// A price axis that starts and ends on round numbers.
fn nice_range(lo: f64, hi: f64) -> (f64, f64) {
    let span = (hi - lo).max(1e-6);
    let step = hyperpane::chart::nice_step(span / 5.0);
    ((lo / step).floor() * step, (hi / step).ceil() * step)
}

pub struct RowIds {
    pub row: Id,
    pub last: Id,
    pub change: Id,
    pub volume: Id,
}

pub struct Ids {
    pub bar: TitleBar,
    pub rows: Vec<RowIds>,
    pub chart: Id,
    pub chart_title: Id,
    pub chart_price: Id,
    pub book: Id,
    pub tape: Id,
    pub status: Id,
}

pub fn theme() -> Theme {
    let f = fonts();
    Theme { bg: BG, ink: INK, muted: DIM, accent: GOLD, selection: Color::hex(0x2A3340), error: DOWN, scrollbar: DIM.alpha(110), grid: LINE, axis: LINE, font: f.sans, font_numeric: f.tab, font_numeric_strong: f.tab_med }
}

fn money(v: f64) -> String {
    let s = format!("{:.2}", v);
    let (int, dec) = s.split_once('.').unwrap_or((&s, "00"));
    let mut out = String::new();
    for (i, ch) in int.chars().enumerate() {
        if i > 0 && (int.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{out}.{dec}")
}

fn volume(v: u64) -> String {
    if v >= 1_000_000 {
        format!("{:.2}M", v as f64 / 1e6)
    } else {
        format!("{:.1}K", v as f64 / 1e3)
    }
}

/// The chart's geometry in `r`: the price plot, the volume strip, the price range.
fn chart_geom(r: Rect, s: &State) -> (Rect, Rect, f64, f64) {
    let sym = s.selected();
    let (lo, hi) = sym.candles.iter().fold((f64::MAX, f64::MIN), |(l, h), k| (l.min(k.low), h.max(k.high)));
    let (lo, hi) = nice_range(lo, hi);
    let plot = Rect::new(r.x, r.y + 4.0, r.w - 64.0, r.h * 0.78 - 8.0);
    let vol = Rect::new(r.x, plot.bottom() + 8.0, plot.w, r.bottom() - plot.bottom() - 8.0);
    (plot, vol, lo, hi)
}

/// The chart: a cached grid with price labels, then candles and volume over it.
fn draw_chart(c: &mut dyn Canvas, r: Rect, s: &State) {
    let f = fonts();
    let sym = s.selected();
    let (plot, vol, lo, hi) = chart_geom(r, s);
    let y_of = |p: f64| plot.y + plot.h - ((p - lo) / (hi - lo)) as f32 * plot.h;
    // The grid and its labels change only with the range: drawn once per range.
    c.draw_cached(s.grid_key, r, &|c, _| {
        let step = hyperpane::chart::nice_step((hi - lo) / 5.0);
        let mut p = lo;
        while p <= hi + step * 0.01 {
            let y = y_of(p).round() + 0.5;
            c.line(plot.x, y, plot.right(), y, LINE, 1.0);
            let run = shape(f.tab, 11.5, &money(p));
            c.draw_text(&run, plot.right() + 8.0, y + 4.0, DIM);
            p += step;
        }
        c.line(vol.x, vol.y - 4.0, vol.right(), vol.y - 4.0, LINE, 1.0);
    });
    let n = sym.candles.len();
    let w = plot.w / n as f32;
    let vmax = sym.candles.iter().map(|k| k.volume).fold(1.0, f64::max);
    for (i, k) in sym.candles.iter().enumerate() {
        let x = plot.x + i as f32 * w;
        let col = if k.close >= k.open { UP } else { DOWN };
        let mid = (x + w / 2.0).round() + 0.5;
        c.line(mid, y_of(k.high), mid, y_of(k.low), col, 1.0);
        let (yo, yc) = (y_of(k.open), y_of(k.close));
        let body = Rect::new(x + w * 0.18, yo.min(yc), w * 0.64, (yo - yc).abs().max(1.0));
        c.fill_rect(body, col);
        let vh = (k.volume / vmax) as f32 * (vol.h - 4.0);
        c.fill_rect(Rect::new(x + w * 0.18, vol.bottom() - vh, w * 0.64, vh), col.alpha(90));
    }
    // The last price: a dashed line and its tag on the axis.
    let y = y_of(sym.price).round() + 0.5;
    s.drawn_y.set(Some(y));
    let mut x = plot.x;
    while x < plot.right() {
        c.line(x, y, (x + 4.0).min(plot.right()), y, GOLD.alpha(160), 1.0);
        x += 8.0;
    }
    let tag = Rect::new(plot.right() + 2.0, y - 9.0, 62.0, 18.0);
    c.fill_round_rect(tag, 3.0, GOLD);
    let run = shape(f.tab_med, 11.5, &money(sym.price));
    c.draw_text(&run, tag.x + 6.0, y + 4.0, BG);
}

/// The order book: asks above (red), bids below (green), each with a depth bar.
fn draw_book(c: &mut dyn Canvas, r: Rect, s: &State) {
    let f = fonts();
    let row_h = (r.h / (BOOK_LEVELS * 2 + 1) as f32).floor();
    let max = s.book.0.iter().chain(s.book.1.iter()).map(|l| l.1).max().unwrap_or(1) as f32;
    let row = |c: &mut dyn Canvas, i: usize, price: f64, size: u32, col: Color| {
        let y = r.y + i as f32 * row_h;
        let bw = r.w * size as f32 / max;
        c.fill_rect(Rect::new(r.right() - bw, y + 1.0, bw, row_h - 2.0), col.alpha(38));
        let p = shape(f.tab, 12.0, &money(price));
        c.draw_text(&p, r.x + 4.0, y + row_h * 0.72, col);
        let q = shape(f.tab, 12.0, &size.to_string());
        c.draw_text(&q, r.right() - q.width - 6.0, y + row_h * 0.72, INK);
    };
    for i in 0..BOOK_LEVELS {
        let (p, q) = s.book.1[BOOK_LEVELS - 1 - i];
        row(c, i, p, q, DOWN);
    }
    let y = r.y + BOOK_LEVELS as f32 * row_h;
    let sym = s.selected();
    let run = shape(f.tab_bold, 15.0, &money(sym.price));
    c.draw_text(&run, r.x + 4.0, y + row_h * 0.78, if sym.up { UP } else { DOWN });
    let spread = s.book.1[0].0 - s.book.0[0].0;
    let sp = shape(f.tab, 11.0, &format!("spread {:.2}", spread));
    c.draw_text(&sp, r.right() - sp.width - 6.0, y + row_h * 0.74, DIM);
    for i in 0..BOOK_LEVELS {
        let (p, q) = s.book.0[i];
        row(c, BOOK_LEVELS + 1 + i, p, q, UP);
    }
}

/// The tape: the latest trades of the selected symbol, newest on top.
fn draw_tape(c: &mut dyn Canvas, r: Rect, s: &State) {
    let f = fonts();
    let row_h = (r.h / TAPE as f32).floor().max(12.0);
    for (i, t) in s.tape.iter().enumerate() {
        let y = r.y + i as f32 * row_h;
        if y + row_h > r.bottom() {
            break;
        }
        let col = if t.buy { UP } else { DOWN };
        let p = shape(f.tab, 12.0, &money(t.price));
        c.draw_text(&p, r.x + 4.0, y + row_h * 0.72, col);
        let q = shape(f.tab, 12.0, &t.size.to_string());
        c.draw_text(&q, r.x + r.w * 0.55 - q.width, y + row_h * 0.72, INK);
        let secs = s.t - t.at;
        let a = shape(f.tab, 11.0, &format!("{:.1}s", secs.max(0.0)));
        c.draw_text(&a, r.right() - a.width - 6.0, y + row_h * 0.72, DIM);
    }
}

pub fn build() -> (Ui, Ids, Rc<RefCell<State>>) {
    let f = fonts();
    let state = Rc::new(RefCell::new(State::new()));
    let mut ui = Ui::new(theme());
    ui.nodes[ui.root].style.fill = Some(BG);
    let root = ui.root;

    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(36.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(14.0));
    ui.text(bar, Label::new("Markets", f.sans_semi, 14.0, GOLD), Style::new());
    let status = ui.text(bar, Label::new("", f.tab, 12.0, DIM), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, DIM), icon: Some(icon), hover_fill: ROW_SEL, press_fill: LINE, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 36.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 36.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 36.0));

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(8.0, 0.0, 8.0, 8.0).gap(8.0));

    // Watchlist: a header and a scrolling list of clickable rows.
    let wl = ui.column(body, Style::new().w(Len::Px(430.0)).h(Len::Fill(1.0)).fill(PANEL).radius(6.0).pad(0.0, 6.0, 0.0, 6.0));
    let cols: [(&str, f32, Align); 4] = [("Symbol", 92.0, Align::Start), ("Last", 110.0, Align::End), ("Chg %", 96.0, Align::End), ("Volume", 110.0, Align::End)];
    let head = ui.row(wl, Style::new().w(Len::Fill(1.0)).h(Len::Px(24.0)).pad(10.0, 0.0, 10.0, 0.0).cross(Align::Center));
    for (name, w, a) in cols {
        ui.text(head, Label::new(name, f.sans_med, 11.5, DIM).align(a), Style::new().w(Len::Px(w)));
    }
    let list = ui.list(wl, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    ui.set_name(list, "Watchlist");
    let mut rows = Vec::new();
    {
        let s = state.borrow();
        for sym in &s.syms {
            let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(24.0)).pad(10.0, 0.0, 10.0, 0.0).cross(Align::Center).clickable());
            let cell = |ui: &mut Ui, text: &str, (w, a, font, col): (f32, Align, hyperpane::text::Font, Color)| ui.text(row, Label::new(text, font, 12.5, col).align(a), Style::new().w(Len::Px(w)).h(Len::Px(20.0)).pad(4.0, 0.0, 4.0, 0.0).radius(3.0));
            cell(&mut ui, sym.name, (92.0, Align::Start, f.sans_semi, INK));
            let last = cell(&mut ui, &money(sym.price), (110.0, Align::End, f.tab, INK));
            let change = cell(&mut ui, "", (96.0, Align::End, f.tab, INK));
            let volume = cell(&mut ui, "", (110.0, Align::End, f.tab, DIM));
            rows.push(RowIds { row, last, change, volume });
        }
    }

    // Chart in the middle.
    let mid = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).fill(PANEL).radius(6.0).pad(12.0, 8.0, 8.0, 10.0).gap(4.0));
    let head = ui.row(mid, Style::new().w(Len::Fill(1.0)).h(Len::Px(28.0)).cross(Align::Center).gap(12.0));
    let chart_title = ui.text(head, Label::new("", f.sans_semi, 16.0, INK), Style::new());
    let chart_price = ui.text(head, Label::new("", f.tab_med, 14.0, UP), Style::new().w(Len::Fill(1.0)));
    let st = state.clone();
    let chart = ui.custom(mid, Rc::new(move |c: &mut dyn Canvas, r: Rect| draw_chart(c, r, &st.borrow())), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));

    // Book and tape on the right.
    let right = ui.column(body, Style::new().w(Len::Px(250.0)).h(Len::Fill(1.0)).gap(8.0));
    let bookp = ui.column(right, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.4)).fill(PANEL).radius(6.0).pad(8.0, 6.0, 4.0, 6.0).gap(2.0));
    ui.text(bookp, Label::new("Order book", f.sans_med, 12.0, DIM), Style::new());
    let st = state.clone();
    let book = ui.custom(bookp, Rc::new(move |c: &mut dyn Canvas, r: Rect| draw_book(c, r, &st.borrow())), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let tapep = ui.column(right, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).fill(PANEL).radius(6.0).pad(8.0, 6.0, 4.0, 6.0).gap(2.0));
    ui.text(tapep, Label::new("Trades", f.sans_med, 12.0, DIM), Style::new());
    let st = state.clone();
    let tape = ui.custom(tapep, Rc::new(move |c: &mut dyn Canvas, r: Rect| draw_tape(c, r, &st.borrow())), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    ui.set_name(chart, "Chart");
    ui.set_name(book, "Order book");
    ui.set_name(tape, "Trades");

    let ids = Ids { bar: TitleBar { height: 36.0, min, max, close }, rows, chart, chart_title, chart_price, book, tape, status };
    {
        let s = state.borrow();
        for i in 0..s.syms.len() {
            show_row(&mut ui, &ids, &s, i);
        }
        show_selection(&mut ui, &ids, &s, None);
    }
    (ui, ids, state)
}

/// A watchlist row's texts and flash.
fn show_row(ui: &mut Ui, ids: &Ids, s: &State, i: usize) {
    let (sym, r) = (&s.syms[i], &ids.rows[i]);
    let chg = (sym.price / sym.open - 1.0) * 100.0;
    ui.set_text(r.last, &money(sym.price));
    ui.set_text(r.change, &format!("{:+.2}%", chg));
    ui.set_color(r.change, if chg >= 0.0 { UP } else { DOWN });
    ui.set_text(r.volume, &volume(sym.volume));
    flash(ui, r.last, sym);
}

/// The flash behind a changed price: strong at once, gone after `FLASH` seconds.
fn flash(ui: &mut Ui, id: Id, sym: &Sym) {
    let k = sym.flash / FLASH;
    let fill = if k > 0.0 { Some((if sym.up { UP } else { DOWN }).alpha((k * 70.0) as u8)) } else { None };
    if ui.nodes[id].style.fill != fill {
        ui.set_fill(id, fill);
    }
}

/// The selected row's highlight, the chart's title and the panels that follow the symbol.
fn show_selection(ui: &mut Ui, ids: &Ids, s: &State, old: Option<usize>) {
    if let Some(o) = old {
        ui.set_fill(ids.rows[o].row, None);
    }
    ui.set_fill(ids.rows[s.sel].row, Some(ROW_SEL));
    ui.set_text(ids.chart_title, s.selected().name);
    for id in [ids.chart, ids.book, ids.tape] {
        ui.mark_dirty(id);
    }
}

/// One frame of the clock: the market moves; only what changed is marked.
pub fn frame(ui: &mut Ui, ids: &Ids, state: &Rc<RefCell<State>>, dt: f64) {
    let (changed, version, full) = {
        let mut s = state.borrow_mut();
        let v = s.chart_version;
        let ch = s.step(dt as f32);
        let full = std::mem::take(&mut s.chart_full);
        (ch, v != s.chart_version, full)
    };
    let s = state.borrow();
    if full {
        ui.mark_dirty(ids.chart);
    }
    for i in changed {
        show_row(ui, ids, &s, i);
    }
    // Fading flashes on rows that did not change this frame.
    for (i, sym) in s.syms.iter().enumerate() {
        flash(ui, ids.rows[i].last, sym);
    }
    let sym = s.selected();
    let chg = (sym.price / sym.open - 1.0) * 100.0;
    ui.set_text(ids.chart_price, &format!("{}   {:+.2}%", money(sym.price), chg));
    ui.set_color(ids.chart_price, if chg >= 0.0 { UP } else { DOWN });
    if version {
        chart_damage(ui, ids, &s);
        ui.mark_dirty(ids.tape);
    }
    ui.mark_dirty(ids.book);
    ui.set_text(ids.status, &format!("{} updates  ·  {:.0}/s", s.updates, UPDATES_PER_SECOND));
}

/// A tick of the charted symbol: only the last candle's column and the price line's old
/// and new strips (with its tag) change, unless the last candle's volume is now the tallest,
/// which rescales every volume bar.
fn chart_damage(ui: &mut Ui, ids: &Ids, s: &State) {
    let r = ui.nodes[ids.chart].rect;
    let sym = s.selected();
    let n = sym.candles.len();
    let last = sym.candles[n - 1].volume;
    if sym.candles[..n - 1].iter().all(|k| k.volume < last) {
        ui.mark_dirty(ids.chart);
        return;
    }
    let (plot, vol, lo, hi) = chart_geom(r, s);
    let w = plot.w / n as f32;
    let x = plot.x + (n - 1) as f32 * w;
    ui.damage_rect(Rect::new(x - 2.0, plot.y - 2.0, w + 4.0, vol.bottom() - plot.y + 4.0));
    let new_y = (plot.y + plot.h - ((sym.price - lo) / (hi - lo)) as f32 * plot.h).round() + 0.5;
    for y in [s.drawn_y.get(), Some(new_y)].into_iter().flatten() {
        ui.damage_rect(Rect::new(r.x, y - 11.0, r.w, 22.0));
    }
}

/// A watchlist row was clicked: true when it was one.
pub fn handle_click(ui: &mut Ui, ids: &Ids, state: &Rc<RefCell<State>>, id: Id) -> bool {
    let Some(i) = ids.rows.iter().position(|r| r.row == id || r.last == id || r.change == id || r.volume == id) else { return false };
    let old = state.borrow().sel;
    state.borrow_mut().select(i);
    show_selection(ui, ids, &state.borrow(), Some(old));
    true
}
