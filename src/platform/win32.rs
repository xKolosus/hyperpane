//! The Win32 backend of the platform layer: plain Win32 through `windows-sys`, no frame, our own title bar.
//!
//! - Frameless: `WM_NCCALCSIZE` makes the whole window client area; `WM_NCHITTEST` answers
//!   caption, resize edges and `HTMAXBUTTON` (Snap Layouts on Windows 11), the same rules
//!   as `invoiceapp-app/src/app/titlebar.rs`; `DwmExtendFrameIntoClientArea` keeps the shadow.
//! - Drawing: the back buffer is a 32-bit DIB section that tiny-skia draws into (BGRA).
//!   Input changes the widget tree, the damaged rectangles are re-rendered right away, and
//!   `WM_PAINT` only copies them to the screen with `BitBlt`.
//! - Per-monitor DPI v2; text input through WM_CHAR (dead keys arrive composed) and IMM.

use super::{App, FrameStats, Insets, Kiosk, Options, SystemSettings, TitleBar, WindowMode};

#[cfg(feature = "access")]
#[path = "win32_access.rs"]
mod access;
#[cfg(feature = "gpu")]
#[path = "win32_gpu.rs"]
pub mod gpu_layers;

use crate::skia::clear_glyph_cache;
use crate::widgets::{Clipboard, Cursor, Icon, Key, Mods, Ui, UiEvent};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Dwm::{DwmExtendFrameIntoClientArea, DwmFlush, DwmGetCompositionTimingInfo, DWM_TIMING_INFO};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Memory::*;
use windows_sys::Win32::System::Power::*;
use windows_sys::Win32::UI::Controls::MARGINS;
use windows_sys::Win32::UI::HiDpi::*;
use windows_sys::Win32::UI::Input::Ime::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;

pub struct Ctx {
    hwnd: HWND,
    pub scale: f32,
    budget_ms: f32,
}

impl Ctx {
    /// The frame budget in milliseconds: one refresh of the display the window is on (16.7
    /// at 60 Hz, 6.9 at 144 Hz), as the layer policy and the frame clock use it.
    pub fn frame_budget_ms(&self) -> f32 {
        self.budget_ms
    }
    /// The display's refresh rate in Hz.
    pub fn refresh_hz(&self) -> f32 {
        1000.0 / self.budget_ms
    }

    /// What the GPU layers did (feature `gpu`): the device, each layer, presents.
    #[cfg(feature = "gpu")]
    pub fn gpu_stats(&self) -> gpu_layers::GpuStats {
        gpu_layers::STATS.with(|s| s.borrow().clone())
    }

    /// Simulates the driver losing the GPU device (self-tests): every layer drops to the CPU
    /// at once and one new device is tried after 2 s.
    #[cfg(feature = "gpu")]
    pub fn gpu_simulate_loss(&self) {
        unsafe { PostMessageW(self.hwnd, WM_HP_GPU_LOSS, 0, 0) };
    }

    /// Changes the title bar's height (logical pixels) for dragging and Snap Layouts, after
    /// the app made its bar taller or shorter.
    pub fn set_title_bar_height(&self, h: f32) {
        unsafe { PostMessageW(self.hwnd, WM_HP_BAR, (h.max(0.0) * 100.0) as usize, 0) };
    }

    /// Resizes the window's client area to `w`×`h` logical pixels (an installer's size, a
    /// layout that needs room), keeping its position.
    pub fn set_size(&self, w: f32, h: f32) {
        unsafe { PostMessageW(self.hwnd, WM_HP_SIZE, (w.max(1.0) * 100.0) as usize, (h.max(1.0) * 100.0) as isize) };
    }

    /// The system's accessibility settings now (contrast, text size, animations).
    pub fn system(&self) -> SystemSettings {
        system_settings()
    }

    /// The parts of the window the system draws over: none on Windows, a phone has some.
    pub fn insets(&self) -> Insets {
        Insets::default()
    }

    /// App timers use ids from 100.
    pub fn set_timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(self.hwnd, id, ms, None) };
    }
    pub fn kill_timer(&self, id: usize) {
        unsafe { KillTimer(self.hwnd, id) };
    }
    /// Queues a typed character, as the keyboard would after `TranslateMessage`.
    pub fn post_char(&self, ch: char) {
        unsafe { PostMessageW(self.hwnd, WM_CHAR, ch as usize, 1) };
    }
    /// Queues a key press, as the keyboard would (the real Ctrl and Shift state applies).
    pub fn post_key(&self, key: Key) {
        unsafe { PostMessageW(self.hwnd, WM_KEYDOWN, vk_of(key) as usize, 1) };
    }
    /// Queues a key press with the given modifiers, whatever the real keyboard holds: for
    /// scripted runs and benchmarks that press Ctrl or Shift combinations on their own
    /// window, never through the system's input queue.
    pub fn post_key_with(&self, key: Key, mods: Mods) {
        let m = mods.shift as isize | (mods.ctrl as isize) << 1 | (mods.alt as isize) << 2;
        unsafe { PostMessageW(self.hwnd, WM_HP_KEY, vk_of(key) as usize, m) };
    }
    /// Queues typed text (each character as `WM_CHAR`).
    pub fn post_text(&self, s: &str) {
        for u in s.encode_utf16() {
            unsafe { PostMessageW(self.hwnd, WM_CHAR, u as usize, 1) };
        }
    }
    /// Starts or stops the frame clock: while on, `App::frame` runs once per display refresh
    /// (paced by the compositor with `DwmFlush`, not a timer: `SetTimer` fires on the 15.6 ms
    /// system tick). The window is idle again when it is off.
    pub fn animate(&self, on: bool) {
        ANIMATE.with(|a| a.set(on));
        unsafe { PostMessageW(self.hwnd, WM_NULL, 0, 0) };
    }

    /// Closes the window, in every mode (a kiosk ignores only the user's attempts).
    pub fn close(&self) {
        unsafe { PostMessageW(self.hwnd, WM_HP_CLOSE, 0, 0) };
    }
    /// Switches between a normal window, fullscreen and kiosk (applied right after the
    /// current event).
    pub fn set_mode(&self, mode: WindowMode) {
        let (w, l) = match mode {
            WindowMode::Normal => (0, 0),
            WindowMode::Fullscreen => (1, 0),
            WindowMode::Kiosk(k) => (2, k.allow_close as isize | (k.keep_awake as isize) << 1),
        };
        unsafe { PostMessageW(self.hwnd, WM_HP_MODE, w, l) };
    }
    /// The window's handle, for the app's own Windows calls (dialogs, the shell).
    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }
}

/// Seconds on the clock a finger's path is timed with.
fn clock_s() -> f64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_secs_f64()
}

/// A key posted with explicit modifiers (`Ctx::post_key_with`).
const WM_HP_KEY: u32 = WM_APP + 0x48;
/// The app closes its window (`Ctx::close`), which a kiosk allows.
const WM_HP_CLOSE: u32 = WM_APP + 0x49;
/// `Ctx::set_mode`: wParam 0 normal, 1 fullscreen, 2 kiosk; lParam the kiosk's flags.
const WM_HP_MODE: u32 = WM_APP + 0x4A;
/// `Ctx::set_title_bar_height`: wParam is the height × 100.
const WM_HP_BAR: u32 = WM_APP + 0x4C;
/// `Ctx::set_size`: wParam and lParam are the client width and height × 100 (logical).
const WM_HP_SIZE: u32 = WM_APP + 0x4D;
/// `Ctx::gpu_simulate_loss`.
#[cfg(feature = "gpu")]
const WM_HP_GPU_LOSS: u32 = WM_APP + 0x4E;

/// The punctuation keys (`Key::Punct`) and what each types unshifted on a US layout.
const PUNCT: [(u16, char); 11] = [
    (VK_OEM_PERIOD, '.'),
    (VK_OEM_COMMA, ','),
    (VK_OEM_MINUS, '-'),
    (VK_OEM_PLUS, '='),
    (VK_OEM_1, ';'),
    (VK_OEM_2, '/'),
    (VK_OEM_3, '`'),
    (VK_OEM_4, '['),
    (VK_OEM_5, '\\'),
    (VK_OEM_6, ']'),
    (VK_OEM_7, '\''),
];

