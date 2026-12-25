//! Six small apps of the most common kinds, at a phone's size: tasks, chat, weather, a
//! calculator, contacts and settings.
//!
//! - On a phone or an emulator each is an app of its own, with its icon, process and data:
//!   `android/demos.sh`, then `adb install -r target/android/tasks-aarch64.apk` and so on.
//!   They share one library (`library.rs`), built once; the app's name says which of them it is.
//! - On Windows `cargo run --release --example phone -- --app tasks` shows one in a window of
//!   a phone's size, and without `--app` a list of them all (`--dark` for the dark theme).

#[path = "../common/screen.rs"]
mod screen;

mod apps;

#[cfg(any(windows, target_os = "android"))]
mod window {
    use super::apps::{Page, Phone, Shell};
    use hyperpane::platform::{self, App, Ctx, Insets, Options, SystemSettings, TitleBar};
    use hyperpane::widgets::{Ui, UiEvent};

    const TICK: usize = 100;

    struct Demo {
        phone: Phone,
        dark: bool,
        insets: Insets,
        /// Milliseconds between ticks, 0 for none.
        ticking: u32,
    }

    impl Demo {
        fn after(&mut self, ui: &mut Ui, ctx: &Ctx) {
            let want = self.phone.tick_ms();
            if want != self.ticking {
                self.ticking = want;
                if want > 0 {
                    ctx.set_timer(TICK, want);
                } else {
                    ctx.kill_timer(TICK);
                }
            }
            self.phone.keep_clear(ui, self.insets);
        }
    }

    impl App for Demo {
        fn event(&mut self, ui: &mut Ui, ev: UiEvent, ctx: &Ctx) {
            self.phone.event(ui, ev);
            self.after(ui, ctx);
        }
        fn timer(&mut self, ui: &mut Ui, id: usize, ctx: &Ctx) {
            if id == TICK {
                self.phone.tick(ui);
                self.after(ui, ctx);
            }
        }
        fn back(&mut self, ui: &mut Ui, ctx: &Ctx) -> bool {
            let used = self.phone.back(ui);
            self.after(ui, ctx);
            used
        }
        fn insets_changed(&mut self, ui: &mut Ui, insets: Insets, _ctx: &Ctx) {
            self.insets = insets;
            self.phone.keep_clear(ui, insets);
        }
        /// Android may end the app from here on: what it keeps is written now.
        #[cfg(target_os = "android")]
        fn left_screen(&mut self, _ui: &mut Ui, _ctx: &Ctx) {
            let (file, new) = (platform::data_dir().join("saved.txt"), platform::data_dir().join("saved.new"));
            if let Err(e) = std::fs::write(&new, self.phone.saved()).and_then(|()| std::fs::rename(&new, &file)) {
                platform::log(&format!("not saved: {e}"));
            }
        }
        fn system_changed(&mut self, ui: &mut Ui, s: &SystemSettings, _ctx: &Ctx) {
            // On a phone the theme is the system's; the window on Windows has its own.
            let dark = if cfg!(windows) { self.dark } else { s.dark_apps };
            self.phone.recolour(ui, dark);
            self.phone.keep_clear(ui, self.insets);
        }
    }

    pub fn main() {
        let dark = std::env::args().any(|a| a == "--dark");
        let shell = if cfg!(windows) { Shell::Window } else { Shell::Phone };
        #[cfg(target_os = "android")]
        let app = platform::package();
        #[cfg(windows)]
        let app = std::env::args().skip_while(|a| a != "--app").nth(1).unwrap_or_default();
        #[cfg_attr(windows, allow(unused_mut))]
        let (mut ui, mut phone) = Phone::new(shell, dark, Page::of(&app));
        #[cfg(target_os = "android")]
        if let Ok(saved) = std::fs::read_to_string(platform::data_dir().join("saved.txt")) {
            phone.restore(&mut ui, &saved);
        }
        ui.mouse_is_finger = cfg!(windows);
        let bar = TitleBar { height: phone.caption.height, min: phone.caption.min, max: phone.caption.max, close: phone.caption.close };
        let options = Options { title: "Hyperpane demos".into(), width: 412.0, height: 892.0, min_width: 320.0, min_height: 480.0, maximized: false };
        let code = platform::run(options, ui, bar, Box::new(Demo { phone, dark, insets: Insets::default(), ticking: 0 }));
        if cfg!(windows) {
            std::process::exit(code);
        }
    }
}

pub fn main() {
    #[cfg(any(windows, target_os = "android"))]
    window::main();
    #[cfg(not(any(windows, target_os = "android")))]
    eprintln!("this system has no window yet");
}
