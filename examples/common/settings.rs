//! The settings sample: every control on one page, in light or dark. A theme choice
//! (light/dark), accent swatches, density, notification toggles, account fields and a reset
//! dialog. Rebuilt from scratch when the theme changes (building it takes a few
//! milliseconds), so no widget has to know about themes.
//!
//! Needs `screen.rs` included next to it as `crate::screen` (fonts and palettes).
#![allow(dead_code)]

use crate::screen::{button, fonts, theme_for, Palette, DARK, LIGHT};
use hyperpane::canvas::Color;
use hyperpane::platform::TitleBar;
use hyperpane::widgets::{Align, Button, Choice, Field, Icon, Id, Label, Len, Overlay, ShortcutTarget, Style, Swatch, Toggle, Ui, UiEvent};

pub const ACCENTS: [(&str, u32); 6] = [("Blue", 0x2F5BD3), ("Teal", 0x0F8B8D), ("Green", 0x2E8B57), ("Amber", 0xC98A12), ("Red", 0xC0392B), ("Graphite", 0x4A4F57)];
pub const ACCENT_GROUP: u32 = 1;

/// What the settings hold; the page is built from it.
#[derive(Clone, Debug, PartialEq)]
pub struct State {
    pub dark: bool,
    pub accent: usize,
    pub density: usize,
    pub notify_email: bool,
    pub notify_desktop: bool,
    pub weekly_summary: bool,
    pub name: String,
    pub email: String,
    /// The system's contrast theme, when one is on: the page uses its colours.
    pub contrast: Option<hyperpane::SystemColors>,
}

impl Default for State {
    fn default() -> State {
        State { dark: false, accent: 0, density: 1, notify_email: true, notify_desktop: false, weekly_summary: true, name: "Alex Moreno".into(), email: "alex@example.com".into(), contrast: None }
    }
}

pub struct Ids {
    pub bar: TitleBar,
    pub theme: Id,
    pub swatches: Vec<Id>,
    pub density: Id,
    pub notify_email: Id,
    pub notify_desktop: Id,
    pub weekly_summary: Id,
    pub name: Id,
    pub email: Id,
    pub reset: Id,
    pub dialog: Id,
    pub dialog_cancel: Id,
    pub dialog_reset: Id,
}

pub fn palette(st: &State) -> Palette {
    if let Some(c) = &st.contrast {
        return crate::screen::contrast(c);
    }
    let mut p = if st.dark { DARK } else { LIGHT };
    let a = Color::hex(ACCENTS[st.accent.min(ACCENTS.len() - 1)].1);
    p.accent = a;
    p.accent_hover = a;
    p
}

