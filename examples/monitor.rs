//! `hyperpane-monitor`: the patient monitor sample in a window, sweeping once per display
//! refresh on the frame clock.
//! `--fullscreen` or `--kiosk` start that way (F11 switches a normal window to fullscreen
//! and back). `--kiosk --selftest` checks the kiosk in a real window: it covers the monitor,
//! stays on top, and survives close, minimise and system-menu commands posted to it; then
//! the app closes itself and writes `out/kiosk-selftest.json`.
//! `--bench` runs headless: 600 ticks (10 s of sweep), each laid out and only its damage
//! repainted, as the window does; appends one JSON line to `out/monitor.jsonl`.
#![windows_subsystem = "windows"]

#[path = "common/monitor.rs"]
mod monitor;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, FrameStats, Kiosk, Options, TitleBar, WindowMode};
use hyperpane::widgets::ShortcutTarget;
use hyperpane::skia::render_offscreen;
use hyperpane::widgets::{Ui, UiEvent};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

const T_CHECK: usize = 101;
const T_VERIFY: usize = 102;
const ACTION_FULLSCREEN: u32 = 11;

struct Monitor {
    ids: monitor::Ids,
    data: Rc<RefCell<monitor::Data>>,
    started: bool,
    mode: WindowMode,
    selftest: Option<Vec<String>>,
}

/// Left, top, right, bottom, in device pixels.
type Edges = (i32, i32, i32, i32);

/// The window's rectangle, the monitor's, and whether it is topmost, a popup, and alive (open, not minimised).
fn placement(ctx: &Ctx) -> (Edges, Edges, bool, bool, bool) {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    unsafe {
        let h = ctx.hwnd();
        let mut r: RECT = std::mem::zeroed();
        GetWindowRect(h, &mut r);
        let mut mi: MONITORINFO = std::mem::zeroed();
        mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi);
        let m = mi.rcMonitor;
        let topmost = GetWindowLongPtrW(h, GWL_EXSTYLE) & WS_EX_TOPMOST as isize != 0;
        let popup = GetWindowLongPtrW(h, GWL_STYLE) & WS_POPUP as isize != 0;
        let alive = IsWindow(h) != 0 && IsIconic(h) == 0;
        ((r.left, r.top, r.right, r.bottom), (m.left, m.top, m.right, m.bottom), topmost, popup, alive)
    }
}

impl App for Monitor {
    fn event(&mut self, _ui: &mut Ui, ev: UiEvent, ctx: &Ctx) {
        if ev == UiEvent::Action(ACTION_FULLSCREEN) && !matches!(self.mode, WindowMode::Kiosk(_)) {
            self.mode = if self.mode == WindowMode::Fullscreen { WindowMode::Normal } else { WindowMode::Fullscreen };
            ctx.set_mode(self.mode);
        }
    }
    fn frame(&mut self, ui: &mut Ui, _t: f64, _dt: f64, _ctx: &Ctx) {
        monitor::tick(ui, &self.ids, &self.data);
    }
    fn timer(&mut self, _ui: &mut Ui, id: usize, ctx: &Ctx) {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        match id {
            T_CHECK => {
                ctx.kill_timer(T_CHECK);
                let (w, m, top, popup, alive) = placement(ctx);
                if let Some(f) = self.selftest.as_mut() {
                    f.push(format!("\"covers_monitor\":{},\"window\":\"{w:?}\",\"monitor\":\"{m:?}\",\"topmost\":{top},\"popup\":{popup},\"alive_at_start\":{alive}", w == m));
                }
                // What Alt+F4, the close button, Win+Down and Alt+Space send: all to our own window.
                unsafe {
                    let h = ctx.hwnd();
                    PostMessageW(h, WM_CLOSE, 0, 0);
                    PostMessageW(h, WM_SYSCOMMAND, SC_CLOSE as usize, 0);
                    PostMessageW(h, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                    PostMessageW(h, WM_SYSCOMMAND, SC_MOVE as usize, 0);
                    PostMessageW(h, WM_SYSCOMMAND, SC_KEYMENU as usize, b' ' as isize);
                }
                ctx.set_timer(T_VERIFY, 500);
            }
            T_VERIFY => {
                ctx.kill_timer(T_VERIFY);
                let (w, m, top, _, alive) = placement(ctx);
                if let Some(mut f) = self.selftest.take() {
                    f.push(format!("\"survived_close_minimise_move_menu\":{},\"still_covers\":{},\"still_topmost\":{top}", alive, w == m));
                    let _ = std::fs::create_dir_all("out");
                    let _ = std::fs::write("out/kiosk-selftest.json", format!("{{{}}}
", f.join(",")));
                }
                ctx.close();
            }
            _ => {}
        }
    }
    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if !self.started {
            self.started = true;
            // One sweep step per display refresh (the frame clock, not a timer).
            ctx.animate(true);
            if self.selftest.is_some() {
                ctx.set_timer(T_CHECK, 600);
            }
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
    let commit = env!("HYPERPANE_COMMIT");
    let line = format!("{{\"bench\":\"hyperpane-monitor 1\",\"commit\":\"{commit}\",\"full_repaint_ms\":{full_ms:.2},\"tick_median_ms\":{m:.3},\"tick_p95_ms\":{p95:.3},\"tick_max_ms\":{mx:.3},\"tick_pixels_median\":{pxm:.0},\"tick_pixels_max\":{pxmax:.0},\"ticks\":600}}");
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
    let args: Vec<String> = std::env::args().collect();
    let has = |f: &str| args.iter().any(|a| a == f);
    let mode = if has("--kiosk") { WindowMode::Kiosk(Kiosk::default()) } else if has("--fullscreen") { WindowMode::Fullscreen } else { WindowMode::Normal };
    let (mut ui, ids, data) = monitor::build();
    if matches!(mode, WindowMode::Kiosk(_)) {
        // A kiosk shows no window buttons.
        for b in [ids.bar.min, ids.bar.max, ids.bar.close] {
            ui.set_visible(b, false);
        }
    }
    ui.add_shortcut("F11", ShortcutTarget::Action(ACTION_FULLSCREEN));
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let selftest = has("--selftest").then(Vec::new);
    let app = Monitor { ids, data, started: false, mode, selftest };
    let code = hyperpane::platform::run_mode(Options { title: "Hyperpane patient monitor".into(), width: 1366.0, height: 768.0, min_width: 900.0, min_height: 560.0, maximized: false }, mode, ui, bar, Box::new(app));
    std::process::exit(code);
}
