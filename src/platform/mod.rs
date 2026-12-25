//! The platform layer: a window, input, presenting and the event loop. Only this module
//! knows the operating system; widgets, layout, text and drawing do not. Today there are two
//! backends, Win32 (`win32.rs`) and Android (`android.rs`, with the thin Java layer in
//! `android/java`). A macOS (AppKit + CoreGraphics blit) or Linux (Wayland/X11 shared-memory
//! buffer) backend would provide the same items, `run` and `Ctx`, with the clipboard, IME and
//! DPI handling behind them, driving the same `Ui`.
//!
//! On other systems the rest of the library builds and draws offscreen
//! ([`crate::skia::render_offscreen`]), and there is no `run`: an app that opens a window does
//! not compile there, rather than start without one.

use crate::widgets::{Id, Key, Mods, Ui, UiEvent};
use std::time::Instant;

#[cfg(windows)]
mod win32;
#[cfg(windows)]
pub use win32::{run, run_mode, startup_marks, startup_memory, system_settings, Ctx};

/// The window, as [`App`] gets it. This system has no window yet, so there is never one.
#[cfg(not(any(windows, target_os = "android")))]
pub enum Ctx {}

#[cfg(target_os = "android")]
mod android;
#[cfg(target_os = "android")]
pub use android::{data_dir, log, package, run, run_mode, start, system_settings, Ctx};

/// The refresh rate, in Hz, of the primary display (the compositor's rate), for benchmark
/// rows taken without a window: a frame budget is one refresh (`layers::frame_budget_ms`).
/// A window asks for its own display's rate through `Ctx::frame_budget_ms`.
pub fn primary_refresh_hz() -> f32 {
    #[cfg(windows)]
    {
        win32::display_refresh_hz(std::ptr::null_mut())
    }
    #[cfg(target_os = "android")]
    {
        android::display_hz()
    }
    #[cfg(not(any(windows, target_os = "android")))]
    {
        60.0
    }
}

/// The title bar's widgets, which the window answers hit-tests and clicks for.
pub struct TitleBar {
    /// Logical height.
    pub height: f32,
    pub min: Id,
    pub max: Id,
    pub close: Id,
}

pub struct Options {
    pub title: String,
    /// Logical client size.
    pub width: f32,
    pub height: f32,
    pub min_width: f32,
    pub min_height: f32,
    /// Open maximised (small screens: a 1366×768 laptop has no room for a window).
    pub maximized: bool,
}

/// How the window sits on the screen.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum WindowMode {
    /// A normal window: title bar, resize edges, Snap Layouts.
    #[default]
    Normal,
    /// Borderless over the whole monitor it is on (F11-style); leaving it restores the
    /// window where it was.
    Fullscreen,
    /// Fullscreen, always on top, and fixed: no moving, resizing or minimising, and the
    /// title-bar buttons, Alt+F4 and the system menu do nothing unless `allow_close`. The app
    /// itself can still close with `Ctx::close`. An app cannot block Ctrl+Alt+Del or the
    /// Windows key: for a locked-down device, run it under Windows' Assigned Access (kiosk
    /// mode), which this complements.
    Kiosk(Kiosk),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Kiosk {
    /// Alt+F4 and the close button close the window.
    pub allow_close: bool,
    /// Keep the display on and the PC awake while the window lives.
    pub keep_awake: bool,
}

impl Default for Kiosk {
    fn default() -> Kiosk {
        Kiosk { allow_close: false, keep_awake: true }
    }
}

/// What the system asks of the app's look, the same on every platform: high contrast (with
/// its colours), how much bigger text should be, whether animations are wanted. Read it with
/// `platform::system_settings()` when building a screen; the window applies the text scale
/// and the high-contrast flag itself and tells the app through [`App::system_changed`].
#[derive(Clone, Debug, PartialEq)]
pub struct SystemSettings {
    /// A contrast theme is on, with these colours (map the app's palette onto them,
    /// [`crate::Theme::system_contrast`]).
    pub high_contrast: Option<crate::theme::SystemColors>,
    /// Text size factor: 1.0 to 2.25 (Windows: Accessibility, Text size).
    pub text_scale: f32,
    /// Animations wanted (Windows: "Show animations in Windows"); when false, show end
    /// states instead of tweening.
    pub animations: bool,
    /// The text cursor's width in device pixels, 1 to 20 (Windows: Accessibility, Text
    /// cursor, thickness). The window draws fields' carets with it.
    pub caret_width: u32,
    /// The user picked dark mode for apps (Windows: Personalisation, Colours, "Choose your
    /// app mode"). The window leaves the palette to the app: pick a dark or light theme
    /// from it, in [`App::system_changed`] for changes while running.
    pub dark_apps: bool,
}