fn vk_of(key: Key) -> u16 {
    {
        match key {
            Key::Left => VK_LEFT,
            Key::Right => VK_RIGHT,
            Key::Up => VK_UP,
            Key::Down => VK_DOWN,
            Key::Home => VK_HOME,
            Key::End => VK_END,
            Key::PageUp => VK_PRIOR,
            Key::PageDown => VK_NEXT,
            Key::Backspace => VK_BACK,
            Key::Delete => VK_DELETE,
            Key::Tab => VK_TAB,
            Key::Enter => VK_RETURN,
            Key::Escape => VK_ESCAPE,
            Key::Space => VK_SPACE,
            Key::Insert => VK_INSERT,
            Key::Menu => VK_APPS,
            Key::F4 => VK_F4,
            Key::Letter(c) => c.to_ascii_uppercase() as u16,
            Key::Digit(d) => 0x30 + d as u16,
            Key::A => 0x41,
            Key::C => 0x43,
            Key::V => 0x56,
            Key::X => 0x58,
            Key::Y => 0x59,
            Key::Z => 0x5A,
            Key::F(n) => VK_F1 + (n.clamp(1, 24) as u16 - 1),
            Key::Punct(c) => PUNCT.iter().find(|p| p.1 == c).map_or(0, |p| p.0),
        }
    }
}

struct Win {
    hwnd: HWND,
    ui: Ui,
    app: Box<dyn App>,
    bar: TitleBar,
    scale: f32,
    /// One refresh of the window's display, in milliseconds (`display_refresh_hz`).
    budget_ms: f32,
    /// The monitor the budget was read for.
    monitor: HMONITOR,
    min_size: (f32, f32),
    mem_dc: HDC,
    dib: HBITMAP,
    bits: *mut u8,
    w: i32,
    h: i32,
    scratch: Vec<u8>,
    /// When the last frame was drawn, and whether the `TRIM` timer is running: it is set
    /// once and looks at this when it fires, so a frame costs it no system call.
    drawn_at: Instant,
    trim_armed: bool,
    input_at: Option<Instant>,
    render_ms: f64,
    rects: usize,
    pixels: u64,
    surrogate: u16,
    ime_on: bool,
    tracking: bool,
    cursor: Cursor,
    /// An Alt shortcut was handled: drop the WM_SYSCHAR that follows (it would beep).
    ate_syskey: bool,
    mode: WindowMode,
    /// The modifiers last reported to `App::modifiers`.
    mods: Mods,
    /// A key was taken (by the app, or Space by a button-like control): drop the WM_CHAR
    /// TranslateMessage makes of it, which would type a stray space.
    eat_char: bool,
    /// Where the window was before fullscreen or kiosk, to go back to.
    saved: Option<WINDOWPLACEMENT>,
    /// The system's accessibility settings last applied (contrast, text size, animations).
    system: SystemSettings,
    /// GPU layers for the paint nodes the policy promotes (feature `gpu`).
    #[cfg(feature = "gpu")]
    gpu: Option<gpu_layers::GpuLayers>,
    /// Screen readers: the UI Automation provider (inactive until one asks).
    #[cfg(feature = "access")]
    access: Option<access::Access>,
}

const BLINK: usize = 1;
/// Running while frames come: when it finds the last one `pool::IDLE_TRIM` old the app has
/// sat still, so the window thread
/// frees its scratch and band buffers and compacts the heap, as idle workers do.
const TRIM: usize = 2;
/// A frame repainting fewer device pixels than this neither starts nor puts off the idle
/// trimming: a blinking caret or a hover highlight grows no buffer worth freeing (64 KB of
/// scratch at most), and counted as activity it kept an app with a text field focused from
/// ever being found still.
const TRIM_MIN_PX: u64 = 16_384;

