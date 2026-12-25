//! Android: the window's side of an app that runs in a `SurfaceView`.
//!
//! The Java layer (`android/java`) owns the activity, the surface, the frame clock and the
//! on-screen keyboard, and calls the functions at the end of this file, all on the
//! activity's main thread. Input only changes the tree; everything is laid out, drawn and
//! shown in `frame`, once per display refresh and only while something asks for it. The
//! picture is drawn on the CPU as on Windows, into a copy of the screen kept here, and the
//! changed part is copied into the surface: Android may hand back a buffer with an older
//! picture and ask for more of it than changed.
//!
//! An app is a shared library with [`crate::android_main!`] naming the function that builds
//! its screen and calls [`run`], as `main` does elsewhere; here `run` returns at once.

use super::{App, FrameStats, Insets, Options, SystemSettings, TitleBar, WindowMode};
use crate::typing::Piece;
use crate::widgets::{Clipboard, Id, Key, Mods, Ui, UiEvent};
use std::cell::{Cell, RefCell};
use std::ffi::c_void;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::PathBuf;
use std::time::{Duration, Instant};

type Ptr = *mut c_void;

/// `ANativeWindow_Buffer`.
#[repr(C)]
struct Buffer {
    width: i32,
    height: i32,
    /// Pixels from one row to the next.
    stride: i32,
    format: i32,
    bits: Ptr,
    reserved: [u32; 6],
}

/// `ARect`.
#[repr(C)]
struct Area {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

/// `WINDOW_FORMAT_RGBA_8888`.
const RGBA: i32 = 1;

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(env: Ptr, surface: Ptr) -> Ptr;
    fn ANativeWindow_release(window: Ptr);
    fn ANativeWindow_setBuffersGeometry(window: Ptr, w: i32, h: i32, format: i32) -> i32;
    fn ANativeWindow_lock(window: Ptr, out: *mut Buffer, dirty: *mut Area) -> i32;
    fn ANativeWindow_unlockAndPost(window: Ptr) -> i32;
}

#[link(name = "log")]
extern "C" {
    fn __android_log_write(level: i32, tag: *const std::ffi::c_char, text: *const std::ffi::c_char) -> i32;
}

/// Writes `text` to the system's log (`adb logcat -s hyperpane`), line by line: a line longer
/// than some 4,000 bytes is cut there.
pub fn log(text: &str) {
    for l in text.lines() {
        let line = std::ffi::CString::new(l.replace('\0', " ")).unwrap_or_default();
        unsafe { __android_log_write(4, c"hyperpane".as_ptr(), line.as_ptr()) };
    }
}

thread_local! {
    static WIN: RefCell<Option<Win>> = const { RefCell::new(None) };
    static ASKED: RefCell<Asked> = const { RefCell::new(Asked { timers: Vec::new(), input: Vec::new() }) };
    static ANIMATE: Cell<bool> = const { Cell::new(false) };
    static CLOSE: Cell<bool> = const { Cell::new(false) };
    static PLACE: RefCell<Place> = RefCell::new(Place::default());
    static CLIP: RefCell<Clip> = const { RefCell::new(Clip { text: None, copied: false }) };
}

/// What an app asked for through [`Ctx`], done in the next frame.
struct Asked {
    /// Id, when it is due, and how often.
    timers: Vec<(usize, Instant, Duration)>,
    input: Vec<Input>,
}

enum Input {
    Key(Key, Mods),
    Text(String),
}

/// What the system says about where the app runs.
#[derive(Clone)]
struct Place {
    scale: f32,
    hz: f32,
    files: String,
    package: String,
    system: SystemSettings,
    insets: Insets,
}

impl Default for Place {
    fn default() -> Place {
        Place { scale: 1.0, hz: 60.0, files: String::new(), package: String::new(), system: SystemSettings::default(), insets: Insets::default() }
    }
}

struct Clip {
    text: Option<String>,
    copied: bool,
}

struct Clips;
impl Clipboard for Clips {
    fn get(&mut self) -> Option<String> {
        CLIP.with(|c| c.borrow().text.clone())
    }
    fn set(&mut self, s: &str) {
        CLIP.with(|c| *c.borrow_mut() = Clip { text: Some(s.to_string()), copied: true });
    }
}

