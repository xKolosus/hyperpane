//! The demos themselves: what is on the screen and what a tap does, with no system in it, so
//! the tests drive and draw them as they are (`tests/phone.rs`).
//!
//! Needs `screen.rs` included next to it as `super::screen`.

use super::screen::{button, fonts, theme_for, Fonts, Palette, DARK, LIGHT};
use hyperpane::canvas::{Canvas, Color, Path, Rect};
use hyperpane::platform::{Insets, TitleBar};
use hyperpane::text::{shape, text_scale};
use hyperpane::widgets::{Align, Button, Choice, Field, Icon, Id, Kind, Label, Len, Overlay, Paragraph, Style, Toggle, Ui, UiEvent};
use std::rc::Rc;

/// What is around the app: a phone's own bars, or a window with a title bar.
#[derive(Clone, Copy, PartialEq)]
pub enum Shell {
    Phone,
    Window,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Home,
    Tasks,
    Chat,
    Weather,
    Calculator,
    Contacts,
    Settings,
}

impl Page {
    /// The app called `id` (`dev.hyperpane.tasks` on a phone, `tasks` on a command line);
    /// the list of them all for any other name.
    pub fn of(id: &str) -> Page {
        let id = id.rsplit('.').next().unwrap_or(id);
        DEMOS.iter().find(|d| d.1.eq_ignore_ascii_case(id)).map_or(Page::Home, |d| d.0)
    }
}

/// The apps, and what the list of them shows: the page, its name, a line, its colour.
const DEMOS: [(Page, &str, &str, u32); 6] = [
    (Page::Tasks, "Tasks", "A list to tick off and add to", 0x2F7D5B),
    (Page::Chat, "Chat", "Messages, and a field over the keyboard", 0x2F5BD3),
    (Page::Weather, "Weather", "A drawn curve and a week", 0xB4631A),
    (Page::Calculator, "Calculator", "Large keys", 0x5A4FB5),
    (Page::Contacts, "Contacts", "Two thousand rows to flick through", 0x9A3B5E),
    (Page::Settings, "Settings", "Switches, a choice, a dialog", 0x4E5865),
];

const ALL: Len = Len::Fill(1.0);
/// The least a finger needs.
const TOUCH: f32 = 48.0;
const SIDE: f32 = 20.0;

/// `px` at the usual text size, and `more` for each time the text is that size again: what
/// stands around text grows with it. The page is built again when the setting changes.
fn grown(px: f32, more: f32) -> f32 {
    px + more * (text_scale() - 1.0).max(0.0)
}

/// The size of text that is a picture, as the letters in a circle: the same at every setting.
fn drawn(size: f32) -> f32 {
    size / text_scale()
}

pub struct Phone {
    pub page: Page,
    /// The app's first page: Back from it leaves the app.
    first: Page,
    pub caption: TitleBar,
    p: Palette,
    f: Fonts,
    /// Everything under the title bar; it draws behind the phone's bars.
    body: Id,
    /// The page's own header and content.
    back: Option<Id>,
    /// Pages open from here, each with the node that opens it.
    links: Vec<(Id, Page)>,
    tasks: Vec<(String, bool)>,
    ticks: Vec<Id>,
    chat: Vec<(bool, String)>,
    /// Ticks until the other side answers.
    answer_in: u32,
    calc: Calc,
    keys: Vec<(Id, char)>,
    display: Option<Id>,
    sum: Option<Id>,
    field: Option<Id>,
    send: Option<Id>,
    list: Option<Id>,
    person: Option<usize>,
    dialog: Option<Id>,
    dialog_ok: Option<Id>,
    reset: Option<Id>,
    switches: [bool; 3],
    switch_ids: Vec<Id>,
    size: usize,
    choice: Option<Id>,
}

const SWITCHES_AT_FIRST: [bool; 3] = [true, false, true];

const REPLIES: [&str; 4] = ["Sounds good. I'll be there at six.", "Can you send me the address again?", "Yes! And bring the blue folder, please.", "Ha, that is what I said too."];