thread_local! {
    /// Animating: the loop runs a frame per display refresh instead of waiting for messages.
    static ANIMATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

thread_local! {
    static MARKS: std::cell::RefCell<Vec<(&'static str, f64)>> = const { std::cell::RefCell::new(Vec::new()) };
    static MEMORY_MARKS: std::cell::RefCell<Vec<(&'static str, f64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Milliseconds from `run` to each start-up step (class, window, dwm, first_render,
/// shown, presented), for start-up profiling.
pub fn startup_marks() -> Vec<(&'static str, f64)> {
    MARKS.with(|m| m.borrow().clone())
}

/// The process's private bytes, in MB, at the same start-up steps as [`startup_marks`]
/// plus `dib` (the window's back buffer just made): what each step costs in memory.
pub fn startup_memory() -> Vec<(&'static str, f64)> {
    MEMORY_MARKS.with(|m| m.borrow().clone())
}

/// Private bytes (the commit charge this process alone holds), in MB.
fn private_mb() -> f64 {
    use windows_sys::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS, PROCESS_MEMORY_COUNTERS_EX};
    use windows_sys::Win32::System::Threading::GetCurrentProcess;
    let mut c: PROCESS_MEMORY_COUNTERS_EX = unsafe { std::mem::zeroed() };
    c.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS_EX>() as u32;
    unsafe { K32GetProcessMemoryInfo(GetCurrentProcess(), &mut c as *mut _ as *mut PROCESS_MEMORY_COUNTERS, c.cb) };
    c.PrivateUsage as f64 / 1048576.0
}

fn memory_mark(name: &'static str) {
    MEMORY_MARKS.with(|m| m.borrow_mut().push((name, private_mb())));
}
const WM_MOUSELEAVE_: u32 = 0x02A3;

fn lo(l: LPARAM) -> i32 {
    (l & 0xFFFF) as i16 as i32
}
fn hi(l: LPARAM) -> i32 {
    ((l >> 16) & 0xFFFF) as i16 as i32
}

fn current_mods() -> Mods {
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
    Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) }
}

impl Win {
    fn ctx(&self) -> Ctx {
        Ctx { hwnd: self.hwnd, scale: self.scale, budget_ms: self.budget_ms }
    }

    /// Reads the display's refresh rate again when the window is on another monitor than
    /// last time, or `force` (a mode change): the policy and the clock follow the display.
    fn refresh_budget(&mut self, force: bool) {
        let m = unsafe { MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST) };
        if force || m != self.monitor {
            self.monitor = m;
            self.budget_ms = crate::layers::frame_budget_ms(display_refresh_hz(self.hwnd));
        }
    }

    fn resize(&mut self, w: i32, h: i32) {
        if w <= 0 || h <= 0 || (w == self.w && h == self.h && !self.dib.is_null()) {
            return;
        }
        unsafe {
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..std::mem::zeroed()
                },
                ..std::mem::zeroed()
            };
            let mut bits = std::ptr::null_mut();
            let dib = CreateDIBSection(self.mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0);
            SelectObject(self.mem_dc, dib);
            let first = self.dib.is_null();
            if !first {
                DeleteObject(self.dib);
            }
            self.dib = dib;
            self.bits = bits as *mut u8;
            if first {
                memory_mark("dib");
            }
        }
        self.w = w;
        self.h = h;
        self.ui.size = (w as f32 / self.scale, h as f32 / self.scale);
        self.ui.damage_all();
        let max = unsafe { IsZoomed(self.hwnd) } != 0;
        self.ui.set_icon(self.bar.max, if max { Icon::Restore } else { Icon::Maximize });
        self.update();
    }


    /// Lays out, renders every damaged rectangle into the DIB and invalidates it.
    fn update(&mut self) {
        if self.bits.is_null() {
            return;
        }
        // Events raised by input that returns none (a press that closed a popup).
        let pending = self.ui.take_events();
        if !pending.is_empty() {
            self.dispatch(pending);
        }
        let t = Instant::now();
        self.ui.layer_cx.budget_ms = self.budget_ms;
        self.ui.layout();
        let ctx = self.ctx();
        self.app.placed(&self.ui, &ctx);
        let damage = crate::damage::merge(self.ui.take_damage(), crate::damage::MAX_RECTS);
        #[cfg(feature = "access")]
        if let Some(a) = self.access.as_mut() {
            a.changed(&self.ui, self.scale, !damage.is_empty());
        }
        if damage.is_empty() {
            self.sync_ime();
            return;
        }
        let s = self.scale;
        let dev: Vec<RECT> = damage
            .iter()
            .map(|r| {
                let (left, top, right, bottom) = crate::skia::device_rect(r, s, self.w, self.h);
                RECT { left, top, right, bottom }
            })
            .collect();
        self.render(&dev);
        for r in &dev {
            unsafe { InvalidateRect(self.hwnd, r, 0) };
        }
        self.render_ms += t.elapsed().as_secs_f64() * 1000.0;
        // Each paint node's cost this frame, for the layer policy; a GPU node's CPU cost is
        // measured again now and then.
        self.ui.estimate_gpu_costs(self.scale);
        self.ui.end_frame();
        // Promoted nodes are drawn into their GPU layers, which are placed and shown.
        #[cfg(feature = "gpu")]
        if let Some(g) = self.gpu.as_mut() {
            g.frame(&mut self.ui, self.scale);
        }
        self.sync_ime();
    }

    /// Renders this frame's damaged rectangles into the DIB: directly when small, in tiles
    /// on every core when large (`skia::render_rects`).
    fn render(&mut self, rects: &[RECT]) {
        let dev: Vec<(i32, i32, i32, i32)> = rects.iter().map(|r| (r.left, r.top, r.right, r.bottom)).collect();
        self.rects += dev.len();
        let px = dev.iter().map(|r| ((r.2 - r.0).max(0) as u64) * ((r.3 - r.1).max(0) as u64)).sum::<u64>();
        self.pixels += px;
        // The DIB is not part of `self`'s borrows: it belongs to GDI.
        let dib = unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h * 4) as usize) };
        crate::skia::render_rects(&self.ui, dib, self.w as u32, self.h as u32, &dev, self.scale, true, &mut self.scratch);
        // Buffers stay warm while frames keep coming: the timer, once running, measures the
        // stillness from here.
        if px >= TRIM_MIN_PX {
            self.drawn_at = Instant::now();
            if !self.trim_armed {
                self.trim_armed = true;
                unsafe { SetTimer(self.hwnd, TRIM, crate::pool::IDLE_TRIM.as_millis() as u32, None) };
            }
        }
    }

    /// The app has been still for a while: the partial-repaint scratch (sized to the last
    /// partial damage, which after a scroll is most of the window), this thread's band
    /// buffer and the node list's spare room go back to the system; the next frame grows
    /// the buffers again.
    fn trim(&mut self) {
        // A frame since the timer was set: wait out what is left of the second.
        let still = self.drawn_at.elapsed();
        if still < crate::pool::IDLE_TRIM {
            let left = (crate::pool::IDLE_TRIM - still).as_millis() as u32;
            unsafe { SetTimer(self.hwnd, TRIM, left.max(10), None) };
            return;
        }
        unsafe { KillTimer(self.hwnd, TRIM) };
        self.trim_armed = false;
        self.scratch = Vec::new();
        self.ui.shrink();
        crate::skia::trim_caller_thread();
    }

    /// The IME is on only while a text field has the focus.
    fn sync_ime(&mut self) {
        let want = self.ui.focused_field().is_some();
        if want != self.ime_on {
            unsafe { ImmAssociateContextEx(self.hwnd, std::ptr::null_mut(), if want { IACE_DEFAULT } else { 0 }) };
            self.ime_on = want;
        }
    }

    fn place_ime(&self) {
        let Some(r) = self.ui.caret_rect() else { return };
        let s = self.scale;
        unsafe {
            let himc = ImmGetContext(self.hwnd);
            if himc.is_null() {
                return;
            }
            let pt = POINT { x: (r.x * s) as i32, y: (r.y * s) as i32 };
            let area = RECT { left: pt.x, top: pt.y, right: pt.x + 1, bottom: ((r.bottom()) * s) as i32 };
            let cf = COMPOSITIONFORM { dwStyle: CFS_POINT, ptCurrentPos: pt, rcArea: area };
            ImmSetCompositionWindow(himc, &cf);
            let cand = CANDIDATEFORM { dwIndex: 0, dwStyle: CFS_EXCLUDE, ptCurrentPos: POINT { x: pt.x, y: area.bottom }, rcArea: area };
            ImmSetCandidateWindow(himc, &cand);
            ImmReleaseContext(self.hwnd, himc);
        }
    }

    fn kiosk(&self) -> Option<Kiosk> {
        match self.mode {
            WindowMode::Kiosk(k) => Some(k),
            _ => None,
        }
    }

    /// Puts the window in a mode: borderless over its monitor (and on top for a kiosk), or
    /// back where it was.
    fn apply_mode(&mut self, mode: WindowMode) {
        unsafe {
            let hwnd = self.hwnd;
            if mode != WindowMode::Normal {
                if self.mode == WindowMode::Normal {
                    let mut p: WINDOWPLACEMENT = std::mem::zeroed();
                    p.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
                    if GetWindowPlacement(hwnd, &mut p) != 0 {
                        self.saved = Some(p);
                    }
                }
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                let visible = GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE as isize;
                SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_POPUP | WS_CLIPCHILDREN) as isize | visible);
                let mut mi: MONITORINFO = std::mem::zeroed();
                mi.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut mi);
                let r = mi.rcMonitor;
                let after = if matches!(mode, WindowMode::Kiosk(_)) { HWND_TOPMOST } else { HWND_NOTOPMOST };
                SetWindowPos(hwnd, after, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_FRAMECHANGED | SWP_NOACTIVATE);
            } else if self.mode != WindowMode::Normal {
                let visible = GetWindowLongPtrW(hwnd, GWL_STYLE) & WS_VISIBLE as isize;
                SetWindowLongPtrW(hwnd, GWL_STYLE, (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN) as isize | visible);
                SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED | SWP_NOACTIVATE);
                if let Some(p) = self.saved.take() {
                    SetWindowPlacement(hwnd, &p);
                }
            }
            let awake = matches!(mode, WindowMode::Kiosk(Kiosk { keep_awake: true, .. }));
            SetThreadExecutionState(ES_CONTINUOUS | if awake { ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { 0 });
        }
        self.mode = mode;
    }

    /// Applies the system's settings: text size and the high-contrast flag in the tree, then
    /// tells the app, which may recolour or rebuild.
    fn apply_system(&mut self, s: SystemSettings) {
        if s.text_scale != crate::text::text_scale() {
            crate::text::set_text_scale(s.text_scale);
            self.ui.text_scale_changed();
        }
        self.ui.set_high_contrast(s.high_contrast.is_some());
        self.ui.set_selection_ink(s.high_contrast.map(|c| c.highlight_text));
        self.ui.set_caret_width(s.caret_width as f32 / self.scale);
        self.system = s.clone();
        let ctx = self.ctx();
        self.app.system_changed(&mut self.ui, &s, &ctx);
        self.ui.damage_all();
    }

    /// One frame of the clock: the app animates, then the damage is rendered and presented.
    fn frame(&mut self, t: f64, dt: f64) {
        self.ui.touch_frame(clock_s());
        if ANIMATE.with(|a| a.get()) {
            let ctx = self.ctx();
            self.app.frame(&mut self.ui, t, dt, &ctx);
        }
        self.update();
    }

    fn dispatch(&mut self, events: Vec<UiEvent>) {
        let ctx = self.ctx();
        for e in events {
            match e {
                // A kiosk's own title-bar buttons do nothing (the app should hide them).
                UiEvent::Clicked(id) if self.kiosk().is_some() && (id == self.bar.min || id == self.bar.max) => {}
                UiEvent::Clicked(id) if id == self.bar.close && self.kiosk().is_some_and(|k| !k.allow_close) => {}
                UiEvent::Clicked(id) if id == self.bar.min => unsafe {
                    PostMessageW(self.hwnd, WM_SYSCOMMAND, SC_MINIMIZE as usize, 0);
                },
                UiEvent::Clicked(id) if id == self.bar.close => unsafe {
                    PostMessageW(self.hwnd, WM_CLOSE, 0, 0);
                },
                UiEvent::Clicked(id) if id == self.bar.max => self.toggle_max(),
                e => self.app.event(&mut self.ui, e, &ctx),
            }
        }
    }

    fn toggle_max(&self) {
        let cmd = if unsafe { IsZoomed(self.hwnd) } != 0 { SC_RESTORE } else { SC_MAXIMIZE };
        unsafe { PostMessageW(self.hwnd, WM_SYSCOMMAND, cmd as usize, 0) };
    }

    fn hit_test(&self, x: i32, y: i32) -> u32 {
        // Fullscreen and kiosk: no caption to drag, no edges, no Snap Layouts.
        if self.mode != WindowMode::Normal {
            return HTCLIENT;
        }
        let s = self.scale;
        let edge = (6.0 * s).round() as i32;
        if unsafe { IsZoomed(self.hwnd) } == 0 {
            let (l, r, t, b) = (x < edge, x >= self.w - edge, y < edge, y >= self.h - edge);
            match (l, r, t, b) {
                (true, _, true, _) => return HTTOPLEFT,
                (_, true, true, _) => return HTTOPRIGHT,
                (true, _, _, true) => return HTBOTTOMLEFT,
                (_, true, _, true) => return HTBOTTOMRIGHT,
                (true, ..) => return HTLEFT,
                (_, true, ..) => return HTRIGHT,
                (_, _, true, _) => return HTTOP,
                (_, _, _, true) => return HTBOTTOM,
                _ => {}
            }
        }
        let (lx, ly) = (x as f32 / s, y as f32 / s);
        // The bar may have grown (a bigger text size): its buttons' bottom counts too.
        let bar_h = self.bar.height.max(self.ui.nodes[self.bar.close].rect.bottom());
        if ly < bar_h {
            if self.ui.nodes[self.bar.max].rect.contains(lx, ly) {
                return HTMAXBUTTON;
            }
            if self.ui.interactive_at(lx, ly).is_some() {
                return HTCLIENT;
            }
            return HTCAPTION;
        }
        HTCLIENT
    }

    fn key_down(&mut self, vk: u16) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL as i32) } < 0;
        let shift = unsafe { GetKeyState(VK_SHIFT as i32) } < 0;
        let alt = unsafe { GetKeyState(VK_MENU as i32) } < 0;
        self.key_with(vk, Mods { shift, ctrl, alt })
    }

    /// A key press with its modifiers (from the keyboard, or posted by `Ctx::post_key_with`).
    /// The app sees it first (`App::key`: moving between table cells), then shortcuts and
    /// the focused widget (`Ui::key`).
    fn key_with(&mut self, vk: u16, mods: Mods) -> bool {
        let Mods { ctrl, alt, .. } = mods;
        // AltGr is Ctrl+Alt on Windows: AltGr+2 is `@` on a Spanish keyboard, typed text.
        let altgr = ctrl && alt;
        let key = match vk {
            VK_LEFT => Key::Left,
            VK_RIGHT => Key::Right,
            VK_UP => Key::Up,
            VK_DOWN => Key::Down,
            VK_HOME => Key::Home,
            VK_END => Key::End,
            VK_PRIOR => Key::PageUp,
            VK_NEXT => Key::PageDown,
            VK_BACK => Key::Backspace,
            VK_DELETE => Key::Delete,
            VK_TAB => Key::Tab,
            VK_RETURN => Key::Enter,
            VK_ESCAPE => Key::Escape,
            VK_SPACE => Key::Space,
            VK_INSERT => Key::Insert,
            VK_APPS => Key::Menu,
            VK_F4 => Key::F4,
            0x41 if ctrl && !altgr => Key::A,
            0x43 if ctrl && !altgr => Key::C,
            0x56 if ctrl && !altgr => Key::V,
            0x58 if ctrl && !altgr => Key::X,
            0x59 if ctrl && !altgr => Key::Y,
            0x5A if ctrl && !altgr => Key::Z,
            0x41..=0x5A if (ctrl || alt) && !altgr => Key::Letter(vk as u8 as char),
            0x30..=0x39 if (ctrl || alt) && !altgr => Key::Digit(vk as u8 - b'0'),
            _ if (ctrl || alt) && !altgr && PUNCT.iter().any(|p| p.0 == vk) => Key::Punct(PUNCT.iter().find(|p| p.0 == vk).unwrap().1),
            VK_F1..=VK_F24 => Key::F((vk - VK_F1 + 1) as u8),
            _ => return false,
        };
        self.input_at.get_or_insert_with(Instant::now);
        let ctx = self.ctx();
        if self.app.key(&mut self.ui, key, mods, &ctx) {
            self.ate_syskey = alt;
            self.eat_char = true;
            self.restart_blink();
            self.update();
            return true;
        }
        // Alt keys and F10 come as WM_SYSKEYDOWN: take them only for our shortcuts (and
        // Shift+F10, which opens the context menu), so Alt+F4, Alt+Space and menu access
        // keep working.
        let shift_f10 = key == Key::F(10) && mods.shift && !mods.ctrl && !mods.alt;
        if (alt || (key == Key::F(10) && !shift_f10)) && !self.ui.has_shortcut(key, mods) {
            return false;
        }
        self.ate_syskey = alt;
        // Space activates a button, choice, toggle, swatch or list row; only a text field
        // types it.
        let text_field = self.ui.focused_field().is_some();
        self.eat_char = key == Key::Space && !text_field && self.ui.focused.is_some();
        let ev = self.ui.key(key, mods, &mut WinClipboard(self.hwnd));
        self.dispatch(ev);
        self.restart_blink();
        self.update();
        true
    }

    /// Typed text goes to the focused field or choice; with none, the app gets it.
    fn typed(&mut self, s: &str) {
        if !self.ui.focused_takes_text() {
            let ctx = self.ctx();
            self.app.text(&mut self.ui, s, &ctx);
            return;
        }
        let ev = self.ui.insert_text(s);
        self.dispatch(ev);
    }

    /// Reports the modifiers to the app when they changed.
    fn sync_mods(&mut self, released_all: bool) {
        let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
        let now = if released_all { Mods::NONE } else { Mods { shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), alt: down(VK_MENU) } };
        if now != self.mods {
            self.mods = now;
            let ctx = self.ctx();
            self.app.modifiers(&mut self.ui, now, &ctx);
            self.update();
        }
    }

    fn restart_blink(&self) {
        unsafe { SetTimer(self.hwnd, BLINK, GetCaretBlinkTime(), None) };
    }

    fn present(&mut self) {
        unsafe {
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let hdc = BeginPaint(self.hwnd, &mut ps);
            let r = ps.rcPaint;
            BitBlt(hdc, r.left, r.top, r.right - r.left, r.bottom - r.top, self.mem_dc, r.left, r.top, SRCCOPY);
            EndPaint(self.hwnd, &ps);
            GdiFlush();
        }
        let frame = FrameStats { rects: self.rects, pixels: self.pixels, input_at: self.input_at.take(), render_ms: self.render_ms, presented_at: Instant::now() };
        self.rects = 0;
        self.pixels = 0;
        self.render_ms = 0.0;
        let ctx = self.ctx();
        self.app.presented(&mut self.ui, &frame, &ctx);
        // The app may have changed something in response.
        self.update();
    }
}

