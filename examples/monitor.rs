//! `hyperpane-monitor`: the patient monitor sample in a window, sweeping at the timer's rate.
//! `--bench` runs headless: 600 ticks (10 s of sweep), each laid out and only its damage
//! repainted, as the window does; appends one JSON line to `out/monitor.jsonl`.
#![windows_subsystem = "windows"]

#[path = "common/monitor.rs"]
mod monitor;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, FrameStats, Options, TitleBar};
use hyperpane::skia::render_offscreen;
use hyperpane::widgets::{Ui, UiEvent};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

const T_TICK: usize = 100;

struct Monitor {
    ids: monitor::Ids,
    data: Rc<RefCell<monitor::Data>>,
    started: bool,
}

impl App for Monitor {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}
    fn timer(&mut self, ui: &mut Ui, id: usize, _ctx: &Ctx) {
        if id == T_TICK {
            monitor::tick(ui, &self.ids, &self.data);
        }
    }
    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if !self.started {
            self.started = true;
            ctx.set_timer(T_TICK, 16);
        }
    }
}

fn bench() {
    let (mut ui, ids, data) = monitor::build();
    ui.size = (1366.0, 768.0);
    let (full_ms, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    let (mut ms, mut px) = (Vec::new(), Vec::new());
    for _ in 0..600 {
        let t = Instant::now();
        monitor::tick(&mut ui, &ids, &data);
        let (_, p) = hyperpane::skia::repaint_damage(&mut ui, &mut pm, 1.0);
        px.push(p as f64);
        ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let med = |mut v: Vec<f64>| {
        v.sort_by(|a, b| a.partial_cmp(b).unwrap());
        (v[v.len() / 2], v[v.len() * 95 / 100], v[v.len() - 1])
    };
    let (m, p95, mx) = med(ms);
    let (pxm, _, pxmax) = med(px);
    let line = format!("{{\"bench\":\"hyperpane-monitor 1\",\"full_repaint_ms\":{full_ms:.2},\"tick_median_ms\":{m:.3},\"tick_p95_ms\":{p95:.3},\"tick_max_ms\":{mx:.3},\"tick_pixels_median\":{pxm:.0},\"tick_pixels_max\":{pxmax:.0},\"ticks\":600}}");
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/monitor.jsonl") {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}

fn main() {
    if std::env::args().any(|a| a == "--bench") {
        bench();
        return;
    }
    let (ui, ids, data) = monitor::build();
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let code = hyperpane::platform::run(Options { title: "Hyperpane patient monitor".into(), width: 1366.0, height: 768.0, min_width: 900.0, min_height: 560.0, maximized: false }, ui, bar, Box::new(Monitor { ids, data, started: false }));
    std::process::exit(code);
}
