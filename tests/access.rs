//! Accessibility tests: the tree a screen reader gets, dumped as text and compared with an
//! approved file in `tests/golden/*.access.txt` (approve with
//! `UPDATE_GOLDEN=1 cargo test --release --test access`, after reading the diff), and the
//! actions a screen reader can take (click, focus, set a value, expand), applied in-process.
#![cfg(feature = "access")]

#[path = "../examples/common/screen.rs"]
mod screen;
#[path = "../examples/common/settings.rs"]
mod settings;
#[path = "../examples/common/ledger.rs"]
mod ledger;
#[path = "../examples/common/mail.rs"]
mod mail;

use accesskit::{Action, ActionData, ActionRequest, Role, TreeId};
use hyperpane::access::{apply, dump, node_id, tree_update};
use hyperpane::widgets::{Clipboard, Field, Id, Key, Len, Mods, Style, Ui, UiEvent};
use std::path::PathBuf;

struct NoClip;
impl Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

fn root() -> PathBuf {
    // Asked at run time first (Cargo sets it): the program may have been built on another system.
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| env!("CARGO_MANIFEST_DIR").into(), PathBuf::from)
}

/// Compares a dump with `tests/golden/{name}.access.txt`.
fn check(name: &str, actual: &str) {
    let golden = root().join("tests/golden").join(format!("{name}.access.txt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, actual).unwrap();
        return;
    }
    let out = root().join("target/golden");
    let _ = std::fs::create_dir_all(&out);
    let Ok(expected) = std::fs::read_to_string(&golden) else {
        std::fs::write(out.join(format!("{name}.access.txt")), actual).unwrap();
        panic!("{name}: no approved tree at {}; the dump is in target/golden/{name}.access.txt (approve with UPDATE_GOLDEN=1)", golden.display());
    };
    let expected = expected.replace("\r\n", "\n");
    if expected != actual {
        std::fs::write(out.join(format!("{name}.access.txt")), actual).unwrap();
        let first = expected.lines().zip(actual.lines()).position(|(a, b)| a != b).unwrap_or(expected.lines().count().min(actual.lines().count()));
        panic!(
            "{name}: the accessibility tree changed at line {}:\n  approved: {}\n  now:      {}\n(full dump in target/golden/{name}.access.txt)",
            first + 1,
            expected.lines().nth(first).unwrap_or("<end>"),
            actual.lines().nth(first).unwrap_or("<end>")
        );
    }
}

fn req(action: Action, id: Id, data: Option<ActionData>) -> ActionRequest {
    ActionRequest { action, target_tree: TreeId::ROOT, target_node: node_id(id), data }
}

fn laid_out(mut ui: Ui, w: f32, h: f32) -> Ui {
    ui.size = (w, h);
    ui.layout();
    ui
}

#[test]
fn settings_tree() {
    let (ui, ids) = settings::build(&settings::State::default());
    let mut ui = laid_out(ui, 900.0, 760.0);
    ui.focus(Some(ids.swatches[2]), true);
    check("settings", &dump(&ui, "Hyperpane settings"));
}

#[test]
fn order_form_tree_with_dialog_and_choice_popup() {
    let (ui, ids, _) = screen::build(6);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.focus(Some(ids.customer), true);
    check("screen", &dump(&ui, "Order 2026-0142"));

    ui.focus(Some(ids.tax), true);
    ui.key(Key::Space, Mods::NONE, &mut NoClip);
    ui.layout();
    check("screen_choice_popup", &dump(&ui, "Order 2026-0142"));
    ui.key(Key::Escape, Mods::NONE, &mut NoClip);

    ui.open(ids.dialog);
    ui.layout();
    check("screen_dialog", &dump(&ui, "Order 2026-0142"));
}

#[test]
fn ledger_tree_shows_only_visible_rows_with_their_place_in_a_million() {
    let (ui, ids, data) = ledger::build(1_000_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.focus(Some(ids.list), true);
    for _ in 0..3 {
        for e in ui.key(Key::Down, Mods::NONE, &mut NoClip) {
            ledger::handle(&mut ui, &ids, &data, e);
        }
    }
    ui.layout();
    let d = dump(&ui, "Ledger");
    assert!(d.lines().count() < 120, "a million rows, but only the visible ones in the tree: {} lines", d.lines().count());
    check("ledger", &d);
}

#[test]
fn mail_tree() {
    let (ui, _) = mail::build(&screen::LIGHT);
    let ui = laid_out(ui, 1366.0, 768.0);
    check("mail", &dump(&ui, "Mail"));
}

#[test]
fn a_password_never_reaches_the_tree() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0));
    let pw = ui.field(col, Field::new("hunter2 secret", f.sans, 14.0, screen::INK).password(), Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)));
    ui.set_name(pw, "SMTP password");
    let ui = laid_out(ui, 400.0, 100.0);
    let up = tree_update(&ui, 1.0, "Mail settings");
    let node = &up.nodes.iter().find(|(id, _)| *id == node_id(pw)).unwrap().1;
    assert_eq!(node.role(), Role::PasswordInput);
    assert_eq!(node.label(), Some("SMTP password"));
    assert_eq!(node.value().map(|v| v.chars().count()), Some(14));
    let all = format!("{:?}", up.nodes);
    assert!(!all.contains("hunter2") && !all.contains("secret"), "the password text is nowhere in the tree");
}