/// The app's handle to its window, as on Windows.
pub struct Ctx {
    pub scale: f32,
    budget_ms: f32,
}

impl Ctx {
    /// The frame budget in milliseconds: one refresh of the display.
    pub fn frame_budget_ms(&self) -> f32 {
        self.budget_ms
    }
    /// The display's refresh rate in Hz.
    pub fn refresh_hz(&self) -> f32 {
        1000.0 / self.budget_ms
    }
    /// The system's settings now (text size, animations, dark mode).
    pub fn system(&self) -> SystemSettings {
        system_settings()
    }
    /// The parts of the screen the system draws over.
    pub fn insets(&self) -> Insets {
        PLACE.with(|p| p.borrow().insets)
    }
    /// Calls `App::timer` every `ms` milliseconds until [`Ctx::kill_timer`], as on Windows;
    /// not while the app is off the screen.
    pub fn set_timer(&self, id: usize, ms: u32) {
        let every = Duration::from_millis(ms.max(1) as u64);
        ASKED.with(|a| {
            let mut a = a.borrow_mut();
            a.timers.retain(|t| t.0 != id);
            a.timers.push((id, Instant::now() + every, every));
        });
    }
    pub fn kill_timer(&self, id: usize) {
        ASKED.with(|a| a.borrow_mut().timers.retain(|t| t.0 != id));
    }
    pub fn post_char(&self, ch: char) {
        self.post_text(&ch.to_string());
    }
    pub fn post_text(&self, s: &str) {
        ASKED.with(|a| a.borrow_mut().input.push(Input::Text(s.to_string())));
    }
    pub fn post_key(&self, key: Key) {
        self.post_key_with(key, Mods::NONE);
    }
    pub fn post_key_with(&self, key: Key, mods: Mods) {
        ASKED.with(|a| a.borrow_mut().input.push(Input::Key(key, mods)));
    }
    /// Starts or stops the frame clock: while on, `App::frame` runs once per display refresh.
    pub fn animate(&self, on: bool) {
        ANIMATE.with(|a| a.set(on));
    }
    /// Closes the app's screen.
    pub fn close(&self) {
        CLOSE.with(|c| c.set(true));
    }
    /// Nothing here: the app has the whole screen.
    pub fn set_mode(&self, _mode: WindowMode) {}
    /// Nothing here: there is no title bar.
    pub fn set_title_bar_height(&self, _h: f32) {}
    /// Nothing here: the screen has the size it has.
    pub fn set_size(&self, _w: f32, _h: f32) {}
}

pub fn system_settings() -> SystemSettings {
    PLACE.with(|p| p.borrow().system.clone())
}

pub(super) fn display_hz() -> f32 {
    PLACE.with(|p| p.borrow().hz)
}

/// The folder where the app keeps its own files.
pub fn data_dir() -> PathBuf {
    PLACE.with(|p| p.borrow().files.clone().into())
}

/// The app's own name in the system, as its manifest has it (`dev.hyperpane.tasks`).
pub fn package() -> String {
    PLACE.with(|p| p.borrow().package.clone())
}

/// Hands the app its window. Unlike on Windows this returns at once, with 0: the system calls
/// from here on. The title bar's buttons are the app's to leave out; a phone has none.
pub fn run(opts: Options, ui: Ui, bar: impl Into<Option<TitleBar>>, app: Box<dyn App>) -> i32 {
    run_mode(opts, WindowMode::Normal, ui, bar, app)
}

pub fn run_mode(_opts: Options, _mode: WindowMode, ui: Ui, _bar: impl Into<Option<TitleBar>>, app: Box<dyn App>) -> i32 {
    ANIMATE.with(|a| a.set(false));
    CLOSE.with(|c| c.set(false));
    ASKED.with(|a| *a.borrow_mut() = Asked { timers: Vec::new(), input: Vec::new() });
    let scale = PLACE.with(|p| p.borrow().scale);
    let mut win = Win { ui, app, scale, w: 0, h: 0, pixels: Vec::new(), scratch: Vec::new(), surface: None, stale: true, clock: None, blinked: Instant::now(), input_at: None, typed: (None, 0) };
    win.apply_system();
    win.apply_insets();
    WIN.with(|w| *w.borrow_mut() = Some(win));
    0
}

