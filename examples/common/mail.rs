//! The mail sample (office): folders, a virtual message list, a reading pane of wrapped
//! paragraphs, and a reply dialog with a multi-line body. Proves wrapped text and the
//! multi-line field.
//!
//! Needs `screen.rs` included next to it as `crate::screen`.
#![allow(dead_code)]

use crate::screen::{button, fonts, theme_for, Palette};
use hyperpane::canvas::Color;
use hyperpane::platform::TitleBar;
use hyperpane::widgets::{Align, Button, Field, Icon, Id, Label, Len, Overlay, Paragraph, Style, Ui, UiEvent};
use std::rc::Rc;

pub struct Message {
    pub from: &'static str,
    pub subject: &'static str,
    pub when: &'static str,
    pub body: &'static str,
}

pub const MESSAGES: [Message; 6] = [
    Message { from: "Laura Gómez", subject: "Kitchen tiles: delivery moved to Thursday", when: "09:41", body: "Hi Alex,\n\nThe supplier called this morning: the 60×60 porcelain tiles for the second-floor kitchen will now arrive on Thursday between 8 and 10, not Wednesday. They apologised and will waive the delivery fee.\n\nCould you make sure someone is on site to sign for them? The pallets are heavy and need the side entrance, so please keep the driveway clear.\n\nAlso, the client asked whether we could start grouting on Friday instead of Monday. I said I would check with you before promising anything.\n\nThanks,\nLaura" },
    Message { from: "Northwind Renovations", subject: "Quote 2026-0142 accepted", when: "08:15", body: "Good morning,\n\nWe accept quote 2026-0142 for the kitchen renovation as sent on 12 November, including the optional waterproofing membrane.\n\nPlease send the first invoice for the 30 % deposit. Our accounts department needs the purchase order number NW-88231 on it.\n\nKind regards,\nPurchasing" },
    Message { from: "Coho Electrics", subject: "Re: rewiring schedule", when: "Yesterday", body: "We can start the rewiring on the 24th if the plasterers are done by then. Two electricians, three days. The consumer unit will be swapped on the last day, so the power will be off for about four hours." },
    Message { from: "Bank", subject: "Payment received: 4,118.40", when: "Yesterday", body: "A payment of 4,118.40 from Contoso Builders has been credited to your account ending 0412." },
    Message { from: "Mario Rossi", subject: "Photos from the site visit", when: "Mon", body: "Attached are the photos from Monday's visit. The damp patch behind the boiler is worse than we thought; I would add a line for the extra plaster work before we send the final invoice." },
    Message { from: "Accountant", subject: "Quarterly VAT figures", when: "Mon", body: "Please send the purchase invoices for the quarter by Friday so I can prepare the VAT return. Electronic copies are fine." },
];

pub struct Ids {
    pub bar: TitleBar,
    /// The round "+" on the rail.
    pub new_message: Id,
    pub list: Id,
    pub subject: Id,
    pub from: Id,
    pub body: Id,
    pub reply: Id,
    pub compose: Id,
    pub to: Id,
    pub compose_subject: Id,
    pub compose_body: Id,
    pub send: Id,
    pub discard: Id,
}