impl Default for SystemSettings {
    fn default() -> SystemSettings {
        SystemSettings { high_contrast: None, text_scale: 1.0, animations: true, caret_width: 1, dark_apps: false }
    }
}

/// How much of each edge of the screen the system draws over, in logical pixels: a phone's
/// status and navigation bars and its camera cut-out, and its on-screen keyboard. All zero in
/// a window on a desktop.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
    /// How far the keyboard reaches up from the bottom edge, over the bar there; 0 when it is down.
    pub keyboard: f32,
}

/// One presented frame.
pub struct FrameStats {
    pub rects: usize,
    pub pixels: u64,
    /// When the input that caused this frame arrived (WM_CHAR, WM_KEYDOWN, mouse).
    pub input_at: Option<Instant>,
    /// Layout and rendering of the damaged rectangles.
    pub render_ms: f64,
    /// After `BitBlt` and `GdiFlush`: the pixels are in the window's surface.
    pub presented_at: Instant,
}

/// What the app implements; the platform calls it on its event loop.
pub trait App {
    /// A key press before the focused widget sees it: shortcuts (F keys, Ctrl+letter) and
    /// moving between cells. Return true when the app handled it; the widget then never
    /// sees it. Typed text does not come here: it goes to the focused widget.
    fn key(&mut self, _ui: &mut Ui, _key: Key, _mods: Mods, _ctx: &Ctx) -> bool {
        false
    }
    /// Typed text while no field or choice has the keyboard (a row is selected, say):
    /// the app may start an edit with it.
    fn text(&mut self, _ui: &mut Ui, _text: &str, _ctx: &Ctx) {}
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, ctx: &Ctx);
    /// Ctrl, Shift or Alt was pressed or released (and all count as released when the window
    /// loses the keyboard): for hints shown while Ctrl is held, say.
    fn modifiers(&mut self, _ui: &mut Ui, _mods: crate::widgets::Mods, _ctx: &Ctx) {}
    /// Once per display frame while animating (`Ctx::animate(true)`), paced by the
    /// compositor: `t` seconds since animating started, `dt` since the last frame. Change the
    /// tree or mark custom nodes dirty; only what changed is repainted.
    fn frame(&mut self, _ui: &mut Ui, _t: f64, _dt: f64, _ctx: &Ctx) {}
    fn timer(&mut self, _ui: &mut Ui, _id: usize, _ctx: &Ctx) {}
    /// Once before the first frame and whenever the user changes a system setting that
    /// affects the look (contrast theme, text size, animations). The window has already
    /// applied the text scale and the high-contrast flag; rebuild or recolour here (for
    /// example `Theme::system_contrast` when `settings.high_contrast` is set).
    fn system_changed(&mut self, _ui: &mut Ui, _settings: &SystemSettings, _ctx: &Ctx) {}
    fn presented(&mut self, _ui: &mut Ui, _frame: &FrameStats, _ctx: &Ctx) {}
    /// After every layout, before anything is painted (also when nothing has to be): every
    /// node's rectangle is final. For moving something that is not drawn by Hyperpane, such
    /// as another program's view in a child window (`Ctx::hwnd`), with the node that holds
    /// its place. It runs often: do nothing when nothing moved.
    fn placed(&mut self, _ui: &Ui, _ctx: &Ctx) {}
    /// What the system covers changed ([`Insets`]): once at the start, when the phone turns, and
    /// when its keyboard comes and goes. Keeps the whole tree in the free part unless the app
    /// takes it over, to draw behind the bars.
    fn insets_changed(&mut self, ui: &mut Ui, insets: Insets, _ctx: &Ctx) {
        ui.set_pad(ui.root, [insets.left, insets.top, insets.right, insets.bottom.max(insets.keyboard)]);
    }
    /// A phone's Back, with nothing open that it closes: return true when the app used it (it
    /// went a page back), else the system leaves the app.
    fn back(&mut self, _ui: &mut Ui, _ctx: &Ctx) -> bool {
        false
    }
    /// The app left a phone's screen. Save here: the system may end the app from now on
    /// without another word. It comes each time, so be quick and safe to repeat.
    fn left_screen(&mut self, _ui: &mut Ui, _ctx: &Ctx) {}
    /// Windows is ending the session (sign-out, restart or shut-down; `WM_ENDSESSION` with
    /// wParam TRUE). Save here: once this returns, Windows may end the process at any moment,
    /// so `run` may never return and nothing after it, nor any `Drop`, is sure to run. The
    /// window calls this on its own thread, before it answers the message. The session can no
    /// longer be stopped at this point, and the app will not be called again.
    fn end_session(&mut self, _ui: &mut Ui, _ctx: &Ctx) {}
}