pub fn build(st: &State) -> (Ui, Ids) {
    let f = fonts();
    let p = palette(st);
    let mut ui = Ui::new(theme_for(&p));
    let bar = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center));
    ui.text(bar, Label::new("Hyperpane · Settings sample", f.sans, 13.0, p.body), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));
    let page = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(40.0, 28.0, 40.0, 28.0).gap(22.0));
    ui.text(page, Label::new("Settings", f.serif, 28.0, p.ink), Style::new());

    let section = |ui: &mut Ui, title: &str| {
        let s = ui.column(page, Style::new().w(Len::Fill(1.0)).pad(20.0, 16.0, 20.0, 16.0).gap(4.0).radius(12.0).border(1.0, p.line).fill(p.side));
        ui.text(s, Label::new(title, f.sans_semi, 15.0, p.ink), Style::new().pad(0.0, 5.0, 0.0, 5.0));
        s
    };
    // One row: a label and a hint on the left, the control on the right.
    let row = |ui: &mut Ui, sec: Id, label: &str, hint: &str| {
        // Auto heights: with bigger text (Windows' Text size) rows and controls grow.
        let r = ui.row(sec, Style::new().w(Len::Fill(1.0)).pad(0.0, 9.0, 0.0, 9.0).cross(Align::Center).gap(16.0));
        let text = ui.column(r, Style::new().w(Len::Fill(1.0)).gap(2.0));
        ui.text(text, Label::new(label, f.sans_med, 14.0, p.ink), Style::new());
        if !hint.is_empty() {
            ui.text(text, Label::new(hint, f.sans, 12.5, p.muted), Style::new());
        }
        r
    };

    let look = section(&mut ui, "Appearance");
    let r = row(&mut ui, look, "Theme", "Light or dark; everything follows it.");
    let theme = ui.choice(r, Choice::new(&["Light", "Dark"], st.dark as usize, f.sans, 14.0, p.ink), Style::new().w(Len::Px(160.0)).pad(10.0, 8.0, 10.0, 8.0).radius(7.0).border(1.0, p.line).fill(p.bg));
    let r = row(&mut ui, look, "Accent colour", "Buttons, focus, selection and charts.");
    let sw_row = ui.row(r, Style::new().gap(10.0).cross(Align::Center));
    let swatches: Vec<Id> = ACCENTS.iter().enumerate().map(|(i, a)| ui.swatch(sw_row, Swatch::new(Color::hex(a.1), ACCENT_GROUP, i == st.accent), Style::new().size(24.0, 24.0))).collect();
    // Screen readers say "Blue, radio button" rather than the colour's hex code.
    for (sw, a) in swatches.iter().zip(ACCENTS) {
        ui.set_name(*sw, a.0);
    }
    let r = row(&mut ui, look, "Density", "Spacing of lists and tables.");
    let density = ui.choice(r, Choice::new(&["Compact", "Comfortable", "Spacious"], st.density, f.sans, 14.0, p.ink), Style::new().w(Len::Px(160.0)).pad(10.0, 8.0, 10.0, 8.0).radius(7.0).border(1.0, p.line).fill(p.bg));

    let notes = section(&mut ui, "Notifications");
    let r = row(&mut ui, notes, "Email", "When a quote is accepted or an invoice is paid.");
    let notify_email = ui.toggle(r, Toggle::new(st.notify_email), Style::new());
    let r = row(&mut ui, notes, "Desktop", "A Windows notification, even when the app is in the background.");
    let notify_desktop = ui.toggle(r, Toggle::new(st.notify_desktop), Style::new());
    let r = row(&mut ui, notes, "Weekly summary", "");
    let weekly_summary = ui.toggle(r, Toggle::new(st.weekly_summary), Style::new());

    let acct = section(&mut ui, "Account");
    let field = |ui: &mut Ui, label: &str, text: &str| {
        let r = row(ui, acct, label, "");
        ui.field(r, Field::new(text, f.sans, 14.0, p.ink), Style::new().w(Len::Px(280.0)).pad(10.0, 8.0, 10.0, 8.0).radius(7.0).border(1.0, p.line).fill(p.bg))
    };
    let name = field(&mut ui, "Name", &st.name);
    let email = field(&mut ui, "Email", &st.email);
    let actions = ui.row(page, Style::new().w(Len::Fill(1.0)).main(Align::End));
    let reset = ui.button(actions, button("Reset to defaults", f.sans_med, 13.5, p.ink, p.chip_hover), Style::new().pad(14.0, 8.0, 14.0, 8.0).radius(8.0).fill(p.chip));

    let mut ds = Style::new().w(Len::Px(400.0)).pad(22.0, 20.0, 22.0, 18.0).gap(10.0).radius(12.0).fill(p.dialog);
    if let Some(b) = p.dialog_border {
        ds = ds.border(1.0, b);
    }
    let dialog = ui.overlay(Overlay::dialog(), ds);
    ui.text(dialog, Label::new("Reset all settings?", f.sans_semi, 17.0, p.ink), Style::new());
    ui.text(dialog, Label::new("Theme, colours and notifications go back to their defaults.", f.sans, 13.5, p.body), Style::new());
    let da = ui.row(dialog, Style::new().w(Len::Fill(1.0)).pad(0.0, 10.0, 0.0, 0.0).gap(10.0).main(Align::End));
    let dialog_cancel = ui.button(da, button("Cancel", f.sans_med, 13.5, p.ink, p.chip_hover), Style::new().pad(14.0, 8.0, 14.0, 8.0).radius(8.0).fill(p.chip));
    let dialog_reset = ui.button(da, button("Reset", f.sans_semi, 13.5, p.on_accent, p.danger_hover), Style::new().pad(16.0, 8.0, 16.0, 8.0).radius(8.0).fill(p.danger));
    ui.add_shortcut("Ctrl+D", ShortcutTarget::Action(1));

    (ui, Ids { bar: TitleBar { height: 40.0, min, max, close }, theme, swatches, density, notify_email, notify_desktop, weekly_summary, name, email, reset, dialog, dialog_cancel, dialog_reset })
}

/// Applies an event to the state. Returns true when the page must be rebuilt (the theme or
/// accent changed, or everything was reset).
pub fn handle(ui: &mut Ui, ids: &Ids, st: &mut State, ev: UiEvent) -> bool {
    match ev {
        UiEvent::Changed(id) if id == ids.theme => {
            st.dark = ui.choice_selected(id) == 1;
            true
        }
        UiEvent::Action(1) => {
            st.dark = !st.dark;
            true
        }
        UiEvent::Changed(id) if ids.swatches.contains(&id) => {
            st.accent = ids.swatches.iter().position(|&s| s == id).unwrap_or(0);
            true
        }
        UiEvent::Changed(id) if id == ids.density => {
            st.density = ui.choice_selected(id);
            false
        }
        UiEvent::Changed(id) if id == ids.notify_email => {
            st.notify_email = ui.toggle_on(id);
            false
        }
        UiEvent::Changed(id) if id == ids.notify_desktop => {
            st.notify_desktop = ui.toggle_on(id);
            false
        }
        UiEvent::Changed(id) if id == ids.weekly_summary => {
            st.weekly_summary = ui.toggle_on(id);
            false
        }
        UiEvent::Changed(id) if id == ids.name => {
            st.name = ui.field_text(id).to_string();
            false
        }
        UiEvent::Changed(id) if id == ids.email => {
            st.email = ui.field_text(id).to_string();
            false
        }
        UiEvent::Clicked(id) if id == ids.reset => {
            ui.open(ids.dialog);
            false
        }
        UiEvent::Clicked(id) if id == ids.dialog_cancel => {
            ui.close(ids.dialog);
            false
        }
        UiEvent::Clicked(id) if id == ids.dialog_reset => {
            *st = State::default();
            true
        }
        _ => false,
    }
}

/// Rebuilds the page for a new state in place, keeping the window size and the focus (the
/// build is deterministic, so ids are the same).
pub fn rebuild(ui: &mut Ui, ids: &mut Ids, st: &State) {
    let (size, focused, kb) = (ui.size, ui.focused, ui.focus_visible);
    let (mut fresh, fresh_ids) = build(st);
    fresh.keep_system_from(ui);
    fresh.size = size;
    fresh.layout();
    if let Some(f) = focused.filter(|&f| f < fresh.nodes.len() && fresh.top_overlay().is_none()) {
        fresh.focus(Some(f), kb);
    }
    fresh.damage_all();
    *ui = fresh;
    *ids = fresh_ids;
}