#[test]
fn screen_reader_actions_do_what_a_click_or_key_would() {
    let (ui, ids) = settings::build(&settings::State::default());
    let mut ui = laid_out(ui, 900.0, 760.0);

    // A button: Click is a click.
    assert_eq!(apply(&mut ui, &req(Action::Click, ids.reset, None)), vec![UiEvent::Clicked(ids.reset)]);

    // A toggle: Click flips it.
    let before = ui.toggle_on(ids.notify_desktop);
    assert_eq!(apply(&mut ui, &req(Action::Click, ids.notify_desktop, None)), vec![UiEvent::Changed(ids.notify_desktop)]);
    assert_eq!(ui.toggle_on(ids.notify_desktop), !before);

    // A swatch: Click picks it, and the others in its group are unpicked.
    assert_eq!(apply(&mut ui, &req(Action::Click, ids.swatches[3], None)), vec![UiEvent::Changed(ids.swatches[3])]);
    assert_eq!(ui.swatch_selected(settings::ACCENT_GROUP), Some(ids.swatches[3]));

    // Focus moves the keyboard focus, with the ring.
    apply(&mut ui, &req(Action::Focus, ids.email, None));
    assert_eq!(ui.focused, Some(ids.email));
    assert!(ui.focus_visible);

    // SetValue replaces a field's text.
    assert_eq!(apply(&mut ui, &req(Action::SetValue, ids.name, Some(ActionData::Value("Robin Doe".into())))), vec![UiEvent::Changed(ids.name)]);
    assert_eq!(ui.field_text(ids.name), "Robin Doe");

    // A choice: Expand opens its popup, Click on an option picks it, as the mouse would.
    apply(&mut ui, &req(Action::Expand, ids.density, None));
    ui.layout();
    let up = tree_update(&ui, 1.0, "t");
    let combo = &up.nodes.iter().find(|(id, _)| *id == node_id(ids.density)).unwrap().1;
    assert_eq!(combo.is_expanded(), Some(true));
    let option = up.nodes.iter().find(|(_, n)| n.role() == Role::ListBoxOption && n.label() == Some("Spacious")).map(|(id, _)| *id).expect("the open popup lists Spacious");
    let ev = apply(&mut ui, &ActionRequest { action: Action::Click, target_tree: TreeId::ROOT, target_node: option, data: None });
    let ev: Vec<UiEvent> = ev.into_iter().chain(ui.take_events()).collect();
    assert!(ev.contains(&UiEvent::Changed(ids.density)), "{ev:?}");
    assert_eq!(ui.choice_selected(ids.density), 2);
}

