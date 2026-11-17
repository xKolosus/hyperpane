//! `hyperpane-trading`: the trading terminal sample on the frame clock (one frame per display
//! refresh). Click a watchlist row, or Up/Down, to chart another symbol. `--fullscreen`
//! starts full screen (F11 switches).
//!
//! `--bench`: headless, 600 frames (10 s of market, about 4,000 price updates) at 1366x768
//! and 1920x1080, each frame laid out and only its damage repainted as the window does;
//! appends a JSON line to `out/trading.jsonl`.
#![windows_subsystem = "windows"]

#[path = "common/trading.rs"]
mod trading;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, FrameStats, Kiosk, Options, TitleBar, WindowMode};
use hyperpane::skia::{render_offscreen, repaint_damage};
use hyperpane::widgets::{Key, Mods, ShortcutTarget, Ui, UiEvent};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

const ACTION_FULLSCREEN: u32 = 1;

fn stats(v: &[f64]) -> (f64, f64, f64) {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    (s[s.len() / 2], s[s.len() * 95 / 100], s[s.len() - 1])
}

fn bench() {
    let load = screen::Load::start();
    let mut fields = vec!["\"bench\":\"hyperpane-trading 1\"".to_string(), format!("\"commit\":\"{}\"", env!("HYPERPANE_COMMIT"))];
    for (w, h, name) in [(1366u32, 768u32, "1366x768"), (1920, 1080, "1920x1080")] {
        let (mut ui, ids, state) = trading::build();
        ui.size = (w as f32, h as f32);
        let t = Instant::now();
        let (_, mut pm) = render_offscreen(&mut ui, w, h, 1.0);
        let first = t.elapsed().as_secs_f64() * 1000.0;
        ui.layout();
        ui.take_damage();
        let (mut ms, mut px) = (Vec::new(), Vec::new());
        for _ in 0..600 {
            let t = Instant::now();
            trading::frame(&mut ui, &ids, &state, 1.0 / 60.0);
            px.push(repaint_damage(&mut ui, &mut pm, 1.0).1 as f64);
            ms.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        let (m, p95, mx) = stats(&ms[10..]);
        let share = stats(&px).0 / (w * h) as f64 * 100.0;
        fields.push(format!("\"{name}_layers\":{}", screen::layer_summary(&ui)));
        fields.push(format!("\"{name}_first_render_ms\":{first:.2},\"{name}_frame_median_ms\":{m:.2},\"{name}_frame_p95_ms\":{p95:.2},\"{name}_frame_max_ms\":{mx:.2},\"{name}_repainted_pct\":{share:.1}"));
    }
    fields.push(load.fields());
    let line = format!("{{{}}}", fields.join(","));
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/trading.jsonl") {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}

struct Trading {
    ids: trading::Ids,
    state: Rc<RefCell<trading::State>>,
    mode: WindowMode,
    started: bool,
}

impl App for Trading {
    fn key(&mut self, ui: &mut Ui, key: Key, mods: Mods, _ctx: &Ctx) -> bool {
        let n = self.ids.rows.len();
        let sel = self.state.borrow().sel;
        let next = match (key, mods == Mods::NONE) {
            (Key::Down, true) => (sel + 1) % n,
            (Key::Up, true) => (sel + n - 1) % n,
            _ => return false,
        };
        trading::handle_click(ui, &self.ids, &self.state, self.ids.rows[next].row);
        ui.scroll_into_view(self.ids.rows[next].row);
        true
    }
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, ctx: &Ctx) {
        match ev {
            UiEvent::Clicked(id) => {
                trading::handle_click(ui, &self.ids, &self.state, id);
            }
            UiEvent::Action(ACTION_FULLSCREEN) if !matches!(self.mode, WindowMode::Kiosk(_)) => {
                self.mode = if self.mode == WindowMode::Fullscreen { WindowMode::Normal } else { WindowMode::Fullscreen };
                ctx.set_mode(self.mode);
            }
            _ => {}
        }
    }
    fn frame(&mut self, ui: &mut Ui, _t: f64, dt: f64, _ctx: &Ctx) {
        // A long pause (the window was hidden) is not caught up: the market moves on.
        trading::frame(ui, &self.ids, &self.state, dt.min(0.1));
    }
    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if !self.started {
            self.started = true;
            ctx.animate(true);
        }
    }
}

fn main() {
    if std::env::args().any(|a| a == "--bench") {
        bench();
        return;
    }
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let mode = if has("--kiosk") { WindowMode::Kiosk(Kiosk::default()) } else if has("--fullscreen") { WindowMode::Fullscreen } else { WindowMode::Normal };
    let (mut ui, ids, state) = trading::build();
    if matches!(mode, WindowMode::Kiosk(_)) {
        for b in [ids.bar.min, ids.bar.max, ids.bar.close] {
            ui.set_visible(b, false);
        }
    }
    ui.add_shortcut("F11", ShortcutTarget::Action(ACTION_FULLSCREEN));
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Trading { ids, state, mode, started: false };
    let code = hyperpane::platform::run_mode(Options { title: "Hyperpane markets".into(), width: 1366.0, height: 768.0, min_width: 1100.0, min_height: 600.0, maximized: false }, mode, ui, bar, Box::new(app));
    std::process::exit(code);
}
