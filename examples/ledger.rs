//! `hyperpane-ledger`: up to a million invoices in a virtual list.
//!
//! `--rows N` (default 100000), `--dark`. `--bench` runs headless (no window) and appends
//! one JSON line to `out/ledger.jsonl`: building the screen, nodes, memory, a full repaint,
//! scrolling (wheel steps and Page Down: layout + repainting the damage), jumping to the
//! end, filtering and sorting; then the memory once left alone (`idle_private_mb`: the
//! raster threads gone, `idle_after_ms` later, and the idle trimming a window does); a wheel
//! step after a pause, `--pauses N` times (default 10, 0 to skip: 3 s still and the raster
//! threads gone, `wheel_after_pause_*`, with when its last thread came in against a warm
//! step's, `wheel_last_thread_in_median_ms`); and,
//! like every bench row, the machine's other load, the raster threads and the display's
//! refresh rate.
#![windows_subsystem = "windows"]

#[path = "common/ledger.rs"]
mod ledger;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, Options, TitleBar};
use hyperpane::skia::render_offscreen;
use hyperpane::widgets::{Key, Mods, Ui, UiEvent};
use std::cell::RefCell;
use std::io::Write as _;
use std::rc::Rc;
use std::time::Instant;

struct Ledger {
    ids: ledger::Ids,
    data: Rc<RefCell<ledger::Data>>,
}

impl App for Ledger {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        ledger::handle(ui, &self.ids, &self.data, ev);
    }
}

fn private_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    c.PrivateUsage as f64 / 1048576.0
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    v[v.len() / 2]
}

struct NoClip;
impl hyperpane::widgets::Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

/// Layout, then paint only the damage into `pm`, as the window does. Milliseconds.
fn frame(ui: &mut Ui, pm: &mut tiny_skia::Pixmap) -> f64 {
    let t = Instant::now();
    hyperpane::skia::repaint_damage(ui, pm, 1.0);
    t.elapsed().as_secs_f64() * 1000.0
}