#[test]
fn a_screen_reader_selects_a_virtual_row_by_clicking_it() {
    let (ui, ids, _) = ledger::build(1_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    let (row, item) = ui.virtual_rows(ids.list).into_iter().find_map(|(r, i)| i.filter(|&i| i == 3).map(|i| (r, i))).expect("row 3 is visible");
    assert_eq!(apply(&mut ui, &req(Action::Click, row, None)), vec![UiEvent::Changed(ids.list)]);
    assert_eq!(ui.virtual_selected(ids.list), Some(item));
}

/// What a screen reader costs while it listens: the tree is rebuilt after every update that
/// repaints something. Prints the median time per screen (`--nocapture` to see it).
///
/// The limits come from rows on the dev PC (i5-8600K, Balanced plan, about 1.2 GHz): the
/// 500-line order form took 1.00 ms in a release build and 2.49 ms in a debug one, so each
/// build's limit is twice its own figure. The per-node check holds in either build and at
/// any clock: a fixed cost per node kind (reshaping every field's text on each build made
/// the settings screen 25 µs a node against the order form's 1.2) shows as a ratio.
#[test]
fn building_the_tree_is_cheap_enough_to_do_after_every_update() {
    let limit_ms = if cfg!(debug_assertions) { 5.0 } else { 2.0 };
    let time = |name: &str, ui: &Ui| -> f64 {
        let mut t: Vec<f64> = (0..41)
            .map(|_| {
                let s = std::time::Instant::now();
                std::hint::black_box(tree_update(ui, 1.0, "t"));
                s.elapsed().as_secs_f64() * 1000.0
            })
            .collect();
        t.sort_by(f64::total_cmp);
        let nodes = tree_update(ui, 1.0, "t").nodes.len();
        println!("{{\"bench\":\"access tree\",\"screen\":\"{name}\",\"nodes\":{nodes},\"median_ms\":{:.3}}}", t[20]);
        assert!(t[20] < limit_ms, "{name}: {:.3} ms (limit {limit_ms} ms in this build)", t[20]);
        t[20] * 1000.0 / nodes as f64
    };
    let (ui, _) = settings::build(&settings::State::default());
    let settings_us = time("settings", &laid_out(ui, 900.0, 760.0));
    let (ui, _, _) = screen::build(500);
    let form_us = time("order form, 500 lines", &laid_out(ui, 1366.0, 768.0));
    let (ui, _, _) = ledger::build(1_000_000, &screen::LIGHT);
    time("ledger, 1,000,000 rows", &laid_out(ui, 1366.0, 768.0));
    // Fields, switches and choices cost about what the form's rows do, node for node
    // (2.4 against 1.2 µs in a debug build once fields kept their shaped text).
    assert!(settings_us < 5.0 * form_us, "settings: {settings_us:.1} µs a node against the order form's {form_us:.1}");
}

#[test]
fn fields_expose_text_runs_with_the_caret_for_reading_by_character_word_and_line() {
    use hyperpane::access::text_run_id;
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0).gap(8.0));
    let notes = ui.field(col, Field::new("Deliver on Thursday between 8 and 10.\nSide entrance.", f.sans, 14.0, screen::INK).multiline(), Style::new().w(Len::Px(160.0)).h(Len::Auto));
    let pw = ui.field(col, Field::new("ab cd", f.sans, 14.0, screen::INK).password(), Style::new().w(Len::Px(160.0)).h(Len::Px(30.0)));
    let mut ui = laid_out(ui, 400.0, 300.0);
    ui.focus(Some(notes), true);
    ui.key(Key::End, Mods::CTRL, &mut NoClip);
    ui.layout();
    let up = tree_update(&ui, 1.0, "t");
    let get = |id| &up.nodes.iter().find(|(n, _)| *n == id).unwrap().1;

    // The runs of the notes, in order, add up to the text, line break included.
    let field = get(node_id(notes));
    let runs: Vec<_> = field.children().to_vec();
    assert!(runs.len() >= 3, "wrapped into several lines: {}", runs.len());
    let joined: String = runs.iter().map(|r| get(*r).value().unwrap().to_string()).collect();
    assert_eq!(joined, "Deliver on Thursday between 8 and 10.\nSide entrance.");
    for r in &runs {
        let n = get(*r);
        assert_eq!(n.role(), Role::TextRun);
        let chars = n.value().unwrap().chars().count();
        assert_eq!(n.character_lengths().len(), chars);
        assert_eq!(n.character_positions().unwrap().len(), chars);
    }
    // Ctrl+End: the caret at the end of the last run.
    let sel = field.text_selection().unwrap();
    let last = *runs.last().unwrap();
    assert_eq!(sel.focus.node, last);
    assert_eq!(sel.focus.character_index, get(last).value().unwrap().chars().count());
    // Words start where they should in the first line.
    let first = get(runs[0]);
    let v: Vec<char> = first.value().unwrap().chars().collect();
    assert!(first.word_starts().iter().all(|&i| i == 0 || v[i as usize - 1] == ' '));

    // A password's run is dots, one per character, never the text.
    let p = get(text_run_id(pw, 0));
    assert_eq!(p.value().unwrap().chars().count(), 5);
    assert!(!p.value().unwrap().contains('a'));
}

