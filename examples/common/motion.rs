//! The motion lab: six panels that move on every frame, each a different kind of motion and
//! a different load on the renderer. Not a game: the motion data apps show.
//!
//! 1. Easing: dots along tracks with seven easing curves.
//! 2. Flow field: 2,000 particles drifting through a moving vector field (many short strokes).
//! 3. Morphing bars: twelve bars springing to new values, gradient-filled, with a line over them.
//! 4. Gauges: three gauges with gradient arcs and spring needles, and spinning rings.
//! 5. Curves: a Lissajous figure of 1,200 points, its phase drifting, stroked with a gradient.
//! 6. Interference: two moving wave sources over a 96×54 grid of cells (5,184 fills a frame).
//!
//! Deterministic: `step` with a fixed `dt` gives the same frames every run.
//! Needs `screen.rs` included next to it as `crate::screen` (fonts).
#![allow(dead_code)]

use crate::screen::fonts;
use hyperpane::anim::{mix, Ease, Tween};
use hyperpane::canvas::{Canvas, Color, Fill, Path, Rect};
use hyperpane::platform::TitleBar;
use hyperpane::widgets::{Align, Button, Icon, Id, Label, Len, Style, Ui};
use hyperpane::Theme;
use std::cell::RefCell;
use std::f32::consts::{PI, TAU};
use std::rc::Rc;

pub const PARTICLES: usize = 2000;
const BG: Color = Color::hex(0x07080B);
pub const CARD: Color = Color::hex(0x0F1116);
pub const EDGE: Color = Color::hex(0x1C2028);
pub const INK: Color = Color::hex(0xE8EAED);
const DIM: Color = Color::hex(0x7D8590);
const HUES: [u32; 6] = [0x7AA2FF, 0x3DDC84, 0xF5D547, 0xFF7A90, 0x35D0F5, 0xB48CFF];

pub struct State {
    pub t: f64,
    pub frames: u64,
    seed: u64,
    /// x, y in 0..1 of the panel.
    particles: Vec<(f32, f32)>,
    bars: Vec<Tween>,
    needles: [Tween; 3],
}

impl State {
    pub fn new() -> State {
        let mut s = State { t: 0.0, frames: 0, seed: 0x2545F4914F6CDD1D, particles: Vec::new(), bars: Vec::new(), needles: [Tween::new(0.0, 0.0, 0.0, 1.0, Ease::Spring); 3] };
        s.particles = (0..PARTICLES).map(|_| (s.rand(), s.rand())).collect();
        s.bars = (0..12).map(|_| Tween::new(0.0, 0.3 + 0.6 * s.rand(), 0.0, 1.2, Ease::OutBack)).collect();
        s
    }

    fn rand(&mut self) -> f32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        (self.seed >> 40) as f32 / (1u64 << 24) as f32
    }

    /// The vector field the particles follow: an angle at (x, y) and time t.
    fn angle(x: f32, y: f32, t: f32) -> f32 {
        (x * 3.1 + t * 0.4).sin() * 1.7 + (y * 4.3 - t * 0.3).cos() * 1.3 + (x * y * 6.0 + t * 0.2).sin()
    }

    pub fn step(&mut self, dt: f64) {
        self.t += dt;
        self.frames += 1;
        let t = self.t as f32;
        let speed = 0.06 * dt as f32;
        for i in 0..self.particles.len() {
            let (x, y) = self.particles[i];
            let a = State::angle(x, y, t);
            let (mut nx, mut ny) = (x + a.cos() * speed, y + a.sin() * speed);
            if !(0.0..=1.0).contains(&nx) || !(0.0..=1.0).contains(&ny) || self.rand() < 0.002 {
                nx = self.rand();
                ny = self.rand();
            }
            self.particles[i] = (nx, ny);
        }
        // New bar values every 1.5 s, new needle targets every 2 s.
        if (self.t / 1.5).floor() != ((self.t - dt) / 1.5).floor() {
            for i in 0..self.bars.len() {
                let now = self.bars[i].at(self.t);
                let to = 0.15 + 0.8 * self.rand();
                self.bars[i] = Tween::new(now, to, self.t + i as f64 * 0.03, 1.1, Ease::OutBack);
            }
        }
        if (self.t / 2.0).floor() != ((self.t - dt) / 2.0).floor() || self.frames == 1 {
            for i in 0..3 {
                let now = self.needles[i].at(self.t);
                let to = 0.1 + 0.85 * self.rand();
                self.needles[i] = Tween::new(now, to, self.t, 1.4, Ease::Spring);
            }
        }
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub stats: Id,
    pub panels: [Id; 6],
}