pub fn build(p: &Palette) -> (Ui, Ids) {
    let f = fonts();
    let p = *p;
    let mut ui = Ui::new(theme_for(&p));
    let root = ui.root;

    let bar = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).pad(14.0, 0.0, 0.0, 0.0).cross(Align::Center).fill(p.side));
    ui.text(bar, Label::new("Hyperpane · Mail sample", f.sans, 13.0, p.body), Style::new().w(Len::Fill(1.0)));
    let caption = |icon| Button { label: Label::new("", f.sans, 12.0, p.ink), icon: Some(icon), hover_fill: p.chip_hover, press_fill: p.caption_press, hover_ink: None, focusable: false };
    let min = ui.button(bar, caption(Icon::Minimize), Style::new().size(46.0, 40.0));
    let max = ui.button(bar, caption(Icon::Maximize), Style::new().size(46.0, 40.0));
    let close = ui.button(bar, Button { hover_fill: Color::hex(0xC42B1C), press_fill: Color::hex(0xC94F43), hover_ink: Some(Color::WHITE), ..caption(Icon::Close) }, Style::new().size(46.0, 40.0));

    let body = ui.row(root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    // An account rail: a narrow dark strip with round initials and a compose button, instead
    // of a sidebar of folder names.
    let rail_bg = if p.bg.r < 128 { Color::hex(0x0F1013) } else { Color::hex(0x1E2140) };
    let rail = ui.column(body, Style::new().w(Len::Px(68.0)).h(Len::Fill(1.0)).pad(14.0, 16.0, 14.0, 16.0).gap(14.0).fill(rail_bg).cross(Align::Center));
    let compose_btn = ui.button(rail, button("+", f.sans_semi, 22.0, Color::WHITE, p.accent_hover), Style::new().size(40.0, 40.0).radius(20.0).fill(p.accent));
    ui.column(rail, Style::new().w(Len::Px(24.0)).h(Len::Px(1.0)).fill(Color::WHITE.alpha(40)));
    for (i, (initials, color)) in [("AM", 0xF2A541u32), ("NW", 0x5BC0BE), ("CB", 0xE76F51)].iter().enumerate() {
        let a = ui.button(rail, button(initials, f.sans_semi, 13.0, Color::hex(0x1B1D22), Color::hex(*color)), Style::new().size(40.0, 40.0).radius(20.0).fill(Color::hex(*color)));
        if i == 0 {
            ui.set_border(a, Some((2.5, Color::WHITE)));
        }
    }

    // The message column: folder pills over the list.
    let msgs = ui.column(body, Style::new().w(Len::Px(380.0)).h(Len::Fill(1.0)));
    let pills = ui.row(msgs, Style::new().w(Len::Fill(1.0)).pad(14.0, 14.0, 14.0, 10.0).gap(6.0).cross(Align::Center));
    for (i, name) in ["Inbox  6", "Drafts", "Sent", "Archive"].iter().enumerate() {
        let (ink, fill) = if i == 0 { (p.on_accent, p.accent) } else { (p.body, p.chip) };
        ui.button(pills, button(name, f.sans_med, 12.5, ink, if i == 0 { p.accent_hover } else { p.chip_hover }), Style::new().h(Len::Px(28.0)).pad(12.0, 0.0, 12.0, 0.0).radius(14.0).fill(fill));
    }
    ui.column(msgs, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(p.line));

    // Messages: two text lines and a preview line per row.
    let make = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.nodes[row].style = Style::new().w(Len::Fill(1.0)).h(Len::Px(78.0)).pad(14.0, 10.0, 16.0, 10.0).gap(12.0);
        ui.text(row, Label::new("", f.sans_semi, 13.0, Color::WHITE).align(Align::Center), Style::new().size(38.0, 38.0).radius(19.0));
        let col = ui.column(row, Style::new().w(Len::Fill(1.0)).gap(3.0));
        let top = ui.row(col, Style::new().w(Len::Fill(1.0)));
        ui.text(top, Label::new("", f.sans_semi, 13.5, p.ink), Style::new().w(Len::Fill(1.0)));
        ui.text(top, Label::new("", f.sans, 12.0, p.muted), Style::new());
        ui.text(col, Label::new("", f.sans_med, 13.0, p.body), Style::new().w(Len::Fill(1.0)));
        ui.text(col, Label::new("", f.sans, 12.5, p.muted), Style::new().w(Len::Fill(1.0)));
    });
    let bind = Rc::new(move |ui: &mut Ui, row: Id, i: usize| {
        let m = &MESSAGES[i];
        let (avatar, col) = (ui.nodes[row].children[0], ui.nodes[row].children[1]);
        let initials: String = m.from.split_whitespace().filter_map(|w| w.chars().next()).take(2).collect();
        ui.set_text(avatar, &initials);
        const HUES: [u32; 6] = [0x5B6CF0, 0x2E9C8F, 0xD9822B, 0x8E5BD9, 0xC2416B, 0x4A8FD9];
        ui.set_fill(avatar, Some(Color::hex(HUES[i % HUES.len()])));
        let top = ui.nodes[col].children[0];
        let (from, when) = (ui.nodes[top].children[0], ui.nodes[top].children[1]);
        let (subject, preview) = (ui.nodes[col].children[1], ui.nodes[col].children[2]);
        ui.set_text(from, m.from);
        ui.set_text(when, m.when);
        ui.set_text(subject, m.subject);
        // The whole first line: the label ends it with "…" where the row is too narrow.
        let first = m.body.split('\n').find(|l| l.len() > 12).unwrap_or("");
        ui.set_text(preview, &first);
    });
    let list = ui.virtual_list(msgs, MESSAGES.len(), 78.0, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    ui.set_name(list, "Messages");
    // Typing a sender's name finds their message, as in a Windows list.
    ui.set_row_text(list, Rc::new(|i| MESSAGES[i].from.to_string()));
    ui.column(body, Style::new().w(Len::Px(1.0)).h(Len::Fill(1.0)).fill(p.line));

    // Reading pane: the body wraps to the pane's width.
    let read = ui.list(body, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad(32.0, 24.0, 32.0, 24.0).gap(10.0));
    let subject = ui.paragraph(read, Paragraph::new("", f.serif, 24.0, p.ink).leading(1.15), Style::new().w(Len::Fill(1.0)));
    let meta = ui.row(read, Style::new().w(Len::Fill(1.0)).cross(Align::Center).gap(12.0));
    let from = ui.text(meta, Label::new("", f.sans, 13.0, p.muted), Style::new().w(Len::Fill(1.0)));
    let reply = ui.button(meta, button("Reply", f.sans_semi, 13.5, p.on_accent, p.accent_hover), Style::new().h(Len::Px(32.0)).pad(16.0, 0.0, 16.0, 0.0).radius(8.0).fill(p.accent));
    ui.column(read, Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)).fill(p.line));
    let body_p = ui.paragraph(read, Paragraph::new("", f.sans, 14.5, p.body).leading(1.45), Style::new().w(Len::Fill(1.0)).pad(0.0, 8.0, 0.0, 0.0));

    // Reply dialog with a multi-line body.
    let mut ds = Style::new().w(Len::Px(620.0)).pad(22.0, 20.0, 22.0, 18.0).gap(10.0).radius(12.0).fill(p.dialog);
    if let Some(b) = p.dialog_border {
        ds = ds.border(1.0, b);
    }
    let compose = ui.overlay(Overlay::dialog(), ds);
    ui.text(compose, Label::new("Reply", f.sans_semi, 17.0, p.ink), Style::new());
    let field = |ui: &mut Ui, label: &str, text: &str| {
        let r = ui.row(compose, Style::new().w(Len::Fill(1.0)).cross(Align::Center).gap(10.0));
        ui.text(r, Label::new(label, f.sans_med, 12.5, p.muted), Style::new().w(Len::Px(56.0)));
        ui.field(r, Field::new(text, f.sans, 14.0, p.ink), Style::new().w(Len::Fill(1.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, p.line).fill(p.bg))
    };
    let to = field(&mut ui, "To", "");
    let compose_subject = field(&mut ui, "Subject", "");
    let compose_body = ui.field(compose, Field::new("", f.sans, 14.0, p.ink).multiline().placeholder("Write your reply. Enter starts a new line; Ctrl+Enter sends.", p.muted), Style::new().w(Len::Fill(1.0)).h(Len::Px(220.0)).pad(12.0, 10.0, 12.0, 10.0).radius(8.0).border(1.0, p.line).fill(p.bg));
    let actions = ui.row(compose, Style::new().w(Len::Fill(1.0)).pad(0.0, 6.0, 0.0, 0.0).gap(10.0).main(Align::End));
    let discard = ui.button(actions, button("Discard", f.sans_med, 13.5, p.ink, p.chip_hover), Style::new().h(Len::Px(34.0)).pad(14.0, 0.0, 14.0, 0.0).radius(8.0).fill(p.chip));
    let send = ui.button(actions, button("Send", f.sans_semi, 13.5, p.on_accent, p.accent_hover), Style::new().h(Len::Px(34.0)).pad(18.0, 0.0, 18.0, 0.0).radius(8.0).fill(p.accent));

    ui.set_name(compose_btn, "New message");
    let ids = Ids { bar: TitleBar { height: 40.0, min, max, close }, new_message: compose_btn, list, subject, from, body: body_p, reply, compose, to, compose_subject, compose_body, send, discard };
    ui.select_row(list, Some(0));
    show(&mut ui, &ids, 0);
    (ui, ids)
}