#[test]
fn a_screen_reader_moves_the_caret_and_selects_a_word() {
    use accesskit::{TextPosition, TextSelection};
    use hyperpane::access::text_run_id;
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0));
    let field = ui.field(col, Field::new("Añadir línea nueva", f.sans, 14.0, screen::INK), Style::new().w(Len::Px(300.0)).h(Len::Px(30.0)));
    let mut ui = laid_out(ui, 400.0, 100.0);
    let at = |i| TextPosition { node: text_run_id(field, 0), character_index: i };
    // Select "línea" (characters 7..12; "ñ" and "í" are two bytes each).
    apply(&mut ui, &req(Action::SetTextSelection, field, Some(ActionData::SetTextSelection(TextSelection { anchor: at(7), focus: at(12) }))));
    assert_eq!(ui.focused, Some(field));
    let e = &ui.field_ref(field).unwrap().edit;
    assert_eq!(e.selected_text(), "línea");
    // Typing replaces the selection, as it would with the keyboard.
    let ev = apply(&mut ui, &req(Action::ReplaceSelectedText, field, Some(ActionData::Value("fila".into()))));
    assert!(ev.contains(&UiEvent::Changed(field)));
    assert_eq!(ui.field_text(field), "Añadir fila nueva");
}

#[test]
fn live_regions_announce_toasts_and_totals() {
    use hyperpane::widgets::{Label, Live};
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0).gap(8.0));
    let total = ui.text(col, Label::new("17,028.18", f.sans, 14.0, screen::INK), Style::new());
    let toast = ui.row(col, Style::new().gap(6.0));
    ui.text(toast, Label::new("Saved", f.sans, 13.0, screen::INK), Style::new());
    ui.text(toast, Label::new("Invoice F-0142", f.sans, 13.0, screen::INK), Style::new());
    ui.set_live(total, Live::Polite);
    ui.set_live(toast, Live::Assertive);
    let mut ui = laid_out(ui, 400.0, 100.0);
    let get = |ui: &Ui, id| tree_update(ui, 1.0, "t").nodes.into_iter().find(|(n, _)| *n == node_id(id)).unwrap().1;
    assert_eq!(get(&ui, total).live(), Some(accesskit::Live::Polite));
    let t = get(&ui, toast);
    assert_eq!((t.role(), t.live(), t.label()), (Role::Group, Some(accesskit::Live::Assertive), Some("Saved, Invoice F-0142")));
    // A change of its text changes what is announced.
    ui.set_text(ui.nodes[toast].children[0], "Sent");
    assert_eq!(get(&ui, toast).label(), Some("Sent, Invoice F-0142"));
    ui.set_live(total, Live::Off);
    assert_eq!(get(&ui, total).live(), None);
}

