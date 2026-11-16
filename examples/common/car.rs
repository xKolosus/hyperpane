//! The car dashboard sample (automotive HMI): full-screen night palette, two large round
//! gauges (speed and engine revs) with ticks, numerals, a red zone and glowing needles that
//! follow the car on a spring, a huge gear letter, trip and fuel in the middle, blinking
//! turn signals, and big touch buttons for the drive mode (Eco, Comfort, Sport), which
//! change the accent colour and how briskly the needles move.
//!
//! The car drives a scripted 30-second loop (pull away, shift up, cruise, change lanes,
//! brake, pull away, stop), so every run and every test sees the same thing at the same
//! time. Each frame repaints the two gauges; the numbers in the middle are set only when
//! they change.
//!
//! Needs `screen.rs` included next to it as `crate::screen` (fonts).
#![allow(dead_code)]

use crate::screen::fonts;
use hyperpane::canvas::{Canvas, Color, Fill, Path, Rect};
use hyperpane::platform::TitleBar;
use hyperpane::text::{shape, TextRun};
use hyperpane::widgets::{Align, Button, Icon, Id, Label, Len, Style, Ui};
use hyperpane::Theme;
use std::cell::RefCell;
use std::f32::consts::PI;
use std::rc::Rc;

pub const BG: Color = Color::hex(0x05070B);
pub const FACE: Color = Color::hex(0x0D1522);
pub const INK: Color = Color::hex(0xE8EEF7);
pub const DIM: Color = Color::hex(0x6B7A90);
pub const TICK: Color = Color::hex(0x8FA0B8);
pub const TICK_MINOR: Color = Color::hex(0x3A4658);
pub const RED: Color = Color::hex(0xFF4D5E);
pub const SIGNAL: Color = Color::hex(0x3DDC84);
pub const CHIP: Color = Color::hex(0x111A28);
pub const CHIP_HOVER: Color = Color::hex(0x172235);

/// Keys of the gauges' cached faces (Canvas::draw_cached).
const FACE_SPEED: u64 = 0xCA2_0001;
const FACE_REVS: u64 = 0xCA2_0002;

/// Drive modes: name, accent, needle spring (rad/s), shift-up revs factor.
pub const MODES: [(&str, u32, f32, f32); 3] = [("Eco", 0x3DDC97, 5.0, 0.8), ("Comfort", 0x4EA8FF, 8.0, 1.0), ("Sport", 0xFF5A6E, 14.0, 1.35)];

/// The loop's keyframes: (seconds, km/h). Smoothly interpolated.
const DRIVE: [(f32, f32); 9] = [(0.0, 0.0), (2.0, 0.0), (10.0, 112.0), (18.0, 108.0), (23.0, 32.0), (26.0, 64.0), (28.5, 18.0), (29.5, 0.0), (30.0, 0.0)];
/// The lane change: right indicator on between these seconds.
const SIGNAL_ON: (f32, f32) = (13.0, 16.5);
/// Revs per km/h in each gear (1 to 6).
const RATIO: [f32; 6] = [118.0, 72.0, 50.0, 39.0, 31.0, 26.0];

/// A critically damped spring: follows its target without overshoot.
#[derive(Clone, Copy, Default)]
pub struct Spring {
    pub x: f32,
    pub v: f32,
}

impl Spring {
    fn step(&mut self, target: f32, omega: f32, dt: f32) {
        let f = 1.0 + 2.0 * dt * omega;
        let o2 = omega * omega;
        let dt_o2 = dt * o2;
        let det = f + dt * dt_o2;
        let x = (f * self.x + dt * self.v + dt * dt_o2 * target) / det;
        self.v = (self.v + dt_o2 * (target - self.x)) / det;
        self.x = x;
    }
}

pub struct State {
    pub t: f32,
    pub mode: usize,
    pub speed: Spring,
    pub revs: Spring,
    pub gear: usize,
    pub parked: bool,
    pub trip_km: f64,
    pub fuel: f32,
    /// The gauges' numerals, shaped once: (speed labels, revs labels).
    numerals: (Vec<TextRun>, Vec<TextRun>),
}