struct WinClipboard(HWND);

impl WinClipboard {
    /// Another program (a clipboard history, a remote desktop) may hold the clipboard for a
    /// moment: tried again for a tenth of a second.
    fn open(&self) -> bool {
        (0..10).any(|i| {
            if i > 0 {
                std::thread::sleep(std::time::Duration::from_millis(10));
            }
            unsafe { OpenClipboard(self.0) != 0 }
        })
    }
}

impl Clipboard for WinClipboard {
    fn get(&mut self) -> Option<String> {
        unsafe {
            if !self.open() {
                return None;
            }
            let h = GetClipboardData(13); // CF_UNICODETEXT
            let mut out = None;
            if !h.is_null() {
                let p = GlobalLock(h) as *const u16;
                if !p.is_null() {
                    let mut n = 0;
                    while *p.add(n) != 0 {
                        n += 1;
                    }
                    out = Some(String::from_utf16_lossy(std::slice::from_raw_parts(p, n)));
                    GlobalUnlock(h);
                }
            }
            CloseClipboard();
            out
        }
    }

    fn set(&mut self, s: &str) {
        let wide: Vec<u16> = s.encode_utf16().chain(std::iter::once(0)).collect();
        unsafe {
            if !self.open() {
                return;
            }
            EmptyClipboard();
            let h = GlobalAlloc(GMEM_MOVEABLE, wide.len() * 2);
            if !h.is_null() {
                let p = GlobalLock(h) as *mut u16;
                std::ptr::copy_nonoverlapping(wide.as_ptr(), p, wide.len());
                GlobalUnlock(h);
                SetClipboardData(13, h);
            }
            CloseClipboard();
        }
    }
}

