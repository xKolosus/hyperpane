//! `hyperpane-bench`: opens the sample screen in a real window, measures it and writes one
//! JSON object per run (appended to `--out`, default `out/bench.jsonl`, and printed).
//!
//! Measured, in this order:
//! - **first frame**: process creation (`GetProcessTimes`) to the first frame `BitBlt`-ed and
//!   `GdiFlush`-ed, plus the start-up marks of `platform::run`;
//! - **memory** after 1.5 s idle: private bytes and working set; and private bytes at
//!   checkpoints (`mem_*_private_mb`: started, fonts parsed, tree built, first frame shown);
//!   and again 1.5 s after the last key (`idle_caret_private_mb`: the quantity field
//!   focused, its caret blinking, which is how a form usually sits);
//! - **key to present**: `--keys` keys (default 60) typed into the quantity field, '7' and
//!   Backspace in turn, each posted to our own window (`PostMessageW`, never the OS input
//!   queue) and timed until the damaged rectangles of the resulting frame are presented;
//!   the line amount and the totals change on every key and are checked; `key_queue_*` is
//!   the part before the window read the key, `key_clock_ghz_*` the core's clock measured
//!   just before each key was posted (`clock_ghz`: the power plan's doing);
//! - **key after a pause**: `--pauses N` (default 10, 0 to skip) single keys, each after
//!   3 s with nothing typed (the caret blinking, the window trimmed, the raster threads
//!   gone): `key_after_pause_*` next to the keystroke figures above;
//! - **full repaints** offscreen (layout + every pixel): 1366×768 and 1920×1080 at 100 %,
//!   3840×2160 at 200 %;
//! - **chart**: the bar chart at 392×210 (first draw and warm) and stretched over 4K.
//!
//! Flags: `--lines N` (order lines, default 24), `--keys N`, `--pauses N`, `--out PATH`, `--label TEXT`
//! (free text stored with the run: the device, say), `--shot PATH` (a PNG of the screen),
//! `--still` (show the form and wait, measuring nothing: for `scripts/compare.ps1`, which
//! times first paint from outside and reads memory, then closes the window), `--heap`
//! (count the heap: see below), `--first` (the first frame's figures only, then close: many
//! runs a minute, for a rare slow first frame).
//! Every row records `load_pct` (other processes' CPU), `threads` (the pool's size),
//! `threads_peak` and `workers_spawned` (what the frames used and what that cost in
//! threads), and `refresh_hz`. With `--heap`, `mem_*_heap_mb` is the heap alone at each
//! checkpoint, counted from `main` on by the allocator below: what is left of
//! `mem_*_private_mb` is stacks, DLL data, the DIB and the heap's slack; `idle_heaps_*`
//! say how much of each (a walk of the heaps and the address space, `memory_map`). Counting is an
//! atomic add on every allocation, shared by every thread, so it is off unless asked for
//! and a `--heap` row's times are not for quoting (the row says `"heap_counted":1`).
//! `window_repaint_*`: the window's own full repaint (recorded, banded as the thread policy
//! decides) at its size, against `repaint_1366x768` which draws directly on one thread.
//! `first_record_ms`, `first_raster_ms`, `first_threads_drew` and `first_last_thread_in_ms`
//! split the first frame (`skia::last_banded_frame`): recording, rasterising, the threads
//! that drew and when the last of them started (workers are started by that frame).
#![windows_subsystem = "windows"]

