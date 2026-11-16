//! `hyperpane-settings`: the settings sample in a window. Ctrl+D switches light and dark.
//!
//! `--selftest`: with a toggle focused, posts the WM_KEYDOWN a real Space key sends (scan
//! code included, so TranslateMessage makes its WM_CHAR too) to its own window, then checks
//! that the toggle flipped and that no stray space reached the app as typed text; then types
//! a word into the Name field to check text still arrives there. Writes
//! `out/settings-selftest.json` and closes.
#![windows_subsystem = "windows"]

#[path = "common/screen.rs"]
mod screen;
#[path = "common/settings.rs"]
mod settings;

use hyperpane::platform::{self, App, Ctx, FrameStats, Options, SystemSettings, TitleBar};
use hyperpane::widgets::{Mods, Ui, UiEvent};

const T_SPACE: usize = 100;
const T_TYPE: usize = 101;
const T_DONE: usize = 102;

struct Settings {
    ids: settings::Ids,
    st: settings::State,
    selftest: bool,
    started: bool,
    stray: String,
    mods_seen: Vec<Mods>,
    toggle_before: bool,
}

/// What a real key press posts: WM_KEYDOWN with its scan code, so TranslateMessage also makes
/// the WM_CHAR a keyboard would.
fn post_real_key(ctx: &Ctx, vk: u16, scan: u32) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_KEYDOWN, WM_KEYUP};
    unsafe {
        PostMessageW(ctx.hwnd(), WM_KEYDOWN, vk as usize, (1 | scan << 16) as isize);
        PostMessageW(ctx.hwnd(), WM_KEYUP, vk as usize, (1 | scan << 16 | 0xC000_0000) as isize);
    }
}

impl App for Settings {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        if settings::handle(ui, &self.ids, &mut self.st, ev) {
            settings::rebuild(ui, &mut self.ids, &self.st);
        }
    }

    /// A contrast theme or the text size changed: the page is built again in the system's
    /// colours (the window has already applied the text size).
    fn system_changed(&mut self, ui: &mut Ui, s: &SystemSettings, _ctx: &Ctx) {
        if self.st.contrast != s.high_contrast || s.text_scale != 1.0 {
            self.st.contrast = s.high_contrast;
            settings::rebuild(ui, &mut self.ids, &self.st);
        }
    }

    fn text(&mut self, _ui: &mut Ui, text: &str, _ctx: &Ctx) {
        self.stray.push_str(text);
    }

    fn modifiers(&mut self, _ui: &mut Ui, mods: Mods, _ctx: &Ctx) {
        self.mods_seen.push(mods);
    }

    fn presented(&mut self, _ui: &mut Ui, _f: &FrameStats, ctx: &Ctx) {
        if self.selftest && !self.started {
            self.started = true;
            ctx.set_timer(T_SPACE, 400);
        }
    }

    fn timer(&mut self, ui: &mut Ui, id: usize, ctx: &Ctx) {
        ctx.kill_timer(id);
        match id {
            T_SPACE => {
                ui.focus(Some(self.ids.notify_desktop), true);
                self.toggle_before = ui.toggle_on(self.ids.notify_desktop);
                post_real_key(ctx, 0x20, 0x39); // Space
                ctx.set_timer(T_TYPE, 300);
            }
            T_TYPE => {
                ui.focus(Some(self.ids.name), true);
                post_real_key(ctx, 0x20, 0x39); // Space: replaces the selected name
                post_real_key(ctx, 0x4F, 0x18); // O
                post_real_key(ctx, 0x4B, 0x25); // K
                ctx.set_timer(T_DONE, 300);
            }
            T_DONE => {
                let flipped = ui.toggle_on(self.ids.notify_desktop) != self.toggle_before;
                let name = ui.field_text(self.ids.name).to_string();
                let json = format!("{{\"toggle_flipped_by_space\":{flipped},\"stray_text_to_app\":{:?},\"no_stray_space\":{},\"name_after_typing\":{name:?},\"space_still_types_in_fields\":{}}}\n", self.stray, self.stray.is_empty(), name.starts_with(' ') || name.contains(' '));
                let _ = std::fs::create_dir_all("out");
                let _ = std::fs::write("out/settings-selftest.json", json);
                ctx.close();
            }
            _ => {}
        }
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let st = settings::State { dark: args.iter().any(|a| a == "--dark"), ..Default::default() };
    let (ui, ids) = settings::build(&st);
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Settings { ids, st, selftest: args.iter().any(|a| a == "--selftest"), started: false, stray: String::new(), mods_seen: Vec::new(), toggle_before: false };
    let code = platform::run(Options { title: "Hyperpane settings".into(), width: 900.0, height: 760.0, min_width: 640.0, min_height: 480.0, maximized: false }, ui, bar, Box::new(app));
    std::process::exit(code);
}