struct Surface(Ptr);
impl Drop for Surface {
    fn drop(&mut self) {
        unsafe { ANativeWindow_release(self.0) };
    }
}

struct Win {
    ui: Ui,
    app: Box<dyn App>,
    scale: f32,
    /// The surface's size, device pixels.
    w: i32,
    h: i32,
    /// The whole picture, RGBA.
    pixels: Vec<u8>,
    scratch: Vec<u8>,
    surface: Option<Surface>,
    /// The surface has none of the picture yet.
    stale: bool,
    /// When the frame clock started, and its last frame.
    clock: Option<(f64, f64)>,
    blinked: Instant,
    /// The field the keyboard types in and a hash of its text, as the keyboard knows them.
    typed: (Option<Id>, u64),
    input_at: Option<Instant>,
}

/// How long the caret shows, and then does not.
const BLINK: Duration = Duration::from_millis(500);

impl Win {
    fn ctx(&self) -> Ctx {
        Ctx { scale: self.scale, budget_ms: crate::layers::frame_budget_ms(display_hz()) }
    }

    fn dispatch(&mut self, events: Vec<UiEvent>) {
        let ctx = self.ctx();
        for e in events {
            self.app.event(&mut self.ui, e, &ctx);
        }
    }

    fn apply_system(&mut self) {
        let s = system_settings();
        if s.text_scale != crate::text::text_scale() {
            crate::text::set_text_scale(s.text_scale);
            self.ui.text_scale_changed();
        }
        self.ui.set_caret_width(2.0);
        let ctx = self.ctx();
        self.app.system_changed(&mut self.ui, &s, &ctx);
        self.ui.damage_all();
    }

    fn apply_insets(&mut self) {
        let ctx = self.ctx();
        self.app.insets_changed(&mut self.ui, ctx.insets(), &ctx);
        self.ui.layout();
        // The keyboard came up: what is being typed in stays in view.
        if let Some(f) = self.ui.focused_field() {
            self.ui.scroll_into_view(f);
        }
    }

    fn key(&mut self, key: Key, mods: Mods) -> bool {
        self.input_at.get_or_insert_with(Instant::now);
        self.show_caret();
        let ctx = self.ctx();
        if self.app.key(&mut self.ui, key, mods, &ctx) {
            return true;
        }
        let ev = self.ui.key(key, mods, &mut Clips);
        self.typed_in(ev);
        true
    }

    fn text(&mut self, s: &str) {
        self.input_at.get_or_insert_with(Instant::now);
        self.show_caret();
        if self.ui.focused_takes_text() {
            let ev = self.ui.insert_text(s);
            self.typed_in(ev);
        } else {
            let ctx = self.ctx();
            self.app.text(&mut self.ui, s, &ctx);
        }
    }

    /// The keyboard itself changed the text: it knows, and the app hears of it.
    fn typed_in(&mut self, events: Vec<UiEvent>) {
        self.input_at.get_or_insert_with(Instant::now);
        self.show_caret();
        self.typed = self.typing();
        self.dispatch(events);
    }

    /// The focused field and a hash of what is in it (not the text: it may be a password).
    fn typing(&self) -> (Option<Id>, u64) {
        let id = self.ui.focused_field();
        let mut h = DefaultHasher::new();
        if let Some(f) = id.and_then(|id| self.ui.field_ref(id)) {
            (&f.edit.text, &f.edit.preedit).hash(&mut h);
        }
        (id, h.finish())
    }

    fn show_caret(&mut self) {
        self.blinked = Instant::now();
        if !self.ui.caret_on {
            self.ui.blink();
        }
    }