impl Phone {
    pub fn new(shell: Shell, dark: bool, first: Page) -> (Ui, Phone) {
        let p = if dark { DARK } else { LIGHT };
        let f = fonts();
        let mut ui = Ui::new(theme_for(&p));
        let height = 36.0;
        let bar = ui.row(ui.root, Style::new().w(ALL).h(Len::Px(height)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).fill(p.side));
        ui.text(bar, Label::new("Hyperpane demos", f.sans, 12.5, p.muted), Style::new().w(ALL));
        let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
        let [min, max, close] = [Icon::Minimize, Icon::Maximize, Icon::Close].map(|i| ui.button(bar, caption(i), Style::new().size(44.0, height)));
        ui.set_visible(bar, shell == Shell::Window);
        let body = ui.column(ui.root, Style::new().w(ALL).h(ALL).fill(p.bg));
        let tasks = [("Send the quote to Northwind", true), ("Order 60 × 60 tiles", false), ("Call the electrician", false), ("Book the van for Friday", false), ("Photos of the finished kitchen", true)];
        let chat = [(false, "Hi! Are we still on for tonight?"), (true, "Yes, the small place by the station."), (false, "Perfect. What time?")];
        let mut phone = Phone {
            page: first,
            first,
            caption: TitleBar { height, min, max, close },
            p,
            f,
            body,
            back: None,
            links: Vec::new(),
            tasks: tasks.map(|t| (t.0.to_string(), t.1)).to_vec(),
            ticks: Vec::new(),
            chat: chat.map(|t| (t.0, t.1.to_string())).to_vec(),
            answer_in: 0,
            calc: Calc::default(),
            keys: Vec::new(),
            display: None,
            sum: None,
            field: None,
            send: None,
            list: None,
            person: None,
            dialog: None,
            dialog_ok: None,
            reset: None,
            switches: SWITCHES_AT_FIRST,
            switch_ids: Vec::new(),
            size: 1,
            choice: None,
        };
        phone.show(&mut ui, first);
        (ui, phone)
    }

    /// What the app keeps between runs, as text: a line for each thing.
    /// (On a phone only: the window on Windows starts afresh.)
    #[cfg_attr(windows, allow(dead_code))]
    pub fn saved(&self) -> String {
        let mut s = String::new();
        for (text, done) in &self.tasks {
            s += &format!("{}\t{text}\n", if *done { "done" } else { "to do" });
        }
        for (mine, text) in &self.chat {
            s += &format!("{}\t{text}\n", if *mine { "me" } else { "them" });
        }
        let on: String = self.switches.iter().map(|&b| if b { '1' } else { '0' }).collect();
        s + &format!("switches\t{on}\nsize\t{}\n", self.size)
    }

    /// Takes back what [`Phone::saved`] gave; anything else in it is left out.
    #[cfg_attr(windows, allow(dead_code))]
    pub fn restore(&mut self, ui: &mut Ui, saved: &str) {
        self.tasks.clear();
        self.chat.clear();
        for (kind, text) in saved.lines().filter_map(|l| l.split_once('\t')) {
            match kind {
                "done" | "to do" => self.tasks.push((text.to_string(), kind == "done")),
                "me" | "them" => self.chat.push((kind == "me", text.to_string())),
                "switches" => self.switches.iter_mut().zip(text.chars()).for_each(|(on, c)| *on = c == '1'),
                "size" => self.size = text.parse().unwrap_or(1).min(2),
                _ => {}
            }
        }
        self.show(ui, self.page);
    }

    /// Other colours: the page is built again in them, with what was being typed.
    pub fn recolour(&mut self, ui: &mut Ui, dark: bool) {
        let typed = self.field.map(|f| (ui.field_text(f).to_string(), ui.focused_field() == Some(f)));
        self.p = if dark { DARK } else { LIGHT };
        ui.theme = theme_for(&self.p);
        ui.set_fill(self.body, Some(self.p.bg));
        self.show(ui, self.page);
        if let (Some(f), Some((text, focused))) = (self.field, typed) {
            ui.set_field_text(f, &text);
            if focused {
                ui.focus(Some(f), false);
            }
        }
    }

    /// Content stays clear of the phone's bars and keyboard; the colour goes on under them.
    pub fn keep_clear(&mut self, ui: &mut Ui, i: Insets) {
        ui.set_pad(self.body, [i.left, i.top, i.right, i.bottom.max(i.keyboard)]);
    }

    pub fn show(&mut self, ui: &mut Ui, page: Page) {
        ui.clear(self.body);
        if let Some(d) = self.dialog.take() {
            ui.remove_overlay(d);
        }
        self.page = page;
        (self.back, self.display, self.sum, self.field, self.send, self.list) = (None, None, None, None, None, None);
        (self.dialog_ok, self.reset, self.choice) = (None, None, None);
        self.links.clear();
        self.ticks.clear();
        self.keys.clear();
        self.switch_ids.clear();
        if page != Page::Contacts {
            self.person = None;
        }
        match page {
            Page::Home => self.home(ui),
            Page::Tasks => self.tasks_page(ui),
            Page::Chat => self.chat_page(ui),
            Page::Weather => self.weather(ui),
            Page::Calculator => self.calculator(ui),
            Page::Contacts => self.contacts(ui),
            Page::Settings => self.settings(ui),
        }
    }

    /// A page back; false on the app's first one.
    pub fn back(&mut self, ui: &mut Ui) -> bool {
        match self.page {
            Page::Contacts if self.person.take().is_some() => {
                self.show(ui, Page::Contacts);
                true
            }
            page if page == self.first => false,
            _ => {
                self.show(ui, self.first);
                true
            }
        }
    }

