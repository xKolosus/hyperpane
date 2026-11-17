//! `hyperpane-bench`: opens the sample screen in a real window, measures it and writes one
//! JSON object per run (appended to `--out`, default `out/bench.jsonl`, and printed).
//!
//! Measured, in this order:
//! - **first frame**: process creation (`GetProcessTimes`) to the first frame `BitBlt`-ed and
//!   `GdiFlush`-ed, plus the start-up marks of `platform::run`;
//! - **memory** after 1.5 s idle: private bytes and working set; and private bytes at
//!   checkpoints (`mem_*_private_mb`: started, fonts parsed, tree built, first frame shown);
//! - **key to present**: `--keys` keys (default 60) typed into the quantity field, '7' and
//!   Backspace in turn, each posted to our own window (`PostMessageW`, never the OS input
//!   queue) and timed until the damaged rectangles of the resulting frame are presented;
//!   the line amount and the totals change on every key and are checked;
//! - **full repaints** offscreen (layout + every pixel): 1366×768 and 1920×1080 at 100 %,
//!   3840×2160 at 200 %;
//! - **chart**: the bar chart at 392×210 (first draw and warm) and stretched over 4K.
//!
//! Flags: `--lines N` (order lines, default 24), `--keys N`, `--out PATH`, `--label TEXT`
//! (free text stored with the run: the device, say), `--shot PATH` (a PNG of the screen),
//! `--still` (show the form and wait, measuring nothing: for `scripts/compare.ps1`, which
//! times first paint from outside and reads memory, then closes the window).
//! Every row records `load_pct` (other processes' CPU), `threads` (the pool's size),
//! `threads_peak` and `workers_spawned` (what the frames used and what that cost in
//! threads), and `refresh_hz`. `mem_*_heap_mb` is the heap alone at each checkpoint (a
//! counting allocator): what is left of `mem_*_private_mb` is stacks, DLL data and the DIB.
//! `window_repaint_*`: the window's own full repaint (recorded, banded as the thread policy
//! decides) at its size, against `repaint_1366x768` which draws directly on one thread.
#![windows_subsystem = "windows"]

/// Live heap bytes: every allocation counted, so a checkpoint says what the heap holds,
/// apart from the heap's own slack and what is not heap at all.
struct Counting;
static HEAP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        HEAP.fetch_add(l.size(), std::sync::atomic::Ordering::Relaxed);
        std::alloc::System.alloc(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        HEAP.fetch_sub(l.size(), std::sync::atomic::Ordering::Relaxed);
        std::alloc::System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        HEAP.fetch_add(new, std::sync::atomic::Ordering::Relaxed);
        HEAP.fetch_sub(l.size(), std::sync::atomic::Ordering::Relaxed);
        std::alloc::System.realloc(p, l, new)
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

fn heap_mb() -> f64 {
    HEAP.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1048576.0
}

#[path = "common/screen.rs"]
mod screen;

use hyperpane::canvas::{Color, Rect, Transform};
use hyperpane::chart;
use hyperpane::platform::{self, App, Ctx, FrameStats, Options};
use hyperpane::skia::{render_offscreen, SkiaCanvas};
use hyperpane::widgets::{Key, Ui, UiEvent};
use std::fmt::Write as _;
use std::io::Write as _;
use std::time::Instant;

const T_IDLE: usize = 100;
const T_KEY: usize = 101;

fn memory_mb() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    (c.PrivateUsage as f64 / 1048576.0, c.WorkingSetSize as f64 / 1048576.0)
}

fn since_process_start_ms() -> f64 {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let z = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
    let (mut created, mut exit, mut kernel, mut user, mut now) = (z, z, z, z, z);
    let ticks = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
    unsafe {
        GetProcessTimes(GetCurrentProcess(), &mut created, &mut exit, &mut kernel, &mut user);
        GetSystemTimeAsFileTime(&mut now);
    }
    (ticks(now) - ticks(created)) as f64 / 10_000.0
}

fn cpu_name() -> String {
    #[cfg(target_arch = "x86_64")]
    {
        use std::arch::x86_64::__cpuid;
        let mut bytes = Vec::new();
        for leaf in 0x8000_0002u32..=0x8000_0004 {
            let r = __cpuid(leaf);
            for v in [r.eax, r.ebx, r.ecx, r.edx] {
                bytes.extend_from_slice(&v.to_le_bytes());
            }
        }
        String::from_utf8_lossy(&bytes).trim_matches(char::from(0)).trim().to_string()
    }
    #[cfg(not(target_arch = "x86_64"))]
    String::from(std::env::consts::ARCH)
}

