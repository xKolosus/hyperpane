//! `hyperpane-dashboard`: the live dashboard in a window, updated 30 times a second.
//!
//! `--dark` for the dark palette. `--bench [SECONDS]` (default 10) measures every frame for
//! that long, then appends one JSON line to `out/dashboard.jsonl`: the CPU time to render
//! each frame's damage, the pixels it covered, and tick-to-present latency, at the window's
//! size; plus offscreen full frames at 1080p and 4K. `--size WxH` sets the window.
#![windows_subsystem = "windows"]

#[path = "common/dashboard.rs"]
mod dashboard;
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

struct Dash {
    ids: dashboard::Ids,
    data: Rc<RefCell<dashboard::Data>>,
    bench: Option<(f64, Instant)>,
    ticked: Option<Instant>,
    render_ms: Vec<f64>,
    pixels: Vec<f64>,
    latency_ms: Vec<f64>,
    started: bool,
}

fn stats(name: &str, v: &[f64]) -> String {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if s.is_empty() {
        return format!("\"{name}_n\":0");
    }
    let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
    format!("\"{name}_median\":{:.3},\"{name}_p95\":{:.3},\"{name}_max\":{:.3},\"{name}_n\":{}", at(0.5), at(0.95), s[s.len() - 1], s.len())
}

impl Dash {
    fn finish(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let size = ui.size;
        let mut f = vec![
            "\"bench\":\"hyperpane-dashboard 1\"".to_string(),
            format!("\"commit\":\"{}\"", env!("HYPERPANE_COMMIT")),
            format!("\"window\":\"{}x{}\",\"scale\":{}", size.0, size.1, ctx.scale),
            stats("frame_render_ms", &self.render_ms),
            stats("frame_pixels", &self.pixels),
            stats("tick_to_present_ms", &self.latency_ms),
        ];
        for (w, h, s, name) in [(1920u32, 1080u32, 1.0f32, "full_1920x1080_ms"), (3840, 2160, 2.0, "full_3840x2160_200pct_ms")] {
            let v: Vec<f64> = (0..11).map(|_| render_offscreen(ui, w, h, s).0).collect();
            f.push(stats(name, &v[1..]));
        }
        let line = format!("{{{}}}", f.join(","));
        let _ = std::fs::create_dir_all("out");
        if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open("out/dashboard.jsonl") {
            let _ = writeln!(file, "{line}");
        }
        println!("{line}");
        ctx.close();
    }
}

impl App for Dash {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}

    fn timer(&mut self, ui: &mut Ui, id: usize, ctx: &Ctx) {
        if id != T_TICK {
            return;
        }
        if let Some((secs, t0)) = self.bench {
            if t0.elapsed().as_secs_f64() > secs {
                ctx.kill_timer(T_TICK);
                self.finish(ui, ctx);
                return;
            }
        }
        self.ticked = Some(Instant::now());
        dashboard::tick(ui, &self.ids, &self.data);
    }

    fn presented(&mut self, _ui: &mut Ui, frame: &FrameStats, ctx: &Ctx) {
        if !self.started {
            self.started = true;
            ctx.set_timer(T_TICK, 33);
            if let Some(b) = self.bench.as_mut() {
                b.1 = Instant::now();
            }
            return;
        }
        if let Some(t) = self.ticked.take() {
            self.render_ms.push(frame.render_ms);
            self.pixels.push(frame.pixels as f64);
            self.latency_ms.push((frame.presented_at - t).as_secs_f64() * 1000.0);
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let dark = args.iter().any(|a| a == "--dark");
    let bench = args.iter().position(|a| a == "--bench").map(|i| args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(10.0));
    let (w, h) = args.iter().position(|a| a == "--size").and_then(|i| args.get(i + 1)).and_then(|s| s.split_once('x')).and_then(|(a, b)| Some((a.parse().ok()?, b.parse().ok()?))).unwrap_or((1366.0, 768.0));
    let (ui, ids, data) = dashboard::build(if dark { &screen::DARK } else { &screen::LIGHT });
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Dash { ids, data, bench: bench.map(|s| (s, Instant::now())), ticked: None, render_ms: Vec::new(), pixels: Vec::new(), latency_ms: Vec::new(), started: false };
    let code = hyperpane::platform::run(Options { title: "Hyperpane dashboard".into(), width: w, height: h, min_width: 800.0, min_height: 560.0, maximized: false }, ui, bar, Box::new(app));
    std::process::exit(code);
}
