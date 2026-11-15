//! `hyperpane-settings`: the settings sample in a window. Ctrl+D switches light and dark.
#![windows_subsystem = "windows"]

#[path = "common/screen.rs"]
mod screen;
#[path = "common/settings.rs"]
mod settings;

use hyperpane::platform::{self, App, Ctx, Options, TitleBar};
use hyperpane::widgets::{Ui, UiEvent};

struct Settings {
    ids: settings::Ids,
    st: settings::State,
}

impl App for Settings {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        if settings::handle(ui, &self.ids, &mut self.st, ev) {
            settings::rebuild(ui, &mut self.ids, &self.st);
        }
    }
}

fn main() {
    let st = settings::State { dark: std::env::args().any(|a| a == "--dark"), ..Default::default() };
    let (ui, ids) = settings::build(&st);
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let code = platform::run(Options { title: "Hyperpane settings".into(), width: 900.0, height: 760.0, min_width: 640.0, min_height: 480.0, maximized: false }, ui, bar, Box::new(Settings { ids, st }));
    std::process::exit(code);
}
