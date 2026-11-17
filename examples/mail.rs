//! `hyperpane-mail`: the mail sample in a window. `--dark` for the dark palette. `--bench`
//! runs headless and appends a row to `out/mail.jsonl`: the tree's nodes, what building it
//! cost in time and private memory, a full repaint drawn directly and the window's own
//! (recorded, on the threads the policy picks).
#![windows_subsystem = "windows"]

#[path = "common/mail.rs"]
mod mail;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, Options, TitleBar};
use hyperpane::widgets::{Ui, UiEvent};

struct Mail {
    ids: mail::Ids,
}

impl App for Mail {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        mail::handle(ui, &self.ids, ev);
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

fn bench() {
    use std::io::Write as _;
    use std::time::Instant;
    let load = screen::Load::start();
    screen::fonts();
    let mem_fonts = private_mb();
    let t = Instant::now();
    let (mut ui, _ids) = mail::build(&screen::LIGHT);
    let build_ms = t.elapsed().as_secs_f64() * 1000.0;
    let mem_tree = private_mb();
    let nodes = ui.live_nodes();
    ui.size = (1366.0, 768.0);
    let full: Vec<f64> = (0..11).map(|_| hyperpane::skia::render_offscreen(&mut ui, 1366, 768, 1.0).0).collect();
    let (_, mut pm) = hyperpane::skia::render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    let window: Vec<f64> = (0..21)
        .map(|_| {
            ui.damage_all();
            let t = Instant::now();
            hyperpane::skia::repaint_damage(&mut ui, &mut pm, 1.0);
            t.elapsed().as_secs_f64() * 1000.0
        })
        .collect();
    let line = format!(
        "{{\"bench\":\"hyperpane-mail 1\",\"commit\":\"{}\",\"nodes\":{nodes},\"node_bytes\":{},\"build_ms\":{build_ms:.2},\"private_mb_after_fonts\":{mem_fonts:.3},\"private_mb_after_build\":{mem_tree:.3},\"tree_private_mb\":{:.3},\"full_repaint_median_ms\":{:.2},\"window_repaint_median_ms\":{:.2},\"window_repaint_threads\":{},{}}}",
        env!("HYPERPANE_COMMIT"),
        std::mem::size_of::<hyperpane::widgets::Node>(),
        mem_tree - mem_fonts,
        median(full[1..].to_vec()),
        median(window[1..].to_vec()),
        hyperpane::pool::last_threads(),
        load.fields()
    );
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/mail.jsonl") {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}

fn main() {
    if std::env::args().any(|a| a == "--bench") {
        bench();
        return;
    }
    let dark = std::env::args().any(|a| a == "--dark");
    let (ui, ids) = mail::build(if dark { &screen::DARK } else { &screen::LIGHT });
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let code = hyperpane::platform::run(Options { title: "Hyperpane mail".into(), width: 1366.0, height: 768.0, min_width: 900.0, min_height: 540.0, maximized: false }, ui, bar, Box::new(Mail { ids }));
    std::process::exit(code);
}
