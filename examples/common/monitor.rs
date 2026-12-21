//! The patient monitor sample (healthcare): black, huge coloured numerals, three sweeping
//! waveforms (ECG, pulse oximetry, respiration) and a flashing alarm. Waveforms sweep like a
//! real monitor: each tick writes a few new samples at the cursor and erases a gap ahead of
//! it, and only that thin strip is damaged, so a 60 Hz sweep costs a sliver of the screen.
//!
//! Needs `screen.rs` included next to it as `crate::screen` (fonts).
#![allow(dead_code)]

use crate::screen::fonts;
use hyperpane::canvas::{Canvas, Color, Path, Rect};
use hyperpane::platform::TitleBar;
use hyperpane::widgets::{Align, Button, Icon, Id, Label, Len, Style, Ui};
use hyperpane::Theme;
use std::cell::RefCell;
use std::rc::Rc;

/// Samples across a waveform panel.
pub const SAMPLES: usize = 1400;
/// Samples written per tick (60 ticks a second, 120 samples a second: a sweep of about
/// 12 s, close to a monitor's 25 mm/s).
pub const PER_TICK: usize = 2;
/// Samples erased ahead of the cursor.
pub const GAP: usize = 20;

pub const GREEN: Color = Color::hex(0x3DDC84);
pub const CYAN: Color = Color::hex(0x35D0F5);
pub const YELLOW: Color = Color::hex(0xF5D547);
pub const ORANGE: Color = Color::hex(0xFF9F43);
pub const RED: Color = Color::hex(0xE5484D);
pub const GREY: Color = Color::hex(0x8A9099);

pub struct Wave {
    pub samples: Vec<f32>,
    pub color: Color,
    /// Where the next sample is written.
    pub cursor: usize,
}

pub struct Data {
    pub t: u64,
    pub waves: [Wave; 3],
    pub hr: f64,
    pub spo2: f64,
    pub rr: f64,
    pub alarm_on: bool,
}

/// One ECG beat shape at phase `p` in 0..1: P wave, QRS complex, T wave.
fn ecg(p: f32) -> f32 {
    let g = |c: f32, w: f32, a: f32| a * (-((p - c) / w).powi(2)).exp();
    g(0.18, 0.025, 0.12) - g(0.31, 0.008, 0.12) + g(0.33, 0.010, 1.0) - g(0.355, 0.010, 0.28) + g(0.58, 0.05, 0.28)
}
fn pleth(p: f32) -> f32 {
    let up = (p * 3.0).min(1.0);
    let main = (std::f32::consts::PI * up).sin().max(0.0) * if p < 0.34 { 1.0 } else { 0.0 };
    let tail = (1.0 - p) * 0.55 * if p >= 0.34 { 1.0 } else { 0.0 } + 0.08 * (-((p - 0.45) / 0.05).powi(2)).exp();
    main.max(tail)
}

impl Data {
    pub fn new() -> Data {
        let wave = |color| Wave { samples: vec![f32::NAN; SAMPLES], color, cursor: 0 };
        let mut d = Data { t: 0, waves: [wave(GREEN), wave(CYAN), wave(YELLOW)], hr: 72.0, spo2: 97.0, rr: 16.0, alarm_on: false };
        // Fill most of one sweep, as if the monitor had been running.
        for _ in 0..SAMPLES - 120 {
            d.step();
        }
        d
    }