/// The car's speed on the script at `t` (seconds into the loop).
pub fn script_speed(t: f32) -> f32 {
    let t = t.rem_euclid(30.0);
    for w in DRIVE.windows(2) {
        let ((t0, v0), (t1, v1)) = (w[0], w[1]);
        if t >= t0 && t <= t1 {
            let k = if t1 > t0 { (t - t0) / (t1 - t0) } else { 1.0 };
            let s = 0.5 - 0.5 * (PI * k).cos();
            return v0 + (v1 - v0) * s;
        }
    }
    0.0
}

impl State {
    pub fn new() -> State {
        let f = fonts();
        let speed: Vec<TextRun> = (0..=12).map(|i| shape(f.tab_med, 15.0, &(i * 20).to_string())).collect();
        let revs: Vec<TextRun> = (0..=8).map(|i| shape(f.tab_med, 15.0, &i.to_string())).collect();
        State { t: 0.0, mode: 1, speed: Spring::default(), revs: Spring { x: 800.0, v: 0.0 }, gear: 1, parked: true, trip_km: 128.4, fuel: 0.62, numerals: (speed, revs) }
    }

    pub fn accent(&self) -> Color {
        Color::hex(MODES[self.mode].1)
    }

    /// Moves the car on by `dt` seconds.
    pub fn step(&mut self, dt: f32) {
        self.t += dt;
        let target = script_speed(self.t);
        let (_, _, omega, shift) = MODES[self.mode];
        self.speed.step(target, omega, dt);
        let v = self.speed.x.max(0.0);
        let lt = self.t.rem_euclid(30.0);
        self.parked = !(1.5..29.6).contains(&lt);
        // Shift up past 2,600 revs (more in Sport), down below 1,300.
        let up = 2600.0 * shift;
        while self.gear < 6 && v * RATIO[self.gear - 1] > up {
            self.gear += 1;
        }
        while self.gear > 1 && v * RATIO[self.gear - 1] < 1300.0 {
            self.gear -= 1;
        }
        let rpm = if v < 3.0 { 800.0 } else { (v * RATIO[self.gear - 1]).max(900.0) };
        self.revs.step(rpm, omega * 1.4, dt);
        self.trip_km += (v as f64) * dt as f64 / 3600.0;
        self.fuel = (self.fuel - v * dt * 2e-6).max(0.05);
    }

    pub fn signal_lit(&self) -> bool {
        let lt = self.t.rem_euclid(30.0);
        (SIGNAL_ON.0..SIGNAL_ON.1).contains(&lt) && (lt * 1.5).fract() < 0.55
    }

