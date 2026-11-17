//! `hyperpane-text-costs`: what font fallback costs, in a fresh process (the system fonts
//! are mapped once per process, on first need). Draws seven lines in seven scripts (the
//! fallback test's picture) offscreen: the first time, with fonts found, mapped and glyphs
//! rasterised, then again warm; and the private memory it added. Appends a JSON line to
//! `out/text-costs.jsonl`. Run it several times (scripts/bench.ps1 style) and take medians.

#[path = "common/screen.rs"]
mod screen;

use hyperpane::skia::render_offscreen;
use hyperpane::widgets::{Label, Len, Style, Ui};
use std::io::Write as _;
use std::time::Instant;

fn private_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    c.PrivateUsage as f64 / 1048576.0
}

const LINES: [&str; 7] = ["Japanese  東京の工事現場 · 見積書", "Chinese  厨房瓷砖 · 发票", "Korean  주방 타일 · 견적서", "Greek  Ωμέγα · Αθήνα", "Cyrillic  Москва · счёт", "Hindi  नमस्ते · चालान", "Symbols  ⚠ ✓ ★ → ← ↑ ↓ ☎ ✉ ⌘ ∑ ≈ ≠ ∞"];

/// Builds and draws the lines; returns the milliseconds for shaping, layout and drawing.
fn draw(lines: &[&str]) -> f64 {
    let f = screen::fonts();
    let t = Instant::now();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(16.0).gap(8.0));
    for line in lines {
        ui.text(col, Label::new(line, f.sans, 16.0, screen::INK), Style::new());
    }
    ui.size = (560.0, 340.0);
    ui.layout();
    let _ = render_offscreen(&mut ui, 560, 340, 1.0);
    t.elapsed().as_secs_f64() * 1000.0
}

fn main() {
    // The app's own fonts and Latin text first, so the figures below are fallback only.
    let latin: Vec<&str> = LINES.iter().map(|l| l.split("  ").next().unwrap()).collect();
    let latin_ms = draw(&latin);
    let before = private_mb();
    let first_ms = draw(&LINES);
    let after = private_mb();
    let warm: Vec<f64> = (0..9).map(|_| draw(&LINES)).collect();
    let mut w = warm.clone();
    w.sort_by(f64::total_cmp);
    let line = format!(
        "{{\"bench\":\"hyperpane-text-costs 1\",\"commit\":\"{}\",\"latin_first_ms\":{latin_ms:.2},\"fallback_first_ms\":{first_ms:.2},\"fallback_warm_median_ms\":{:.2},\"fallback_private_mb\":{:.2},\"scripts\":{}}}",
        env!("HYPERPANE_COMMIT"),
        w[w.len() / 2],
        after - before,
        LINES.len()
    );
    let _ = std::fs::create_dir_all("out");
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open("out/text-costs.jsonl") {
        let _ = writeln!(f, "{line}");
    }
    println!("{line}");
}