fn bench(n: u32, pauses: usize) {
    let load = screen::Load::start();
    let mem0 = private_mb();
    let t = Instant::now();
    let (mut ui, ids, data) = ledger::build(n, &screen::LIGHT);
    let build_ms = t.elapsed().as_secs_f64() * 1000.0;
    ui.size = (1366.0, 768.0);
    let (full_ms, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    let r = ui.nodes[ids.list].rect;
    let mut wheel_in = Vec::new();
    let wheel: Vec<f64> = (0..60).map(|_| {
        ui.wheel(r.x + 50.0, r.y + 50.0, -1.0);
        let ms = frame(&mut ui, &mut pm);
        wheel_in.push(hyperpane::skia::last_banded_frame().last_thread_in_ms as f64);
        ms
    }).collect();
    ui.focus(Some(ids.list), true);
    let pages: Vec<f64> = (0..30).map(|_| {
        for e in ui.key(Key::PageDown, Mods::NONE, &mut NoClip) {
            ledger::handle(&mut ui, &ids, &data, e);
        }
        frame(&mut ui, &mut pm)
    }).collect();
    let t = Instant::now();
    for e in ui.key(Key::End, Mods::NONE, &mut NoClip) {
        ledger::handle(&mut ui, &ids, &data, e);
    }
    frame(&mut ui, &mut pm);
    let end_ms = t.elapsed().as_secs_f64() * 1000.0;
    let nodes = ui.live_nodes();
    let mem_scrolled = private_mb();
    // Filter as you type ("wood": one client), then sort by amount.
    ui.focus(Some(ids.search), false);
    let mut filter_ms = Vec::new();
    for ch in ["w", "o", "o", "d"] {
        let t = Instant::now();
        for e in ui.insert_text(ch) {
            ledger::handle(&mut ui, &ids, &data, e);
        }
        frame(&mut ui, &mut pm);
        filter_ms.push(t.elapsed().as_secs_f64() * 1000.0);
    }
    let shown = data.borrow().order.len();
    ui.set_field_text(ids.search, "");
    ledger::handle(&mut ui, &ids, &data, UiEvent::Changed(ids.search));
    ui.set_choice_selected(ids.sort, 2);
    let t = Instant::now();
    ledger::handle(&mut ui, &ids, &data, UiEvent::Changed(ids.sort));
    frame(&mut ui, &mut pm);
    let sort_ms = t.elapsed().as_secs_f64() * 1000.0;
    // Left alone, as a window is once its last frame is a second old: the raster threads
    // trim and then exit (the longer they drew, the later), and the window's thread gives
    // back the node list's spare room, its buffers and the heap's slack. The pixmap stays:
    // it stands for the window's back buffer.
    let t = Instant::now();
    while hyperpane::pool::live() > 0 && t.elapsed().as_secs() < 15 {
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let idle_after_ms = t.elapsed().as_secs_f64() * 1000.0;
    ui.shrink();
    hyperpane::skia::trim_caller_thread();
    let mem_idle = private_mb();
    // A wheel step after a pause, `pauses` times: 3 s still and the raster threads gone
    // (as after the user reads a page), so the step starts its workers afresh.
    let (mut paused, mut paused_in, mut paused_drew) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..pauses {
        let t = Instant::now();
        while (t.elapsed().as_secs_f64() < 3.0 || hyperpane::pool::live() > 0) && t.elapsed().as_secs() < 15 {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        ui.wheel(r.x + 50.0, r.y + 50.0, -1.0);
        paused.push(frame(&mut ui, &mut pm));
        let b = hyperpane::skia::last_banded_frame();
        paused_in.push(b.last_thread_in_ms as f64);
        paused_drew.push(b.threads_drew as f64);
    }
    let pause_fields = if paused.is_empty() {
        String::new()
    } else {
        format!(
            "\"wheel_after_pause_median_ms\":{:.3},\"wheel_after_pause_max_ms\":{:.3},\"wheel_after_pause_n\":{},\"wheel_after_pause_last_thread_in_median_ms\":{:.3},\"wheel_after_pause_threads_drew_median\":{},\"wheel_last_thread_in_median_ms\":{:.3},",
            median(paused.clone()),
            paused.iter().cloned().fold(0.0, f64::max),
            paused.len(),
            median(paused_in),
            median(paused_drew),
            median(wheel_in)
        )
    };
    let commit = env!("HYPERPANE_COMMIT");
    let line = format!(
        "{{\"bench\":\"hyperpane-ledger 1\",\"commit\":\"{commit}\",\"rows\":{n},\"build_ms\":{build_ms:.2},\"nodes\":{nodes},\"private_mb_after_build\":{:.1},\"private_mb_grown\":{:.1},\"full_repaint_ms\":{full_ms:.2},\"wheel_frame_median_ms\":{:.3},\"wheel_frame_max_ms\":{:.3},\"page_down_frame_median_ms\":{:.3},\"end_jump_ms\":{end_ms:.2},\"filter_keystroke_median_ms\":{:.2},\"filter_shown\":{shown},\"sort_by_amount_ms\":{sort_ms:.1},\"idle_private_mb\":{mem_idle:.2},\"idle_after_ms\":{idle_after_ms:.0},\"threads_peak\":{},\"workers_spawned\":{},{pause_fields}{}}}",
        mem_scrolled, mem_scrolled - mem0, median(wheel.clone()), wheel.iter().cloned().fold(0.0, f64::max), median(pages), median(filter_ms), hyperpane::pool::peak_threads(), hyperpane::pool::spawned(), load.fields()
    );
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/ledger.jsonl") {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let n: u32 = args.iter().position(|a| a == "--rows").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(100_000);
    if args.iter().any(|a| a == "--bench") {
        let pauses = args.iter().position(|a| a == "--pauses").and_then(|i| args.get(i + 1)).and_then(|s| s.parse().ok()).unwrap_or(10);
        bench(n, pauses);
        return;
    }
    let dark = args.iter().any(|a| a == "--dark");
    let (ui, ids, data) = ledger::build(n, if dark { &screen::DARK } else { &screen::LIGHT });
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let code = hyperpane::platform::run(Options { title: "Hyperpane ledger".into(), width: 1366.0, height: 768.0, min_width: 800.0, min_height: 500.0, maximized: false }, ui, bar, Box::new(Ledger { ids, data }));
    std::process::exit(code);
}