    /// One refresh of the display, at `t` seconds on the clock touches use: what is due, then
    /// layout, drawing and showing.
    fn frame(&mut self, t: f64) {
        let input = ASKED.with(|a| std::mem::take(&mut a.borrow_mut().input));
        for i in input {
            match i {
                Input::Key(k, m) => {
                    self.key(k, m);
                }
                Input::Text(s) => self.text(&s),
            }
        }
        let now = Instant::now();
        let due: Vec<usize> = ASKED.with(|a| {
            let mut a = a.borrow_mut();
            let due = a.timers.iter_mut().filter(|t| t.1 <= now);
            due.map(|t| {
                t.1 = now + t.2;
                t.0
            })
            .collect()
        });
        let ctx = self.ctx();
        for id in due {
            self.app.timer(&mut self.ui, id, &ctx);
        }
        if self.ui.focused_field().is_some() && self.blinked.elapsed() >= BLINK {
            self.blinked = now;
            self.ui.blink();
        }
        self.ui.touch_frame(t);
        if ANIMATE.with(|a| a.get()) {
            let (start, last) = *self.clock.get_or_insert((t, t));
            self.app.frame(&mut self.ui, t - start, t - last, &ctx);
            self.clock = Some((start, t));
        } else {
            self.clock = None;
        }
        // What an event changes may raise another, but not for ever.
        for _ in 0..8 {
            let events = self.ui.take_events();
            if events.is_empty() {
                break;
            }
            self.dispatch(events);
        }
        self.draw();
    }

    fn draw(&mut self) {
        if self.surface.is_none() || self.w <= 0 || self.h <= 0 {
            return;
        }
        let t = Instant::now();
        let ctx = self.ctx();
        self.ui.layer_cx.budget_ms = ctx.budget_ms;
        self.ui.layout();
        self.app.placed(&self.ui, &ctx);
        let damage = crate::damage::merge(self.ui.take_damage(), crate::damage::MAX_RECTS);
        if damage.is_empty() && !self.stale {
            return;
        }
        let rects: Vec<(i32, i32, i32, i32)> = damage.iter().map(|r| crate::skia::device_rect(r, self.scale, self.w, self.h)).filter(|r| r.0 < r.2 && r.1 < r.3).collect();
        crate::skia::render_rects(&self.ui, &mut self.pixels, self.w as u32, self.h as u32, &rects, self.scale, false, &mut self.scratch);
        self.ui.estimate_gpu_costs(self.scale);
        self.ui.end_frame();
        let render_ms = t.elapsed().as_secs_f64() * 1000.0;
        if self.stale || !rects.is_empty() {
            self.show(&rects);
        }
        let px = rects.iter().map(|r| (r.2 - r.0) as u64 * (r.3 - r.1) as u64).sum();
        let frame = FrameStats { rects: rects.len(), pixels: px, input_at: self.input_at.take(), render_ms, presented_at: Instant::now() };
        self.app.presented(&mut self.ui, &frame, &ctx);
    }

    /// Copies the changed part of the picture into the surface and shows it.
    fn show(&mut self, rects: &[(i32, i32, i32, i32)]) {
        let Some(surface) = &self.surface else { return };
        let whole = Area { left: 0, top: 0, right: self.w, bottom: self.h };
        let mut part = match rects.iter().copied().reduce(|a, b| (a.0.min(b.0), a.1.min(b.1), a.2.max(b.2), a.3.max(b.3))) {
            Some((left, top, right, bottom)) if !self.stale => Area { left, top, right, bottom },
            _ => whole,
        };
        let mut buffer = Buffer { width: 0, height: 0, stride: 0, format: 0, bits: std::ptr::null_mut(), reserved: [0; 6] };
        if unsafe { ANativeWindow_lock(surface.0, &mut buffer, &mut part) } != 0 {
            self.stale = true;
            return;
        }
        if !buffer.bits.is_null() && buffer.format == RGBA {
            // Android says what it wants redrawn, which may be all of it.
            let (l, r) = (part.left.clamp(0, self.w), part.right.min(self.w).min(buffer.width));
            let (top, bottom) = (part.top.clamp(0, self.h), part.bottom.min(self.h).min(buffer.height));
            if l < r {
                for y in top..bottom {
                    let from = &self.pixels[(y as usize * self.w as usize + l as usize) * 4..][..(r - l) as usize * 4];
                    // Safety: the buffer has `height` rows of `stride` pixels of 4 bytes, and
                    // is ours until it is posted; the row is within both.
                    unsafe { std::ptr::copy_nonoverlapping(from.as_ptr(), (buffer.bits as *mut u8).add((y as usize * buffer.stride as usize + l as usize) * 4), from.len()) };
                }
            }
        }
        self.stale = unsafe { ANativeWindow_unlockAndPost(surface.0) } != 0;
    }

