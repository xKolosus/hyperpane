//! `hyperpane-hello`: the app from `docs/guide.md`, kept here so the guide's code compiles.
//! A to-do list: a title bar, a field with a placeholder, an Add button (also Enter and
//! Ctrl+N), a scrolling list that grows, a toggle and a live count.
#![windows_subsystem = "windows"]

use hyperpane::canvas::Color;
use hyperpane::platform::{self, App, Ctx, Options, TitleBar};
use hyperpane::text::{register_font, Font};
use hyperpane::widgets::{Align, Button, Field, Icon, Id, Label, Len, ShortcutTarget, Style, Toggle, Ui, UiEvent};
use hyperpane::Theme;

const INK: Color = Color::hex(0x1B1D22);
const MUTED: Color = Color::hex(0x6B717C);
const LINE: Color = Color::hex(0xDADDE2);
const CHIP: Color = Color::hex(0xF1F2F4);
const HOVER: Color = Color::hex(0xE6E8EB);

/// The ids the app keeps: everything it will read or change later.
struct Ids {
    bar: TitleBar,
    input: Id,
    add: Id,
    list: Id,
    compact: Id,
    count: Id,
}

fn button(text: &str, font: Font) -> Button {
    Button { label: Label::new(text, font, 13.5, INK).align(Align::Center), icon: None, hover_fill: HOVER, press_fill: HOVER, hover_ink: None, focusable: true }
}

fn build(font: Font) -> (Ui, Ids) {
    let mut ui = Ui::new(Theme::neutral(font));

    // The title bar is ordinary widgets; the window makes it drag, snap and close.
    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center));
    ui.text(bar, Label::new("To do", font, 13.0, MUTED), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", font, 12.0, INK), icon: Some(icon), hover_fill: HOVER, press_fill: LINE, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    // The page: a column that fills the rest of the window.
    let page = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad_all(24.0).gap(14.0));
    let entry = ui.row(page, Style::new().w(Len::Fill(1.0)).gap(10.0).cross(Align::Center));
    let input = ui.field(entry, Field::new("", font, 14.0, INK).placeholder("What needs doing?", MUTED), Style::new().w(Len::Fill(1.0)).h(Len::Px(36.0)).pad(10.0, 0.0, 10.0, 0.0).radius(8.0).border(1.0, LINE));
    let add = ui.button(entry, button("Add", font), Style::new().h(Len::Px(36.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(CHIP));

    // A list scrolls and clips its children; rows are added to it as the user types.
    let list = ui.list(page, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(6.0));

    let foot = ui.row(page, Style::new().w(Len::Fill(1.0)).gap(10.0).cross(Align::Center));
    let count = ui.text(foot, Label::new("0 items", font, 13.0, MUTED), Style::new().w(Len::Fill(1.0)));
    ui.text(foot, Label::new("Compact", font, 13.0, INK), Style::new());
    let compact = ui.toggle(foot, Toggle::new(false), Style::new());

    ui.add_shortcut("Ctrl+N", ShortcutTarget::Click(add));
    ui.focus(Some(input), true);
    (ui, Ids { bar: TitleBar { height: 40.0, min, max, close }, input, add, list, compact, count })
}

struct Todo {
    ids: Ids,
    font: Font,
    items: usize,
}

impl Todo {
    fn add_item(&mut self, ui: &mut Ui) {
        let text = ui.field_text(self.ids.input).trim().to_string();
        if text.is_empty() {
            return;
        }
        let row = ui.row(self.ids.list, Style::new().w(Len::Fill(1.0)).h(Len::Px(38.0)).pad(12.0, 0.0, 12.0, 0.0).radius(8.0).fill(CHIP).cross(Align::Center));
        ui.text(row, Label::new(&text, self.font, 14.0, INK), Style::new().w(Len::Fill(1.0)));
        ui.set_field_text(self.ids.input, "");
        self.items += 1;
        ui.set_text(self.ids.count, &format!("{} item{}", self.items, if self.items == 1 { "" } else { "s" }));
        ui.scroll_into_view(row);
    }
}

impl App for Todo {
    fn event(&mut self, ui: &mut Ui, ev: UiEvent, _ctx: &Ctx) {
        match ev {
            UiEvent::Clicked(id) if id == self.ids.add => self.add_item(ui),
            UiEvent::Submit(id) if id == self.ids.input => self.add_item(ui),
            UiEvent::Changed(id) if id == self.ids.compact => {
                let gap = if ui.toggle_on(id) { 2.0 } else { 6.0 };
                ui.nodes[self.ids.list].style.gap = gap;
                ui.mark_dirty(self.ids.list);
            }
            _ => {}
        }
    }
}

fn main() {
    // Fonts are the app's: bundle one (here the OFL Figtree the samples use) or read a
    // Windows font at run time. Characters it lacks fall back to Windows' fonts by script.
    let font = register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).expect("font");
    let (ui, ids) = build(font);
    let bar = TitleBar { height: ids.bar.height, min: ids.bar.min, max: ids.bar.max, close: ids.bar.close };
    let app = Todo { ids, font, items: 0 };
    let opts = Options { title: "To do".into(), width: 520.0, height: 640.0, min_width: 360.0, min_height: 400.0, maximized: false };
    std::process::exit(platform::run(opts, ui, bar, Box::new(app)));
}