pub fn theme() -> Theme {
    let f = fonts();
    Theme { bg: BG, ink: INK, muted: DIM, accent: Color::hex(HUES[0]), selection: Color::hex(0x23314F), error: Color::hex(0xFF7A90), scrollbar: DIM.alpha(110), grid: Color::hex(0x161A21), axis: EDGE, font: f.sans, font_numeric: f.tab, font_numeric_strong: f.tab_med }
}

fn hue(i: usize) -> Color {
    Color::hex(HUES[i % HUES.len()])
}

fn label(c: &mut dyn Canvas, text: &str, x: f32, y: f32, color: Color, size: f32) {
    let f = fonts();
    let run = hyperpane::text::shape(f.sans_med, size, text);
    c.draw_text(&run, x, y, color);
}

/// An arc as a polyline (the Path has no arcs yet).
fn arc(cx: f32, cy: f32, r: f32, a0: f32, a1: f32) -> Path {
    let mut p = Path::new();
    let n = ((a1 - a0).abs() * r / 4.0).ceil().max(8.0) as usize;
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

/// The range every curve reaches, both ways (out back and out elastic overshoot 0 and 1).
fn easing_range() -> (f32, f32) {
    static R: std::sync::OnceLock<(f32, f32)> = std::sync::OnceLock::new();
    *R.get_or_init(|| {
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for e in Ease::ALL {
            for i in 0..=400 {
                let v = e.at(i as f32 / 400.0);
                lo = lo.min(v).min(1.0 - v);
                hi = hi.max(v).max(1.0 - v);
            }
        }
        (lo, hi)
    })
}

/// Where curve `e`'s ball is at time `t` in panel `r`, and where its 0..1 track runs: the
/// whole range the curves reach maps inside the panel, so an overshoot shows but never
/// leaves it or lands on the label.
pub fn easing_x(r: Rect, e: Ease, t: f64) -> (f32, f32, f32) {
    let p = ((t % 3.2) / 1.6) as f32;
    let (p, back) = if p <= 1.0 { (p, false) } else { (p - 1.0, true) };
    let k = if back { 1.0 - e.at(p) } else { e.at(p) };
    let (lo, hi) = easing_range();
    // Ball centres from the label column's edge plus a radius to the panel's edge minus one.
    let (a, b) = (r.x + 96.0 + 7.0, r.right() - 7.0);
    let at = |v: f32| a + (b - a) * (v - lo) / (hi - lo);
    (at(k), at(0.0), at(1.0))
}

fn draw_easing(c: &mut dyn Canvas, r: Rect, s: &State) {
    let rows = Ease::ALL.len();
    let h = r.h / rows as f32;
    for (i, e) in Ease::ALL.iter().enumerate() {
        let y = r.y + h * (i as f32 + 0.5);
        let (x, x0, x1) = easing_x(r, *e, s.t);
        label(c, e.name(), r.x, y + 4.0, DIM, 11.5);
        c.line(x0, y, x1, y, EDGE, 2.0);
        c.fill_path_with(&Path::round_rect(Rect::new(x - 7.0, y - 7.0, 14.0, 14.0), 7.0), &Fill::Radial { center: (x - 2.0, y - 2.0), radius: 9.0, stops: vec![(0.0, Color::WHITE), (1.0, hue(i))] });
    }
}

fn draw_flow(c: &mut dyn Canvas, r: Rect, s: &State) {
    let t = s.t as f32;
    // Four strokes, one per colour band, of many short segments each.
    let mut paths = [Path::new(), Path::new(), Path::new(), Path::new()];
    for &(x, y) in &s.particles {
        let a = State::angle(x, y, t);
        let band = (((a.sin() + 1.0) * 2.0) as usize).min(3);
        let (px, py) = (r.x + x * r.w, r.y + y * r.h);
        paths[band].move_to(px, py).line_to(px - a.cos() * 7.0, py - a.sin() * 7.0);
    }
    for (i, p) in paths.iter().enumerate() {
        c.stroke_path(p, hue(i + 1).alpha(170), 1.4);
    }
}

fn draw_bars(c: &mut dyn Canvas, r: Rect, s: &State) {
    let n = s.bars.len();
    let slot = r.w / n as f32;
    let base = r.bottom() - 4.0;
    let mut line = Path::new();
    for (i, b) in s.bars.iter().enumerate() {
        let v = b.at(s.t).max(0.0);
        let h = v * (r.h - 16.0);
        let x = r.x + slot * i as f32 + slot * 0.18;
        let w = slot * 0.64;
        let top = base - h;
        c.fill_path_with(&Path::round_rect(Rect::new(x, top, w, h.max(1.0)), 4.0f32.min(h / 2.0)), &Fill::Linear { from: (0.0, top), to: (0.0, base), stops: vec![(0.0, Color::hex(0x7AA2FF)), (1.0, Color::hex(0x2B3A80))] });
        let (cx, cy) = (x + w / 2.0, top - 6.0);
        if i == 0 {
            line.move_to(cx, cy);
        } else {
            line.line_to(cx, cy);
        }
    }
    c.stroke_path(&line, Color::hex(0xF5D547), 2.0);
}

fn draw_gauges(c: &mut dyn Canvas, r: Rect, s: &State) {
    let t = s.t as f32;
    let rad = (r.w / 3.0).min(r.h) * 0.36;
    for i in 0..3 {
        let (cx, cy) = (r.x + r.w * (i as f32 + 0.5) / 3.0, r.y + r.h * 0.52);
        let (a0, a1) = (PI * 0.75, PI * 2.25);
        c.stroke_path(&arc(cx, cy, rad, a0, a1), EDGE, 10.0);
        let v = s.needles[i].at(s.t).clamp(-0.05, 1.1);
        let grad = Fill::Linear { from: (cx - rad, cy), to: (cx + rad, cy), stops: vec![(0.0, Color::hex(0x3DDC84)), (0.6, Color::hex(0xF5D547)), (1.0, Color::hex(0xFF7A90))] };
        c.stroke_path_with(&arc(cx, cy, rad, a0, a0 + (a1 - a0) * v.clamp(0.0, 1.0)), &grad, 10.0);
        let a = a0 + (a1 - a0) * v;
        c.line(cx, cy, cx + (rad - 16.0) * a.cos(), cy + (rad - 16.0) * a.sin(), INK, 3.0);
        c.fill_path(&Path::round_rect(Rect::new(cx - 6.0, cy - 6.0, 12.0, 12.0), 6.0), INK);
        // A spinning ring under each gauge.
        let spin = t * (1.5 + i as f32 * 0.7);
        c.stroke_path_with(&arc(cx, cy + rad + 22.0, 9.0, spin, spin + PI * 1.4), &Fill::Solid(hue(i + 3)), 3.0);
        label(c, &format!("{:.0}", v * 100.0), cx - 12.0, cy + rad * 0.62, INK, 18.0);
    }
}

fn draw_curves(c: &mut dyn Canvas, r: Rect, s: &State) {
    let t = s.t as f32;
    let (cx, cy, ax, ay) = (r.x + r.w / 2.0, r.y + r.h / 2.0, r.w * 0.44, r.h * 0.44);
    let mut p = Path::new();
    let n = 1200;
    for i in 0..=n {
        let u = TAU * i as f32 / n as f32;
        let (x, y) = (cx + ax * (3.0 * u + t * 0.7).sin(), cy + ay * (4.0 * u).sin() * (0.8 + 0.2 * (t * 0.5).cos()));
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    let k = (t * 0.25).sin() * 0.5 + 0.5;
    c.stroke_path_with(&p, &Fill::Linear { from: (r.x, r.y), to: (r.right(), r.bottom()), stops: vec![(0.0, mix(hue(5), hue(1), k)), (1.0, mix(hue(4), hue(3), k))] }, 1.6);
}

fn draw_interference(c: &mut dyn Canvas, r: Rect, s: &State) {
    let t = s.t as f32;
    let (cols, rows) = (96usize, 54usize);
    let (cw, ch) = (r.w / cols as f32, r.h / rows as f32);
    let src = [(0.3 + 0.2 * (t * 0.5).cos(), 0.5 + 0.3 * (t * 0.7).sin()), (0.7 + 0.2 * (t * 0.4).sin(), 0.5 + 0.3 * (t * 0.6).cos())];
    let (lo, hi) = (Color::hex(0x0B1030), Color::hex(0x35D0F5));
    for j in 0..rows {
        for i in 0..cols {
            let (x, y) = ((i as f32 + 0.5) / cols as f32, (j as f32 + 0.5) / rows as f32);
            let v: f32 = src.iter().map(|(sx, sy)| (((x - sx).powi(2) + (y - sy).powi(2)).sqrt() * 40.0 - t * 4.0).sin()).sum::<f32>() * 0.25 + 0.5;
            c.fill_rect(Rect::new(r.x + i as f32 * cw, r.y + j as f32 * ch, cw + 0.5, ch + 0.5), mix(lo, hi, v));
        }
    }
}

pub fn build() -> (Ui, Ids, Rc<RefCell<State>>) {
    let f = fonts();
    let state = Rc::new(RefCell::new(State::new()));
    state.borrow_mut().step(1.0 / 60.0);
    let mut ui = Ui::new(theme());
    let root = ui.root;
    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(16.0, 0.0, 0.0, 0.0).cross(Align::Center).gap(16.0));
    ui.text(bar, Label::new("Motion lab", f.sans_semi, 14.0, INK), Style::new());
    let stats = ui.text(bar, Label::new("", f.tab, 12.5, DIM), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, INK), icon: Some(icon), hover_fill: Color::hex(0x1C2028), press_fill: Color::hex(0x262B35), hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    let grid = ui.column(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(12.0, 4.0, 12.0, 12.0).gap(12.0));
    type Draw = fn(&mut dyn Canvas, Rect, &State);
    let panels: [(&str, Draw); 6] = [("Easing", draw_easing), ("Flow field · 2,000 particles", draw_flow), ("Morphing bars", draw_bars), ("Gauges", draw_gauges), ("Curves · 1,200 points", draw_curves), ("Interference · 5,184 cells", draw_interference)];
    let mut ids = [0; 6];
    for row in 0..2 {
        let r = ui.row(grid, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(12.0));
        for col in 0..3 {
            let k = row * 3 + col;
            let card = ui.column(r, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(14.0, 10.0, 14.0, 12.0).gap(6.0).radius(10.0).fill(CARD).border(1.0, EDGE));
            ui.text(card, Label::new(panels[k].0, f.sans_med, 12.5, DIM), Style::new());
            let st = state.clone();
            let draw = panels[k].1;
            ids[k] = ui.custom(card, Rc::new(move |c: &mut dyn Canvas, r: Rect| draw(c, r, &st.borrow())), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
            ui.set_name(ids[k], panels[k].0);
        }
    }
    (ui, Ids { bar: TitleBar { height: 40.0, min, max, close }, stats, panels: ids }, state)
}

/// One frame: the state moves on and every panel is marked for repainting.
pub fn frame(ui: &mut Ui, ids: &Ids, state: &Rc<RefCell<State>>, dt: f64) {
    state.borrow_mut().step(dt);
    for &p in &ids.panels {
        ui.mark_dirty(p);
    }
}
