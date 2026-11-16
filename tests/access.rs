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
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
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
#[test]
fn building_the_tree_is_cheap_enough_to_do_after_every_update() {
    let time = |name: &str, ui: &Ui| {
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
        assert!(t[20] < 2.0, "{name}: {:.3} ms", t[20]);
    };
    let (ui, _) = settings::build(&settings::State::default());
    time("settings", &laid_out(ui, 900.0, 760.0));
    let (ui, _, _) = screen::build(500);
    time("order form, 500 lines", &laid_out(ui, 1366.0, 768.0));
    let (ui, _, _) = ledger::build(1_000_000, &screen::LIGHT);
    time("ledger, 1,000,000 rows", &laid_out(ui, 1366.0, 768.0));
}