fn ime_string(himc: HIMC, kind: u32) -> String {
    unsafe {
        let bytes = ImmGetCompositionStringW(himc, kind, std::ptr::null_mut(), 0);
        if bytes <= 0 {
            return String::new();
        }
        let mut buf = vec![0u16; bytes as usize / 2];
        ImmGetCompositionStringW(himc, kind, buf.as_mut_ptr() as _, bytes as u32);
        String::from_utf16_lossy(&buf)
    }
}

/// The system's accessibility settings now: contrast theme and its colours, text size,
/// animations. Cheap (a few system calls); the window re-reads them on WM_SETTINGCHANGE.
pub fn system_settings() -> SystemSettings {
    use windows_sys::Win32::Graphics::Gdi::GetSysColor;
    use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
    let mut s = SystemSettings::default();
    unsafe {
        let mut hc: HIGHCONTRASTW = std::mem::zeroed();
        hc.cbSize = std::mem::size_of::<HIGHCONTRASTW>() as u32;
        if SystemParametersInfoW(SPI_GETHIGHCONTRAST, hc.cbSize, &mut hc as *mut _ as *mut _, 0) != 0 && hc.dwFlags & HCF_HIGHCONTRASTON != 0 {
            let c = |i: i32| {
                let v = GetSysColor(i as _);
                crate::canvas::Color { r: (v & 0xFF) as u8, g: (v >> 8 & 0xFF) as u8, b: (v >> 16 & 0xFF) as u8, a: 255 }
            };
            s.high_contrast = Some(crate::theme::SystemColors {
                window: c(COLOR_WINDOW),
                window_text: c(COLOR_WINDOWTEXT),
                highlight: c(COLOR_HIGHLIGHT),
                highlight_text: c(COLOR_HIGHLIGHTTEXT),
                button_face: c(COLOR_BTNFACE),
                button_text: c(COLOR_BTNTEXT),
                gray_text: c(COLOR_GRAYTEXT),
                hotlight: c(COLOR_HOTLIGHT),
            });
        }
        let mut anim: i32 = 1;
        if SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, &mut anim as *mut i32 as *mut _, 0) != 0 {
            s.animations = anim != 0;
        }
        let mut caret: u32 = 1;
        if SystemParametersInfoW(SPI_GETCARETWIDTH, 0, &mut caret as *mut u32 as *mut _, 0) != 0 {
            s.caret_width = caret.clamp(1, 20);
        }
        // "Make text bigger" (Settings, Accessibility, Text size): a percentage in the
        // registry, 100 to 225; UWP's TextScaleFactor reads the same value.
        use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        let key = wide("Software\\Microsoft\\Accessibility");
        let name = wide("TextScaleFactor");
        let mut v: u32 = 100;
        let mut len = 4u32;
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut len) == 0 {
            s.text_scale = (v as f32 / 100.0).clamp(1.0, 2.25);
        }
        // "Choose your app mode": 0 is dark. Missing (before Windows 10 1809) is light.
        // A change sends WM_SETTINGCHANGE ("ImmersiveColorSet"), which re-reads all this.
        let key = wide("Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize");
        let name = wide("AppsUseLightTheme");
        let (mut v, mut len) = (1u32, 4u32);
        if RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut v as *mut u32 as *mut _, &mut len) == 0 {
            s.dark_apps = v == 0;
        }
    }
    s
}

/// `HYPERPANE_TRACE=present`: per frame of the clock, when draining the messages (the last
/// frame's present) began and ended, when `DwmFlush` returned, when the frame was rendered,
/// and the compositor's counters then (refreshes, frames composed, frames it missed), and the
/// frame's banded render (recording, rasterising, threads, the last one's arrival). Written
/// to stderr at exit as CSV, milliseconds from the first frame.
#[derive(Default)]
struct PresentTrace {
    origin: Option<Instant>,
    rows: Vec<(f64, f64, f64, f64, u64, u64, u64)>,
    /// The frame's banded render, when it had one (`skia::last_banded_frame`, read after
    /// the frame: the same figures twice means no banded render this frame).
    banded: Vec<crate::skia::BandedFrame>,
}

impl PresentTrace {
    fn push(&mut self, drain: Instant, drained: Instant, flushed: Instant, rendered: Instant) {
        let o = *self.origin.get_or_insert(drain);
        let ms = |t: Instant| t.saturating_duration_since(o).as_secs_f64() * 1000.0;
        let mut info: DWM_TIMING_INFO = unsafe { std::mem::zeroed() };
        info.cbSize = std::mem::size_of::<DWM_TIMING_INFO>() as u32;
        unsafe { DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) };
        self.rows.push((ms(drain), ms(drained), ms(flushed), ms(rendered), info.cRefresh, info.cFrame, info.cFramesMissed));
        self.banded.push(crate::skia::last_banded_frame());
    }

    fn write(&self) {
        use std::io::Write as _;
        let mut s = String::from("drain_ms,drained_ms,flushed_ms,rendered_ms,dwm_refresh,dwm_frame,dwm_frames_missed,record_ms,raster_ms,threads,threads_drew,last_thread_in_ms\n");
        for (r, b) in self.rows.iter().zip(&self.banded) {
            s.push_str(&format!("{:.3},{:.3},{:.3},{:.3},{},{},{},{:.3},{:.3},{},{},{:.3}\n", r.0, r.1, r.2, r.3, r.4, r.5, r.6, b.record_ms, b.raster_ms, b.threads, b.threads_drew, b.last_thread_in_ms));
        }
        let _ = std::io::stderr().write_all(s.as_bytes());
    }
}

/// The refresh rate, in Hz, of the display the window is on: the current mode of its
/// monitor (`EnumDisplaySettings`, what the window's frames are shown at), else the
/// compositor's rate (`DwmGetCompositionTimingInfo`, what `DwmFlush` paces by), else 60.
/// A fixed 60 made the layer policy promote at the wrong threshold on a 144 Hz display and
/// the "fps" reports wrong.
pub fn display_refresh_hz(hwnd: HWND) -> f32 {
    unsafe {
        let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
        let mut mi: MONITORINFOEXW = std::mem::zeroed();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !mon.is_null() && GetMonitorInfoW(mon, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO) != 0 {
            let mut dm: DEVMODEW = std::mem::zeroed();
            dm.dmSize = std::mem::size_of::<DEVMODEW>() as u16;
            // 0 and 1 mean "the hardware's default", not a rate.
            if EnumDisplaySettingsW(mi.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0 && dm.dmDisplayFrequency > 1 {
                return dm.dmDisplayFrequency as f32;
            }
        }
        let mut info: DWM_TIMING_INFO = std::mem::zeroed();
        info.cbSize = std::mem::size_of::<DWM_TIMING_INFO>() as u32;
        if DwmGetCompositionTimingInfo(std::ptr::null_mut(), &mut info) >= 0 && info.rateRefresh.uiDenominator > 0 {
            let hz = info.rateRefresh.uiNumerator as f32 / info.rateRefresh.uiDenominator as f32;
            if (20.0..=1000.0).contains(&hz) {
                return hz;
            }
        }
    }
    60.0
}

/// The Windows UI language as a tag for [`crate::widgets::CaptionNames::for_language`].
fn ui_language() -> &'static str {
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3FF;
    match id {
        0x0A => "es",
        0x03 => "ca",
        0x0C => "fr",
        0x07 => "de",
        0x10 => "it",
        0x16 => "pt",
        0x13 => "nl",
        0x18 => "ro",
        0x15 => "pl",
        _ => "en",
    }
}