    /// Back: closes what is open above the screen, else asks the app.
    fn back(&mut self) -> bool {
        if self.ui.top_overlay_closes() {
            let ev = self.ui.key(Key::Escape, Mods::NONE, &mut Clips);
            self.dispatch(ev);
            return true;
        }
        let ctx = self.ctx();
        self.app.back(&mut self.ui, &ctx)
    }
}

/// Runs `f` on the window. Nothing yet, or called from within itself: `other`.
fn with<R>(other: R, f: impl FnOnce(&mut Win) -> R) -> R {
    WIN.with(|w| match w.try_borrow_mut() {
        Ok(mut w) => match w.as_mut() {
            Some(w) => f(w),
            None => other,
        },
        Err(_) => other,
    })
}

// ---- Java's side: `dev.hyperpane.Native`. Every name, argument and result here is matched
// against `Native.java` by `tests/android_contract.rs`.

/// Slots of Java's function table (`JNINativeInterface`, in the order the JNI specification
/// fixes). The same test checks them against the NDK's `jni.h` when there is one.
pub const NEW_STRING: usize = 163;
pub const GET_STRING_LENGTH: usize = 164;
pub const GET_STRING_REGION: usize = 220;

/// Function `slot` of the table of `env`.
///
/// # Safety
/// `env` is the calling thread's `JNIEnv*`.
unsafe fn table(env: Ptr, slot: usize) -> *const c_void {
    unsafe { *(*(env as *const *const *const c_void)).add(slot) }
}

/// A Java string's text.
fn text_in(env: Ptr, s: Ptr) -> String {
    if s.is_null() {
        return String::new();
    }
    type Length = unsafe extern "system" fn(Ptr, Ptr) -> i32;
    type Region = unsafe extern "system" fn(Ptr, Ptr, i32, i32, *mut u16);
    // Safety: Java passed `env` and `s` to the function that asks, and the slots have these types.
    unsafe {
        let length: Length = std::mem::transmute(table(env, GET_STRING_LENGTH));
        let region: Region = std::mem::transmute(table(env, GET_STRING_REGION));
        let n = length(env, s).max(0);
        let mut units = vec![0u16; n as usize];
        region(env, s, 0, n, units.as_mut_ptr());
        String::from_utf16_lossy(&units)
    }
}

/// A new Java string.
fn text_out(env: Ptr, s: &str) -> Ptr {
    type New = unsafe extern "system" fn(Ptr, *const u16, i32) -> Ptr;
    let units: Vec<u16> = s.encode_utf16().collect();
    // Safety: as in `text_in`; Java copies the units.
    unsafe {
        let new: New = std::mem::transmute(table(env, NEW_STRING));
        new(env, units.as_ptr(), units.len() as i32)
    }
}

/// What the Java layer does after a frame.
pub const NEXT_FRAME: i32 = 1;
pub const KEYBOARD: i32 = 2;
pub const FINISH: i32 = 4;
/// The app's background is dark: light icons in the system's bars.
pub const DARK: i32 = 8;
/// The field with the keyboard has several lines.
pub const LINES: i32 = 16;
/// It hides what is typed.
pub const SECRET: i32 = 32;

/// Called by [`crate::android_main!`]: starts the app unless it runs already (its screen came back).
#[doc(hidden)]
pub fn start(env: Ptr, files: Ptr, package: Ptr, main: fn()) {
    if WIN.with(|w| w.borrow().is_some()) {
        return;
    }
    std::panic::set_hook(Box::new(|p| log(&format!("panic: {p}"))));
    PLACE.with(|p| {
        let mut p = p.borrow_mut();
        (p.files, p.package) = (text_in(env, files), text_in(env, package));
    });
    main();
}