    /// How often [`Phone::tick`] is wanted, 0 for never.
    pub fn tick_ms(&self) -> u32 {
        if self.answer_in > 0 { 400 } else { 0 }
    }

    pub fn tick(&mut self, ui: &mut Ui) {
        if self.answer_in == 0 {
            return;
        }
        self.answer_in -= 1;
        if self.answer_in == 0 {
            let said = self.chat.iter().filter(|m| m.0).count();
            self.chat.push((false, REPLIES[said % REPLIES.len()].to_string()));
            if self.page == Page::Chat {
                self.add_message(ui, self.chat.len() - 1);
            }
        }
    }

    pub fn event(&mut self, ui: &mut Ui, ev: UiEvent) {
        match ev {
            UiEvent::Clicked(id) if Some(id) == self.back => {
                self.back(ui);
            }
            UiEvent::Clicked(id) => {
                if let Some(&(_, page)) = self.links.iter().find(|l| l.0 == id) {
                    self.show(ui, page);
                } else if let Some(&(_, key)) = self.keys.iter().find(|k| k.0 == id) {
                    self.calc.press(key);
                    self.show_sum(ui);
                } else if let Some(i) = self.ticks.iter().position(|&t| t == id) {
                    self.tasks[i].1 = !self.tasks[i].1;
                    self.show_task(ui, i);
                } else if Some(id) == self.send {
                    self.submit(ui);
                } else if Some(id) == self.reset {
                    ui.open(self.dialog.expect("the dialog"));
                } else if Some(id) == self.dialog_ok {
                    ui.close(self.dialog.expect("the dialog"));
                    (self.switches, self.size) = (SWITCHES_AT_FIRST, 1);
                    self.show(ui, Page::Settings);
                }
            }
            UiEvent::Submit(id) if Some(id) == self.field => self.submit(ui),
            UiEvent::Submit(id) if Some(id) == self.list => {
                self.person = ui.virtual_selected(id);
                self.show(ui, Page::Contacts);
            }
            UiEvent::Changed(id) => {
                if let Some(i) = self.switch_ids.iter().position(|&s| s == id) {
                    self.switches[i] = ui.toggle_on(id);
                } else if Some(id) == self.choice {
                    self.size = ui.choice_selected(id);
                }
            }
            _ => {}
        }
    }

    /// Adds what is in the field: a task, or a message.
    fn submit(&mut self, ui: &mut Ui) {
        let Some(field) = self.field else { return };
        let text = ui.field_text(field).trim().to_string();
        if text.is_empty() {
            return;
        }
        ui.set_field_text(field, "");
        if self.page == Page::Tasks {
            self.tasks.push((text, false));
            self.add_task(ui, self.tasks.len() - 1);
        } else {
            self.chat.push((true, text));
            self.add_message(ui, self.chat.len() - 1);
            self.answer_in = 3;
        }
        if let Some(list) = self.list {
            self.to_end(ui, list);
        }
    }

    fn to_end(&self, ui: &mut Ui, list: Id) {
        ui.layout();
        if let Some(&last) = ui.nodes[list].children.last() {
            ui.scroll_into_view(last);
        }
    }

    // ---- Parts every page uses.

    fn label(&self, text: &str, size: f32, strong: bool, color: Color) -> Label {
        Label::new(text, if strong { self.f.sans_semi } else { self.f.sans }, size, color)
    }

    /// The label's text, going on in a second line where it is too long for one.
    fn words(&self, ui: &mut Ui, parent: Id, l: Label, style: Style) -> Id {
        ui.paragraph(parent, Paragraph::new(l.text(), l.font, l.size, l.color).leading(1.0), style.w(ALL))
    }

    fn header(&mut self, ui: &mut Ui, title: &str) {
        let p = self.p;
        let leads_back = self.page != self.first || self.person.is_some();
        let row = ui.row(self.body, Style::new().w(ALL).h(Len::Px(60.0)).pad(if leads_back { 8.0 } else { SIDE }, 0.0, SIDE, 0.0).gap(4.0).cross(Align::Center));
        if leads_back {
            self.arrow(ui, row);
        }
        ui.text(row, self.label(title, 22.0, true, p.ink), Style::new().w(ALL));
    }