    /// One tick: `PER_TICK` samples per wave. Returns the sample range written.
    pub fn step(&mut self) -> (usize, usize) {
        let start = self.waves[0].cursor;
        for _ in 0..PER_TICK {
            let secs = self.t as f32 / (60.0 * PER_TICK as f32);
            // The heart rate drifts up over a minute and back (it triggers the alarm).
            self.hr = 72.0 + 56.0 * (0.5 - 0.5 * (secs * 0.1).cos()) as f64;
            let dt = 1.0 / (60.0 * PER_TICK as f32);
            // Peak-preserving decimation, as monitors draw: of four sub-samples across this
            // sample's time, keep the one furthest from the baseline (the QRS spike is
            // narrower than a sample and would otherwise be hit at random heights).
            let peak = |f: &dyn Fn(f32) -> f32, rate: f32| {
                (0..4).map(|k| f(((secs + dt * k as f32 / 4.0) * rate / 60.0).fract())).fold(0.0f32, |a, v| if v.abs() > a.abs() { v } else { a })
            };
            let hr = self.hr as f32;
            let breath = (secs * self.rr as f32 / 60.0).fract();
            let vals = [peak(&ecg, hr), pleth((secs * hr / 60.0 + 0.85).fract()), 0.5 - 0.5 * (breath * std::f32::consts::TAU).cos()];
            for (w, v) in self.waves.iter_mut().zip(vals) {
                w.samples[w.cursor] = v;
                w.cursor = (w.cursor + 1) % SAMPLES;
                for g in 0..GAP {
                    w.samples[(w.cursor + g) % SAMPLES] = f32::NAN;
                }
            }
            self.t += 1;
        }
        self.spo2 = 97.0 - (self.hr - 72.0) / 40.0;
        (start, self.waves[0].cursor)
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub waves: [Id; 3],
    pub hr: Id,
    pub spo2: Id,
    pub rr: Id,
    pub nibp: Id,
    pub temp: Id,
    pub alarm: Id,
    pub alarm_text: Id,
    pub clock: Id,
}

pub fn theme() -> Theme {
    let f = fonts();
    Theme { bg: Color::hex(0x000000), ink: Color::hex(0xE8EAED), muted: GREY, accent: GREEN, selection: Color::hex(0x1E3A2A), error: RED, scrollbar: GREY.alpha(110), grid: Color::hex(0x1A1D21), axis: Color::hex(0x2A2E33), font: f.sans, font_numeric: f.tab, font_numeric_strong: f.tab_bold }
}

/// Draws a waveform: the samples as a line, broken at the gap ahead of the cursor, on a faint
/// grid (like a monitor's 5 mm squares).
fn draw_wave(c: &mut dyn Canvas, r: Rect, w: &Wave, scale: f32) {
    let grid = Color::hex(0x0E1A12);
    let mut x = r.x;
    while x < r.right() {
        c.line(x.round() + 0.5, r.y, x.round() + 0.5, r.bottom(), grid, 1.0);
        x += 40.0;
    }
    let step = r.w / (SAMPLES - 1) as f32;
    let y_of = |v: f32| r.bottom() - 8.0 - v * scale * (r.h - 16.0);
    // Only the samples inside the area being repainted (a sweep repaints a thin strip).
    let (lo, hi) = match c.visible() {
        Some(v) => (((v.x - r.x) / step).floor().max(0.0) as usize, (((v.right() - r.x) / step).ceil() as usize + 2).min(SAMPLES)),
        None => (0, SAMPLES),
    };
    // A margin of a few pixels of samples on each side: a 2 px stroke's joins reach past the
    // samples they belong to, and the cut path must draw the strip exactly as the whole one.
    let margin = (4.0 / step).ceil() as usize + 1;
    let (lo, hi) = (lo.saturating_sub(margin), (hi + margin).min(SAMPLES));
    let mut path = Path::new();
    let mut pen = false;
    for (i, &v) in w.samples.iter().enumerate().take(hi).skip(lo) {
        if v.is_nan() {
            pen = false;
            continue;
        }
        let (px, py) = (r.x + i as f32 * step, y_of(v));
        if pen {
            path.line_to(px, py);
        } else {
            path.move_to(px, py);
            pen = true;
        }
    }
    c.stroke_path(&path, w.color, 2.0);
}

pub fn build() -> (Ui, Ids, Rc<RefCell<Data>>) {
    let f = fonts();
    let data = Rc::new(RefCell::new(Data::new()));
    let mut ui = Ui::new(theme());
    let root = ui.root;

    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(16.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(18.0).fill(Color::hex(0x0B0C0E)));
    ui.text(bar, Label::new("BED 12", f.sans_semi, 14.0, Color::hex(0xE8EAED)), Style::new());
    ui.text(bar, Label::new("ICU 3  ·  Moreno, A.  ·  54 y  ·  Adult", f.sans, 13.0, GREY), Style::new().w(Len::Fill(1.0)));
    let clock = ui.text(bar, Label::new("14:32:07", f.tab_med, 14.0, Color::hex(0xE8EAED)), Style::new());
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, Color::hex(0xC9CDD3)), icon: Some(icon), hover_fill: Color::hex(0x24272D), press_fill: Color::hex(0x30343B), hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    let alarm = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(36.0)).pad(16.0, 0.0, 16.0, 0.0).cross(Align::Center).fill(Color::hex(0x0B0C0E)));
    let alarm_text = ui.text(alarm, Label::new("", f.sans_semi, 15.0, Color::WHITE), Style::new());

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(12.0, 10.0, 12.0, 12.0).gap(12.0));
    let left = ui.column(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(10.0));
    let mut waves = [0; 3];
    for (k, (name, scale)) in [("II  ECG  25 mm/s", 0.85f32), ("Pleth  SpO₂", 0.9), ("Resp  imp.", 0.8)].iter().enumerate() {
        let panel = ui.column(left, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(10.0, 6.0, 10.0, 6.0).radius(6.0).border(1.0, Color::hex(0x15181C)));
        let color = data.borrow().waves[k].color;
        ui.text(panel, Label::new(name, f.sans_med, 12.0, color), Style::new());
        let d = data.clone();
        let scale = *scale;
        waves[k] = ui.custom(panel, Rc::new(move |c: &mut dyn Canvas, r: Rect| draw_wave(c, r, &d.borrow().waves[k], scale)), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    }

    let right = ui.column(body, Style::new().w(Len::Px(360.0)).h(Len::Fill(1.0)).gap(10.0));
    let tile = |ui: &mut Ui, name: &str, unit: &str, color: Color, size: f32, h: Len| {
        let t = ui.column(right, Style::new().w(Len::Fill(1.0)).h(h).pad(16.0, 10.0, 16.0, 8.0).radius(6.0).border(1.0, Color::hex(0x15181C)));
        let head = ui.row(t, Style::new().w(Len::Fill(1.0)).gap(8.0));
        ui.text(head, Label::new(name, f.sans_semi, 14.0, color), Style::new().w(Len::Fill(1.0)));
        ui.text(head, Label::new(unit, f.sans, 12.0, GREY), Style::new());
        ui.text(t, Label::new("", f.tab_bold, size, color).align(Align::End), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)))
    };
    let hr = tile(&mut ui, "HR", "bpm", GREEN, 96.0, Len::Fill(1.4));
    let spo2 = tile(&mut ui, "SpO₂", "%", CYAN, 80.0, Len::Fill(1.2));
    let nibp = tile(&mut ui, "NIBP", "mmHg  ·  5 min", Color::hex(0xE8EAED), 44.0, Len::Fill(0.9));
    let row = ui.row(right, Style::new().w(Len::Fill(1.0)).h(Len::Fill(0.9)).gap(10.0));
    let small = |ui: &mut Ui, name: &str, unit: &str, color: Color| {
        let t = ui.column(row, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(14.0, 10.0, 14.0, 8.0).radius(6.0).border(1.0, Color::hex(0x15181C)));
        let head = ui.row(t, Style::new().w(Len::Fill(1.0)));
        ui.text(head, Label::new(name, f.sans_semi, 14.0, color), Style::new().w(Len::Fill(1.0)));
        ui.text(head, Label::new(unit, f.sans, 12.0, GREY), Style::new());
        ui.text(t, Label::new("", f.tab_bold, 44.0, color).align(Align::End), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)))
    };
    let rr = small(&mut ui, "RR", "rpm", YELLOW);
    let temp = small(&mut ui, "Temp", "°C", ORANGE);

    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, waves, hr, spo2, rr, nibp, temp, alarm, alarm_text, clock };
    ui.set_text(ids.nibp, "118/76 (90)");
    ui.set_text(ids.temp, "36.8");
    numbers(&mut ui, &ids, &data.borrow());
    (ui, ids, data)
}