/// Live heap bytes since `--heap` turned the count on (first thing in `main`): every
/// allocation counted, so a checkpoint says what the heap holds, apart from the heap's own
/// slack and what is not heap at all. Off (the default), an allocation pays one load of a
/// flag nobody writes and a predicted branch, and every call goes to the system allocator
/// under its own name (`alloc_zeroed` too).
struct Counting;
static COUNT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static HEAP: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
/// The most the counted heap has held since the tree was built (the window and the first
/// frame: their short-lived blocks), and the sizes of the blocks of 32 KB or more taken
/// since then (`HYPERPANE_MEMMAP=1` prints them: the buffers a frame takes from the heap).
static PEAK: std::sync::atomic::AtomicIsize = std::sync::atomic::AtomicIsize::new(0);
static BIG: [std::sync::atomic::AtomicUsize; 512] = [const { std::sync::atomic::AtomicUsize::new(0) }; 512];
static BIG_N: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
fn counted(size: usize, grown: isize) {
    use std::sync::atomic::Ordering::Relaxed;
    let now = HEAP.fetch_add(grown, Relaxed) + grown;
    PEAK.fetch_max(now, Relaxed);
    if size >= 32768 {
        let i = BIG_N.fetch_add(1, Relaxed);
        if i < BIG.len() {
            BIG[i].store(size, Relaxed);
        }
    }
}
unsafe impl std::alloc::GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: std::alloc::Layout) -> *mut u8 {
        if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
            counted(l.size(), l.size() as isize);
        }
        std::alloc::System.alloc(l)
    }
    // Passed on as it is: left to the trait's default (allocate, then clear) a 33 MB pixmap
    // is cleared by hand when the system would have handed out zero pages, which made the
    // 4K repaint row 1.2 ms slower (10.4 -> 11.6 ms) while this allocator was always on.
    unsafe fn alloc_zeroed(&self, l: std::alloc::Layout) -> *mut u8 {
        if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
            counted(l.size(), l.size() as isize);
        }
        std::alloc::System.alloc_zeroed(l)
    }
    unsafe fn dealloc(&self, p: *mut u8, l: std::alloc::Layout) {
        if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
            HEAP.fetch_sub(l.size() as isize, std::sync::atomic::Ordering::Relaxed);
        }
        std::alloc::System.dealloc(p, l)
    }
    unsafe fn realloc(&self, p: *mut u8, l: std::alloc::Layout, new: usize) -> *mut u8 {
        if COUNT.load(std::sync::atomic::Ordering::Relaxed) {
            counted(new, new as isize - l.size() as isize);
        }
        std::alloc::System.realloc(p, l, new)
    }
}
#[global_allocator]
static ALLOC: Counting = Counting;