#[test]
fn the_chosen_row_is_the_current_item_of_a_list_and_of_the_field_that_drives_it() {
    let (ui, ids, data) = ledger::build(1_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.set_controls(ids.search, ids.list);
    ui.focus(Some(ids.list), true);
    for e in ui.key(Key::Down, Mods::NONE, &mut NoClip) {
        ledger::handle(&mut ui, &ids, &data, e);
    }
    ui.layout();
    let up = tree_update(&ui, 1.0, "t");
    let get = |id| &up.nodes.iter().find(|(n, _)| *n == node_id(id)).unwrap().1;
    let sel = ui.virtual_selected(ids.list).unwrap();
    let row = ui.virtual_rows(ids.list).into_iter().find(|r| r.1 == Some(sel)).unwrap().0;
    assert_eq!(get(ids.list).active_descendant(), Some(node_id(row)), "the list announces its selected row");
    assert_eq!(get(ids.search).active_descendant(), Some(node_id(row)), "so does the search field over it");
    assert_eq!(get(ids.search).controls(), &[node_id(ids.list)]);
    // A picker of plain rows: the app names the current one.
    ui.set_active_descendant(ids.search, Some(ids.count));
    assert_eq!(tree_update(&ui, 1.0, "t").nodes.iter().find(|(n, _)| *n == node_id(ids.search)).unwrap().1.active_descendant(), Some(node_id(ids.count)));
}

/// AccessKit's reader panics on a `controls` id that is not in the tree.
#[test]
fn a_node_refers_only_to_nodes_in_the_tree() {
    use hyperpane::widgets::Label;
    // Every relation of the tree, each checked; the search field's own two.
    let refs = |ui: &Ui, field: Id| {
        let up = tree_update(ui, 1.0, "t");
        let has = |id| up.nodes.iter().any(|(n, _)| *n == id);
        for (id, n) in &up.nodes {
            let sel = n.text_selection().map(|s| [s.anchor.node, s.focus.node]);
            let all = n.children().iter().chain(n.controls()).copied().chain(n.active_descendant()).chain(sel.into_iter().flatten());
            for to in all {
                assert!(has(to), "{id:?} refers to {to:?}, which is not in the tree");
            }
        }
        let n = &up.nodes.iter().find(|(n, _)| *n == node_id(field)).unwrap().1;
        (n.controls().to_vec(), n.active_descendant())
    };
    let (ui, ids, _) = ledger::build(1_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.set_controls(ids.search, ids.list);
    ui.select_row(ids.list, Some(0));
    ui.layout();
    let shown = refs(&ui, ids.search);
    assert_eq!(shown.0, [node_id(ids.list)]);
    assert!(shown.1.is_some());

    // The list hidden (no results), then back.
    ui.set_visible(ids.list, false);
    ui.layout();
    assert_eq!(refs(&ui, ids.search), (vec![], None));
    ui.set_visible(ids.list, true);
    ui.layout();
    assert_eq!(refs(&ui, ids.search), shown);

    // A current item the app named, hidden.
    ui.set_active_descendant(ids.search, Some(ids.count));
    ui.set_visible(ids.count, false);
    ui.layout();
    assert_eq!(refs(&ui, ids.search).1, None);

    // The list and the item removed: whatever takes their ids is not what the field drives.
    ui.remove(ids.list);
    ui.remove(ids.count);
    ui.layout();
    assert_eq!(refs(&ui, ids.search), (vec![], None));
    let f = screen::fonts();
    for k in 0..200 {
        ui.text(ui.root, Label::new(&format!("Line {k}"), f.sans, 14.0, screen::INK), Style::new());
    }
    ui.layout();
    assert_eq!(refs(&ui, ids.search), (vec![], None));
}

#[test]
fn a_modal_overlay_with_nothing_to_focus_gets_the_focus_and_captions_follow_the_language() {
    use hyperpane::access::WINDOW;
    use hyperpane::widgets::{CaptionNames, Label, Overlay};
    let f = screen::fonts();
    let (ui, ids) = settings::build(&settings::State::default());
    let mut ui = laid_out(ui, 900.0, 760.0);
    ui.focus(Some(ids.name), true);
    let history = ui.overlay(Overlay::dialog(), Style::new().w(Len::Px(300.0)).pad_all(10.0));
    ui.text(history, Label::new("Historial", f.sans, 14.0, screen::INK), Style::new());
    ui.open(history);
    ui.focus(Some(ids.name), true); // the app left the focus behind it
    ui.layout();
    assert_eq!(tree_update(&ui, 1.0, "t").focus, node_id(history));
    ui.close(history);
    assert_ne!(tree_update(&ui, 1.0, "t").focus, WINDOW);

    assert_eq!(CaptionNames::for_language("es-ES").close, "Cerrar");
    assert_eq!(CaptionNames::for_language("xx").minimize, "Minimize");
    ui.set_caption_names(CaptionNames::for_language("es"));
    let up = tree_update(&ui, 1.0, "t");
    let close = &up.nodes.iter().find(|(n, _)| *n == node_id(ids.bar.close)).unwrap().1;
    assert_eq!(close.label(), Some("Cerrar"));
}

#[path = "../examples/common/car.rs"]
mod car;

#[test]
fn car_dashboard_tree() {
    let (mut ui, ids, state) = car::build();
    for _ in 0..900 {
        car::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    }
    let ui = laid_out(ui, 1366.0, 768.0);
    check("car", &dump(&ui, "Car dashboard"));
}

#[path = "../examples/common/trading.rs"]
mod trading;

#[test]
fn trading_terminal_tree() {
    let (mut ui, ids, state) = trading::build();
    for _ in 0..120 {
        trading::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    }
    let ui = laid_out(ui, 1366.0, 768.0);
    let d = dump(&ui, "Markets");
    assert!(d.contains("Button \"NWND, "), "watchlist rows are clickable and named by their cells");
    check("trading", &d);
}

#[test]
fn the_current_line_is_announced_with_nothing_focused_and_a_toast_can_be_said_twice() {
    use hyperpane::access::WINDOW;
    use hyperpane::widgets::Label;
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0).gap(4.0));
    let mut lines = Vec::new();
    for t in ["Tiles, 60×60", "Grout, anthracite", "Labour, m²"] {
        let r = ui.row(col, Style::new().w(Len::Fill(1.0)).gap(8.0));
        ui.text(r, Label::new(t, f.sans, 14.0, screen::INK), Style::new());
        ui.text(r, Label::new("12.50", f.tab, 14.0, screen::INK), Style::new());
        lines.push(r);
    }
    let toast = ui.text(col, Label::new("Saved", f.sans, 13.0, screen::INK), Style::new());
    let mut ui = laid_out(ui, 400.0, 200.0);
    assert_eq!(ui.focused, None);
    // The editor moves its selection to the second line, with no widget focused.
    ui.set_active_descendant(ui.root, Some(lines[1]));
    let up = tree_update(&ui, 1.0, "Editor");
    assert_eq!(up.focus, WINDOW);
    let win = &up.nodes.iter().find(|(n, _)| *n == WINDOW).unwrap().1;
    assert_eq!(win.active_descendant(), Some(node_id(lines[1])));
    let line = &up.nodes.iter().find(|(n, _)| *n == node_id(lines[1])).unwrap().1;
    assert_eq!(line.label(), Some("Grout, anthracite, 12.50"), "the line is in the tree, named by its cells");

    // The same toast twice: its name changes invisibly so readers say it again.
    let name = |ui: &Ui| tree_update(ui, 1.0, "t").nodes.into_iter().find(|(n, _)| *n == node_id(toast)).unwrap().1.value().map(str::to_string);
    let first = name(&ui);
    ui.announce(toast);
    let second = name(&ui);
    ui.announce(toast);
    let third = name(&ui);
    assert_ne!(first, second);
    assert_ne!(second, third);
    assert_eq!(second.as_deref().map(|s| s.trim_end_matches('\u{200B}')), Some("Saved"));
}