/// The numbers and the alarm (once a second on a real monitor; here every 60 ticks).
pub fn numbers(ui: &mut Ui, ids: &Ids, d: &Data) {
    ui.set_text(ids.hr, &format!("{:.0}", d.hr));
    ui.set_text(ids.spo2, &format!("{:.0}", d.spo2));
    ui.set_text(ids.rr, &format!("{:.0}", d.rr));
    let secs = d.t / (60 * PER_TICK as u64);
    ui.set_text(ids.clock, &format!("14:{:02}:{:02}", 32 + (7 + secs) / 60 % 28, (7 + secs) % 60));
    let alarm = d.hr > 120.0;
    ui.set_text(ids.alarm_text, if alarm { "***  HR HIGH  >120 bpm   ·   check patient" } else { "No active alarms" });
    ui.set_color(ids.alarm_text, if alarm { Color::WHITE } else { GREY });
    ui.set_color(ids.hr, if alarm { RED } else { GREEN });
}

/// One 60 Hz tick: new samples, the strip they cover damaged, numbers once a second and the
/// alarm banner flashing twice a second.
pub fn tick(ui: &mut Ui, ids: &Ids, data: &Rc<RefCell<Data>>) {
    let (a, b) = data.borrow_mut().step();
    for &w in &ids.waves {
        let r = ui.nodes[w].rect;
        let step = r.w / (SAMPLES - 1) as f32;
        // From the last sample before the new ones to the end of the gap ahead of them.
        let strip = |from: usize, to: usize| Rect::new(r.x + from as f32 * step - 3.0, r.y, (to - from) as f32 * step + 6.0, r.h);
        let end = b + GAP;
        let from = a.saturating_sub(1);
        if end <= SAMPLES && b >= a {
            ui.damage_rect(strip(from, end));
        } else {
            // Wrapped around the panel's edge: two strips.
            ui.damage_rect(strip(from, SAMPLES));
            ui.damage_rect(strip(0, end % SAMPLES + 1));
        }
    }
    let d = data.borrow();
    let tick = d.t / PER_TICK as u64;
    if tick.is_multiple_of(60) {
        numbers(ui, ids, &d);
    }
    if tick.is_multiple_of(30) {
        let flash = d.hr > 120.0 && (tick / 30).is_multiple_of(2);
        ui.set_fill(ids.alarm, Some(if flash { RED } else if d.hr > 120.0 { Color::hex(0x5A1A1C) } else { Color::hex(0x0B0C0E) }));
    }
}