    /// The way back at the top of a page.
    fn arrow(&mut self, ui: &mut Ui, row: Id) {
        let p = self.p;
        let back = ui.button(row, button("", self.f.sans, 20.0, p.ink, p.chip_hover), Style::new().size(TOUCH, TOUCH).radius(TOUCH / 2.0).cross(Align::Center).main(Align::Center));
        ui.custom(back, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            let mut path = Path::new();
            path.move_to(x + 3.5, y - 7.0).line_to(x - 3.5, y).line_to(x + 3.5, y + 7.0);
            c.stroke_path(&path, p.ink, 2.2);
        }), Style::new().size(TOUCH, TOUCH));
        ui.set_name(back, "Back");
        self.back = Some(back);
    }

    fn scroller(&self, ui: &mut Ui) -> Id {
        ui.list(self.body, Style::new().w(ALL).h(ALL).pad(SIDE, 4.0, SIDE, 24.0))
    }

    fn line(&self, ui: &mut Ui, parent: Id) {
        ui.column(parent, Style::new().w(ALL).h(Len::Px(1.0)).fill(self.p.line));
    }

    /// The field and its button at the bottom, over the keyboard.
    fn entry(&mut self, ui: &mut Ui, hint: &str, name: &str, action: &str) {
        let p = self.p;
        self.line(ui, self.body);
        let row = ui.row(self.body, Style::new().w(ALL).pad(SIDE, 10.0, SIDE, 10.0).gap(10.0).cross(Align::Center));
        let mut field = Field::new("", self.f.sans, 16.0, p.ink).placeholder(hint, p.muted);
        field.focus_ring = false;
        let field = ui.field(row, field, Style::new().w(ALL).h(Len::Px(TOUCH)).pad(16.0, 0.0, 16.0, 0.0).radius(24.0).fill(p.chip));
        ui.set_name(field, name);
        let press = Button { press_fill: p.accent_hover, ..button(action, self.f.sans_semi, 15.0, p.on_accent, p.accent_hover) };
        self.send = Some(ui.button(row, press, Style::new().w(Len::Px(grown(76.0, 34.0))).h(Len::Px(TOUCH)).radius(24.0).fill(p.accent)));
        self.field = Some(field);
    }

    // ---- The pages.

    fn home(&mut self, ui: &mut Ui) {
        let p = self.p;
        let list = self.scroller(ui);
        ui.text(list, self.label("Demos", 32.0, true, p.ink), Style::new().w(ALL).pad(0.0, 28.0, 0.0, 4.0));
        ui.paragraph(list, Paragraph::new("Small apps of the usual kinds, drawn by Hyperpane.", self.f.sans, 15.5, p.muted), Style::new().w(ALL).pad(0.0, 0.0, 0.0, 18.0));
        for (i, (page, name, what, colour)) in DEMOS.into_iter().enumerate() {
            if i > 0 {
                self.line(ui, list);
            }
            let row = ui.row(list, Style::new().w(ALL).pad(0.0, 14.0, 0.0, 14.0).gap(16.0).cross(Align::Center).clickable());
            ui.set_name(row, name);
            ui.text(row, Label::new(&name[..1], self.f.serif, drawn(21.0), Color::WHITE).align(Align::Center), Style::new().size(44.0, 44.0).radius(12.0).fill(Color::hex(colour)));
            let text = ui.column(row, Style::new().w(ALL).gap(2.0));
            self.words(ui, text, self.label(name, 17.0, true, p.ink), Style::new());
            self.words(ui, text, self.label(what, 14.0, false, p.muted), Style::new());
            self.links.push((row, page));
        }
    }

    fn tasks_page(&mut self, ui: &mut Ui) {
        self.header(ui, "Tasks");
        // The rows reach both edges, so a pressed one does too.
        let list = ui.list(self.body, Style::new().w(ALL).h(ALL).pad(0.0, 4.0, 0.0, 24.0));
        self.list = Some(list);
        for i in 0..self.tasks.len() {
            self.add_task(ui, i);
        }
        self.entry(ui, "Add a task", "New task", "Add");
    }

    fn add_task(&mut self, ui: &mut Ui, i: usize) {
        let list = self.list.expect("the list");
        let row = ui.row(list, Style::new().w(ALL).pad(SIDE, 15.0, SIDE, 15.0).gap(14.0).cross(Align::Center).clickable());
        self.ticks.push(row);
        self.show_task(ui, i);
    }

    fn show_task(&mut self, ui: &mut Ui, i: usize) {
        let (row, p) = (self.ticks[i], self.p);
        let (text, done) = self.tasks[i].clone();
        ui.clear(row);
        ui.set_name(row, &format!("{text}, {}", if done { "done" } else { "to do" }));
        ui.custom(row, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let r = r.inset(1.0, 1.0, 1.0, 1.0);
            if done {
                c.fill_round_rect(r, 11.0, p.accent);
                let mut tick = Path::new();
                tick.move_to(r.x + 6.0, r.y + 11.5).line_to(r.x + 9.6, r.y + 15.0).line_to(r.x + 16.2, r.y + 7.6);
                c.stroke_path(&tick, p.on_accent, 2.2);
            } else {
                c.stroke_path(&Path::round_rect(r, 11.0), p.muted, 1.6);
            }
        }), Style::new().size(24.0, 24.0));
        self.words(ui, row, self.label(&text, 16.5, false, if done { p.muted } else { p.ink }), Style::new());
    }

    fn chat_page(&mut self, ui: &mut Ui) {
        self.header(ui, "Laura Gómez");
        let list = ui.list(self.body, Style::new().w(ALL).h(ALL).pad(SIDE, 12.0, SIDE, 12.0).gap(8.0));
        self.list = Some(list);
        for i in 0..self.chat.len() {
            self.add_message(ui, i);
        }
        self.entry(ui, "Message", "Message", "Send");
    }

    fn add_message(&mut self, ui: &mut Ui, i: usize) {
        let (list, p) = (self.list.expect("the list"), self.p);
        let (mine, text) = self.chat[i].clone();
        let row = ui.row(list, Style::new().w(ALL).main(if mine { Align::End } else { Align::Start }));
        let (fill, ink) = if mine { (p.accent, p.on_accent) } else { (p.chip, p.ink) };
        // As wide as the text up to three quarters of the usual phone, then it wraps.
        let one_line = shape(self.f.sans, 16.0, &text).width;
        let width = if one_line + 30.0 <= 290.0 { Len::Px((one_line + 30.0).ceil()) } else { Len::Px(290.0) };
        ui.paragraph(row, Paragraph::new(&text, self.f.sans, 16.0, ink), Style::new().w(width).pad(14.0, 9.0, 14.0, 10.0).radius(18.0).fill(fill));
        self.to_end(ui, list);
    }

    fn weather(&mut self, ui: &mut Ui) {
        const HOURS: [f32; 13] = [4.0, 3.5, 3.0, 3.5, 5.5, 8.0, 10.5, 11.5, 11.0, 9.0, 7.0, 6.0, 5.0];
        const WEEK: [(&str, &str, i32, i32); 7] = [("Today", "Clear", 3, 12), ("Thu", "Clear", 2, 13), ("Fri", "Cloudy", 5, 11), ("Sat", "Rain", 7, 10), ("Sun", "Rain", 6, 9), ("Mon", "Cloudy", 4, 10), ("Tue", "Clear", 1, 12)];
        let (p, f) = (self.p, self.f);
        self.header(ui, "Santa Coloma");
        let list = self.scroller(ui);
        let warm = Color::hex(0xD9822B);
        ui.text(list, Label::new("11°", f.serif, 88.0, p.ink), Style::new().w(ALL));
        self.words(ui, list, self.label("Clear, 12° at most. Wind from the west, 9 km/h.", 15.5, false, p.body), Style::new().pad(0.0, 0.0, 0.0, 22.0));
        // Over the curve and under it, room for its numbers.
        let edge = grown(26.0, 16.0);
        let curve = ui.custom(list, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let (top, bottom) = (r.y + edge, r.bottom() - edge);
            let at = |i: usize| (r.x + 6.0 + (r.w - 12.0) * i as f32 / 12.0, bottom - (HOURS[i] - 2.0) / 10.0 * (bottom - top));
            let mut path = Path::new();
            let first = at(0);
            path.move_to(first.0, first.1);
            // Through every hour without a step, and level only where it turns.
            let slope = |i: usize| {
                if i == 0 || i == HOURS.len() - 1 {
                    return 0.0;
                }
                let (up, on) = (at(i).1 - at(i - 1).1, at(i + 1).1 - at(i).1);
                if up * on <= 0.0 { 0.0 } else { 2.0 * up * on / (up + on) }
            };
            for i in 1..HOURS.len() {
                let (a, b) = (at(i - 1), at(i));
                let third = (b.0 - a.0) / 3.0;
                path.cubic_to(a.0 + third, a.1 + slope(i - 1) / 3.0, b.0 - third, b.1 - slope(i) / 3.0, b.0, b.1);
            }
            let mut under = Path { els: path.els.clone() };
            under.line_to(at(12).0, bottom + 4.0).line_to(first.0, bottom + 4.0).close();
            c.fill_path(&under, warm.alpha(36));
            c.stroke_path(&path, warm, 2.6);
            for i in [2, 7, 12] {
                let (x, y) = at(i);
                c.fill_round_rect(Rect::new(x - 4.0, y - 4.0, 8.0, 8.0), 4.0, warm);
                let run = shape(f.tab_med, 13.0, &format!("{}°", HOURS[i].round()));
                let left = (x - run.width / 2.0).clamp(r.x, r.right() - run.width);
                c.draw_text(&run, left, y - 11.0, p.ink);
            }
            for i in [0, 3, 6, 9, 12] {
                let run = shape(f.tab, 12.5, &format!("{:02}", i * 2));
                let left = (at(i).0 - run.width / 2.0).clamp(r.x, r.right() - run.width);
                c.draw_text(&run, left, r.bottom() - 4.0, p.muted);
            }
        }), Style::new().w(ALL).h(Len::Px(118.0 + 2.0 * edge)));
        ui.set_name(curve, "Temperature today: 3° at night, 12° at two in the afternoon");
        ui.column(list, Style::new().w(ALL).h(Len::Px(18.0)));
        let (days, degrees) = (Len::Px(grown(64.0, 30.0)), Len::Px(grown(36.0, 21.0)));
        for (day, sky, low, high) in WEEK {
            self.line(ui, list);
            let row = ui.row(list, Style::new().w(ALL).h(Len::Px(52.0)).gap(12.0).cross(Align::Center));
            ui.text(row, self.label(day, 16.0, day == "Today", p.ink), Style::new().w(days));
            ui.text(row, self.label(sky, 15.0, false, p.muted), Style::new().w(ALL));
            ui.text(row, Label::new(&format!("{low}°"), f.tab, 16.0, p.muted).align(Align::End), Style::new().w(degrees));
            ui.text(row, Label::new(&format!("{high}°"), f.tab_med, 16.0, p.ink).align(Align::End), Style::new().w(degrees));
        }
    }

    fn calculator(&mut self, ui: &mut Ui) {
        const KEYS: [&str; 5] = ["C±%÷", "789×", "456−", "123+", "0.⌫="];
        let p = self.p;
        self.header(ui, "Calculator");
        let top = ui.column(self.body, Style::new().w(ALL).h(ALL).pad(SIDE, 0.0, SIDE, 16.0).gap(4.0).main(Align::End));
        self.sum = Some(ui.text(top, Label::new("", self.f.tab, 18.0, p.muted).align(Align::End), Style::new().w(ALL)));
        let display = ui.text(top, Label::new("0", self.f.tab_med, 56.0, p.ink).align(Align::End), Style::new().w(ALL));
        ui.set_live(display, hyperpane::widgets::Live::Polite);
        self.display = Some(display);
        let pad = ui.column(self.body, Style::new().w(ALL).pad(14.0, 0.0, 14.0, 16.0).gap(10.0));
        for line in KEYS {
            let row = ui.row(pad, Style::new().w(ALL).gap(10.0));
            for key in line.chars() {
                let (fill, press, ink) = match key {
                    '=' => (p.accent, p.accent_hover, p.on_accent),
                    '÷' | '×' | '−' | '+' => (p.soft, p.chip_hover, p.ink),
                    _ => (p.chip, p.chip_hover, p.ink),
                };
                // The keys no font of ours has are drawn from the system's; "del" needs none.
                let text = if key == '⌫' { "del".to_string() } else { key.to_string() };
                let size = if key == '⌫' { 18.0 } else { 25.0 };
                let id = ui.button(row, button(&text, self.f.sans_med, size, ink, press), Style::new().w(ALL).h(Len::Px(68.0)).radius(20.0).fill(fill));
                let name = match key {
                    'C' => "Clear",
                    '±' => "Change sign",
                    '%' => "Percent",
                    '÷' => "Divide",
                    '×' => "Times",
                    '−' => "Minus",
                    '+' => "Plus",
                    '⌫' => "Delete",
                    '=' => "Equals",
                    _ => "",
                };
                if !name.is_empty() {
                    ui.set_name(id, name);
                }
                self.keys.push((id, key));
            }
        }
        // Its place first: how large the number is depends on the room there.
        ui.layout();
        self.show_sum(ui);
    }

    fn show_sum(&self, ui: &mut Ui) {
        if let (Some(display), Some(sum)) = (self.display, self.sum) {
            // A long number is written smaller, not cut.
            let room = ui.nodes[display].rect.w;
            let whole = shape(self.f.tab_med, 56.0, &self.calc.shown).width;
            if let Kind::Text(l) = &mut ui.nodes[display].kind {
                l.size = if room > 0.0 && whole > room { 56.0 * room / whole } else { 56.0 };
            }
            ui.set_text(display, &self.calc.shown);
            ui.set_text(sum, &self.calc.so_far());
        }
    }

    fn contacts(&mut self, ui: &mut Ui) {
        let (p, f) = (self.p, self.f);
        let (name, mail) = (|i: usize| person(i).0, |i: usize| person(i).1);
        if let Some(i) = self.person {
            self.header(ui, "");
            let card = ui.column(self.body, Style::new().w(ALL).h(ALL).pad(SIDE, 12.0, SIDE, 0.0).gap(6.0));
            ui.text(card, Label::new(&initials(&name(i)), f.sans_semi, drawn(30.0), Color::WHITE).align(Align::Center), Style::new().size(88.0, 88.0).radius(44.0).fill(hue(i)));
            self.words(ui, card, self.label(&name(i), 28.0, true, p.ink), Style::new().pad(0.0, 12.0, 0.0, 0.0));
            self.words(ui, card, self.label(&mail(i), 16.0, false, p.muted), Style::new());
            return;
        }
        self.header(ui, "Contacts");
        let high = grown(68.0, 40.0);
        let make = Rc::new(move |ui: &mut Ui, row: Id| {
            ui.nodes[row].style = Style::new().w(ALL).h(Len::Px(high)).pad(SIDE, 0.0, SIDE, 0.0).gap(14.0).cross(Align::Center);
            ui.text(row, Label::new("", f.sans_semi, drawn(15.0), Color::WHITE).align(Align::Center), Style::new().size(44.0, 44.0).radius(22.0));
            let text = ui.column(row, Style::new().w(ALL).gap(1.0));
            ui.text(text, Label::new("", f.sans_med, 16.5, p.ink), Style::new().w(ALL));
            ui.text(text, Label::new("", f.sans, 14.0, p.muted), Style::new().w(ALL));
        });
        let bind = Rc::new(move |ui: &mut Ui, row: Id, i: usize| {
            let (mark, text) = (ui.nodes[row].children[0], ui.nodes[row].children[1]);
            let (first, second) = (ui.nodes[text].children[0], ui.nodes[text].children[1]);
            ui.set_text(mark, &initials(&name(i)));
            ui.set_fill(mark, Some(hue(i)));
            ui.set_text(first, &name(i));
            ui.set_text(second, &mail(i));
        });
        let list = ui.virtual_list(self.body, 2000, high, make, bind, Style::new().w(ALL).h(ALL));
        ui.set_name(list, "Contacts");
        self.list = Some(list);
    }

    fn settings(&mut self, ui: &mut Ui) {
        const SWITCHES: [(&str, &str); 3] = [("Notifications", "Messages and finished work"), ("Only on Wi-Fi", "Pictures wait until there is some"), ("Vibrate", "A short one for each key")];
        let p = self.p;
        self.header(ui, "Settings");
        let list = self.scroller(ui);
        for (i, (name, what)) in SWITCHES.into_iter().enumerate() {
            let row = ui.row(list, Style::new().w(ALL).pad(0.0, 14.0, 0.0, 14.0).gap(16.0).cross(Align::Center));
            let text = ui.column(row, Style::new().w(ALL).gap(2.0));
            self.words(ui, text, self.label(name, 16.5, false, p.ink), Style::new());
            self.words(ui, text, self.label(what, 14.0, false, p.muted), Style::new());
            let t = ui.toggle(row, Toggle::new(self.switches[i]), Style::new().size(52.0, 32.0).pad(16.0, 0.0, 0.0, 0.0));
            ui.set_name(t, name);
            self.switch_ids.push(t);
            self.line(ui, list);
        }
        let row = ui.row(list, Style::new().w(ALL).pad(0.0, 12.0, 0.0, 12.0).gap(16.0).cross(Align::Center));
        self.words(ui, row, self.label("Text size", 16.5, false, p.ink), Style::new());
        let choice = ui.choice(row, Choice::new(&["Small", "Usual", "Large"], self.size, self.f.sans, 16.0, p.ink), Style::new().w(Len::Px(grown(130.0, 40.0))).h(Len::Px(TOUCH)).pad(14.0, 0.0, 14.0, 0.0).radius(12.0).fill(p.chip));
        ui.set_name(choice, "Text size");
        self.choice = Some(choice);
        self.line(ui, list);
        ui.column(list, Style::new().w(ALL).h(Len::Px(20.0)));
        self.reset = Some(ui.button(list, button("Set everything back", self.f.sans_semi, 16.0, p.error, p.chip_hover), Style::new().w(ALL).h(Len::Px(52.0)).radius(14.0).fill(p.chip)));

        let mut place = Overlay::dialog();
        place.close_on_outside = true;
        let dialog = ui.overlay(place, Style::new().w(Len::Px(312.0)).pad(22.0, 20.0, 22.0, 16.0).gap(10.0).radius(22.0).fill(p.dialog));
        self.words(ui, dialog, self.label("Set everything back?", 19.0, true, p.ink), Style::new());
        ui.paragraph(dialog, Paragraph::new("The switches and the text size go back to how they were at first.", self.f.sans, 15.5, p.body), Style::new().w(ALL).pad(0.0, 0.0, 0.0, 8.0));
        self.dialog_ok = Some(ui.button(dialog, button("Set back", self.f.sans_semi, 16.0, p.on_accent, p.danger_hover), Style::new().w(ALL).h(Len::Px(50.0)).radius(14.0).fill(p.danger)));
        self.dialog = Some(dialog);
    }
}