/// Names the function that builds an app's screen and calls `platform::run`: what `main` is
/// elsewhere. In a `cdylib`; does nothing on other systems.
#[macro_export]
macro_rules! android_main {
    ($main:path) => {
        #[no_mangle]
        pub extern "system" fn Java_dev_hyperpane_Native_start(env: *mut ::std::ffi::c_void, _class: *mut ::std::ffi::c_void, files: *mut ::std::ffi::c_void, package: *mut ::std::ffi::c_void) {
            $crate::platform::start(env, files, package, $main);
        }
    };
}

/// The screen and the system's settings, before `start` and whenever they change.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_settings(_env: Ptr, _class: Ptr, density: f32, hz: f32, font_scale: f32, dark: u8, animations: u8) {
    // Asked again every time the app comes to the front. The app hears of it only when something
    // did change: it may build its page anew then, and what is being typed would be lost.
    let changed = PLACE.with(|p| {
        let mut p = p.borrow_mut();
        p.hz = if hz > 1.0 { hz } else { 60.0 };
        let scale = if density > 0.0 { density } else { 1.0 };
        let system = SystemSettings { text_scale: font_scale.clamp(0.8, 2.25), dark_apps: dark != 0, animations: animations != 0, ..SystemSettings::default() };
        let scaled = std::mem::replace(&mut p.scale, scale) != scale;
        std::mem::replace(&mut p.system, system.clone()) != system || scaled
    });
    if !changed {
        return;
    }
    with((), |w| {
        let (scale, size) = (PLACE.with(|p| p.borrow().scale), (w.w, w.h));
        w.scale = scale;
        w.ui.size = (size.0 as f32 / scale, size.1 as f32 / scale);
        w.apply_system();
    });
}

/// The surface to draw into and its size; null when it is taken away.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_surface(env: Ptr, _class: Ptr, surface: Ptr, width: i32, height: i32) {
    with((), |w| {
        w.surface = None;
        if surface.is_null() || width <= 0 || height <= 0 {
            // Out of sight: the picture's memory goes back, some 10 MB.
            w.pixels = Vec::new();
            w.scratch = Vec::new();
            (w.w, w.h) = (0, 0);
            return;
        }
        // Safety: Java passed its thread's `env` and a live surface.
        let window = unsafe { ANativeWindow_fromSurface(env, surface) };
        if window.is_null() {
            return;
        }
        unsafe { ANativeWindow_setBuffersGeometry(window, width, height, RGBA) };
        w.surface = Some(Surface(window));
        (w.w, w.h) = (width, height);
        w.pixels = vec![0; width as usize * height as usize * 4];
        w.ui.size = (width as f32 / w.scale, height as f32 / w.scale);
        w.ui.damage_all();
        w.stale = true;
    });
}

/// What the system's bars, the cut-out and the keyboard cover, in device pixels.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_insets(_env: Ptr, _class: Ptr, left: i32, top: i32, right: i32, bottom: i32, keyboard: i32) {
    let changed = PLACE.with(|p| {
        let mut p = p.borrow_mut();
        let s = p.scale;
        let now = Insets { left: left as f32 / s, top: top as f32 / s, right: right as f32 / s, bottom: bottom as f32 / s, keyboard: keyboard as f32 / s };
        std::mem::replace(&mut p.insets, now) != now
    });
    if changed {
        with((), |w| w.apply_insets());
    }
}

/// The first finger: 0 down, 1 up, 2 moved, 3 taken away; device pixels, nanoseconds on the
/// frames' clock.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_touch(_env: Ptr, _class: Ptr, action: i32, x: f32, y: f32, nanos: i64) {
    with((), |w| {
        let (x, y, t) = (x / w.scale, y / w.scale, nanos as f64 / 1e9);
        w.input_at.get_or_insert_with(Instant::now);
        match action {
            0 => {
                w.show_caret();
                w.ui.touch_down(x, y, t);
            }
            1 => {
                if let Some(e) = w.ui.touch_up(x, y, t) {
                    w.dispatch(vec![e]);
                }
            }
            2 => w.ui.touch_move(x, y, t),
            _ => w.ui.touch_cancel(),
        }
    });
}