/// What this screen wants for text, from Windows' font smoothing settings (ClearType on or
/// off, stripe order, contrast). The drawing itself is the platform-free one in `skia`.
fn screen_text_rendering() -> crate::skia::TextRendering {
    use crate::skia::{Subpixel, TextRendering};
    let mut r = TextRendering::default();
    unsafe {
        let mut on: i32 = 0;
        let mut kind: u32 = 0;
        let mut order: u32 = 1;
        let mut contrast: u32 = 1400;
        SystemParametersInfoW(SPI_GETFONTSMOOTHING, 0, &mut on as *mut i32 as *mut _, 0);
        SystemParametersInfoW(SPI_GETFONTSMOOTHINGTYPE, 0, &mut kind as *mut u32 as *mut _, 0);
        SystemParametersInfoW(SPI_GETFONTSMOOTHINGORIENTATION, 0, &mut order as *mut u32 as *mut _, 0);
        SystemParametersInfoW(SPI_GETFONTSMOOTHINGCONTRAST, 0, &mut contrast as *mut u32 as *mut _, 0);
        // Remote Desktop compresses the picture: coloured fringes only hurt there.
        let remote = GetSystemMetrics(SM_REMOTESESSION) != 0;
        if on != 0 && kind == FE_FONTSMOOTHINGCLEARTYPE && !remote {
            r.subpixel = if order == 0 { Subpixel::Bgr } else { Subpixel::Rgb };
        }
        // Windows' contrast runs 1000 to 2200 (1400 by default): the default keeps ours.
        r.contrast = (0.25 * contrast as f32 / 1400.0).clamp(0.0, 0.5);
    }
    r
}