/// Two thousand people, in the order of a phone's list, no two with the same name.
fn person(i: usize) -> (String, String) {
    const FIRST: [&str; 40] = ["Ada", "Aina", "Amir", "Bea", "Bruno", "Carla", "Clara", "Daan", "David", "Elena", "Emil", "Farah", "Filip", "Greta", "Hana", "Hugo", "Ines", "Ivan", "Jana", "Joel", "Kofi", "Laura", "Leo", "Marc", "Mei", "Milan", "Nadia", "Nils", "Olga", "Oscar", "Paula", "Radu", "Rosa", "Sofia", "Sven", "Tomas", "Uma", "Vera", "Yusuf", "Zoe"];
    const LAST: [&str; 50] = ["Adler", "Alvarez", "Bauer", "Bianchi", "Costa", "Cruz", "Dubois", "Duarte", "Eriksen", "Esteve", "Ferrer", "Fischer", "Galli", "Gómez", "Hansen", "Horvat", "Ibarra", "Ionescu", "Janssen", "Jensen", "Klein", "Kowalski", "Lang", "Lindqvist", "Marin", "Moreau", "Nagy", "Novak", "Okafor", "Olsen", "Petit", "Popa", "Quintana", "Reyes", "Rossi", "Santos", "Silva", "Soler", "Tanaka", "Torres", "Unger", "Urban", "Vidal", "Vogel", "Weber", "Wolf", "Yilmaz", "Young", "Zanetti", "Ziegler"];
    let (first, last) = (FIRST[i / 50], LAST[i % 50]);
    let plain = format!("{first}.{last}").to_lowercase().replace('ó', "o");
    (format!("{first} {last}"), format!("{plain}@example.com"))
}