fn windows_build() -> String {
    use windows_sys::Win32::System::SystemInformation::OSVERSIONINFOW;
    // RtlGetVersion is not shimmed by the manifest, unlike GetVersionEx.
    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OSVERSIONINFOW) -> i32;
    }
    let mut v: OSVERSIONINFOW = unsafe { std::mem::zeroed() };
    v.dwOSVersionInfoSize = std::mem::size_of::<OSVERSIONINFOW>() as u32;
    unsafe { RtlGetVersion(&mut v) };
    format!("{}.{}.{}", v.dwMajorVersion, v.dwMinorVersion, v.dwBuildNumber)
}

/// A JSON object written by hand (no serde for one file).
#[derive(Default)]
struct Json(String);
impl Json {
    fn sep(&mut self) {
        self.0.push(if self.0.is_empty() { '{' } else { ',' });
    }
    fn num(&mut self, k: &str, v: f64) {
        self.sep();
        let _ = write!(self.0, "\"{k}\":{}", if v.is_finite() { format!("{:.3}", v).trim_end_matches('0').trim_end_matches('.').to_string() } else { "null".into() });
    }
    fn str(&mut self, k: &str, v: &str) {
        self.sep();
        let esc: String = v.chars().flat_map(|c| match c {
            '"' => vec!['\\', '"'],
            '\\' => vec!['\\', '\\'],
            c if (c as u32) < 0x20 => format!("\\u{:04x}", c as u32).chars().collect(),
            c => vec![c],
        }).collect();
        let _ = write!(self.0, "\"{k}\":\"{esc}\"");
    }
    /// Median, p95, max and count of a series of milliseconds.
    fn stats(&mut self, k: &str, v: &[f64]) {
        if v.is_empty() {
            self.num(&format!("{k}_n"), 0.0);
            return;
        }
        let mut s = v.to_vec();
        s.sort_by(|a, b| a.partial_cmp(b).unwrap());
        let at = |q: f64| s[((s.len() - 1) as f64 * q).round() as usize];
        self.num(&format!("{k}_median_ms"), at(0.5));
        self.num(&format!("{k}_p95_ms"), at(0.95));
        self.num(&format!("{k}_max_ms"), s[s.len() - 1]);
        self.num(&format!("{k}_n"), s.len() as f64);
    }
    fn finish(mut self) -> String {
        if self.0.is_empty() {
            self.0.push('{');
        }
        self.0.push('}');
        self.0
    }
}

fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s.get(s.len() / 2).copied().unwrap_or(f64::NAN)
}

struct Bench {
    ids: screen::Ids,
    data: Vec<screen::Line>,
    json: Json,
    keys_wanted: usize,
    keys_sent: usize,
    sent: Option<Instant>,
    key_ms: Vec<f64>,
    render_ms: Vec<f64>,
    pixels: Vec<f64>,
    followed: usize,
    last_total: String,
    first: bool,
    out: std::path::PathBuf,
    shot: Option<std::path::PathBuf>,
    /// Other processes' CPU since start, for the row (a busy PC skews every figure).
    load: screen::Load,
    /// `--still`: show the form and wait, for a start-up timer outside the process.
    still: bool,
}