#[test]
fn the_contrast_theme_maps_the_system_colours() {
    let c = hyperpane::SystemColors::high_contrast_black();
    let t = hyperpane::Theme::system_contrast(&c, screen::fonts().sans);
    assert_eq!((t.bg, t.ink, t.accent, t.selection), (c.window, c.window_text, c.highlight, c.highlight));
    assert!(t.is_dark());
    assert!(!hyperpane::Theme::system_contrast(&hyperpane::SystemColors::high_contrast_white(), screen::fonts().sans).is_dark());
}

#[test]
fn a_virtual_list_with_column_headers_is_a_table_and_the_app_language_reaches_the_tree() {
    let (ui, ids, _) = ledger::build(4_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.set_language(Some("es-ES"));
    ui.set_node_language(ids.search, Some("en-GB"));
    let d = dump(&ui, "Ledger");
    assert!(d.starts_with("Window \"Ledger\" lang=es-ES"), "{}", d.lines().next().unwrap());
    assert!(d.contains("lang=en-GB"), "the field keeps its own language");
    assert!(d.contains("Grid") && d.contains("rows=4000 cols=5"), "the list is a table of 4,000 rows and 5 columns");
    assert_eq!(d.lines().filter(|l| l.trim_start().starts_with("ColumnHeader")).count(), 5);
    let row = d.lines().find(|l| l.trim_start().starts_with("Row ")).expect("a row");
    assert!(row.contains(": ") && row.contains(" 1/4000"), "a row says each cell with its column's name: {row}");
    // A screen reader clicking a cell picks its row.
    let (r, _) = ui.virtual_rows(ids.list).into_iter().find(|&(_, i)| i == Some(2)).unwrap();
    let cell = ui.nodes[r].children[0];
    assert_eq!(apply(&mut ui, &req(Action::Click, cell, None)), vec![UiEvent::Changed(ids.list)]);
    assert_eq!(ui.virtual_selected(ids.list), Some(2));
    ui.set_columns(ids.list, &[]);
    assert!(dump(&ui, "Ledger").contains("ListBox"), "no headers: a plain list again");
}

#[test]
fn a_freed_table_leaves_no_headers_or_languages_on_the_nodes_that_reuse_its_ids() {
    let (ui, ids, _) = ledger::build(4_000, &screen::LIGHT);
    let mut ui = laid_out(ui, 1366.0, 768.0);
    ui.set_node_language(ids.search, Some("en-GB"));
    assert_eq!(dump(&ui, "Ledger").lines().filter(|l| l.trim_start().starts_with("ColumnHeader")).count(), 5);
    // Another screen: the ledger's nodes are freed and new nodes take their ids.
    let root = ui.root;
    ui.clear(root);
    let f = screen::fonts();
    for k in 0..200 {
        ui.text(root, hyperpane::widgets::Label::new(&format!("Line {k}"), f.sans, 14.0, screen::INK), Style::new());
    }
    let ui = laid_out(ui, 1366.0, 768.0);
    let d = dump(&ui, "Other");
    assert!(!d.contains("ColumnHeader") && !d.contains("Grid"), "no headers or table left behind:
{d}");
    assert!(!d.contains("lang=en-GB"), "no language left behind");
}

#[test]
fn the_text_cursor_is_as_thick_as_the_system_asks() {
    use hyperpane::skia::render_offscreen;
    let caret_columns = |w: f32| {
        let mut ui = Ui::new(screen::theme());
        let f = ui.field(ui.root, Field::new("", screen::fonts().sans, 14.0, hyperpane::canvas::Color::hex(0x000000)), Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)).pad(10.0, 0.0, 10.0, 0.0));
        ui.set_caret_width(w);
        let mut ui = laid_out(ui, 240.0, 40.0);
        ui.focus(Some(f), true);
        let (_, pm) = render_offscreen(&mut ui, 240, 40, 1.0);
        // Dark columns on the field's middle line, inside its focus ring.
        let dark: Vec<(u32, u8)> = (4..196).filter_map(|x| pm.pixel(x, 15).map(|p| (x, p.red()))).filter(|p| p.1 < 128).collect();
        dark.len()
    };
    assert_eq!(caret_columns(1.0), 1);
    assert_eq!(caret_columns(3.0), 3);
}