/// A mouse's or touch pad's wheel, in notches (up is positive).
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_wheel(_env: Ptr, _class: Ptr, x: f32, y: f32, notches: f32) {
    with((), |w| {
        let s = w.scale;
        w.ui.wheel(x / s, y / s, notches);
    });
}

/// A key press, with what is on the clipboard for a paste. Whether it was one of ours.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_key(env: Ptr, _class: Ptr, code: i32, mods: i32, clipboard: Ptr) -> u8 {
    let mods = Mods { shift: mods & 1 != 0, ctrl: mods & 2 != 0, alt: mods & 4 != 0 };
    let Some(key) = key_of(code, mods) else { return 0 };
    if !clipboard.is_null() {
        let text = text_in(env, clipboard);
        CLIP.with(|c| *c.borrow_mut() = Clip { text: Some(text), copied: false });
    }
    with(0, |w| w.key(key, mods) as u8)
}

/// What the app copied since this was last asked, or null.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_copied(env: Ptr, _class: Ptr) -> Ptr {
    let text = CLIP.with(|c| {
        let mut c = c.borrow_mut();
        if std::mem::take(&mut c.copied) { c.text.clone() } else { None }
    });
    text.map_or(std::ptr::null_mut(), |t| text_out(env, &t))
}

/// Whether typed text would go into a field.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_takesText(_env: Ptr, _class: Ptr) -> u8 {
    with(0, |w| w.ui.focused_field().is_some() as u8)
}

/// Whether the finger that just left was for the field that has the keyboard.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_touchedField(_env: Ptr, _class: Ptr) -> u8 {
    with(0, |w| w.ui.touched_field() as u8)
}

/// Typed text.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_text(env: Ptr, _class: Ptr, text: Ptr) {
    let text = text_in(env, text);
    with((), |w| w.text(&text));
}

/// Where the keyboard types ([`Ui::typing_at`]): 0 for the start of the selection, 1 for its
/// end, 2 for how much is being composed. -1: in no field.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_at(_env: Ptr, _class: Ptr, what: i32) -> i32 {
    with(-1, |w| w.ui.typing_at().map_or(-1, |(start, end, composed)| [start, end, composed][what as usize] as i32))
}

/// The text around it ([`Ui::typing_text`]): 0 before, 1 after, 2 selected.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_around(env: Ptr, _class: Ptr, what: i32, most: i32) -> Ptr {
    let piece = [Piece::Before, Piece::After, Piece::Selected][what as usize];
    let text = with(String::new(), |w| w.ui.typing_text(piece, most.max(0) as usize));
    text_out(env, &text)
}

/// The keyboard moves the caret or selects.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_select(_env: Ptr, _class: Ptr, start: i32, end: i32) {
    with((), |w| {
        w.show_caret();
        w.ui.typing_select(start.max(0) as usize, end.max(0) as usize);
    });
}

/// It takes out what is between two places...
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_erase(_env: Ptr, _class: Ptr, start: i32, end: i32) {
    with((), |w| {
        let ev = w.ui.typing_erase(start.max(0) as usize, end.max(0) as usize);
        w.typed_in(ev);
    });
}

/// ...or this much before and after the caret.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_eraseAround(_env: Ptr, _class: Ptr, before: i32, after: i32) {
    with((), |w| {
        let ev = w.ui.typing_erase_around(before.max(0) as usize, after.max(0) as usize);
        w.typed_in(ev);
    });
}

/// Text still being composed, shown at the caret; empty ends it.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_compose(env: Ptr, _class: Ptr, text: Ptr) {
    let text = text_in(env, text);
    with((), |w| {
        w.show_caret();
        w.ui.set_preedit(&text);
        w.typed = w.typing();
    });
}

/// Whether something else than the keyboard changed the text it types in, since this was last
/// asked: the app emptied the field after "Send", or a tap finished a word. The keyboard has
/// to start again, or it would add that word a second time.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_retyped(_env: Ptr, _class: Ptr) -> u8 {
    with(0, |w| {
        let now = w.typing();
        (std::mem::replace(&mut w.typed, now) != now) as u8
    })
}

/// Back. Whether it was used here.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_back(_env: Ptr, _class: Ptr) -> u8 {
    with(0, |w| w.back() as u8)
}