unsafe fn state(hwnd: HWND) -> Option<&'static mut Win> {
    (GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *mut Win).as_mut()
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_NCCALCSIZE {
        // The whole window is client area. Maximised windows overhang the screen by the
        // frame width, so pull the client rectangle back in. With wParam FALSE (during
        // CreateWindowEx) lParam is a RECT, the same as the first rectangle of the params,
        // so the window never has a Windows frame and needs no SWP_FRAMECHANGED.
        if IsZoomed(hwnd) != 0 {
            let dpi = GetDpiForWindow(hwnd);
            let fx = GetSystemMetricsForDpi(SM_CXFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let fy = GetSystemMetricsForDpi(SM_CYFRAME, dpi) + GetSystemMetricsForDpi(SM_CXPADDEDBORDER, dpi);
            let r = &mut *(lp as *mut RECT);
            r.left += fx;
            r.right -= fx;
            r.top += fy;
            r.bottom -= fy;
        }
        return 0;
    }
    // A child window (a web page) may have the keyboard: a press on the window takes it back.
    // Before `state`, as the focus messages come back in here.
    if matches!(msg, WM_LBUTTONDOWN | WM_LBUTTONDBLCLK | WM_RBUTTONDOWN) && GetFocus() != hwnd {
        SetFocus(hwnd);
    }
    let Some(st) = state(hwnd) else { return DefWindowProcW(hwnd, msg, wp, lp) };
    match msg {
        WM_NCHITTEST => {
            let mut p = POINT { x: lo(lp), y: hi(lp) };
            ScreenToClient(hwnd, &mut p);
            return st.hit_test(p.x, p.y) as LRESULT;
        }
        WM_NCMOUSEMOVE => {
            let over = wp as u32 == HTMAXBUTTON;
            st.ui.set_hover(if over { Some(st.bar.max) } else { None });
            let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            st.update();
        }
        WM_NCMOUSELEAVE => {
            if st.ui.hovered == Some(st.bar.max) {
                st.ui.set_hover(None);
                st.update();
            }
        }
        // The maximise button is ours to draw: Windows must not paint its own on press.
        WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK if wp as u32 == HTMAXBUTTON => return 0,
        WM_NCLBUTTONUP if wp as u32 == HTMAXBUTTON => {
            st.toggle_max();
            return 0;
        }
        WM_ERASEBKGND => return 1,
        WM_PAINT => {
            st.present();
            return 0;
        }
        WM_SIZE => {
            let (w, h) = ((lp & 0xFFFF) as i32, ((lp >> 16) & 0xFFFF) as i32);
            st.refresh_budget(false);
            st.resize(w, h);
            return 0;
        }
        WM_MOVE => {
            // Dragged onto another monitor: its refresh rate.
            st.refresh_budget(false);
        }
        WM_GETMINMAXINFO => {
            let m = &mut *(lp as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: (st.min_size.0 * st.scale) as i32, y: (st.min_size.1 * st.scale) as i32 };
            return 0;
        }
        WM_SETTINGCHANGE | WM_THEMECHANGED | WM_SYSCOLORCHANGE => {
            // ClearType turned on or off, or tuned: draw the text again the new way.
            let r = screen_text_rendering();
            if r != crate::skia::text_rendering() {
                crate::skia::set_text_rendering(r);
                st.ui.damage_all();
            }
            // A contrast theme, the text size or animations changed.
            let sys = system_settings();
            if sys != st.system {
                st.apply_system(sys);
            }
            st.update();
        }
        WM_DPICHANGED => {
            st.scale = (wp >> 16 & 0xFFFF) as f32 / 96.0;
            st.ui.set_caret_width(st.system.caret_width as f32 / st.scale);
            st.refresh_budget(true);
            clear_glyph_cache();
            st.w = 0; // force a new buffer and a full repaint
            let r = &*(lp as *const RECT);
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        WM_MOUSEMOVE => {
            if !st.tracking {
                let mut t = TRACKMOUSEEVENT { cbSize: std::mem::size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut t);
                st.tracking = true;
            }
            let s = st.scale;
            let (x, y) = (lo(lp) as f32 / s, hi(lp) as f32 / s);
            if st.ui.mouse_is_finger {
                if wp & 0x0001 != 0 {
                    st.ui.touch_move(x, y, clock_s());
                    st.update();
                }
                return 0;
            }
            // The button came up where this window was not told (Alt+Tab, a dialog): the drag ends there.
            if wp & 0x0001 == 0 && (st.ui.dragging().is_some() || st.ui.selecting_text()) {
                if let Some(e) = st.ui.mouse_up(x, y) {
                    st.dispatch(vec![e]);
                }
            }
            let dragging = st.ui.dragging().is_some() || st.ui.selecting_text();
            st.cursor = st.ui.mouse_move(x, y);
            if dragging {
                // Windows sends no WM_SETCURSOR while the mouse is captured.
                let id = match st.cursor {
                    Cursor::IBeam => IDC_IBEAM,
                    Cursor::ResizeV => IDC_SIZENS,
                    _ => IDC_SIZEWE,
                };
                SetCursor(LoadCursorW(std::ptr::null_mut(), id));
                // On the frame clock the next frame lays out and draws: a mouse sends up to a thousand moves a
                // second, and a layout for each took longer than the frames did.
                if ANIMATE.with(|a| a.get()) {
                    let events = st.ui.take_events();
                    st.dispatch(events);
                    return 0;
                }
            }
            st.update();
            return 0;
        }
        WM_MOUSELEAVE_ => {
            st.tracking = false;
            st.ui.mouse_leave();
            st.update();
            return 0;
        }
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            let id = match st.cursor {
                Cursor::Arrow => IDC_ARROW,
                Cursor::IBeam => IDC_IBEAM,
                Cursor::Hand => IDC_HAND,
                Cursor::ResizeH => IDC_SIZEWE,
                Cursor::ResizeV => IDC_SIZENS,
            };
            SetCursor(LoadCursorW(std::ptr::null_mut(), id));
            return 1;
        }
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            SetCapture(hwnd);
            st.input_at = Some(Instant::now());
            let s = st.scale;
            if st.ui.mouse_is_finger {
                st.ui.touch_down(lo(lp) as f32 / s, hi(lp) as f32 / s, clock_s());
            } else {
                st.ui.mouse_down(lo(lp) as f32 / s, hi(lp) as f32 / s, wp & 0x0004 != 0, msg == WM_LBUTTONDBLCLK);
            }
            st.restart_blink();
            st.update();
            return 0;
        }
        WM_LBUTTONUP => {
            ReleaseCapture();
            let s = st.scale;
            let (x, y) = (lo(lp) as f32 / s, hi(lp) as f32 / s);
            let e = if st.ui.mouse_is_finger { st.ui.touch_up(x, y, clock_s()) } else { st.ui.mouse_up(x, y) };
            if let Some(e) = e {
                st.dispatch(vec![e]);
            }
            st.update();
            return 0;
        }
        WM_RBUTTONDOWN => {
            SetCapture(hwnd);
            st.input_at = Some(Instant::now());
            let s = st.scale;
            let ev = st.ui.right_down(lo(lp) as f32 / s, hi(lp) as f32 / s, current_mods());
            if !ev.is_empty() {
                st.dispatch(ev);
            }
            st.update();
            return 0;
        }
        WM_RBUTTONUP => {
            ReleaseCapture();
            st.input_at = Some(Instant::now());
            let s = st.scale;
            let ev = st.ui.right_up(lo(lp) as f32 / s, hi(lp) as f32 / s, current_mods());
            if !ev.is_empty() {
                st.dispatch(ev);
            }
            st.update();
            return 0;
        }
        WM_MOUSEWHEEL => {
            let mut p = POINT { x: lo(lp), y: hi(lp) };
            ScreenToClient(hwnd, &mut p);
            let s = st.scale;
            let notches = ((wp >> 16) & 0xFFFF) as i16 as f32 / WHEEL_DELTA as f32;
            if st.ui.wheel(p.x as f32 / s, p.y as f32 / s, notches) {
                st.update();
            }
            return 0;
        }
        WM_SYSCHAR if std::mem::take(&mut st.ate_syskey) => return 0,
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            st.eat_char = false;
            if matches!(wp as u16, VK_SHIFT | VK_CONTROL | VK_MENU) {
                st.sync_mods(false);
            }
            if st.key_down(wp as u16) {
                return 0;
            }
        }
        WM_KEYUP | WM_SYSKEYUP if matches!(wp as u16, VK_SHIFT | VK_CONTROL | VK_MENU) => {
            st.sync_mods(false);
        }
        WM_HP_KEY => {
            let m = Mods { shift: lp & 1 != 0, ctrl: lp & 2 != 0, alt: lp & 4 != 0 };
            st.key_with(wp as u16, m);
            return 0;
        }
        WM_CHAR if std::mem::take(&mut st.eat_char) => return 0,
        WM_CHAR => {
            let u = wp as u16;
            if (0xD800..0xDC00).contains(&u) {
                st.surrogate = u;
                return 0;
            }
            let s = if (0xDC00..0xE000).contains(&u) {
                String::from_utf16_lossy(&[std::mem::take(&mut st.surrogate), u])
            } else {
                String::from_utf16_lossy(&[u])
            };
            if u < 0x20 || u == 0x7F {
                return 0; // Backspace, Tab, Enter and Ctrl+letters come as WM_KEYDOWN
            }
            st.input_at.get_or_insert_with(Instant::now);
            st.typed(&s);
            st.restart_blink();
            st.update();
            return 0;
        }
        WM_IME_SETCONTEXT => {
            // We draw the composition ourselves, at the caret.
            return DefWindowProcW(hwnd, msg, wp, lp & !(ISC_SHOWUICOMPOSITIONWINDOW as isize));
        }
        WM_IME_STARTCOMPOSITION => {
            st.place_ime();
            return 0;
        }
        WM_IME_COMPOSITION => {
            let himc = ImmGetContext(hwnd);
            if !himc.is_null() {
                if lp as u32 & GCS_RESULTSTR != 0 {
                    let s = ime_string(himc, GCS_RESULTSTR);
                    st.input_at.get_or_insert_with(Instant::now);
                    st.typed(&s);
                }
                if lp as u32 & GCS_COMPSTR != 0 {
                    let s = ime_string(himc, GCS_COMPSTR);
                    st.ui.set_preedit(&s);
                }
                ImmReleaseContext(hwnd, himc);
            }
            st.update();
            st.place_ime();
            return 0;
        }
        WM_IME_ENDCOMPOSITION => {
            st.ui.set_preedit("");
            st.update();
            return 0;
        }
        WM_TIMER => {
            if wp == BLINK {
                st.ui.blink();
            } else if wp == TRIM {
                st.trim();
                return 0;
            } else {
                let ctx = st.ctx();
                st.app.timer(&mut st.ui, wp, &ctx);
            }
            st.update();
            return 0;
        }
        WM_KILLFOCUS => {
            st.sync_mods(true);
            st.ui.caret_on = false;
            #[cfg(feature = "access")]
            if let Some(a) = st.access.as_mut() {
                a.window_focus(false);
            }
        }
        #[cfg(feature = "access")]
        WM_SETFOCUS => {
            if let Some(a) = st.access.as_mut() {
                a.window_focus(true);
            }
        }
        #[cfg(feature = "access")]
        WM_GETOBJECT => {
            if let Some(a) = st.access.as_mut() {
                if let Some(r) = a.get_object(&st.ui, st.scale, wp, lp) {
                    return r;
                }
            }
        }
        #[cfg(feature = "access")]
        access::WM_HP_ACCESS => {
            if let Some(a) = st.access.as_mut() {
                let ev = a.run_requests(&mut st.ui);
                st.dispatch(ev);
                st.update();
            }
            return 0;
        }
        // A kiosk stays on top whatever reorders the windows.
        WM_WINDOWPOSCHANGING if st.kiosk().is_some() => {
            let pos = &mut *(lp as *mut WINDOWPOS);
            pos.hwndInsertAfter = HWND_TOPMOST;
            pos.flags &= !SWP_NOZORDER;
        }
        #[cfg(feature = "gpu")]
        WM_HP_GPU_LOSS => {
            if let Some(g) = st.gpu.as_mut() {
                g.simulate_loss();
            }
            // The policy learns it this frame; the nodes are drawn on the CPU again.
            st.ui.set_layer_context(st.budget_ms, crate::layers::Device::None);
            st.ui.damage_all();
            st.update();
            return 0;
        }
        WM_HP_BAR => {
            st.bar.height = wp as f32 / 100.0;
            return 0;
        }
        WM_HP_SIZE => {
            // The client area at this DPI, plus the frame Windows adds around it (none:
            // the whole window is client area).
            let (w, h) = ((wp as f32 / 100.0 * st.scale).round() as i32, (lp as f32 / 100.0 * st.scale).round() as i32);
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, w, h, SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE);
            return 0;
        }
        WM_HP_CLOSE => {
            DestroyWindow(hwnd);
            return 0;
        }
        // A kiosk ignores the user's attempts to close, minimise, move or resize it, the
        // system menu and the screen saver (Alt+F4 and Alt+Space arrive as these).
        WM_CLOSE if st.kiosk().is_some_and(|k| !k.allow_close) => return 0,
        WM_SYSCOMMAND if st.kiosk().is_some() => {
            let cmd = (wp & 0xFFF0) as u32;
            let allowed = cmd == SC_CLOSE && st.kiosk().is_some_and(|k| k.allow_close);
            if !allowed && matches!(cmd, SC_CLOSE | SC_MINIMIZE | SC_MAXIMIZE | SC_RESTORE | SC_MOVE | SC_SIZE | SC_KEYMENU | SC_SCREENSAVE | SC_MONITORPOWER) {
                return 0;
            }
        }
        WM_HP_MODE => {
            let mode = match wp {
                1 => WindowMode::Fullscreen,
                2 => WindowMode::Kiosk(Kiosk { allow_close: lp & 1 != 0, keep_awake: lp & 2 != 0 }),
                _ => WindowMode::Normal,
            };
            st.apply_mode(mode);
            return 0;
        }
        WM_DISPLAYCHANGE => {
            // The monitor's mode changed: its refresh rate, and a fullscreen window or
            // kiosk covers it again.
            st.refresh_budget(true);
            if st.mode != WindowMode::Normal {
                let m = st.mode;
                st.apply_mode(m);
            }
        }
        // The session is ending: the app saves before this returns, since Windows may end the
        // process at any moment after (App::end_session). With wParam FALSE the shut-down was
        // cancelled and nothing happens.
        WM_ENDSESSION if wp != 0 => {
            let ctx = st.ctx();
            st.app.end_session(&mut st.ui, &ctx);
            return 0;
        }
        WM_DESTROY => {
            SetThreadExecutionState(ES_CONTINUOUS);
            PostQuitMessage(0);
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(hwnd, msg, wp, lp)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Creates the window, shows the first frame and runs the message loop.
pub fn run(opts: Options, ui: Ui, bar: TitleBar, app: Box<dyn App>) -> i32 {
    run_mode(opts, WindowMode::Normal, ui, bar, app)
}

/// `run`, starting fullscreen or as a kiosk (see [`WindowMode`]).
pub fn run_mode(opts: Options, mode: WindowMode, mut ui: Ui, bar: TitleBar, app: Box<dyn App>) -> i32 {
    let t0 = Instant::now();
    // Windows' first font-smoothing query costs tens of milliseconds (90 ms seen on the dev
    // PC): ask on another thread while the window is created, and wait just before drawing.
    let text_settings = std::thread::spawn(screen_text_rendering);
    let mark = |name: &'static str| {
        MARKS.with(|m| m.borrow_mut().push((name, t0.elapsed().as_secs_f64() * 1000.0)));
        memory_mark(name);
    };
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let inst = GetModuleHandleW(std::ptr::null());
        let class = wide("HyperpaneWindow");
        let wc = WNDCLASSW {
            style: CS_DBLCLKS,
            lpfnWndProc: Some(wndproc),
            hInstance: inst,
            lpszClassName: class.as_ptr(),
            hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
            hIcon: LoadIconW(inst, 1 as _),
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        mark("class");
        let mut scale = GetDpiForSystem() as f32 / 96.0;
        let title = wide(&opts.title);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            title.as_ptr(),
            // Painting leaves out child windows an app puts in (`App::placed`).
            WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            (opts.width * scale) as i32,
            (opts.height * scale) as i32,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            inst,
            std::ptr::null(),
        );
        let dpi = GetDpiForWindow(hwnd) as f32 / 96.0;
        mark("window");
        if dpi != scale {
            scale = dpi;
            SetWindowPos(hwnd, std::ptr::null_mut(), 0, 0, (opts.width * scale) as i32, (opts.height * scale) as i32, SWP_NOMOVE | SWP_NOZORDER);
        }
        // Screen readers name the title-bar buttons in the system's language, unless the
        // app chose the names.
        if !ui.captions_set {
            ui.set_caption_names(crate::widgets::CaptionNames::for_language(ui_language()));
        }
        let st = Box::new(Win {
            hwnd,
            ui,
            app,
            bar,
            scale,
            budget_ms: crate::layers::frame_budget_ms(display_refresh_hz(hwnd)),
            monitor: MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST),
            min_size: (opts.min_width, opts.min_height),
            mem_dc: CreateCompatibleDC(std::ptr::null_mut()),
            dib: std::ptr::null_mut(),
            bits: std::ptr::null_mut(),
            w: 0,
            h: 0,
            scratch: Vec::new(),
            drawn_at: Instant::now(),
            trim_armed: false,
            input_at: None,
            render_ms: 0.0,
            rects: 0,
            pixels: 0,
            surrogate: 0,
            ime_on: true,
            tracking: false,
            cursor: Cursor::Arrow,
            ate_syskey: false,
            mode: WindowMode::Normal,
            mods: Mods::NONE,
            eat_char: false,
            saved: None,
            system: SystemSettings::default(),
            #[cfg(feature = "gpu")]
            gpu: Some(gpu_layers::GpuLayers::new(hwnd)),
            // Before anything can send WM_GETOBJECT (AccessKit's rule).
            #[cfg(feature = "access")]
            access: Some(access::Access::new(hwnd, &opts.title)),
        });
        let ptr = Box::into_raw(st);
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, ptr as isize);
        // Keep the Windows shadow on the frameless window.
        let margins = MARGINS { cxLeftWidth: 0, cxRightWidth: 0, cyTopHeight: 1, cyBottomHeight: 0 };
        DwmExtendFrameIntoClientArea(hwnd, &margins);
        mark("dwm");
        if mode != WindowMode::Normal {
            (*ptr).apply_mode(mode);
        }
        crate::skia::set_text_rendering(text_settings.join().unwrap_or_default());
        mark("text_settings");
        (*ptr).apply_system(system_settings());
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        (*ptr).resize(rc.right, rc.bottom);
        mark("first_render");
        let show = if mode != WindowMode::Normal { SW_SHOW } else if opts.maximized { SW_SHOWMAXIMIZED } else { SW_SHOWNORMAL };
        ShowWindow(hwnd, show);
        if matches!(mode, WindowMode::Kiosk(_)) {
            // Topmost set before the window was shown did not always stick (1 run in 3).
            SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
        mark("shown");
        UpdateWindow(hwnd);
        mark("presented");
        SetTimer(hwnd, BLINK, GetCaretBlinkTime(), None);
        let mut msg: MSG = std::mem::zeroed();
        let mut clock: Option<(Instant, Instant)> = None;
        // `HYPERPANE_TRACE=present`: each clock frame's times, kept in memory and written
        // once at exit (a write per frame would cost more than the frame).
        let mut present_trace: Option<PresentTrace> = std::env::var("HYPERPANE_TRACE").is_ok_and(|v| v == "present").then(PresentTrace::default);
        'run: loop {
            if ANIMATE.with(|a| a.get()) || (*ptr).ui.touch_wants_frames() {
                // Drain what is queued (the last frame's WM_PAINT: its present), wait for the
                // compositor's next frame, animate.
                let t_drain = Instant::now();
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_QUIT {
                        break 'run;
                    }
                    TranslateMessage(&msg);
                    DispatchMessageW(&msg);
                }
                let t_drained = Instant::now();
                if DwmFlush() < 0 {
                    std::thread::sleep(std::time::Duration::from_millis(16));
                }
                let now = Instant::now();
                let (start, last) = *clock.get_or_insert((now, now));
                (*ptr).frame((now - start).as_secs_f64(), (now - last).as_secs_f64());
                clock = Some((start, now));
                if let Some(tr) = present_trace.as_mut() {
                    tr.push(t_drain, t_drained, now, Instant::now());
                }
            } else {
                clock = None;
                if GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) <= 0 {
                    break;
                }
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if let Some(tr) = present_trace {
            tr.write();
        }
        SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
        drop(Box::from_raw(ptr));
        msg.wParam as i32
    }
}



#[cfg(test)]
mod tests {
    use super::*;

    /// Each punctuation key has its own virtual key, and `post_key` sends the one the window
    /// reads back as that key (Hearth, 2026-12-14: VK_OEM_PERIOD was dropped, so Ctrl+. could
    /// not be bound).
    #[test]
    fn punctuation_keys_round_trip() {
        for (i, &(vk, c)) in PUNCT.iter().enumerate() {
            assert_eq!(vk_of(Key::Punct(c)), vk, "{c}");
            assert!(PUNCT[i + 1..].iter().all(|p| p.0 != vk && p.1 != c), "{c} twice");
            assert!((0xBA..=0xDE).contains(&vk), "{c}: an OEM key");
        }
        assert_eq!(vk_of(Key::Punct('.')), VK_OEM_PERIOD);
        assert_eq!(vk_of(Key::Menu), VK_APPS);
    }
}
