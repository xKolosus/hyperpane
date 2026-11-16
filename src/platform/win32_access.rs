//! Screen readers on Windows: the window's AccessKit adapter (UI Automation provider).
//!
//! - The adapter is created with the window and stays inactive, costing nothing, until a
//!   client (Narrator, NVDA, Inspect, a UI Automation script) sends `WM_GETOBJECT`; only
//!   then is the tree built ([`crate::access::tree_update`]).
//! - While active, the tree is sent again after every update that repainted something or
//!   moved the focus; AccessKit compares it with the last one and raises only the events
//!   for what changed.
//! - Requests (click, focus, set value…) may arrive on UI Automation's threads: they are
//!   queued and the window is woken with `WM_HP_ACCESS`, so they run on the window's thread
//!   like any input.

use crate::access::{tree_update, apply};
use crate::widgets::{Id, Ui, UiEvent};
use accesskit::{ActionHandler, ActionRequest, ActivationHandler, TreeUpdate};
use accesskit_windows::{Adapter, HWND as AkHwnd, LPARAM as AkLparam, WPARAM as AkWparam};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_APP};

/// Wakes the window to run queued accessibility requests.
pub const WM_HP_ACCESS: u32 = WM_APP + 0x4B;

pub struct Access {
    adapter: Adapter,
    queue: Arc<Mutex<Vec<ActionRequest>>>,
    title: String,
    focus: Option<Id>,
}

struct Requests {
    queue: Arc<Mutex<Vec<ActionRequest>>>,
    /// The window, as an integer: `HWND` is a pointer and not `Send`.
    hwnd: usize,
}

impl ActionHandler for Requests {
    fn do_action(&mut self, request: ActionRequest) {
        self.queue.lock().unwrap().push(request);
        unsafe { PostMessageW(self.hwnd as HWND, WM_HP_ACCESS, 0, 0) };
    }
}

struct Initial<'a> {
    ui: &'a Ui,
    scale: f32,
    title: &'a str,
}

impl ActivationHandler for Initial<'_> {
    fn request_initial_tree(&mut self) -> Option<TreeUpdate> {
        Some(tree_update(self.ui, self.scale, self.title))
    }
}

impl Access {
    /// Call before the window can receive `WM_GETOBJECT` (right after creating it).
    pub fn new(hwnd: HWND, title: &str) -> Access {
        let queue = Arc::new(Mutex::new(Vec::new()));
        let adapter = Adapter::new(AkHwnd(hwnd), false, Requests { queue: queue.clone(), hwnd: hwnd as usize });
        Access { adapter, queue, title: title.to_string(), focus: None }
    }

    /// `WM_GETOBJECT`: the provider for UI Automation, or `None` for `DefWindowProc`.
    pub fn get_object(&mut self, ui: &Ui, scale: f32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
        let mut init = Initial { ui, scale, title: &self.title };
        let r = self.adapter.handle_wm_getobject(AkWparam(wp), AkLparam(lp), &mut init)?;
        Some(r.into().0)
    }

    /// After an update: send the tree if something was repainted or the focus moved.
    pub fn changed(&mut self, ui: &Ui, scale: f32, repainted: bool) {
        if !repainted && ui.focused == self.focus {
            return;
        }
        self.focus = ui.focused;
        let title = &self.title;
        if let Some(events) = self.adapter.update_if_active(|| tree_update(ui, scale, title)) {
            events.raise();
        }
    }

    /// The window gained or lost the keyboard.
    pub fn window_focus(&mut self, focused: bool) {
        if let Some(events) = self.adapter.update_window_focus_state(focused) {
            events.raise();
        }
    }

    /// Runs the queued requests; returns the events for the app.
    pub fn run_requests(&mut self, ui: &mut Ui) -> Vec<UiEvent> {
        let requests = std::mem::take(&mut *self.queue.lock().unwrap());
        requests.iter().flat_map(|r| apply(ui, r)).collect()
    }
}