impl Bench {
    fn finish(&mut self, ui: &mut Ui, ctx: &Ctx) {
        let j = &mut self.json;
        j.num("load_pct", self.load.other_pct());
        j.num("threads", hyperpane::pool::threads() as f64);
        j.num("threads_peak", hyperpane::pool::peak_threads() as f64);
        j.num("workers_spawned", hyperpane::pool::spawned() as f64);
        j.num("refresh_hz", platform::primary_refresh_hz() as f64);
        j.stats("key_to_present", &self.key_ms);
        j.stats("key_render", &self.render_ms);
        j.num("key_pixels_median", median(&self.pixels));
        j.num("keys", self.key_ms.len() as f64);
        j.num("keys_total_followed", self.followed as f64);

        for (w, h, scale, name, n) in [(1366u32, 768u32, 1.0f32, "repaint_1366x768", 21), (1920, 1080, 1.0, "repaint_1920x1080", 21), (3840, 2160, 2.0, "repaint_3840x2160_200pct", 9)] {
            let v: Vec<f64> = (0..n).map(|_| render_offscreen(ui, w, h, scale).0).collect();
            j.stats(name, &v[1..]);
        }
        // The window's own full repaint, as a resize or a theme change makes it: recorded
        // once and rasterised on the threads the policy picks for its cost.
        {
            let s = ctx.scale;
            let (w, h) = ((ui.size.0 * s).round() as u32, (ui.size.1 * s).round() as u32);
            let mut pm = tiny_skia::Pixmap::new(w.max(1), h.max(1)).unwrap();
            let v: Vec<f64> = (0..21)
                .map(|_| {
                    ui.damage_all();
                    let t = Instant::now();
                    hyperpane::skia::repaint_damage(ui, &mut pm, s);
                    t.elapsed().as_secs_f64() * 1000.0
                })
                .collect();
            j.stats("window_repaint", &v[1..]);
            j.num("window_repaint_px", (w * h) as f64);
            j.num("window_repaint_threads", hyperpane::pool::last_threads() as f64);
        }

        let data = screen::chart_data();
        let th = screen::theme();
        hyperpane::skia::clear_glyph_cache();
        let mut pm = tiny_skia::Pixmap::new(392, 210).unwrap();
        let mut v = Vec::new();
        for _ in 0..51 {
            let t = Instant::now();
            let mut c = SkiaCanvas::new(pm.as_mut(), Transform::IDENTITY, false);
            c.clear(Color::WHITE);
            chart::draw(&mut c, Rect::new(0.0, 0.0, 392.0, 210.0), &data, &th);
            v.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        j.num("chart_392x210_first_ms", v[0]);
        j.stats("chart_392x210", &v[1..]);
        let mut big = tiny_skia::Pixmap::new(3840, 2160).unwrap();
        let mut v = Vec::new();
        for _ in 0..9 {
            let t = Instant::now();
            let mut c = SkiaCanvas::new(big.as_mut(), Transform::scale(2.0, 2.0), false);
            c.clear(Color::WHITE);
            chart::draw(&mut c, Rect::new(0.0, 0.0, 1920.0, 1080.0), &data, &th);
            v.push(t.elapsed().as_secs_f64() * 1000.0);
        }
        j.stats("chart_3840x2160_200pct", &v[1..]);

        let (private, ws) = memory_mb();
        j.num("after_4k_private_mb", private);
        j.num("after_4k_working_set_mb", ws);

        if let Some(p) = &self.shot {
            let (_, pm) = render_offscreen(ui, 1366, 768, 1.0);
            if let Ok(file) = std::fs::File::create(p) {
                let mut enc = png::Encoder::new(std::io::BufWriter::new(file), pm.width(), pm.height());
                enc.set_color(png::ColorType::Rgba);
                enc.set_depth(png::BitDepth::Eight);
                if let Ok(mut w) = enc.write_header() {
                    let _ = w.write_image_data(pm.data());
                }
            }
        }
        let line = std::mem::take(&mut self.json).finish();
        if let Some(dir) = self.out.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&self.out) {
            let _ = writeln!(f, "{line}");
        }
        println!("{line}");
        ctx.close();
    }
}