/// Shows message `i` in the reading pane.
pub fn show(ui: &mut Ui, ids: &Ids, i: usize) {
    let m = &MESSAGES[i.min(MESSAGES.len() - 1)];
    ui.set_text(ids.subject, m.subject);
    ui.set_text(ids.from, &format!("{}  ·  {}", m.from, m.when));
    ui.set_text(ids.body, m.body);
}

/// What the sample does with events. Returns the text sent, if a reply was sent.
pub fn handle(ui: &mut Ui, ids: &Ids, ev: UiEvent) -> Option<String> {
    match ev {
        UiEvent::Changed(id) if id == ids.list => {
            if let Some(i) = ui.virtual_selected(id) {
                show(ui, ids, i);
            }
        }
        UiEvent::Clicked(id) if id == ids.reply => {
            let i = ui.virtual_selected(ids.list).unwrap_or(0);
            let m = &MESSAGES[i];
            ui.set_field_text(ids.to, m.from);
            ui.set_field_text(ids.compose_subject, &format!("Re: {}", m.subject));
            ui.set_field_text(ids.compose_body, "");
            ui.open(ids.compose);
            ui.focus(Some(ids.compose_body), false);
        }
        UiEvent::Clicked(id) if id == ids.new_message => {
            ui.set_field_text(ids.to, "");
            ui.set_field_text(ids.compose_subject, "");
            ui.set_field_text(ids.compose_body, "");
            ui.open(ids.compose);
        }
        UiEvent::Clicked(id) if id == ids.discard => ui.close(ids.compose),
        UiEvent::Clicked(id) if id == ids.send => {
            let text = ui.field_text(ids.compose_body).to_string();
            ui.close(ids.compose);
            return Some(text);
        }
        UiEvent::Submit(id) if id == ids.compose_body => {
            let text = ui.field_text(id).to_string();
            ui.close(ids.compose);
            return Some(text);
        }
        _ => {}
    }
    None
}
