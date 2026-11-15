//! `hyperpane-mail`: the mail sample in a window. `--dark` for the dark palette.
#![windows_subsystem = "windows"]

#[path = "common/mail.rs"]
mod mail;
#[path = "common/screen.rs"]
mod screen;

use hyperpane::platform::{App, Ctx, Options, TitleBar};
use hyperpane::widgets::{Ui, UiEvent};

struct Mail {
    ids: mail::Ids,
}

impl App for Mail {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        mail::handle(ui, &self.ids, ev);
    }
}

fn main() {
    let dark = std::env::args().any(|a| a == "--dark");
    let (ui, ids) = mail::build(if dark { &screen::DARK } else { &screen::LIGHT });
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let code = hyperpane::platform::run(Options { title: "Hyperpane mail".into(), width: 1366.0, height: 768.0, min_width: 900.0, min_height: 540.0, maximized: false }, ui, bar, Box::new(Mail { ids }));
    std::process::exit(code);
}