    pub fn gear_letter(&self) -> String {
        if self.parked {
            "P".into()
        } else if self.mode == 2 {
            format!("S{}", self.gear)
        } else {
            "D".into()
        }
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub speed: Id,
    pub revs: Id,
    pub gear: Id,
    pub gear_hint: Id,
    pub trip: Id,
    pub fuel: Id,
    pub range: Id,
    pub left: Id,
    pub right: Id,
    pub modes: [Id; 3],
    pub clock: Id,
}

pub fn theme() -> Theme {
    let f = fonts();
    Theme { bg: BG, ink: INK, muted: DIM, accent: Color::hex(MODES[1].1), selection: Color::hex(0x1C2A44), error: RED, scrollbar: DIM.alpha(110), grid: Color::hex(0x101722), axis: TICK_MINOR, font: f.sans, font_numeric: f.tab, font_numeric_strong: f.tab_med }
}

/// An arc as a polyline (the Path has no arcs yet).
fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Path {
    let mut p = Path::new();
    let n = ((a1 - a0).abs() * r / 3.0).ceil().max(8.0) as usize;
    for i in 0..=n {
        let a = a0 + (a1 - a0) * i as f32 / n as f32;
        let (x, y) = (cx + r * a.cos(), cy + r * a.sin());
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    p
}

/// One round gauge: a 270° sweep from the lower left, `value` of `max`, numerals every
/// `major`, a red zone from `red`, the big digital value and its unit under the hub.
#[allow(clippy::too_many_arguments)]
fn gauge(c: &mut dyn Canvas, r: Rect, key: u64, value: f32, max: f32, major: f32, minor: usize, red: Option<f32>, numerals: &[TextRun], digital: &str, unit: &str, accent: Color) {
    let f = fonts();
    let rad = (r.w.min(r.h) * 0.46).max(20.0);
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (a0, a1) = (PI * 0.75, PI * 2.25);
    let ang = |v: f32| a0 + (a1 - a0) * (v / max).clamp(0.0, 1.03);
    // The face never changes while driving: drawn once, then copied (Canvas::draw_cached).
    c.draw_cached(key, r, &|c, r| gauge_face(c, r, max, major, minor, red, numerals));
    // Where the needle has been: an arc in the mode's colour, brightening towards it.
    let a = ang(value);
    if value > max * 0.005 {
        c.stroke_path_with(&arc(cx, cy, rad - 9.0, a0, a), &Fill::Linear { from: (cx - rad, cy + rad), to: (cx + rad, cy - rad), stops: vec![(0.0, accent.alpha(40)), (1.0, accent.alpha(200))] }, 8.0);
    }
    gauge_needle(c, cx, cy, rad, a, accent);
    // The digital value and its unit, under the hub.
    let big = shape(f.tab_bold, (rad * 0.24).clamp(22.0, 56.0), digital);
    c.draw_text(&big, cx - big.width / 2.0, cy + rad * 0.52, INK);
    let u = shape(f.sans_med, 13.0, unit);
    c.draw_text(&u, cx - u.width / 2.0, cy + rad * 0.52 + 22.0, DIM);
}

/// A gauge's face: a soft radial glow darker at the rim, the track, the red zone, ticks and
/// numerals.
fn gauge_face(c: &mut dyn Canvas, r: Rect, max: f32, major: f32, minor: usize, red: Option<f32>, numerals: &[TextRun]) {
    let rad = (r.w.min(r.h) * 0.46).max(20.0);
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (a0, a1) = (PI * 0.75, PI * 2.25);
    let ang = |v: f32| a0 + (a1 - a0) * (v / max).clamp(0.0, 1.03);
    c.fill_path_with(&Path::round_rect(Rect::new(cx - rad, cy - rad, rad * 2.0, rad * 2.0), rad), &Fill::Radial { center: (cx, cy), radius: rad, stops: vec![(0.0, Color::hex(0x132036)), (0.75, FACE), (1.0, BG)] });
    c.stroke_path(&arc(cx, cy, rad - 2.0, a0, a1), TICK_MINOR, 2.0);
    if let Some(rz) = red {
        c.stroke_path(&arc(cx, cy, rad - 9.0, ang(rz), a1), RED.alpha(170), 8.0);
    }
    let steps = (max / major).round() as usize;
    for i in 0..=steps * minor {
        let v = max * i as f32 / (steps * minor) as f32;
        let t = ang(v);
        let major_tick = i % minor == 0;
        let len = if major_tick { 16.0 } else { 7.0 };
        let in_red = red.is_some_and(|rz| v >= rz);
        let col = if in_red { RED } else if major_tick { TICK } else { TICK_MINOR };
        let (o, i_) = (rad - 16.0, rad - 16.0 - len);
        c.line(cx + o * t.cos(), cy + o * t.sin(), cx + i_ * t.cos(), cy + i_ * t.sin(), col, if major_tick { 2.5 } else { 1.5 });
        if major_tick {
            if let Some(run) = numerals.get(i / minor) {
                let nr = rad - 48.0;
                let (nx, ny) = (cx + nr * t.cos(), cy + nr * t.sin());
                c.draw_text(run, nx - run.width / 2.0, ny + 5.5, if in_red { RED } else { INK.alpha(210) });
            }
        }
    }
}

/// The needle at angle `a`, with a glow under it, and the hub.
fn gauge_needle(c: &mut dyn Canvas, cx: f32, cy: f32, rad: f32, a: f32, accent: Color) {
    let (tip, tail) = (rad - 14.0, 8.0);
    let (x0, y0, x1, y1) = (cx - tail * a.cos(), cy - tail * a.sin(), cx + tip * a.cos(), cy + tip * a.sin());
    c.line(x0, y0, x1, y1, accent.alpha(45), 12.0);
    c.line(x0, y0, x1, y1, accent, 3.5);
    c.fill_path(&Path::round_rect(Rect::new(cx - 13.0, cy - 13.0, 26.0, 26.0), 13.0), Color::hex(0x1A2333));
    c.stroke_path(&arc(cx, cy, 13.0, 0.0, 2.0 * PI), accent, 2.0);
}

/// A turn-signal arrow, lit or dark.
fn arrow(c: &mut dyn Canvas, r: Rect, right: bool, lit: bool) {
    let (cx, cy, s) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.h.min(r.w) * 0.42);
    let d = if right { 1.0 } else { -1.0 };
    let mut p = Path::new();
    p.move_to(cx + d * s, cy).line_to(cx, cy - s * 0.8).line_to(cx, cy - s * 0.35).line_to(cx - d * s, cy - s * 0.35).line_to(cx - d * s, cy + s * 0.35).line_to(cx, cy + s * 0.35).line_to(cx, cy + s * 0.8).close();
    if lit {
        c.fill_path(&p, SIGNAL);
    } else {
        c.stroke_path(&p, TICK_MINOR, 1.5);
    }
}

/// The fuel bar: a rounded track filled to `level`.
fn fuel_bar(c: &mut dyn Canvas, r: Rect, level: f32, accent: Color) {
    c.fill_path(&Path::round_rect(r, r.h / 2.0), CHIP);
    let w = (r.w * level.clamp(0.0, 1.0)).max(r.h);
    let col = if level < 0.15 { Color::hex(0xFFB020) } else { accent };
    c.fill_path_with(&Path::round_rect(Rect::new(r.x, r.y, w, r.h), r.h / 2.0), &Fill::Linear { from: (r.x, 0.0), to: (r.x + r.w, 0.0), stops: vec![(0.0, col.alpha(110)), (1.0, col)] });
}

fn mode_button(name: &str) -> Button {
    let f = fonts();
    Button { label: Label::new(name, f.sans_semi, 17.0, INK).align(Align::Center), icon: None, hover_fill: CHIP_HOVER, press_fill: CHIP_HOVER, hover_ink: None, focusable: true }
}

pub fn build() -> (Ui, Ids, Rc<RefCell<State>>) {
    let f = fonts();
    let state = Rc::new(RefCell::new(State::new()));
    let mut ui = Ui::new(theme());
    ui.nodes[ui.root].style.fill = Some(BG);
    let root = ui.root;

    // Top: the left signal, the clock and outside temperature, the right signal, window buttons.
    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(24.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(16.0));
    // The script only changes lanes to the right: the left arrow stays dark.
    let left = ui.custom(bar, Rc::new(|c: &mut dyn Canvas, r: Rect| arrow(c, r, false, false)), Style::new().size(34.0, 28.0));
    let clock = ui.text(bar, Label::new("21:47  ·  14 °C", f.tab_med, 15.0, DIM).align(Align::Center), Style::new().w(Len::Fill(1.0)));
    let st = state.clone();
    let right = ui.custom(bar, Rc::new(move |c: &mut dyn Canvas, r: Rect| arrow(c, r, true, st.borrow().signal_lit())), Style::new().size(34.0, 28.0));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, DIM), icon: Some(icon), hover_fill: CHIP_HOVER, press_fill: CHIP, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));
    ui.set_name(left, "Left indicator");
    ui.set_name(right, "Right indicator");

    // Middle: speed gauge, the centre column, revs gauge.
    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(24.0, 8.0, 24.0, 8.0).gap(16.0).cross(Align::Center));
    let st = state.clone();
    let speed = ui.custom(
        body,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let s = st.borrow();
            let v = s.speed.x.max(0.0);
            gauge(c, r, FACE_SPEED, v, 240.0, 20.0, 4, None, &s.numerals.0, &format!("{:.0}", v), "km/h", s.accent());
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)),
    );
    let mid = ui.column(body, Style::new().w(Len::Px(300.0)).h(Len::Fill(1.0)).gap(10.0).cross(Align::Center).main(Align::Center));
    let gear = ui.text(mid, Label::new("P", f.tab_bold, 104.0, Color::hex(MODES[1].1)).align(Align::Center), Style::new().w(Len::Fill(1.0)).h(Len::Px(120.0)));
    let gear_hint = ui.text(mid, Label::new("Comfort", f.sans_semi, 15.0, DIM).align(Align::Center), Style::new().w(Len::Fill(1.0)));
    let info = ui.column(mid, Style::new().w(Len::Fill(1.0)).pad(18.0, 14.0, 18.0, 14.0).gap(10.0).radius(16.0).fill(Color::hex(0x0A111C)).border(1.0, Color::hex(0x16202F)));
    let row = |ui: &mut Ui, name: &str, value: &str| {
        let r = ui.row(info, Style::new().w(Len::Fill(1.0)).cross(Align::Center));
        ui.text(r, Label::new(name, f.sans_med, 14.0, DIM), Style::new().w(Len::Fill(1.0)));
        ui.text(r, Label::new(value, f.tab_med, 16.0, INK).align(Align::End), Style::new())
    };
    let trip = row(&mut ui, "Trip A", "128.4 km");
    let range = row(&mut ui, "Range", "486 km");
    let st = state.clone();
    // The bar shows the level the range text shows (whole kilometres), so it repaints with it.
    let fuel = ui.custom(info, Rc::new(move |c: &mut dyn Canvas, r: Rect| { let s = st.borrow(); fuel_bar(c, r, (s.fuel * 780.0).round() / 780.0, s.accent()) }), Style::new().w(Len::Fill(1.0)).h(Len::Px(10.0)));
    ui.set_name(fuel, "Fuel");
    let st = state.clone();
    let revs = ui.custom(
        body,
        Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let s = st.borrow();
            gauge(c, r, FACE_REVS, s.revs.x / 1000.0, 8.0, 1.0, 5, Some(6.5), &s.numerals.1, &format!("{}", s.gear), "×1000 rpm · gear", s.accent());
        }),
        Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)),
    );

    // Bottom: the drive modes, big enough for a gloved finger.
    let foot = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(96.0)).main(Align::Center).cross(Align::Center).gap(14.0));
    let mut modes = [0; 3];
    for (i, m) in MODES.iter().enumerate() {
        modes[i] = ui.button(foot, mode_button(m.0), Style::new().size(170.0, 60.0).radius(14.0).fill(CHIP));
    }
    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, speed, revs, gear, gear_hint, trip, fuel, range, left, right, modes, clock };
    show_mode(&mut ui, &ids, &state.borrow());
    tick(&mut ui, &ids, &state.borrow());
    (ui, ids, state)
}

