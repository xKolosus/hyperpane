//! Windows ending the session (sign-out, restart, shut-down): the window calls
//! `App::end_session` before it answers `WM_ENDSESSION`, since Windows may end the process
//! at any moment after, so `run` returning (or `Drop`) is too late to save. A real window
//! on its own thread, sent the messages from this one, as Windows sends them.

#![cfg(windows)]

#[allow(dead_code)]
#[path = "../examples/common/screen.rs"]
mod screen;

use hyperpane::platform::{self, App, Ctx, Options, TitleBar};
use hyperpane::widgets::{Style, Ui, UiEvent};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, SendMessageW, WM_CLOSE, WM_ENDSESSION, WM_QUERYENDSESSION};

struct Saver {
    saved: Arc<AtomicUsize>,
}

impl App for Saver {
    fn event(&mut self, _ui: &mut Ui, _ev: UiEvent, _ctx: &Ctx) {}
    fn end_session(&mut self, _ui: &mut Ui, _ctx: &Ctx) {
        // Slow on purpose: the sender must still be waiting when this finishes.
        std::thread::sleep(Duration::from_millis(150));
        self.saved.fetch_add(1, Ordering::SeqCst);
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

#[test]
fn the_app_saves_before_the_window_answers_end_session() {
    let saved = Arc::new(AtomicUsize::new(0));
    let title = format!("hyperpane end-session test {}", std::process::id());
    let window = {
        let (saved, title) = (saved.clone(), title.clone());
        std::thread::spawn(move || {
            let mut ui = Ui::new(screen::theme());
            let (min, max, close) = (ui.row(ui.root, Style::new()), ui.row(ui.root, Style::new()), ui.row(ui.root, Style::new()));
            let bar = TitleBar { height: 0.0, min, max, close };
            let opts = Options { title, width: 320.0, height: 200.0, min_width: 200.0, min_height: 100.0, maximized: false };
            platform::run(opts, ui, bar, Box::new(Saver { saved }))
        })
    };
    let name = wide(&title);
    let start = Instant::now();
    let hwnd = loop {
        let h = unsafe { FindWindowW(std::ptr::null(), name.as_ptr()) };
        if !h.is_null() {
            break h;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "the window never appeared");
        std::thread::sleep(Duration::from_millis(20));
    };
    unsafe {
        // Windows asks first; the window agrees (TRUE) and the app is not called yet.
        assert_ne!(SendMessageW(hwnd, WM_QUERYENDSESSION, 0, 0), 0, "the window agrees to end the session");
        assert_eq!(saved.load(Ordering::SeqCst), 0, "asking is not ending");
        // A cancelled shut-down (wParam FALSE) does not end anything.
        SendMessageW(hwnd, WM_ENDSESSION, 0, 0);
        assert_eq!(saved.load(Ordering::SeqCst), 0, "a cancelled shut-down saves nothing");
        // The session ends: by the time the window answers, the app has saved.
        SendMessageW(hwnd, WM_ENDSESSION, 1, 0);
        assert_eq!(saved.load(Ordering::SeqCst), 1, "the app saved before the window answered WM_ENDSESSION");
        PostMessageW(hwnd, WM_CLOSE, 0, 0);
    }
    assert_eq!(window.join().expect("the window thread"), 0);
    assert_eq!(saved.load(Ordering::SeqCst), 1, "saved once");
}