impl App for Bench {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        screen::handle(ui, &self.ids, &mut self.data, ev);
    }

    fn timer(&mut self, ui: &mut Ui, id: usize, ctx: &Ctx) {
        match id {
            T_IDLE => {
                ctx.kill_timer(T_IDLE);
                let (private, ws) = memory_mb();
                self.json.num("idle_private_mb", private);
                self.json.num("idle_working_set_mb", ws);
                self.json.num("idle_heap_mb", heap_mb());
                self.json.num("idle_workers_live", hyperpane::pool::live() as f64);
                // Caret at the end of the quantity field.
                ui.focus(Some(self.ids.qty), false);
                ui.set_field_text(self.ids.qty, ui.field_text(self.ids.qty).to_string().as_str());
                ctx.set_timer(T_KEY, 30);
            }
            T_KEY => {
                if self.sent.is_some() {
                    return; // the last key is not on screen yet
                }
                if self.keys_sent >= self.keys_wanted {
                    ctx.kill_timer(T_KEY);
                    self.finish(ui, ctx);
                    return;
                }
                self.sent = Some(Instant::now());
                if self.keys_sent % 2 == 0 {
                    ctx.post_char('7');
                } else {
                    ctx.post_key(Key::Backspace);
                }
                self.keys_sent += 1;
            }
            _ => {}
        }
    }

    fn presented(&mut self, ui: &mut Ui, frame: &FrameStats, ctx: &Ctx) {
        if self.first {
            self.first = false;
            let ms = since_process_start_ms();
            self.json.num("first_frame_ms", ms);
            self.json.num("first_render_ms", frame.render_ms);
            self.json.num("mem_first_frame_private_mb", memory_mb().0);
            self.json.num("mem_first_frame_heap_mb", heap_mb());
            self.json.num("first_frame_threads", hyperpane::pool::last_threads() as f64);
            for (name, t) in platform::startup_marks() {
                self.json.num(&format!("run_{name}_ms"), t);
            }
            for (name, mb) in platform::startup_memory() {
                self.json.num(&format!("mem_run_{name}_private_mb"), mb);
            }
            if !self.still {
                ctx.set_timer(T_IDLE, 1500);
            }
        }
        let total = ui.nodes[self.ids.total].text().to_string();
        if let Some(t0) = self.sent.take() {
            self.key_ms.push((frame.presented_at - t0).as_secs_f64() * 1000.0);
            self.render_ms.push(frame.render_ms);
            self.pixels.push(frame.pixels as f64);
            if total != self.last_total {
                self.followed += 1;
            }
        }
        self.last_total = total;
    }
}

fn arg<T: std::str::FromStr>(args: &[String], name: &str) -> Option<T> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).and_then(|v| v.parse().ok())
}

fn main() {
    let main_ms = since_process_start_ms();
    let load = screen::Load::start();
    let args: Vec<String> = std::env::args().collect();
    let lines: usize = arg(&args, "--lines").unwrap_or(24);
    let keys: usize = arg(&args, "--keys").unwrap_or(60);
    let out: std::path::PathBuf = arg::<String>(&args, "--out").map(Into::into).unwrap_or_else(|| "out/bench.jsonl".into());
    let shot = arg::<String>(&args, "--shot").map(Into::into);

    let t = Instant::now();
    // Memory checkpoints, to see what each step costs: the process as started, the app's
    // fonts parsed, the widget tree built; the window and first frame, then idle, follow.
    let (mem_main, heap_main) = (memory_mb().0, heap_mb());
    screen::fonts();
    let (mem_fonts, heap_fonts) = (memory_mb().0, heap_mb());
    let (ui, ids, data) = screen::build(lines);
    let (mem_built, heap_built) = (memory_mb().0, heap_mb());
    let built_ms = t.elapsed().as_secs_f64() * 1000.0;

    let mut json = Json::default();
    json.str("bench", "hyperpane-bench 1");
    json.str("commit", env!("HYPERPANE_COMMIT"));
    json.str("label", &arg::<String>(&args, "--label").unwrap_or_default());
    json.str("cpu", &cpu_name());
    json.num("cores", std::thread::available_parallelism().map_or(0, |n| n.get()) as f64);
    json.str("windows", &windows_build());
    json.num("exe_mb", std::env::current_exe().and_then(std::fs::metadata).map_or(f64::NAN, |m| m.len() as f64 / 1048576.0));
    json.num("lines", lines as f64);
    json.num("main_ms", main_ms);
    json.num("tree_built_ms", built_ms);
    json.num("nodes", ui.nodes.len() as f64);
    json.num("mem_main_private_mb", mem_main);
    json.num("mem_fonts_private_mb", mem_fonts);
    json.num("mem_tree_private_mb", mem_built);
    json.num("mem_main_heap_mb", heap_main);
    json.num("mem_fonts_heap_mb", heap_fonts);
    json.num("mem_tree_heap_mb", heap_built);
    json.num("node_bytes", std::mem::size_of::<hyperpane::widgets::Node>() as f64);

    let bar = platform::TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Bench { ids, data, json, keys_wanted: keys, keys_sent: 0, sent: None, key_ms: Vec::new(), render_ms: Vec::new(), pixels: Vec::new(), followed: 0, last_total: String::new(), first: true, out, shot, load, still: args.iter().any(|a| a == "--still") };
    let code = platform::run(Options { title: "Hyperpane bench".into(), width: 1366.0, height: 768.0, min_width: 800.0, min_height: 500.0, maximized: false }, ui, bar, Box::new(app));
    std::process::exit(code);
}