/// The mode buttons and accent after a mode change.
pub fn show_mode(ui: &mut Ui, ids: &Ids, s: &State) {
    for (i, &b) in ids.modes.iter().enumerate() {
        let on = i == s.mode;
        let a = Color::hex(MODES[i].1);
        ui.set_fill(b, Some(if on { a.alpha(40) } else { CHIP }));
        ui.set_border(b, if on { Some((2.0, a)) } else { None });
        ui.set_color(b, if on { a } else { INK });
    }
    ui.set_color(ids.gear, s.accent());
    ui.set_text(ids.gear_hint, MODES[s.mode].0);
    for id in [ids.speed, ids.revs, ids.fuel] {
        ui.mark_dirty(id);
    }
}

/// Puts the state on screen: the gauges repaint; texts change only when their value does.
pub fn tick(ui: &mut Ui, ids: &Ids, s: &State) {
    ui.mark_dirty(ids.speed);
    ui.mark_dirty(ids.revs);
    ui.set_text(ids.gear, &s.gear_letter());
    ui.set_text(ids.trip, &format!("{:.1} km", s.trip_km));
    let range = format!("{:.0} km", s.fuel * 780.0);
    if ui.nodes[ids.range].text() != range {
        ui.set_text(ids.range, &range);
        ui.mark_dirty(ids.fuel);
    }
    ui.set_name(ids.speed, &format!("Speed {:.0} km/h", s.speed.x.max(0.0)));
    ui.set_name(ids.revs, &format!("{:.0} rpm, gear {}", s.revs.x, s.gear));
    // The signals and the fuel bar repaint only when they change.
    let lit = s.signal_lit();
    if ui.name(ids.right) != Some(if lit { "Right indicator on" } else { "Right indicator" }) {
        ui.set_name(ids.right, if lit { "Right indicator on" } else { "Right indicator" });
        ui.mark_dirty(ids.right);
    }
}

/// One frame of the clock: the car moves on and the dashboard follows.
pub fn frame(ui: &mut Ui, ids: &Ids, state: &Rc<RefCell<State>>, dt: f64) {
    state.borrow_mut().step(dt as f32);
    tick(ui, ids, &state.borrow());
}

/// A drive-mode button was pressed: true when it was one.
pub fn handle_click(ui: &mut Ui, ids: &Ids, state: &Rc<RefCell<State>>, id: Id) -> bool {
    let Some(i) = ids.modes.iter().position(|&b| b == id) else { return false };
    state.borrow_mut().mode = i;
    show_mode(ui, ids, &state.borrow());
    true
}