fn initials(name: &str) -> String {
    name.split(' ').filter_map(|w| w.chars().next()).collect()
}

fn hue(i: usize) -> Color {
    const HUES: [u32; 6] = [0x2F5BD3, 0x2F7D5B, 0xB4631A, 0x7A4BB0, 0x9A3B5E, 0x3F6E85];
    Color::hex(HUES[i * 5 % 7 % HUES.len()])
}

/// A pocket calculator: each operation takes the result so far.
#[derive(Clone, Debug)]
pub struct Calc {
    pub shown: String,
    held: Option<(f64, char)>,
    /// The next digit starts a new number.
    fresh: bool,
}

impl Default for Calc {
    fn default() -> Calc {
        Calc { shown: "0".into(), held: None, fresh: true }
    }
}

impl Calc {
    fn value(&self) -> f64 {
        self.shown.replace('−', "-").parse().unwrap_or(0.0)
    }

    fn put(&mut self, v: f64) {
        self.shown = written(v);
        self.fresh = true;
    }

    fn so_far(&self) -> String {
        self.held.map_or(String::new(), |(v, op)| format!("{} {op}", written(v)))
    }

    pub fn press(&mut self, key: char) {
        if self.shown == "Error" && key != 'C' {
            *self = Calc::default();
        }
        match key {
            '0'..='9' | '.' => {
                if self.fresh {
                    self.shown = if key == '.' { "0".into() } else { String::new() };
                    self.fresh = false;
                }
                if self.shown.len() < 12 && !(key == '.' && self.shown.contains('.')) {
                    if self.shown == "0" && key != '.' {
                        self.shown.clear();
                    }
                    self.shown.push(key);
                }
            }
            'C' => *self = Calc::default(),
            '⌫' => {
                self.shown.pop();
                if self.shown.is_empty() || self.shown == "−" {
                    self.shown = "0".into();
                }
            }
            '±' => {
                let v = -self.value();
                let fresh = self.fresh;
                self.put(v);
                self.fresh = fresh;
            }
            '%' => self.put(self.value() / 100.0),
            '=' => {
                self.work_out();
                self.held = None;
            }
            op => {
                if !self.fresh || self.held.is_none() {
                    self.work_out();
                }
                if self.shown != "Error" {
                    self.held = Some((self.value(), op));
                    self.fresh = true;
                }
            }
        }
    }

    fn work_out(&mut self) {
        let Some((a, op)) = self.held else { return };
        let b = self.value();
        self.put(match op {
            '+' => a + b,
            '−' => a - b,
            '×' => a * b,
            _ => a / b,
        });
    }
}

/// A number as a person writes it: 0.3, not 0.30000000000000004.
fn written(v: f64) -> String {
    if !v.is_finite() {
        return "Error".into();
    }
    if v != 0.0 && !(1e-9..1e12).contains(&v.abs()) {
        return format!("{v:.5e}").replace('-', "−");
    }
    let s = format!("{v:.9}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.replace('-', "−") }
}
