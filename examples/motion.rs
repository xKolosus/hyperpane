//! `hyperpane-motion`: the motion lab in a window, on the frame clock (one frame per display
//! refresh). `--fullscreen` to fill the monitor.
//!
//! `--bench`: headless, 300 frames at 1366x768, 1920x1080 and 3840x2160 at 200 %, each frame
//! laid out and only its damage repainted as the window does, plus the cost of each panel
//! alone; appends a JSON line to `out/motion.jsonl`.
//! `--bench-window S`: S seconds in a real window on the frame clock; records the frame rate
//! achieved, frame intervals and render times; appends to `out/motion-window.jsonl`.
#![windows_subsystem = "windows"]

#[path = "common/motion.rs"]
mod motion;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, FrameStats, Options, TitleBar, WindowMode};
use hyperpane::skia::{render_offscreen, render_rect, render_rects, repaint_damage};
use hyperpane::widgets::{Ui, UiEvent};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

fn stats(v: &[f64]) -> (f64, f64, f64) {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (s[s.len() / 2], s[s.len() * 95 / 100], s[s.len() - 1])
}

fn append(file: &str, line: &str) {
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(file) {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}

fn bench() {
    let load = screen::Load::start();
    let mut fields = vec!["\"bench\":\"hyperpane-motion 1\"".to_string(), format!("\"commit\":\"{}\"", env!("HYPERPANE_COMMIT"))];
    for (w, h, s, name) in [(1366u32, 768u32, 1.0f32, "1366x768"), (1920, 1080, 1.0, "1920x1080"), (3840, 2160, 2.0, "3840x2160_200pct")] {
        let (mut ui, ids, state) = motion::build();
        ui.size = (w as f32 / s, h as f32 / s);
        let (_, mut pm) = render_offscreen(&mut ui, w, h, s);
        ui.layout();
        ui.take_damage();
        // Enough frames for the layer policy to decide (it needs a sustained second).
        let n = if w > 2000 { 150 } else { 300 };
        let mut ms = Vec::new();
        let mut px = 0u64;
        for _ in 0..n {
            let t = Instant::now();
            motion::frame(&mut ui, &ids, &state, 1.0 / 60.0);
            px = repaint_damage(&mut ui, &mut pm, s).1;
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let (m, p95, mx) = stats(&ms[5..]);
        fields.push(format!("\"{name}_layers\":{}", screen::layer_summary(&ui)));
        fields.push(format!("\"{name}_frame_median_ms\":{m:.2},\"{name}_frame_p95_ms\":{p95:.2},\"{name}_frame_max_ms\":{mx:.2},\"{name}_pixels\":{px}"));
        // Each panel alone: its rectangle repainted, 60 times, on one thread (`render_rect`:
        // the cost of its drawing) and as the window repaints it (`render_rects`: in bands
        // on every core when large).
        let mut scratch = Vec::new();
        let names = ["easing", "flow", "bars", "gauges", "curves", "interference"];
        for (k, &id) in ids.panels.iter().enumerate() {
            let r = ui.nodes[id].rect;
            let dev = ((r.x * s) as i32, (r.y * s) as i32, (r.right() * s).ceil() as i32, (r.bottom() * s).ceil() as i32);
            let (mut one, mut all) = (Vec::new(), Vec::new());
            for _ in 0..60 {
                state.borrow_mut().step(1.0 / 60.0);
                let t = Instant::now();
                render_rect(&ui, pm.data_mut(), w, h, dev, s, false, &mut scratch);
                one.push(t.elapsed().as_secs_f64() * 1000.0);
                let t = Instant::now();
                render_rects(&ui, pm.data_mut(), w, h, &[dev], s, false, &mut scratch);
                all.push(t.elapsed().as_secs_f64() * 1000.0);
            }
            let prefix = if w == 1366 { String::new() } else { format!("{name}_") };
            fields.push(format!("\"{prefix}panel_{}_ms\":{:.3},\"{prefix}panel_{}_bands_ms\":{:.3}", names[k], stats(&one[5..]).0, names[k], stats(&all[5..]).0));
        }
    }
    fields.push(load.fields());
    append("out/motion.jsonl", &format!("{{{}}}", fields.join(",")));
}

struct Motion {
    ids: motion::Ids,
    state: Rc<RefCell<motion::State>>,
    started: bool,
    until: Option<f64>,
    dts: Vec<f64>,
    renders: Vec<f64>,
    last_stats: f64,
    /// `--gpu-selftest` (feature gpu): when to check, and each frame's (render ms, GPU layers).
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_test: Option<f64>,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_frames: Vec<(f64, usize, f64)>,
    /// The self-test's checkpoints: what was seen at each step.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_checks: Vec<String>,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_step: usize,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    dialog: Option<hyperpane::Id>,
    /// The current self-test step's clock: when it started (or acted), its frames since,
    /// and whether it has acted yet.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_phase_since: f64,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_phase_frames: u32,
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_acted: bool,
    /// Frame intervals (ms) and whether GPU layers were showing.
    #[cfg_attr(not(feature = "gpu"), allow(dead_code))]
    gpu_intervals: Vec<(f64, bool)>,
    /// The machine's other load since the start, for the self-test's record.
    load: screen::Load,
}

impl App for Motion {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}

    fn frame(&mut self, ui: &mut Ui, t: f64, dt: f64, ctx: &Ctx) {
        motion::frame(ui, &self.ids, &self.state, dt.clamp(0.0, 0.1));
        if dt > 0.0 {
            self.dts.push(dt * 1000.0);
            #[cfg(feature = "gpu")]
            self.gpu_intervals.push((dt * 1000.0, !ctx.gpu_stats().layers.is_empty()));
        }
        if t - self.last_stats > 0.5 && self.dts.len() > 10 {
            self.last_stats = t;
            let recent = &self.dts[self.dts.len().saturating_sub(30)..];
            let fps = 1000.0 / (recent.iter().sum::<f64>() / recent.len() as f64);
            let r = &self.renders[self.renders.len().saturating_sub(30)..];
            let rm = if r.is_empty() { 0.0 } else { r.iter().sum::<f64>() / r.len() as f64 };
            #[cfg(feature = "gpu")]
            let where_ = {
                let g = ctx.gpu_stats();
                if g.layers.is_empty() { format!("CPU only, GPU device {}", g.device) } else { format!("{} panels on the GPU ({})", g.layers.len(), g.adapter) }
            };
            #[cfg(not(feature = "gpu"))]
            let where_ = "CPU only, no GPU device".to_string();
            ui.set_text(self.ids.stats, &format!("{fps:.0} fps  ·  render {rm:.1} ms a frame  ·  {where_}"));
        }
        // The checks in a real window: a dialog over a layer freezes it to the CPU and gives it
        // back; a lost device drops every layer at once and a new one brings them back. Each
        // step acts (after a hold), then waits for its condition, up to a timeout, and records
        // how long that took in frames and ms, rather than looking at a fixed time: a new
        // device takes what it takes.
        #[cfg(feature = "gpu")]
        if self.gpu_test.is_some() {
            use hyperpane::widgets::{Label, Overlay, Style};
            let g = ctx.gpu_stats();
            let flow = self.ids.panels[1];
            let state = ui.layer_report().iter().find(|l| l.id == flow).map(|l| format!("{:?}", l.state)).unwrap_or_default();
            // Each step: its label, the hold before it acts, what it waits for (layers on the
            // GPU, the flow field's state, the device) and how long at most.
            type Step = (&'static str, f64, usize, &'static str, Option<&'static str>, f64);
            let steps: [Step; 6] = [
                ("before_dialog", 0.0, 2, "Gpu", Some("ready"), 8.0),
                ("dialog_open", 0.0, 1, "Frozen", None, 2.0),
                // The dialog stays open 1 s (frozen frames are measured), then closes.
                ("dialog_closed", 1.0, 2, "Gpu", None, 2.0),
                // 0.3 s of layers again, then the state at the moment of the loss.
                ("device_lost_at", 0.3, 2, "Gpu", None, 0.0),
                ("after_loss", 0.0, 0, "Wanting", None, 1.0),
                ("after_retry", 0.0, 2, "Gpu", Some("ready"), 6.0),
            ];
            if self.gpu_step < steps.len() {
                let (label, hold, layers, want, device, timeout) = steps[self.gpu_step];
                if !self.gpu_acted {
                    if t - self.gpu_phase_since < hold {
                        return;
                    }
                    match self.gpu_step {
                        1 => {
                            // A dialog in the middle of the window: it covers the flow field.
                            let d = ui.overlay(Overlay::dialog(), Style::new().size(420.0, 220.0).pad_all(20.0).fill(motion::CARD).border(1.0, motion::EDGE).radius(10.0));
                            ui.text(d, Label::new("A dialog over a GPU layer", screen::fonts().sans_semi, 15.0, motion::INK), Style::new());
                            ui.open(d);
                            self.dialog = Some(d);
                        }
                        2 => {
                            if let Some(d) = self.dialog.take() {
                                ui.close(d);
                            }
                        }
                        4 => ctx.gpu_simulate_loss(),
                        _ => {}
                    }
                    self.gpu_acted = true;
                    self.gpu_phase_since = t;
                    self.gpu_phase_frames = 0;
                    // The act shows in the next frame; the loss is a posted message.
                    if timeout > 0.0 {
                        return;
                    }
                }
                self.gpu_phase_frames += 1;
                let waited = t - self.gpu_phase_since;
                let met = g.layers.len() == layers && state == want && device.is_none_or(|d| g.device == d);
                if met || waited >= timeout {
                    let names: Vec<String> = g.layers.iter().map(|l| format!("{:?}", ui.name(l.0).unwrap_or("?"))).collect();
                    self.gpu_checks.push(format!("{{\"step\":\"{label}\",\"ok\":{met},\"t\":{t:.2},\"waited_ms\":{:.1},\"frames\":{},\"device\":{:?},\"layers\":[{}],\"flow_field\":\"{state}\"}}", waited * 1000.0, self.gpu_phase_frames, g.device, names.join(",")));
                    self.gpu_step += 1;
                    self.gpu_acted = false;
                    self.gpu_phase_since = t;
                    self.gpu_phase_frames = 0;
                    if self.gpu_step == steps.len() {
                        // Everything checked: 2.5 s more of frames for the rates, then the record.
                        self.gpu_test = Some(t + 2.5);
                    }
                }
            }
        }
        #[cfg(feature = "gpu")]
        if let Some(at) = self.gpu_test {
            if t >= at {
                self.gpu_test = None;
                gpu_selftest(ui, &self.gpu_frames, &self.gpu_intervals, &self.gpu_checks, ctx, &self.load);
                ctx.animate(false);
                ctx.close();
            }
        }
        if let Some(until) = self.until {
            if t >= until && self.dts.len() > 20 && self.renders.len() > 20 {
                let (fm, fp, fx) = stats(&self.dts[10..]);
                let (rm, rp, rx) = stats(&self.renders[10..]);
                let fps = 1000.0 * self.dts[10..].len() as f64 / self.dts[10..].iter().sum::<f64>();
                // Lost frames: an interval of more than one and a half refreshes, and how many
                // of those followed a frame whose render alone was over the budget (the rest
                // were lost to pacing, presenting or something else on the machine).
                let budget = ctx.frame_budget_ms() as f64;
                let lost: Vec<usize> = (10..self.dts.len()).filter(|&i| self.dts[i] > 1.5 * budget).collect();
                let after_long = lost.iter().filter(|&&i| i >= 1 && i - 1 < self.renders.len() && self.renders[i - 1] > budget).count();
                let commit = env!("HYPERPANE_COMMIT");
                append(
                    "out/motion-window.jsonl",
                    &format!("{{\"bench\":\"hyperpane-motion window 1\",\"commit\":\"{commit}\",\"window\":\"{}x{}\",\"scale\":{},\"refresh_hz\":{:.1},\"seconds\":{until},\"fps\":{fps:.1},\"interval_median_ms\":{fm:.2},\"interval_p95_ms\":{fp:.2},\"interval_max_ms\":{fx:.2},\"render_median_ms\":{rm:.2},\"render_p95_ms\":{rp:.2},\"render_max_ms\":{rx:.2},\"frames\":{},\"frames_lost\":{},\"frames_lost_after_render_over_budget\":{after_long},{}}}", ui.size.0, ui.size.1, ctx.scale, ctx.refresh_hz(), self.dts.len(), lost.len(), self.load.load_fields()),
                );
                self.until = None;
                ctx.animate(false);
                ctx.close();
            }
        }
    }

    fn presented(&mut self, _ui: &mut Ui, f: &FrameStats, ctx: &Ctx) {
        if !self.started {
            self.started = true;
            ctx.animate(true);
            return;
        }
        self.renders.push(f.render_ms);
        #[cfg(feature = "gpu")]
        {
            let g = ctx.gpu_stats();
            self.gpu_frames.push((f.render_ms, g.layers.len(), g.last_gpu_ms));
        }
    }
}

/// `--gpu-selftest`: after a few seconds of animation, are the expensive panels on the GPU,
/// is each layer exactly on its node, and what did the window's frame cost before and after?
#[cfg(feature = "gpu")]
fn gpu_selftest(ui: &Ui, frames: &[(f64, usize, f64)], intervals: &[(f64, bool)], checks: &[String], ctx: &Ctx, load: &screen::Load) {
    let g = ctx.gpu_stats();
    let s = ctx.scale;
    let mut placed = Vec::new();
    for &(id, x, y, w, h) in &g.layers {
        let r = ui.nodes[id].rect;
        let (ex, ey) = ((r.x * s).floor() as i32, (r.y * s).floor() as i32);
        let (ew, eh) = ((((r.right() * s).ceil() as i32) - ex) as u32, (((r.bottom() * s).ceil() as i32) - ey) as u32);
        placed.push(format!("{{\"node\":{:?},\"at\":[{x},{y},{w},{h}],\"node_px\":[{ex},{ey},{ew},{eh}],\"exact\":{}}}", ui.name(id).unwrap_or("?"), (x, y, w, h) == (ex, ey, ew, eh)));
    }
    // placed_by: "app" when the app asked for the GPU (Render::Gpu: the self-test does, for
    // two panels the CPU now draws fast enough), "policy" when measured times decided.
    // cpu_median_ms is the node's CPU time (estimated once a second while on the GPU).
    let report: Vec<String> = ui.layer_report().iter().map(|l| {
        let by = if ui.render_hint(l.id) == hyperpane::layers::Render::Auto { "policy" } else { "app" };
        format!("{{\"node\":{:?},\"state\":\"{:?}\",\"placed_by\":\"{by}\",\"cpu_median_ms\":{:.2}}}", ui.name(l.id).unwrap_or("?"), l.state, l.median_ms)
    }).collect();
    let med = |v: Vec<f64>| { let mut v = v; v.sort_by(f64::total_cmp); if v.is_empty() { 0.0 } else { v[v.len() / 2] } };
    let before = med(frames.iter().filter(|f| f.1 == 0).skip(5).map(|f| f.0).collect());
    let after = med(frames.iter().filter(|f| f.1 > 0).skip(5).map(|f| f.0).collect());
    let gpu_ms = med(frames.iter().filter(|f| f.1 > 0).skip(5).map(|f| f.2).collect());
    let fps = |on: bool| { let v: Vec<f64> = intervals.iter().filter(|i| i.1 == on).skip(5).map(|i| i.0).collect(); if v.is_empty() { 0.0 } else { 1000.0 * v.len() as f64 / v.iter().sum::<f64>() } };
    let commit = env!("HYPERPANE_COMMIT");
    let json = format!("{{\"commit\":\"{commit}\",{},\"refresh_hz\":{:.1},\"frame_budget_ms\":{:.2},\"device\":{:?},\"adapter\":{:?},\"device_create_ms\":{:.1},\"layers\":[{}],\"policy\":[{}],\"presents\":{},\"sprites\":{},\"sprite_batches\":{},\"frames\":{},\"render_ms_median_cpu_only\":{before:.2},\"render_ms_median_with_gpu_layers\":{after:.2},\"gpu_layers_ms_median\":{gpu_ms:.2},\"fps_cpu_only\":{:.1},\"fps_with_gpu_layers\":{:.1},\"all_checks_ok\":{},\"checks\":[{}]}}
", load.load_fields(), ctx.refresh_hz(), ctx.frame_budget_ms(), g.device, g.adapter, g.create_ms, placed.join(","), report.join(","), g.presents, g.sprites, g.sprite_batches, frames.len(), fps(false), fps(true), checks.len() == 6 && checks.iter().all(|c| c.contains("\"ok\":true")), checks.join(","));
    let _ = std::fs::create_dir_all("out");
    let _ = std::fs::write("out/gpu-selftest.json", json);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--bench") {
        bench();
        return;
    }
    let until = args.iter().position(|a| a == "--bench-window").map(|i| args.get(i + 1).and_then(|s| s.parse().ok()).unwrap_or(10.0));
    let mode = if args.iter().any(|a| a == "--fullscreen") { WindowMode::Fullscreen } else { WindowMode::Normal };
    let (mut ui, ids, state) = motion::build();
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let gpu_test = args.iter().any(|a| a == "--gpu-selftest").then_some(30.0);
    if gpu_test.is_some() {
        // Since the CPU fast paths the flow field and interference cost about 1.5 ms each
        // and the policy keeps them on the CPU; the self-test checks the GPU path (layers
        // placed on their nodes, a dialog over one, a lost device), so it asks for it.
        for p in [ids.panels[1], ids.panels[5]] {
            ui.set_render(p, hyperpane::layers::Render::Gpu);
        }
    }
    let app = Motion { ids, state, started: false, until, dts: Vec::new(), renders: Vec::new(), last_stats: 0.0, gpu_test, gpu_frames: Vec::new(), gpu_intervals: Vec::new(), gpu_checks: Vec::new(), gpu_step: 0, dialog: None, gpu_phase_since: 0.0, gpu_phase_frames: 0, gpu_acted: false, load: screen::Load::start() };
    let code = hyperpane::platform::run_mode(Options { title: "Hyperpane motion lab".into(), width: 1366.0, height: 768.0, min_width: 900.0, min_height: 560.0, maximized: false }, mode, ui, bar, Box::new(app));
    std::process::exit(code);
}