/// The app leaves the screen: it saves now, as nothing is said before it is ended.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_left(_env: Ptr, _class: Ptr) {
    with((), |w| {
        w.ui.touch_cancel();
        let ctx = w.ctx();
        w.app.left_screen(&mut w.ui, &ctx);
        w.ui.shrink();
    });
    crate::skia::trim_caller_thread();
}

/// The activity is gone for good (Back, or closed by the app): the next start builds it anew.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_ended(_env: Ptr, _class: Ptr) {
    WIN.with(|w| *w.borrow_mut() = None);
}

/// One display refresh: draws what changed. Returns what the Java layer does next (the
/// constants above).
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_frame(_env: Ptr, _class: Ptr, nanos: i64) -> i32 {
    with(0, |w| {
        w.frame(nanos as f64 / 1e9);
        let mut next = 0;
        let mut set = |on: bool, bit: i32| next |= if on { bit } else { 0 };
        set(ANIMATE.with(|a| a.get()) || w.ui.touch_wants_frames() || w.ui.has_damage() || (w.stale && w.surface.is_some()) || ASKED.with(|a| !a.borrow().input.is_empty()), NEXT_FRAME);
        let field = w.ui.focused_field().and_then(|f| w.ui.field_ref(f));
        set(field.is_some(), KEYBOARD);
        set(field.is_some_and(|f| f.multiline), LINES);
        set(field.is_some_and(|f| f.mask.is_some()), SECRET);
        set(CLOSE.with(|c| c.replace(false)), FINISH);
        let bg = w.ui.theme.bg;
        set((bg.r as u32 * 3 + bg.g as u32 * 6 + bg.b as u32) < 1280, DARK);
        next
    })
}

/// Milliseconds until something is due though nothing moves (a timer, the caret), or -1.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_due(_env: Ptr, _class: Ptr) -> i32 {
    with(-1, |w| {
        let now = Instant::now();
        let timer = ASKED.with(|a| a.borrow().timers.iter().map(|t| t.1).min());
        let caret = w.ui.focused_field().map(|_| w.blinked + BLINK);
        timer.into_iter().chain(caret).min().map_or(-1, |at| at.saturating_duration_since(now).as_millis().min(60_000) as i32)
    })
}

/// The screen as text (`access::dump`), for tests and agents that drive the app; the Java
/// layer asks only in an app that can be debugged.
#[no_mangle]
pub extern "system" fn Java_dev_hyperpane_Native_tree(env: Ptr, _class: Ptr) -> Ptr {
    #[cfg(feature = "access")]
    let tree = with(String::new(), |w| crate::access::dump(&w.ui, "app"));
    #[cfg(not(feature = "access"))]
    let tree = String::new();
    text_out(env, &tree)
}

/// Android's key codes (`KeyEvent.KEYCODE_*`). Letters and digits only with Ctrl or Alt:
/// alone they are typed text.
fn key_of(code: i32, m: Mods) -> Option<Key> {
    let chord = m.ctrl || m.alt;
    Some(match code {
        19 => Key::Up,
        20 => Key::Down,
        21 => Key::Left,
        22 => Key::Right,
        61 => Key::Tab,
        62 if !chord => Key::Space,
        66 | 160 => Key::Enter,
        67 => Key::Backspace,
        82 => Key::Menu,
        92 => Key::PageUp,
        93 => Key::PageDown,
        111 => Key::Escape,
        112 => Key::Delete,
        122 => Key::Home,
        123 => Key::End,
        124 => Key::Insert,
        134 => Key::F4,
        131..=142 => Key::F((code - 130) as u8),
        7..=16 if chord => Key::Digit((code - 7) as u8),
        29..=54 if chord => match b'A' + (code - 29) as u8 {
            b'A' if m.ctrl => Key::A,
            b'C' if m.ctrl => Key::C,
            b'V' if m.ctrl => Key::V,
            b'X' if m.ctrl => Key::X,
            b'Y' if m.ctrl => Key::Y,
            b'Z' if m.ctrl => Key::Z,
            c => Key::Letter(c as char),
        },
        _ => return None,
    })
}