/// The counted heap in MB; `None` without `--heap`.
fn heap_mb() -> Option<f64> {
    COUNT.load(std::sync::atomic::Ordering::Relaxed).then(|| HEAP.load(std::sync::atomic::Ordering::Relaxed) as f64 / 1048576.0)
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
const T_TYPED: usize = 102;
const T_PAUSE: usize = 103;

/// The calling core's clock now, in GHz: 40,000 dependent adds (one cycle each) timed with
/// the performance counter, about 10 µs at full speed. Windows' balanced power plan lets
/// a core idle down between keystrokes; this says at what speed the next frame starts.
fn clock_ghz() -> f64 {
    #[cfg(target_arch = "x86_64")]
    {
        let t = Instant::now();
        let mut x: u64 = 0;
        let mut n: u64 = 5000;
        // SAFETY: registers only; eight dependent adds per turn, so a turn is eight cycles.
        unsafe {
            std::arch::asm!(
                "2:",
                "add {x}, 1", "add {x}, 1", "add {x}, 1", "add {x}, 1",
                "add {x}, 1", "add {x}, 1", "add {x}, 1", "add {x}, 1",
                "dec {n}",
                "jnz 2b",
                x = inout(reg) x,
                n = inout(reg) n,
                options(nomem, nostack),
            );
        }
        std::hint::black_box((x, n));
        40_000.0 / (t.elapsed().as_nanos().max(1) as f64)
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        f64::NAN
    }
}

fn memory_mb() -> (f64, f64) {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    (c.PrivateUsage as f64 / 1048576.0, c.WorkingSetSize as f64 / 1048576.0)
}

/// Where the private bytes are, for `--heap`: what the process heaps have committed and how
/// much of that is live blocks (the rest is the heaps' slack: freed blocks not given back),
/// and the private committed memory outside the heaps (stacks, the DIB, DLL data written
/// to), from a walk of the heaps and of the address space. In MB.
/// `HYPERPANE_MEMMAP=1` also prints every private allocation over 64 KB on stderr.
struct MemoryMap {
    heap_committed: f64,
    heap_busy: f64,
    private_committed: f64,
}

fn memory_map() -> MemoryMap {
    use windows_sys::Win32::System::Memory::{GetProcessHeaps, HeapLock, HeapUnlock, HeapWalk, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, MEM_PRIVATE, PROCESS_HEAP_ENTRY};
    // winnt.h (windows-sys has them under a feature of 30,000 other constants).
    const PROCESS_HEAP_REGION: u32 = 1;
    const PROCESS_HEAP_ENTRY_BUSY: u32 = 4;
    const MB: f64 = 1048576.0;
    let print = std::env::var_os("HYPERPANE_MEMMAP").is_some();
    let mut heaps = [std::ptr::null_mut(); 64];
    let n = (unsafe { GetProcessHeaps(64, heaps.as_mut_ptr()) } as usize).min(64);
    let (mut committed, mut busy) = (0u64, 0u64);
    for (i, &h) in heaps[..n].iter().enumerate() {
        let (mut c, mut b, mut big) = (0u64, 0u64, 0u64);
        // Busy blocks by the megabyte of address space they sit in: (count, bytes, sizes).
        let mut by_mb: std::collections::BTreeMap<usize, (u32, u64, Vec<u32>)> = Default::default();
        unsafe {
            HeapLock(h);
            let mut e: PROCESS_HEAP_ENTRY = std::mem::zeroed();
            let mut region_end = 0usize;
            while HeapWalk(h, &mut e) != 0 {
                if e.wFlags & PROCESS_HEAP_REGION as u16 != 0 {
                    c += e.Anonymous.Region.dwCommittedSize as u64;
                    region_end = e.Anonymous.Region.lpLastBlock as usize;
                } else if e.wFlags & PROCESS_HEAP_ENTRY_BUSY as u16 != 0 {
                    b += e.cbData as u64 + e.cbOverhead as u64;
                    let slot = by_mb.entry(e.lpData as usize >> 20).or_default();
                    slot.0 += 1;
                    slot.1 += e.cbData as u64;
                    slot.2.push(e.cbData);
                    // A block past its region is one the heap took straight from the system.
                    if e.lpData as usize > region_end {
                        big += e.cbData as u64;
                    }
                }
            }
            HeapUnlock(h);
        }
        if print && i == 0 {
            for (mb, (n, bytes, sizes)) in &mut by_mb {
                sizes.sort_unstable_by(|a, b| b.cmp(a));
                let top: Vec<String> = sizes.iter().take(14).map(|s| s.to_string()).collect();
                let small = sizes.iter().filter(|s| **s < 1024).count();
                eprintln!("  at {:#x}00000: {n} busy blocks, {} KB; {small} under 1 KB; largest: {}", mb, *bytes / 1024, top.join(" "));
            }
        }
        if print {
            eprintln!("heap {i}: committed {:.3} MB, busy {:.3} MB, of it in blocks of their own {:.3} MB", c as f64 / MB, b as f64 / MB, big as f64 / MB);
        }
        committed += c + big;
        busy += b;
    }
    // Private committed pages, allocation by allocation.
    let mut total = 0u64;
    let mut allocs: Vec<(usize, u64, u64)> = Vec::new();
    let mut at = 0usize;
    unsafe {
        let mut m: MEMORY_BASIC_INFORMATION = std::mem::zeroed();
        while VirtualQuery(at as *const _, &mut m, std::mem::size_of::<MEMORY_BASIC_INFORMATION>()) != 0 {
            if m.State == MEM_COMMIT && m.Type == MEM_PRIVATE {
                total += m.RegionSize as u64;
                match allocs.last_mut() {
                    Some(a) if a.0 == m.AllocationBase as usize => a.1 += m.RegionSize as u64,
                    _ => allocs.push((m.AllocationBase as usize, m.RegionSize as u64, 0)),
                }
            }
            if let Some(a) = allocs.last_mut().filter(|a| a.0 == m.AllocationBase as usize) {
                a.2 += m.RegionSize as u64;
            }
            at = m.BaseAddress as usize + m.RegionSize;
        }
    }
    if print {
        eprintln!("private committed {:.3} MB in {} allocations; those over 64 KB (base, committed KB, reserved KB):", total as f64 / MB, allocs.len());
        for a in allocs.iter().filter(|a| a.1 >= 65536) {
            eprintln!("  {:#014x} {:>7} {:>7}", a.0, a.1 / 1024, a.2 / 1024);
        }
    }
    MemoryMap { heap_committed: committed as f64 / MB, heap_busy: busy as f64 / MB, private_committed: total as f64 / MB }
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
    /// A number when there is one (the heap figures: only with `--heap`).
    fn opt(&mut self, k: &str, v: Option<f64>) {
        if let Some(v) = v {
            self.num(k, v);
        }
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
    /// Per key: post to the window reading it, and the clock just before posting.
    queue_ms: Vec<f64>,
    clock: Vec<f64>,
    /// Keys after a pause: how many wanted, and their figures.
    pauses_wanted: usize,
    pausing: bool,
    pause_ms: Vec<f64>,
    pause_render_ms: Vec<f64>,
    pause_queue_ms: Vec<f64>,
    pause_clock: Vec<f64>,
    pause_workers_live: usize,
    /// `--first`: write the first frame's row and close.
    first_only: bool,
}

impl Bench {
    /// Posts the next key, '7' and Backspace in turn (the field's text comes back to what
    /// it was every other key), and starts its clock.
    fn post_key(&mut self, ctx: &Ctx) {
        self.sent = Some(Instant::now());
        if self.keys_sent.is_multiple_of(2) {
            ctx.post_char('7');
        } else {
            ctx.post_key(Key::Backspace);
        }
        self.keys_sent += 1;
    }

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
        j.stats("key_queue", &self.queue_ms);
        j.num("key_clock_ghz_median", median(&self.clock));
        j.num("key_clock_ghz_min", self.clock.iter().cloned().fold(f64::NAN, f64::min));
        if !self.pause_ms.is_empty() {
            j.stats("key_after_pause_to_present", &self.pause_ms);
            j.stats("key_after_pause_render", &self.pause_render_ms);
            j.stats("key_after_pause_queue", &self.pause_queue_ms);
            j.num("key_after_pause_clock_ghz_median", median(&self.pause_clock));
            j.num("key_after_pause_workers_live_max", self.pause_workers_live as f64);
        }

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
        self.write_row(ctx);
    }

    /// `--first`: the first frame's figures and the machine's, nothing else, at once (many
    /// runs in a minute, to catch a rare slow first frame).
    fn finish_first(&mut self, ctx: &Ctx) {
        let j = &mut self.json;
        j.num("load_pct", self.load.other_pct());
        j.num("threads", hyperpane::pool::threads() as f64);
        j.num("workers_spawned", hyperpane::pool::spawned() as f64);
        j.num("refresh_hz", platform::primary_refresh_hz() as f64);
        j.num("first_only", 1.0);
        self.write_row(ctx);
    }

    fn write_row(&mut self, ctx: &Ctx) {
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
                self.json.opt("idle_heap_mb", heap_mb());
                if heap_mb().is_some() {
                    let m = memory_map();
                    self.json.num("idle_heaps_committed_mb", m.heap_committed);
                    self.json.num("idle_heaps_busy_mb", m.heap_busy);
                    self.json.num("idle_private_outside_heaps_mb", m.private_committed - m.heap_committed);
                }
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
                    // Still again, but as a form usually sits: a field focused, its caret
                    // blinking (a small repaint twice a second).
                    ctx.kill_timer(T_KEY);
                    ctx.set_timer(T_TYPED, 1500);
                    return;
                }
                self.clock.push(clock_ghz());
                self.post_key(ctx);
            }
            T_TYPED => {
                ctx.kill_timer(T_TYPED);
                self.json.num("idle_caret_private_mb", memory_mb().0);
                if self.pauses_wanted > 0 {
                    ctx.set_timer(T_PAUSE, 3000);
                } else {
                    self.finish(ui, ctx);
                }
            }
            T_PAUSE => {
                ctx.kill_timer(T_PAUSE);
                if self.pause_ms.len() >= self.pauses_wanted {
                    self.finish(ui, ctx);
                    return;
                }
                self.pause_workers_live = self.pause_workers_live.max(hyperpane::pool::live());
                self.pause_clock.push(clock_ghz());
                self.pausing = true;
                self.post_key(ctx);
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
            self.json.opt("mem_first_frame_heap_mb", heap_mb());
            if heap_mb().is_some() {
                use std::sync::atomic::Ordering::Relaxed;
                self.json.num("mem_first_frame_heap_peak_mb", PEAK.load(Relaxed) as f64 / 1048576.0);
                if std::env::var_os("HYPERPANE_MEMMAP").is_some() {
                    let n = BIG_N.load(Relaxed);
                    let sizes: Vec<String> = BIG[..n.min(BIG.len())].iter().map(|s| (s.load(Relaxed) / 1024).to_string()).collect();
                    eprintln!("{n} blocks of 32 KB or more from the tree to the first frame (KB): {}", sizes.join(" "));
                }
            }
            self.json.num("first_frame_threads", hyperpane::pool::last_threads() as f64);
            let b = hyperpane::skia::last_banded_frame();
            self.json.num("first_record_ms", b.record_ms as f64);
            self.json.num("first_raster_ms", b.raster_ms as f64);
            self.json.num("first_threads_drew", b.threads_drew as f64);
            self.json.num("first_last_thread_in_ms", b.last_thread_in_ms as f64);
            for (name, t) in platform::startup_marks() {
                self.json.num(&format!("run_{name}_ms"), t);
            }
            for (name, mb) in platform::startup_memory() {
                self.json.num(&format!("mem_run_{name}_private_mb"), mb);
            }
            if self.first_only {
                self.finish_first(ctx);
                return;
            }
            if !self.still {
                ctx.set_timer(T_IDLE, 1500);
            }
        }
        let total = ui.nodes[self.ids.total].text().to_string();
        if let Some(t0) = self.sent.take() {
            let ms = (frame.presented_at - t0).as_secs_f64() * 1000.0;
            let queue = frame.input_at.map_or(f64::NAN, |i| i.saturating_duration_since(t0).as_secs_f64() * 1000.0);
            if std::mem::take(&mut self.pausing) {
                self.pause_ms.push(ms);
                self.pause_render_ms.push(frame.render_ms);
                self.pause_queue_ms.push(queue);
                // The next pause, or (all done) the rest of the run at once.
                ctx.set_timer(T_PAUSE, if self.pause_ms.len() >= self.pauses_wanted { 1 } else { 3000 });
            } else {
                self.key_ms.push(ms);
                self.render_ms.push(frame.render_ms);
                self.queue_ms.push(queue);
                self.pixels.push(frame.pixels as f64);
                if total != self.last_total {
                    self.followed += 1;
                }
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
    // `--heap`: before anything else allocates much (the arguments are read without a
    // collection first), so the count starts at about what `main` starts with.
    let heap = std::env::args_os().any(|a| a == "--heap");
    COUNT.store(heap, std::sync::atomic::Ordering::Relaxed);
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
    PEAK.store(HEAP.load(std::sync::atomic::Ordering::Relaxed), std::sync::atomic::Ordering::Relaxed);
    BIG_N.store(0, std::sync::atomic::Ordering::Relaxed);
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
    json.opt("mem_main_heap_mb", heap_main);
    json.opt("mem_fonts_heap_mb", heap_fonts);
    json.opt("mem_tree_heap_mb", heap_built);
    if heap {
        json.num("heap_counted", 1.0);
    }
    json.num("node_bytes", std::mem::size_of::<hyperpane::widgets::Node>() as f64);

    let bar = platform::TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Bench { ids, data, json, keys_wanted: keys, keys_sent: 0, sent: None, key_ms: Vec::new(), render_ms: Vec::new(), pixels: Vec::new(), followed: 0, last_total: String::new(), first: true, out, shot, load, still: args.iter().any(|a| a == "--still"), queue_ms: Vec::new(), clock: Vec::new(), pauses_wanted: arg(&args, "--pauses").unwrap_or(10), pausing: false, pause_ms: Vec::new(), pause_render_ms: Vec::new(), pause_queue_ms: Vec::new(), pause_clock: Vec::new(), pause_workers_live: 0, first_only: args.iter().any(|a| a == "--first") };
    let code = platform::run(Options { title: "Hyperpane bench".into(), width: 1366.0, height: 768.0, min_width: 800.0, min_height: 500.0, maximized: false }, ui, bar, Box::new(app));
    std::process::exit(code);
}
