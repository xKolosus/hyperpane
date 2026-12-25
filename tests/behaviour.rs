//! Behaviour tests: editing, selection, clipboard, undo, focus, Tab, buttons, scrolling and
//! damage, driven in-process through `Ui`'s input methods (the same calls the window makes
//! for WM_CHAR, WM_KEYDOWN and mouse messages). The real mouse and keyboard are never used.

#[path = "../examples/common/screen.rs"]
mod screen;

use hyperpane::canvas::Rect;
use hyperpane::widgets::{Button, Clipboard, Field, Id, Key, Len, Mods, Style, Ui, UiEvent};

/// A clipboard that remembers what was copied.
#[derive(Default)]
struct Clip(Option<String>);
impl Clipboard for Clip {
    fn get(&mut self) -> Option<String> {
        self.0.clone()
    }
    fn set(&mut self, s: &str) {
        self.0 = Some(s.to_string());
    }
}

const NONE: Mods = Mods::NONE;
const SHIFT: Mods = Mods::SHIFT;
const CTRL: Mods = Mods::CTRL;
const CTRL_SHIFT: Mods = Mods::CTRL_SHIFT;

/// A form: three fields, a hidden field, a caption button that takes no focus, two buttons.
struct Form {
    ui: Ui,
    fields: [Id; 3],
    hidden: Id,
    caption: Id,
    ok: Id,
    cancel: Id,
}

fn form() -> Form {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(10.0).gap(8.0));
    let caption = ui.button(col, Button { focusable: false, ..screen::button("x", f.sans, 13.0, screen::INK, screen::CHIP) }, Style::new().size(40.0, 30.0));
    let field = |ui: &mut Ui, text: &str| ui.field(col, Field::new(text, f.sans, 14.0, screen::INK), Style::new().w(Len::Px(300.0)).h(Len::Px(32.0)).pad(8.0, 0.0, 8.0, 0.0));
    let a = field(&mut ui, "Northwind");
    let hidden = field(&mut ui, "hidden");
    let b = field(&mut ui, "Añadir línea");
    let c = field(&mut ui, "");
    ui.set_visible(hidden, false);
    let row = ui.row(col, Style::new().gap(8.0));
    let ok = ui.button(row, screen::button("OK", f.sans, 13.0, screen::INK, screen::CHIP), Style::new().size(80.0, 30.0));
    let cancel = ui.button(row, screen::button("Cancel", f.sans, 13.0, screen::INK, screen::CHIP), Style::new().size(80.0, 30.0));
    ui.size = (400.0, 300.0);
    ui.layout();
    ui.take_damage();
    Form { ui, fields: [a, b, c], hidden, caption, ok, cancel }
}

fn center(ui: &Ui, id: Id) -> (f32, f32) {
    let r = ui.nodes[id].rect;
    (r.x + r.w / 2.0, r.y + r.h / 2.0)
}

fn selection(ui: &Ui, id: Id) -> (usize, usize) {
    ui.field_ref(id).unwrap().edit.selection()
}

fn selected(ui: &Ui, id: Id) -> String {
    ui.field_ref(id).unwrap().edit.selected_text().to_string()
}

/// Puts the caret at the end of a field by clicking it and pressing End.
fn click_end(ui: &mut Ui, id: Id) {
    let (x, y) = center(ui, id);
    ui.mouse_down(x, y, false, false);
    ui.mouse_up(x, y);
    ui.key(Key::End, NONE, &mut Clip::default());
}

// ---- Tab and focus ----------------------------------------------------------------------

#[test]
fn tab_follows_tree_order_skips_hidden_and_unfocusable_and_wraps() {
    let mut f = form();
    let mut clip = Clip::default();
    let mut seen = Vec::new();
    for _ in 0..6 {
        f.ui.key(Key::Tab, NONE, &mut clip);
        seen.push(f.ui.focused.unwrap());
    }
    let [a, b, c] = f.fields;
    assert_eq!(seen, vec![a, b, c, f.ok, f.cancel, a], "tree order, hidden field and caption button skipped, wraps");
    assert!(!seen.contains(&f.hidden) && !seen.contains(&f.caption));
    assert!(f.ui.focus_visible, "keyboard focus shows the ring");
}

#[test]
fn shift_tab_goes_backwards_and_starts_from_the_last() {
    let mut f = form();
    let mut clip = Clip::default();
    f.ui.key(Key::Tab, SHIFT, &mut clip);
    assert_eq!(f.ui.focused, Some(f.cancel), "from nothing, Shift+Tab focuses the last");
    f.ui.key(Key::Tab, SHIFT, &mut clip);
    assert_eq!(f.ui.focused, Some(f.ok));
    f.ui.key(Key::Tab, SHIFT, &mut clip);
    assert_eq!(f.ui.focused, Some(f.fields[2]));
}

#[test]
fn keyboard_focus_selects_all_but_a_click_places_the_caret() {
    let mut f = form();
    let mut clip = Clip::default();
    let a = f.fields[0];
    f.ui.key(Key::Tab, NONE, &mut clip);
    assert_eq!(selected(&f.ui, a), "Northwind", "Tab into a field selects its text");
    // A click on another field focuses it without selecting, and hides the ring.
    let b = f.fields[1];
    let r = f.ui.nodes[b].rect;
    f.ui.mouse_down(r.x + 9.0, r.y + 10.0, false, false);
    f.ui.mouse_up(r.x + 9.0, r.y + 10.0);
    assert_eq!(f.ui.focused, Some(b));
    assert!(!f.ui.focus_visible);
    assert_eq!(selection(&f.ui, b), (0, 0), "clicked at the left edge");
}

#[test]
fn unfocusable_buttons_click_without_taking_focus() {
    let mut f = form();
    click_end(&mut f.ui, f.fields[0]);
    let (x, y) = center(&f.ui, f.caption);
    f.ui.mouse_down(x, y, false, false);
    assert_eq!(f.ui.mouse_up(x, y), Some(UiEvent::Clicked(f.caption)));
    assert_eq!(f.ui.focused, Some(f.fields[0]), "the caption button leaves focus where it was");
}

#[test]
fn hiding_the_focused_node_drops_it_from_the_tab_order() {
    let mut f = form();
    let mut clip = Clip::default();
    f.ui.key(Key::Tab, NONE, &mut clip);
    f.ui.key(Key::Tab, NONE, &mut clip);
    assert_eq!(f.ui.focused, Some(f.fields[1]));
    f.ui.set_visible(f.fields[1], false);
    f.ui.layout();
    f.ui.key(Key::Tab, NONE, &mut clip);
    assert_eq!(f.ui.focused, Some(f.fields[0]), "the hidden field is no longer in the order; Tab starts again");
}

// ---- Buttons ----------------------------------------------------------------------------

#[test]
fn buttons_click_by_mouse_enter_and_space() {
    let mut f = form();
    let mut clip = Clip::default();
    let (x, y) = center(&f.ui, f.ok);
    f.ui.mouse_down(x, y, false, false);
    assert_eq!(f.ui.pressed, Some(f.ok));
    assert_eq!(f.ui.mouse_up(x, y), Some(UiEvent::Clicked(f.ok)));
    assert_eq!(f.ui.focused, Some(f.ok));
    assert_eq!(f.ui.key(Key::Enter, NONE, &mut clip), vec![UiEvent::Clicked(f.ok)]);
    assert_eq!(f.ui.key(Key::Space, NONE, &mut clip), vec![UiEvent::Clicked(f.ok)]);
    assert!(f.ui.key(Key::A, NONE, &mut clip).is_empty());
}

#[test]
fn releasing_outside_the_button_cancels_the_click() {
    let mut f = form();
    let (x, y) = center(&f.ui, f.ok);
    f.ui.mouse_down(x, y, false, false);
    let (cx, cy) = center(&f.ui, f.cancel);
    f.ui.mouse_move(cx, cy);
    assert_eq!(f.ui.mouse_up(cx, cy), None);
    assert_eq!(f.ui.pressed, None);
}

#[test]
fn hover_follows_the_pointer_and_leaves() {
    let mut f = form();
    let (x, y) = center(&f.ui, f.ok);
    f.ui.mouse_move(x, y);
    assert_eq!(f.ui.hovered, Some(f.ok));
    let (fx, fy) = center(&f.ui, f.fields[0]);
    assert_eq!(f.ui.mouse_move(fx, fy), hyperpane::widgets::Cursor::IBeam);
    assert_eq!(f.ui.hovered, Some(f.fields[0]));
    f.ui.mouse_leave();
    assert_eq!(f.ui.hovered, None);
}

// ---- Editing ----------------------------------------------------------------------------

#[test]
fn typing_backspace_delete_and_accents() {
    let mut f = form();
    let mut clip = Clip::default();
    let b = f.fields[1];
    click_end(&mut f.ui, b);
    assert_eq!(f.ui.insert_text("s"), vec![UiEvent::Changed(b)]);
    assert_eq!(f.ui.field_text(b), "Añadir líneas");
    // Backspace and Delete step over whole characters, not bytes.
    f.ui.key(Key::Home, NONE, &mut clip);
    f.ui.key(Key::Right, NONE, &mut clip);
    assert_eq!(f.ui.key(Key::Delete, NONE, &mut clip), vec![UiEvent::Changed(b)]);
    assert_eq!(f.ui.field_text(b), "Aadir líneas");
    f.ui.insert_text("ñ");
    assert_eq!(f.ui.field_text(b), "Añadir líneas");
    f.ui.key(Key::Backspace, NONE, &mut clip);
    assert_eq!(f.ui.field_text(b), "Aadir líneas");
    // Nothing to delete: no change, no event.
    f.ui.key(Key::Home, NONE, &mut clip);
    assert!(f.ui.key(Key::Backspace, NONE, &mut clip).is_empty());
    f.ui.key(Key::End, NONE, &mut clip);
    assert!(f.ui.key(Key::Delete, NONE, &mut clip).is_empty());
    // Ctrl+Backspace removes a word.
    f.ui.key(Key::Backspace, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(b), "Aadir ");
}

#[test]
fn control_characters_never_change_the_text() {
    let mut f = form();
    let a = f.fields[0];
    f.ui.key(Key::Tab, NONE, &mut Clip::default());
    assert_eq!(selected(&f.ui, a), "Northwind");
    assert!(f.ui.insert_text("\u{1}").is_empty(), "a stray control character does not replace the selection");
    assert_eq!(f.ui.field_text(a), "Northwind");
    f.ui.insert_text("a\tb\u{7f}");
    assert_eq!(f.ui.field_text(a), "ab");
}

#[test]
fn enter_and_escape_in_a_field_submit_and_cancel() {
    let mut f = form();
    let mut clip = Clip::default();
    let a = f.fields[0];
    click_end(&mut f.ui, a);
    assert_eq!(f.ui.key(Key::Enter, NONE, &mut clip), vec![UiEvent::Submit(a)]);
    assert_eq!(f.ui.key(Key::Escape, NONE, &mut clip), vec![UiEvent::Cancel(a)]);
    assert_eq!(f.ui.field_text(a), "Northwind");
}

#[test]
fn ime_preedit_is_shown_but_not_committed_until_the_result() {
    let mut f = form();
    let c = f.fields[2];
    click_end(&mut f.ui, c);
    f.ui.insert_text("Espa");
    f.ui.set_preedit("ñ");
    assert_eq!(f.ui.field_text(c), "Espa", "the pre-edit is not part of the text");
    let ev = f.ui.insert_text("ña");
    assert_eq!(ev, vec![UiEvent::Changed(c)]);
    assert_eq!(f.ui.field_text(c), "España");
    assert!(f.ui.field_ref(c).unwrap().edit.preedit.is_empty(), "the result clears the pre-edit");
}

// ---- Selection --------------------------------------------------------------------------

#[test]
fn shift_and_ctrl_arrows_select_characters_and_words() {
    let mut f = form();
    let mut clip = Clip::default();
    let b = f.fields[1];
    click_end(&mut f.ui, b);
    f.ui.key(Key::Left, SHIFT, &mut clip);
    f.ui.key(Key::Left, SHIFT, &mut clip);
    assert_eq!(selected(&f.ui, b), "ea");
    f.ui.key(Key::Left, CTRL_SHIFT, &mut clip);
    assert_eq!(selected(&f.ui, b), "línea");
    f.ui.key(Key::Home, SHIFT, &mut clip);
    assert_eq!(selected(&f.ui, b), "Añadir línea");
    // An arrow without Shift collapses to that side of the selection.
    f.ui.key(Key::Right, NONE, &mut clip);
    assert_eq!(selection(&f.ui, b), (14, 14));
    f.ui.key(Key::Home, NONE, &mut clip);
    f.ui.key(Key::Right, CTRL_SHIFT, &mut clip);
    assert_eq!(selected(&f.ui, b), "Añadir ");
    f.ui.key(Key::A, CTRL, &mut clip);
    assert_eq!(selected(&f.ui, b), "Añadir línea");
}

#[test]
fn mouse_drag_double_click_and_shift_click_select() {
    let mut f = form();
    let b = f.fields[1];
    let r = f.ui.nodes[b].rect;
    let y = r.y + r.h / 2.0;
    // Drag from the left edge to the right edge.
    f.ui.mouse_down(r.x + 8.5, y, false, false);
    f.ui.mouse_move(r.right() - 2.0, y);
    f.ui.mouse_up(r.right() - 2.0, y);
    assert_eq!(selected(&f.ui, b), "Añadir línea");
    // Moving after the release does not select any more.
    f.ui.mouse_down(r.x + 8.5, y, false, false);
    f.ui.mouse_up(r.x + 8.5, y);
    f.ui.mouse_move(r.right() - 2.0, y);
    assert_eq!(selection(&f.ui, b), (0, 0));
    // A double click selects the word under the pointer.
    f.ui.mouse_down(r.x + 20.0, y, false, true);
    f.ui.mouse_up(r.x + 20.0, y);
    assert_eq!(selected(&f.ui, b), "Añadir");
    // Shift+click extends from the anchor.
    f.ui.mouse_down(r.x + 8.5, y, false, false);
    f.ui.mouse_up(r.x + 8.5, y);
    f.ui.mouse_down(r.right() - 2.0, y, true, false);
    f.ui.mouse_up(r.right() - 2.0, y);
    assert_eq!(selected(&f.ui, b), "Añadir línea");
}

// ---- Clipboard --------------------------------------------------------------------------

#[test]
fn copy_cut_and_paste_through_the_clipboard() {
    let mut f = form();
    let mut clip = Clip::default();
    let [a, _, c] = f.fields;
    click_end(&mut f.ui, a);
    // Copy without a selection leaves the clipboard alone.
    f.ui.key(Key::C, CTRL, &mut clip);
    assert_eq!(clip.0, None);
    f.ui.key(Key::Left, CTRL_SHIFT, &mut clip);
    f.ui.key(Key::C, CTRL, &mut clip);
    assert_eq!(clip.0.as_deref(), Some("Northwind"));
    assert_eq!(f.ui.key(Key::X, CTRL, &mut clip), vec![UiEvent::Changed(a)]);
    assert_eq!(f.ui.field_text(a), "");
    // Paste into another field; newlines and tabs become spaces in a single-line field.
    click_end(&mut f.ui, c);
    clip.0 = Some("North\r\nwind\tLtd.".into());
    assert_eq!(f.ui.key(Key::V, CTRL, &mut clip), vec![UiEvent::Changed(c)]);
    assert_eq!(f.ui.field_text(c), "North wind Ltd.");
    // Paste replaces a selection.
    f.ui.key(Key::A, CTRL, &mut clip);
    clip.0 = Some("X".into());
    f.ui.key(Key::V, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(c), "X");
}

// ---- Undo -------------------------------------------------------------------------------

#[test]
fn undo_groups_typing_runs_and_redo_restores() {
    let mut f = form();
    let mut clip = Clip::default();
    let c = f.fields[2];
    click_end(&mut f.ui, c);
    for ch in ["1", "2", "3"] {
        f.ui.insert_text(ch);
    }
    f.ui.insert_text(" ");
    for ch in ["a", "b"] {
        f.ui.insert_text(ch);
    }
    assert_eq!(f.ui.field_text(c), "123 ab");
    assert_eq!(f.ui.key(Key::Z, CTRL, &mut clip), vec![UiEvent::Changed(c)]);
    assert_eq!(f.ui.field_text(c), "123 ", "one undo removes the last typed word");
    f.ui.key(Key::Z, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(c), "123");
    f.ui.key(Key::Z, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(c), "");
    assert!(f.ui.key(Key::Z, CTRL, &mut clip).is_empty(), "nothing left to undo: no event");
    f.ui.key(Key::Y, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(c), "123");
    f.ui.key(Key::Z, CTRL_SHIFT, &mut clip);
    assert_eq!(f.ui.field_text(c), "123 ");
    // New typing clears the redo history.
    f.ui.insert_text("x");
    assert!(f.ui.key(Key::Y, CTRL, &mut clip).is_empty());
    assert_eq!(f.ui.field_text(c), "123 x");
}

#[test]
fn deleting_runs_undo_in_one_step_and_moving_the_caret_breaks_a_run() {
    let mut f = form();
    let mut clip = Clip::default();
    let a = f.fields[0];
    click_end(&mut f.ui, a);
    for _ in 0..4 {
        f.ui.key(Key::Backspace, NONE, &mut clip);
    }
    assert_eq!(f.ui.field_text(a), "North");
    f.ui.key(Key::Home, NONE, &mut clip);
    f.ui.key(Key::Delete, NONE, &mut clip);
    assert_eq!(f.ui.field_text(a), "orth");
    f.ui.key(Key::Z, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(a), "North");
    f.ui.key(Key::Z, CTRL, &mut clip);
    assert_eq!(f.ui.field_text(a), "Northwind");
}

#[test]
fn text_set_by_the_app_is_not_undoable() {
    let mut f = form();
    let mut clip = Clip::default();
    let a = f.fields[0];
    click_end(&mut f.ui, a);
    f.ui.insert_text("!");
    f.ui.set_field_text(a, "Contoso");
    assert!(f.ui.key(Key::Z, CTRL, &mut clip).is_empty());
    assert_eq!(f.ui.field_text(a), "Contoso");
}

// ---- Damage and scrolling ---------------------------------------------------------------

#[test]
fn a_keystroke_damages_only_what_changed() {
    let (mut ui, ids, mut data) = screen::build(24);
    ui.size = (1366.0, 768.0);
    ui.layout();
    ui.take_damage();
    click_end(&mut ui, ids.qty);
    ui.layout();
    ui.take_damage();
    let total_before = ui.nodes[ids.total].text().to_string();
    ui.insert_text("2");
    assert!(screen::apply_qty(&mut ui, &ids, &mut data));
    ui.layout();
    let damage = ui.take_damage();
    assert_eq!(ui.field_text(ids.qty), "12");
    assert_ne!(ui.nodes[ids.total].text(), total_before, "the total follows the field");
    let area: f32 = damage.iter().map(Rect::area).sum();
    assert!(area > 0.0 && area < 1366.0 * 768.0 * 0.05, "{} rects, {area} px² of 1,049,088", damage.len());
    for id in [ids.qty, ids.first_amount, ids.total] {
        let r = ui.nodes[id].rect;
        assert!(damage.iter().any(|d| d.intersect(&r).is_some()), "node {id} repainted");
    }
}

#[test]
fn invalid_input_marks_the_field_and_keeps_the_totals() {
    let (mut ui, ids, mut data) = screen::build(4);
    ui.size = (1366.0, 768.0);
    ui.layout();
    click_end(&mut ui, ids.qty);
    let total = ui.nodes[ids.total].text().to_string();
    ui.insert_text("x");
    assert!(!screen::apply_qty(&mut ui, &ids, &mut data));
    assert!(ui.field_ref(ids.qty).unwrap().invalid);
    assert_eq!(ui.nodes[ids.total].text(), total);
    ui.key(Key::Backspace, NONE, &mut Clip::default());
    assert!(screen::apply_qty(&mut ui, &ids, &mut data));
    assert!(!ui.field_ref(ids.qty).unwrap().invalid);
}

fn list_scroll(ui: &Ui, id: Id) -> f32 {
    match ui.nodes[id].kind {
        hyperpane::widgets::Kind::List { scroll, .. } => scroll,
        _ => unreachable!(),
    }
}

#[test]
fn the_wheel_scrolls_lists_within_their_content() {
    let (mut ui, ids, _) = screen::build(60);
    ui.size = (1366.0, 768.0);
    ui.layout();
    let r = ui.nodes[ids.list].rect;
    let (x, y) = (r.x + 50.0, r.y + 50.0);
    assert!(ui.wheel(x, y, 1.0));
    ui.layout();
    assert_eq!(list_scroll(&ui, ids.list), 0.0, "already at the top");
    for _ in 0..200 {
        ui.wheel(x, y, -1.0);
    }
    ui.layout();
    let max = list_scroll(&ui, ids.list);
    assert!(max > 0.0);
    let last_row = ui.nodes[ids.list].children[59];
    assert!(ui.nodes[last_row].vis.h > 30.0, "the last row is fully in view at the bottom");
    assert!(!ui.wheel(5.0, 5.0, -1.0), "the wheel outside any list does nothing");
}

#[test]
fn tab_into_a_scrolled_away_field_brings_it_into_view() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    ui.size = (300.0, 200.0);
    let list = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let fields: Vec<Id> = (0..20).map(|i| ui.field(list, Field::new(&format!("row {i}"), f.sans, 13.0, screen::INK), Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)))).collect();
    ui.layout();
    let mut clip = Clip::default();
    for _ in 0..15 {
        ui.key(Key::Tab, NONE, &mut clip);
        ui.layout();
    }
    assert_eq!(ui.focused, Some(fields[14]));
    assert_eq!(ui.nodes[fields[14]].vis.h, 30.0, "fully visible");
    // Shift+Tab back to the first scrolls up again.
    for _ in 0..14 {
        ui.key(Key::Tab, SHIFT, &mut clip);
        ui.layout();
    }
    assert_eq!(ui.focused, Some(fields[0]));
    assert_eq!(list_scroll(&ui, list), 0.0);
}

// ---- Overlays and dialogs ---------------------------------------------------------------

fn sample() -> (Ui, screen::Ids, Vec<screen::Line>) {
    let (mut ui, ids, data) = screen::build(24);
    ui.size = (1366.0, 768.0);
    ui.layout();
    ui.take_damage();
    (ui, ids, data)
}

/// A click, with the app reacting to what it raises.
fn click(ui: &mut Ui, ids: &screen::Ids, data: &mut [screen::Line], id: Id) {
    let (x, y) = center(ui, id);
    ui.mouse_down(x, y, false, false);
    for e in ui.take_events() {
        screen::handle(ui, ids, data, e);
    }
    if let Some(e) = ui.mouse_up(x, y) {
        screen::handle(ui, ids, data, e);
    }
    ui.layout();
}

fn press(ui: &mut Ui, ids: &screen::Ids, data: &mut [screen::Line], key: Key, m: Mods) {
    for e in ui.key(key, m, &mut Clip::default()) {
        screen::handle(ui, ids, data, e);
    }
    ui.layout();
}

#[test]
fn a_dialog_traps_focus_blocks_the_pointer_and_gives_focus_back() {
    let (mut ui, ids, mut data) = sample();
    // Keyboard: Tab to Cancel, Enter opens the dialog.
    while ui.focused != Some(ids.cancel) {
        press(&mut ui, &ids, &mut data, Key::Tab, NONE);
    }
    press(&mut ui, &ids, &mut data, Key::Enter, NONE);
    assert!(ui.is_open(ids.dialog));
    assert_eq!(ui.top_overlay(), Some(ids.dialog));
    assert_eq!(ui.focused, Some(ids.dialog_keep), "the first button of the dialog");
    let d = ui.nodes[ids.dialog].rect;
    assert!((d.x + d.w / 2.0 - 683.0).abs() < 1.0 && (d.y + d.h / 2.0 - 384.0).abs() < 1.0, "centred: {d:?}");
    // Tab stays inside.
    let mut seen = Vec::new();
    for _ in 0..4 {
        press(&mut ui, &ids, &mut data, Key::Tab, NONE);
        seen.push(ui.focused.unwrap());
    }
    assert_eq!(seen, vec![ids.dialog_discard, ids.dialog_keep, ids.dialog_discard, ids.dialog_keep]);
    // The pointer cannot reach the screen below.
    let (sx, sy) = center(&ui, ids.save);
    assert_eq!(ui.interactive_at(sx, sy), None);
    ui.mouse_down(sx, sy, false, false);
    assert_eq!(ui.mouse_up(sx, sy), None);
    assert!(ui.is_open(ids.dialog), "a press outside a dialog does not close it");
    // Esc closes it and the focus goes back to Cancel.
    let ev = ui.key(Key::Escape, NONE, &mut Clip::default());
    assert_eq!(ev, vec![UiEvent::Closed(ids.dialog)]);
    assert!(!ui.is_open(ids.dialog));
    assert_eq!(ui.focused, Some(ids.cancel));
}

#[test]
fn a_dialog_button_closes_it_and_the_scrim_repaints_the_window() {
    let (mut ui, ids, mut data) = sample();
    click(&mut ui, &ids, &mut data, ids.cancel);
    assert!(ui.is_open(ids.dialog));
    let full: f32 = ui.take_damage().iter().map(Rect::area).fold(0.0, f32::max);
    assert!(full >= 1366.0 * 768.0, "the scrim covers the window");
    click(&mut ui, &ids, &mut data, ids.dialog_discard);
    assert!(!ui.is_open(ids.dialog));
    assert_eq!(ui.focused, Some(ids.cancel));
    assert_eq!(ui.interactive_at(center(&ui, ids.save).0, center(&ui, ids.save).1), Some(ids.save), "the screen takes the pointer again");
}

// ---- Choice -----------------------------------------------------------------------------

fn popup_of(ui: &Ui, ids: &screen::Ids) -> Option<Id> {
    ui.top_overlay().filter(|&p| p != ids.dialog)
}

#[test]
fn a_choice_opens_below_and_a_click_picks_an_option() {
    let (mut ui, ids, mut data) = sample();
    let total = ui.nodes[ids.total].text().to_string();
    click(&mut ui, &ids, &mut data, ids.tax);
    let popup = popup_of(&ui, &ids).expect("the popup opened");
    let (c, p) = (ui.nodes[ids.tax].rect, ui.nodes[popup].rect);
    assert!(p.y >= c.bottom() && p.x == c.x && p.w >= c.w, "below the choice: {c:?} {p:?}");
    let items: Vec<Id> = ui.nodes[ui.nodes[popup].children[0]].children.clone();
    assert_eq!(items.len(), 4);
    assert_eq!(ui.focused, Some(items[0]), "the selected option has the focus");
    click(&mut ui, &ids, &mut data, items[3]);
    assert!(!ui.is_open(popup));
    assert_eq!(ui.choice_selected(ids.tax), 3);
    assert_eq!(ui.nodes[ids.tax].text(), "Exempt");
    assert_eq!(ui.focused, Some(ids.tax));
    assert_ne!(ui.nodes[ids.total].text(), total, "the app recomputed the totals");
    assert!(ui.nodes[ids.subtotal].text().contains("Tax Exempt 0.00"));
}

#[test]
fn a_choice_works_from_the_keyboard() {
    let (mut ui, ids, mut data) = sample();
    while ui.focused != Some(ids.tax) {
        press(&mut ui, &ids, &mut data, Key::Tab, NONE);
    }
    // Closed: Down and Up change the selection directly; End and Home jump.
    let ev = ui.key(Key::Down, NONE, &mut Clip::default());
    assert_eq!(ev, vec![UiEvent::Changed(ids.tax)]);
    assert_eq!(ui.choice_selected(ids.tax), 1);
    press(&mut ui, &ids, &mut data, Key::End, NONE);
    assert_eq!(ui.choice_selected(ids.tax), 3);
    assert!(ui.key(Key::Down, NONE, &mut Clip::default()).is_empty(), "already the last");
    press(&mut ui, &ids, &mut data, Key::Home, NONE);
    assert_eq!(ui.choice_selected(ids.tax), 0);
    // Open with Space, move with the arrows (wrapping), pick with Enter.
    press(&mut ui, &ids, &mut data, Key::Space, NONE);
    let popup = popup_of(&ui, &ids).expect("open");
    press(&mut ui, &ids, &mut data, Key::Down, NONE);
    press(&mut ui, &ids, &mut data, Key::Down, NONE);
    press(&mut ui, &ids, &mut data, Key::Enter, NONE);
    assert!(!ui.is_open(popup));
    assert_eq!(ui.choice_selected(ids.tax), 2);
    assert!(ui.nodes[ids.subtotal].text().contains("Tax 4 %"));
    // Esc closes without changing it; F4 opens too.
    press(&mut ui, &ids, &mut data, Key::F4, NONE);
    assert!(ui.is_open(popup));
    press(&mut ui, &ids, &mut data, Key::Up, NONE);
    let ev = ui.key(Key::Escape, NONE, &mut Clip::default());
    assert_eq!(ev, vec![UiEvent::Closed(popup)]);
    assert_eq!(ui.choice_selected(ids.tax), 2);
    assert_eq!(ui.focused, Some(ids.tax));
}

#[test]
fn a_press_outside_a_popup_closes_it_and_is_swallowed() {
    let (mut ui, ids, mut data) = sample();
    click(&mut ui, &ids, &mut data, ids.tax);
    let popup = popup_of(&ui, &ids).expect("open");
    let (x, y) = center(&ui, ids.save);
    ui.mouse_down(x, y, false, false);
    assert_eq!(ui.take_events(), vec![UiEvent::Closed(popup)]);
    assert_eq!(ui.mouse_up(x, y), None, "the press only closed the popup");
    assert!(!ui.is_open(popup));
    // Reopening reuses the same popup.
    click(&mut ui, &ids, &mut data, ids.tax);
    assert_eq!(popup_of(&ui, &ids), Some(popup));
}

// ---- Shortcuts --------------------------------------------------------------------------

#[test]
fn shortcuts_parse() {
    use hyperpane::widgets::Shortcut;
    let p = |s| Shortcut::parse(s).unwrap();
    assert_eq!(p("Ctrl+S"), Shortcut { key: Key::Letter('S'), mods: CTRL });
    assert_eq!(p("ctrl + shift + z"), Shortcut { key: Key::Z, mods: CTRL_SHIFT });
    assert_eq!(p("Alt+1"), Shortcut { key: Key::Digit(1), mods: Mods::ALT });
    assert_eq!(p("F5"), Shortcut { key: Key::F(5), mods: NONE });
    assert_eq!(p("F4").key, Key::F4);
    assert_eq!(p("Esc").key, Key::Escape);
    assert!(Shortcut::parse("Ctrl+").is_none() && Shortcut::parse("Ctrl+F25").is_none() && Shortcut::parse("Hyper+Q").is_none());
    // Punctuation (Hearth, 2026-12-14: Stop on Ctrl+.), by character or name.
    assert_eq!(p("Ctrl+."), Shortcut { key: Key::Punct('.'), mods: CTRL });
    assert_eq!(p("Ctrl+Period").key, Key::Punct('.'));
    assert_eq!(p("Alt+,").key, Key::Punct(','));
    assert_eq!(p("Ctrl+-").key, Key::Punct('-'));
    assert_eq!(p("Ctrl+Plus"), p("Ctrl+="));
    for (s, c) in [(";", ';'), ("/", '/'), ("`", '`'), ("[", '['), ("\\", '\\'), ("]", ']'), ("'", '\''), ("BracketLeft", '['), ("Quote", '\'')] {
        assert_eq!(Shortcut::parse(&format!("Ctrl+{s}")).unwrap().key, Key::Punct(c), "{s}");
    }
}

#[test]
fn shortcuts_click_buttons_and_raise_actions() {
    let (mut ui, ids, _) = sample();
    let mut clip = Clip::default();
    assert_eq!(ui.key(Key::Letter('S'), CTRL, &mut clip), vec![UiEvent::Clicked(ids.save)]);
    assert_eq!(ui.key(Key::Letter('K'), CTRL, &mut clip), vec![UiEvent::Action(screen::ACTION_SEARCH)]);
    assert!(ui.key(Key::Letter('Q'), CTRL, &mut clip).is_empty(), "unbound");
    assert!(ui.key(Key::Letter('S'), CTRL_SHIFT, &mut clip).is_empty(), "modifiers must match");
    assert!(ui.has_shortcut(Key::Letter('S'), CTRL) && !ui.has_shortcut(Key::F4, Mods::ALT), "Alt+F4 stays with Windows");
}

#[test]
fn a_focused_field_keeps_its_editing_keys() {
    let (mut ui, ids, mut data) = sample();
    let mut clip = Clip::default();
    // A shortcut on Ctrl+A would steal select-all from the field: the field wins.
    ui.add_shortcut("Ctrl+A", hyperpane::widgets::ShortcutTarget::Action(9));
    click_end(&mut ui, ids.customer);
    assert!(ui.key(Key::A, CTRL, &mut clip).is_empty());
    assert_eq!(selected(&ui, ids.customer), "Northwind Renovations Ltd.");
    // With Shift too it is the app's, but Ctrl+Shift+Z is the field's redo.
    for (keys, n) in [("Ctrl+Shift+X", 10), ("Ctrl+Shift+Z", 11)] {
        ui.add_shortcut(keys, hyperpane::widgets::ShortcutTarget::Action(n));
    }
    assert_eq!(ui.key(Key::X, CTRL_SHIFT, &mut clip), vec![UiEvent::Action(10)]);
    assert_eq!(ui.field_text(ids.customer), "Northwind Renovations Ltd.", "nothing was cut");
    assert!(ui.key(Key::Z, CTRL_SHIFT, &mut clip).is_empty());
    // Without a shortcut the field still takes it.
    ui.key(Key::C, CTRL_SHIFT, &mut clip);
    assert_eq!(clip.0.as_deref(), Some("Northwind Renovations Ltd."));
    // Other shortcuts still work from inside a field.
    assert_eq!(ui.key(Key::Letter('S'), CTRL, &mut clip), vec![UiEvent::Clicked(ids.save)]);
    // Away from fields, Ctrl+A is the app's.
    click(&mut ui, &ids, &mut data, ids.tax);
    ui.key(Key::Escape, NONE, &mut clip);
    assert_eq!(ui.key(Key::A, CTRL, &mut clip), vec![UiEvent::Action(9)]);
}

#[test]
fn shortcuts_respect_the_top_layer() {
    let (mut ui, ids, mut data) = sample();
    let mut clip = Clip::default();
    // Ctrl+Enter is bound to the dialog's Discard: nothing while the dialog is closed.
    assert!(ui.key(Key::Enter, CTRL, &mut clip).is_empty());
    click(&mut ui, &ids, &mut data, ids.cancel);
    assert!(ui.is_open(ids.dialog));
    // Under a modal dialog: Ctrl+S (a button below it) and Ctrl+K (an action) do nothing.
    assert!(ui.key(Key::Letter('S'), CTRL, &mut clip).is_empty());
    assert!(ui.key(Key::Letter('K'), CTRL, &mut clip).is_empty());
    // Enter belongs to the focused button (Keep editing); Ctrl+Enter discards.
    assert_eq!(ui.focused, Some(ids.dialog_keep));
    assert_eq!(ui.key(Key::Enter, NONE, &mut clip), vec![UiEvent::Clicked(ids.dialog_keep)]);
    assert_eq!(ui.key(Key::Enter, CTRL, &mut clip), vec![UiEvent::Clicked(ids.dialog_discard)]);
    // A shortcut on plain Enter still yields to a focused button.
    ui.add_shortcut("Enter", hyperpane::widgets::ShortcutTarget::Action(7));
    assert_eq!(ui.key(Key::Enter, NONE, &mut clip), vec![UiEvent::Clicked(ids.dialog_keep)]);
}

// ---- Toggle, swatch and the settings sample ---------------------------------------------

#[path = "../examples/common/settings.rs"]
mod settings;

fn settings_ui(st: &settings::State) -> (Ui, settings::Ids) {
    let (mut ui, ids) = settings::build(st);
    ui.size = (900.0, 760.0);
    ui.layout();
    ui.take_damage();
    (ui, ids)
}

/// A click on the settings page, the app reacting (and rebuilding when it says so).
fn s_click(ui: &mut Ui, ids: &mut settings::Ids, st: &mut settings::State, id: Id) {
    let (x, y) = center(ui, id);
    ui.mouse_down(x, y, false, false);
    let mut evs = ui.take_events();
    evs.extend(ui.mouse_up(x, y));
    for e in evs {
        if settings::handle(ui, ids, st, e) {
            settings::rebuild(ui, ids, st);
        }
    }
    ui.layout();
}

fn s_key(ui: &mut Ui, ids: &mut settings::Ids, st: &mut settings::State, key: Key, m: Mods) {
    for e in ui.key(key, m, &mut Clip::default()) {
        if settings::handle(ui, ids, st, e) {
            settings::rebuild(ui, ids, st);
        }
    }
    ui.layout();
}

#[test]
fn toggles_flip_by_click_space_and_enter() {
    let mut st = settings::State::default();
    let (mut ui, mut ids) = settings_ui(&st);
    assert!(!ui.toggle_on(ids.notify_desktop));
    { let t = ids.notify_desktop; s_click(&mut ui, &mut ids, &mut st, t); }
    assert!(ui.toggle_on(ids.notify_desktop) && st.notify_desktop);
    assert_eq!(ui.focused, Some(ids.notify_desktop), "a click focuses it");
    s_key(&mut ui, &mut ids, &mut st, Key::Space, NONE);
    assert!(!st.notify_desktop);
    s_key(&mut ui, &mut ids, &mut st, Key::Enter, NONE);
    assert!(st.notify_desktop);
    ui.set_toggle(ids.notify_desktop, false);
    assert!(!ui.toggle_on(ids.notify_desktop), "the app can set it without an event");
}

#[test]
fn swatches_pick_like_radio_buttons() {
    let mut st = settings::State::default();
    let (mut ui, mut ids) = settings_ui(&st);
    assert_eq!(ui.swatch_selected(settings::ACCENT_GROUP), Some(ids.swatches[0]));
    // Picking one rebuilds the page with the new accent; the focus stays on that swatch.
    { let t = ids.swatches[2]; s_click(&mut ui, &mut ids, &mut st, t); }
    assert_eq!(st.accent, 2);
    assert_eq!(ui.swatch_selected(settings::ACCENT_GROUP), Some(ids.swatches[2]));
    assert_eq!(ui.theme.accent, hyperpane::canvas::Color::hex(settings::ACCENTS[2].1));
    assert_eq!(ui.focused, Some(ids.swatches[2]));
    // Arrows move and pick within the group, wrapping.
    s_key(&mut ui, &mut ids, &mut st, Key::Right, NONE);
    assert_eq!(st.accent, 3);
    for _ in 0..3 {
        s_key(&mut ui, &mut ids, &mut st, Key::Right, NONE);
    }
    assert_eq!(st.accent, 0, "wrapped from the last to the first");
    s_key(&mut ui, &mut ids, &mut st, Key::Left, NONE);
    assert_eq!(st.accent, 5);
    // Picking the selected one again changes nothing.
    assert!(ui.key(Key::Space, NONE, &mut Clip::default()).is_empty());
    // Tab reaches each swatch once, in order.
    let mut seen = Vec::new();
    ui.focus(Some(ids.swatches[0]), true);
    for _ in 0..6 {
        seen.push(ui.focused.unwrap());
        ui.key(Key::Tab, NONE, &mut Clip::default());
    }
    assert_eq!(seen, ids.swatches);
}

#[test]
fn switching_to_dark_rebuilds_the_page_and_keeps_its_state() {
    let mut st = settings::State::default();
    let (mut ui, mut ids) = settings_ui(&st);
    { let t = ids.notify_desktop; s_click(&mut ui, &mut ids, &mut st, t); }
    click_end(&mut ui, ids.name);
    for e in ui.insert_text(" Jr.") {
        settings::handle(&mut ui, &ids, &mut st, e);
    }
    // The theme choice: open it and pick Dark.
    { let t = ids.theme; s_click(&mut ui, &mut ids, &mut st, t); }
    s_key(&mut ui, &mut ids, &mut st, Key::Down, NONE);
    s_key(&mut ui, &mut ids, &mut st, Key::Enter, NONE);
    assert!(st.dark && ui.theme.is_dark());
    assert_eq!(ui.focused, Some(ids.theme), "focus kept across the rebuild");
    assert!(ui.toggle_on(ids.notify_desktop));
    assert_eq!(ui.field_text(ids.name), "Alex Moreno Jr.");
    // Ctrl+D flips it back.
    s_key(&mut ui, &mut ids, &mut st, Key::Letter('D'), CTRL);
    assert!(!ui.theme.is_dark());
    // Reset, through its dialog. The button is below the fold: focusing scrolls to it.
    let r = ui.nodes[ids.reset].vis;
    assert!(r.h < 30.0, "below the fold at 760 px: {r:?}");
    ui.focus(Some(ids.reset), true);
    ui.layout();
    assert!((ui.nodes[ids.reset].vis.h - ui.nodes[ids.reset].rect.h).abs() < 0.01, "scrolled into view");
    s_key(&mut ui, &mut ids, &mut st, Key::Enter, NONE);
    assert!(ui.is_open(ids.dialog));
    { let t = ids.dialog_reset; s_click(&mut ui, &mut ids, &mut st, t); }
    assert_eq!(st, settings::State::default());
    assert!(!ui.is_open(ids.dialog) && !ui.toggle_on(ids.notify_desktop));
}

// ---- Scrollbar --------------------------------------------------------------------------

fn thumb_of(ui: &Ui, id: Id) -> Rect {
    match ui.nodes[id].kind {
        hyperpane::widgets::Kind::List { thumb, .. } => thumb,
        _ => unreachable!(),
    }
}

#[test]
fn the_scrollbar_widens_on_hover_drags_and_pages() {
    let (mut ui, ids, _) = screen::build(60);
    ui.size = (1366.0, 768.0);
    ui.layout();
    let list = ids.list;
    let r = ui.nodes[list].rect;
    let t = thumb_of(&ui, list);
    assert!(!t.is_empty());
    assert_eq!((t.w, r.right() - t.right()), (6.0, 4.0), "6 px wide, 4 px from the edge");
    assert!(t.y >= r.y + 4.0, "inset from the top");
    // Hover widens it and takes the pointer from the rows.
    ui.mouse_move(t.x + 3.0, t.y + 10.0);
    ui.layout();
    assert_eq!(thumb_of(&ui, list).w, 9.0);
    assert_eq!(ui.hovered, None);
    // Drag it to the bottom: the list scrolls to its end.
    let t = thumb_of(&ui, list);
    ui.mouse_down(t.x + 4.0, t.y + 5.0, false, false);
    ui.mouse_move(t.x + 4.0, r.bottom() + 200.0);
    ui.layout();
    let (_, max) = (0.0, list_scroll(&ui, list));
    assert!(max > 0.0);
    let last_row = *ui.nodes[list].children.last().unwrap();
    assert_eq!(ui.nodes[last_row].vis.h, 31.0, "the last row is in view");
    assert!((thumb_of(&ui, list).bottom() - (r.bottom() - 4.0)).abs() < 0.5, "the thumb at the bottom of the track");
    assert_eq!(ui.mouse_up(t.x + 4.0, r.bottom() + 200.0), None, "a drag is not a click");
    // A press on the track above the thumb pages up by most of a view.
    let t = thumb_of(&ui, list);
    ui.mouse_down(t.x + 4.0, r.y + 10.0, false, false);
    ui.mouse_up(t.x + 4.0, r.y + 10.0);
    ui.layout();
    let view = r.h - ui.nodes[list].style.pad[1] - ui.nodes[list].style.pad[3];
    assert!((max - list_scroll(&ui, list) - view * 0.9).abs() < 1.0);
    // Leaving the window narrows it again.
    ui.mouse_move(600.0, 400.0);
    ui.layout();
    assert_eq!(thumb_of(&ui, list).w, 6.0);
}

#[test]
fn hovering_a_choice_or_toggle_repaints_it() {
    let st = settings::State::default();
    let (mut ui, ids) = settings_ui(&st);
    for id in [ids.theme, ids.notify_email] {
        let (x, y) = center(&ui, id);
        ui.mouse_move(x, y);
        ui.layout();
        let r = ui.nodes[id].rect;
        assert!(ui.take_damage().iter().any(|d| d.intersect(&r).is_some()), "node {id} repainted on hover");
        ui.mouse_move(5.0, 300.0);
        ui.layout();
        assert!(ui.take_damage().iter().any(|d| d.intersect(&r).is_some()), "and on leaving");
    }
}

// ---- Virtual lists (the ledger sample) --------------------------------------------------

#[path = "../examples/common/ledger.rs"]
mod ledger;

fn ledger_ui(n: u32) -> (Ui, ledger::Ids, std::rc::Rc<std::cell::RefCell<ledger::Data>>) {
    let (mut ui, ids, data) = ledger::build(n, &screen::LIGHT);
    ui.size = (1366.0, 768.0);
    ui.layout();
    ui.take_damage();
    (ui, ids, data)
}

fn l_key(ui: &mut Ui, ids: &ledger::Ids, data: &std::rc::Rc<std::cell::RefCell<ledger::Data>>, key: Key) -> Vec<UiEvent> {
    let ev = ui.key(key, NONE, &mut Clip::default());
    for &e in &ev {
        ledger::handle(ui, ids, data, e);
    }
    ui.layout();
    ev
}

#[test]
fn a_million_rows_keep_the_tree_small_and_the_keyboard_reaches_every_one() {
    let (mut ui, ids, data) = ledger_ui(1_000_000);
    let nodes = ui.live_nodes();
    assert!(nodes < 200, "{nodes} nodes for a million rows");
    // Tab reaches the list after the search field and the sort choice.
    while ui.focused != Some(ids.list) {
        ui.key(Key::Tab, NONE, &mut Clip::default());
    }
    assert_eq!(l_key(&mut ui, &ids, &data, Key::Down), vec![UiEvent::Changed(ids.list)]);
    assert_eq!(ui.virtual_selected(ids.list), Some(0));
    l_key(&mut ui, &ids, &data, Key::PageDown);
    let page = ui.virtual_selected(ids.list).unwrap();
    assert!(page > 10, "a page is many rows: {page}");
    l_key(&mut ui, &ids, &data, Key::End);
    assert_eq!(ui.virtual_selected(ids.list), Some(999_999));
    // The last row is on screen, bound to the last item, and highlighted.
    let rows = ui.virtual_rows(ids.list);
    let (last, _) = *rows.iter().find(|r| r.1 == Some(999_999)).expect("bound");
    assert!(ui.nodes[last].vis.h >= ledger::ROW_H - 0.5, "fully visible");
    assert_eq!(ui.nodes[last].style.fill, Some(ui.theme.selection));
    assert!(ui.nodes[ids.detail].text().starts_with("F-0000001"), "newest first: the oldest invoice is last: {}", ui.nodes[ids.detail].text());
    assert!(l_key(&mut ui, &ids, &data, Key::Down).is_empty(), "already the last");
    l_key(&mut ui, &ids, &data, Key::Home);
    assert_eq!(ui.virtual_selected(ids.list), Some(0));
    assert_eq!(l_key(&mut ui, &ids, &data, Key::Enter), vec![UiEvent::Submit(ids.list)]);
    assert_eq!(ui.live_nodes(), nodes, "scrolling a million rows created no nodes");
}

#[test]
fn rows_select_by_click_and_open_by_double_click() {
    let (mut ui, ids, data) = ledger_ui(5_000);
    let rows = ui.virtual_rows(ids.list);
    let (row, item) = rows[3];
    let r = ui.nodes[row].rect;
    ui.mouse_down(r.x + 200.0, r.y + 10.0, false, false);
    let ev = ui.take_events();
    assert_eq!(ev, vec![UiEvent::Changed(ids.list)]);
    for e in ev {
        ledger::handle(&mut ui, &ids, &data, e);
    }
    assert_eq!(ui.virtual_selected(ids.list), item);
    assert_eq!(ui.focused, Some(ids.list));
    assert!(ui.nodes[ids.detail].text().contains(" · "), "the footer shows the invoice");
    ui.mouse_up(r.x + 200.0, r.y + 10.0);
    ui.mouse_down(r.x + 200.0, r.y + 10.0, false, true);
    assert_eq!(ui.take_events(), vec![UiEvent::Submit(ids.list)]);
}

#[test]
fn filtering_and_sorting_rebind_the_rows() {
    let (mut ui, ids, data) = ledger_ui(100_000);
    click_end(&mut ui, ids.search);
    for ch in ["w", "o", "o", "d"] {
        for e in ui.insert_text(ch) {
            ledger::handle(&mut ui, &ids, &data, e);
        }
    }
    ui.layout();
    let shown = data.borrow().order.len();
    assert!(shown > 1000 && shown < 10_000, "one client in 24: {shown}");
    // Every visible row shows a matching client.
    for (row, item) in ui.virtual_rows(ids.list) {
        if item.is_some() {
            let client = ui.nodes[ui.nodes[row].children[2]].text().to_lowercase();
            assert!(client.contains("wood"), "{client}");
        }
    }
    assert!(ui.nodes[ids.count].text().contains(&format!("{shown}").chars().take(1).collect::<String>()));
    // Sorting by amount: the first rows descend.
    ui.set_choice_selected(ids.sort, 2);
    ledger::handle(&mut ui, &ids, &data, UiEvent::Changed(ids.sort));
    ui.layout();
    let amounts: Vec<f64> = ui.virtual_rows(ids.list).iter().filter(|r| r.1.is_some()).map(|r| ui.nodes[ui.nodes[r.0].children[4]].text().replace(',', "").parse().unwrap()).collect();
    assert!(amounts.windows(2).all(|w| w[0] >= w[1]), "{amounts:?}");
}

// ---- Multi-line text (the mail sample) --------------------------------------------------

#[path = "../examples/common/mail.rs"]
mod mail;

fn reply_box() -> (Ui, mail::Ids) {
    let (mut ui, ids) = mail::build(&screen::LIGHT);
    ui.size = (1366.0, 768.0);
    ui.layout();
    mail::handle(&mut ui, &ids, UiEvent::Clicked(ids.reply));
    ui.layout();
    assert_eq!(ui.focused, Some(ids.compose_body));
    (ui, ids)
}

#[test]
fn enter_starts_a_line_and_ctrl_enter_sends() {
    let (mut ui, ids) = reply_box();
    let b = ids.compose_body;
    ui.insert_text("one");
    assert_eq!(ui.key(Key::Enter, NONE, &mut Clip::default()), vec![UiEvent::Changed(b)]);
    ui.insert_text("two");
    assert_eq!(ui.field_text(b), "one\ntwo");
    let ev = ui.key(Key::Enter, CTRL, &mut Clip::default());
    assert_eq!(ev, vec![UiEvent::Submit(b)]);
    assert_eq!(mail::handle(&mut ui, &ids, ev[0]).as_deref(), Some("one\ntwo"));
    assert!(!ui.is_open(ids.compose));
    // Undo takes the line break back as its own step.
    let (mut ui, ids) = reply_box();
    ui.insert_text("ab");
    ui.key(Key::Enter, NONE, &mut Clip::default());
    ui.key(Key::Z, CTRL, &mut Clip::default());
    assert_eq!(ui.field_text(ids.compose_body), "ab");
}

#[test]
fn up_down_home_end_move_by_visual_line() {
    let (mut ui, ids) = reply_box();
    let b = ids.compose_body;
    ui.insert_text("first line");
    ui.key(Key::Enter, NONE, &mut Clip::default());
    ui.insert_text("second line is longer");
    ui.layout();
    let caret = |ui: &Ui| ui.field_ref(b).unwrap().edit.caret;
    // Up from the end of the second line keeps the column as far as the first line goes.
    ui.key(Key::Up, NONE, &mut Clip::default());
    assert_eq!(caret(&ui), "first line".len(), "the first line is shorter: its end");
    ui.key(Key::Home, NONE, &mut Clip::default());
    assert_eq!(caret(&ui), 0);
    ui.key(Key::Right, NONE, &mut Clip::default());
    ui.key(Key::Right, NONE, &mut Clip::default());
    ui.key(Key::Down, NONE, &mut Clip::default());
    // The same x, not the same character count: "fi" is narrower than "se" in a proportional
    // font, so the caret lands after "s" or "se".
    let second = "first line\n".len();
    assert!((second + 1..=second + 2).contains(&caret(&ui)), "on the next line under the same x: {}", caret(&ui));
    ui.key(Key::End, NONE, &mut Clip::default());
    assert_eq!(caret(&ui), ui.field_text(b).len());
    ui.key(Key::Up, SHIFT, &mut Clip::default());
    let sel = ui.field_ref(b).unwrap().edit.selected_text().to_string();
    assert!(sel.contains('\n'), "Shift+Up selects across the line break: {sel:?}");
    ui.key(Key::Home, CTRL, &mut Clip::default());
    assert_eq!(caret(&ui), 0);
    ui.key(Key::End, CTRL, &mut Clip::default());
    assert_eq!(caret(&ui), ui.field_text(b).len());
}

#[test]
fn long_text_wraps_scrolls_to_the_caret_and_clicks_land_on_lines() {
    let (mut ui, ids) = reply_box();
    let b = ids.compose_body;
    for i in 0..30 {
        ui.insert_text(&format!("Line {i} of a reply that is long enough to wrap in the box"));
        ui.key(Key::Enter, NONE, &mut Clip::default());
    }
    ui.layout();
    // The caret is at the bottom: the field scrolled. A click near its top lands on a line
    // that is scrolled into view, not on the first line of the text.
    let r = ui.nodes[b].rect;
    ui.mouse_down(r.x + 14.0, r.y + 14.0, false, false);
    ui.mouse_up(r.x + 14.0, r.y + 14.0);
    let caret = ui.field_ref(b).unwrap().edit.caret;
    assert!(caret > 200, "clicked a later line: byte {caret}");
    // Paste keeps line breaks in a multi-line field.
    ui.key(Key::A, CTRL, &mut Clip::default());
    let mut clip = Clip(Some("a\r\nb\nc".into()));
    ui.key(Key::V, CTRL, &mut clip);
    assert_eq!(ui.field_text(b), "a\nb\nc");
    // Tab still leaves the field (it does not type a tab).
    ui.key(Key::Tab, NONE, &mut Clip::default());
    assert_ne!(ui.focused, Some(b));
}

// ---- Removing overlays and rebuilt rows -------------------------------------------------

#[test]
fn rebuilding_rows_with_choices_does_not_pile_up_popups() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    ui.size = (600.0, 400.0);
    let list = ui.column(ui.root, Style::new().w(Len::Fill(1.0)));
    let mut baseline = 0;
    for round in 0..20 {
        ui.clear(list);
        let row = ui.row(list, Style::new().w(Len::Fill(1.0)).h(Len::Px(36.0)));
        let c = ui.choice(row, hyperpane::widgets::Choice::new(&["21 %", "10 %", "4 %"], 0, f.sans, 14.0, screen::INK), Style::new().size(120.0, 32.0));
        ui.layout();
        // Open its popup (that builds the overlay), then close it.
        let (x, y) = center(&ui, c);
        ui.mouse_down(x, y, false, false);
        ui.mouse_up(x, y);
        assert!(ui.top_overlay().is_some());
        ui.key(Key::Escape, NONE, &mut Clip::default());
        ui.layout();
        if round == 1 {
            baseline = ui.live_nodes();
        }
        if round > 1 {
            assert_eq!(ui.live_nodes(), baseline, "round {round}: the old popup went with its row");
        }
    }
}

#[test]
fn an_overlay_can_be_removed_and_its_nodes_reused() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    ui.size = (600.0, 400.0);
    let before = ui.live_nodes();
    let o = ui.overlay(hyperpane::widgets::Overlay::dialog(), Style::new().size(200.0, 100.0));
    let b = ui.button(o, screen::button("OK", f.sans, 13.0, screen::INK, screen::CHIP), Style::new().size(80.0, 30.0));
    ui.open(o);
    ui.layout();
    assert_eq!(ui.focused, Some(b));
    ui.remove_overlay(o);
    assert!(!ui.is_open(o) && ui.top_overlay().is_none());
    assert_eq!(ui.focused, None);
    assert_eq!(ui.live_nodes(), before, "its nodes are free again");
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "the window repaints where it was");
}

/// A confirm dialog sized to its wrapped text: the overlay is as tall as its paragraph at the
/// width it gets, so the row of buttons under it stays inside (InvoiceApp's confirm dialog lost its
/// wrapped lines and its last row when the overlay took the unwrapped height).
#[test]
fn an_overlay_is_as_tall_as_its_wrapped_text_and_keeps_its_last_row() {
    use hyperpane::widgets::{Overlay, Paragraph};
    let f = screen::fonts();
    let text = "Delete the licence for this client? The invoices made with it stay, but no new ones can be issued until another licence is added.";
    for (window, width) in [((800.0, 600.0), Len::Px(300.0)), ((260.0, 600.0), Len::Auto)] {
        let mut ui = Ui::new(screen::theme());
        ui.size = window;
        let o = ui.overlay(Overlay::dialog(), Style::new().w(width).pad_all(20.0).gap(12.0));
        let p = ui.paragraph(o, Paragraph::new(text, f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)));
        let row = ui.row(o, Style::new().gap(8.0));
        let b = ui.button(row, screen::button("Delete", f.sans, 13.0, screen::INK, screen::CHIP), Style::new().size(80.0, 30.0));
        ui.open(o);
        ui.layout();
        let (or, pr, br) = (ui.nodes[o].rect, ui.nodes[p].rect, ui.nodes[b].rect);
        let line = f.sans.line_height(14.0);
        assert!(pr.h > 2.5 * line, "{width:?}: the text wraps to at least three lines: {pr:?}");
        assert!(or.w <= window.0, "{width:?}: within the window: {or:?}");
        assert!(br.y >= pr.bottom() + 12.0 - 0.5, "{width:?}: the row sits under the whole paragraph: {pr:?} {br:?}");
        assert!((or.bottom() - (br.bottom() + 20.0)).abs() < 0.5, "{width:?}: the overlay ends one padding under its last row: {or:?} {br:?}");
    }
}


#[test]
fn typing_finds_items_in_a_virtual_list_like_a_windows_list() {
    use hyperpane::widgets::{Label, RowBind, RowMake, RowText};
    use std::rc::Rc;
    let names: Rc<Vec<&str>> = Rc::new(vec!["Adams", "Baker", "Bell", "Brown", "Carol", "Carter", "New York", "Newton"]);
    let mut ui = Ui::new(screen::theme());
    let f = screen::fonts();
    let make: RowMake = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.text(row, Label::new("", f.sans, 14.0, screen::INK), Style::new());
    });
    let n = names.clone();
    let bind: RowBind = Rc::new(move |ui: &mut Ui, row: Id, i: usize| {
        let l = ui.nodes[row].children[0];
        ui.set_text(l, n[i]);
    });
    let list = ui.virtual_list(ui.root, names.len(), 24.0, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let n = names.clone();
    let text: RowText = Rc::new(move |i| n[i].to_string());
    ui.set_row_text(list, text);
    ui.size = (300.0, 200.0);
    ui.layout();
    ui.focus(Some(list), true);
    let wait = || std::thread::sleep(std::time::Duration::from_secs_f64(hyperpane::widgets::TYPE_AHEAD_S + 0.1));

    // "b", "b", "b": Baker, Bell, Brown, as Windows' lists cycle on one letter.
    assert_eq!(ui.insert_text("b"), vec![UiEvent::Changed(list)]);
    assert_eq!(ui.virtual_selected(list), Some(1));
    ui.insert_text("B");
    assert_eq!(ui.virtual_selected(list), Some(2));
    ui.insert_text("b");
    assert_eq!(ui.virtual_selected(list), Some(3));
    wait();
    // "car" then "t": Carol, then Carter (the selected item stays while it matches).
    for c in ["c", "a", "r"] {
        ui.insert_text(c);
    }
    assert_eq!(ui.virtual_selected(list), Some(4));
    ui.insert_text("t");
    assert_eq!(ui.virtual_selected(list), Some(5));
    wait();
    // A space inside a search, and none to start one.
    assert!(ui.insert_text(" ").is_empty());
    for c in ["n", "e", "w", " "] {
        ui.insert_text(c);
    }
    assert_eq!(ui.virtual_selected(list), Some(6), "\"new \" is New York, not Newton");
    wait();
    // Nothing matches: the selection stays.
    assert!(ui.insert_text("z").is_empty());
    assert_eq!(ui.virtual_selected(list), Some(6));
}

#[test]
fn the_hand_shows_over_what_a_click_acts_on_only_when_the_app_asks() {
    use hyperpane::widgets::Cursor;
    let mut f = form();
    let (ok, field) = (center(&f.ui, f.ok), center(&f.ui, f.fields[0]));
    assert_eq!(f.ui.mouse_move(ok.0, ok.1), Cursor::Arrow, "the arrow, as Windows' own programs do");
    f.ui.hand_cursor = true;
    assert_eq!(f.ui.mouse_move(ok.0, ok.1), Cursor::Hand);
    assert_eq!(f.ui.mouse_move(field.0, field.1), Cursor::IBeam, "text keeps its own");
    assert_eq!(f.ui.mouse_move(-5.0, -5.0), Cursor::Arrow);
}

/// Two panes with a splitter between them at x = 100, in a 300 by 200 window.
fn panes() -> (Ui, Id) {
    use hyperpane::canvas::Color;
    let mut ui = Ui::new(screen::theme());
    ui.size = (300.0, 200.0);
    let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let left = ui.list(row, Style::new().w(Len::Px(100.0)).h(Len::Fill(1.0)));
    ui.column(left, Style::new().w(Len::Fill(1.0)).h(Len::Px(900.0)));
    let line = ui.splitter(row, hyperpane::widgets::Split::Vertical, Color { r: 60, g: 60, b: 60, a: 255 });
    ui.column(row, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).clickable());
    ui.layout();
    (ui, line)
}

#[test]
fn a_splitter_reports_how_far_it_was_dragged_and_when_it_was_let_go() {
    use hyperpane::widgets::Cursor;
    let (mut ui, line) = panes();
    // Taken 4 px to each side, before the list's scrollbar beside it.
    assert_eq!(ui.mouse_move(97.0, 50.0), Cursor::ResizeH);
    assert_eq!(ui.hovered, Some(line));
    assert_eq!(ui.mouse_move(104.0, 50.0), Cursor::ResizeH);
    assert_eq!(ui.mouse_move(110.0, 50.0), Cursor::Arrow);
    ui.mouse_down(102.0, 50.0, false, false);
    assert_eq!(ui.dragging(), Some(line));
    ui.mouse_move(130.0, 60.0);
    // Past the window's edge too, and always from where it was grabbed.
    assert_eq!(ui.mouse_move(-20.0, 500.0), Cursor::ResizeH);
    assert_eq!(ui.take_events(), [UiEvent::Dragged { id: line, by: 28.0 }, UiEvent::Dragged { id: line, by: -122.0 }]);
    assert_eq!(ui.mouse_up(-20.0, 500.0), Some(UiEvent::DragEnded(line)));
    assert_eq!(ui.dragging(), None);
    // A plain click moves nothing and says nothing; a double click asks for the default.
    ui.mouse_down(100.0, 50.0, false, false);
    assert_eq!(ui.mouse_up(100.0, 50.0), None);
    ui.mouse_down(100.0, 50.0, false, true);
    assert_eq!(ui.mouse_up(100.0, 50.0), None);
    assert_eq!(ui.take_events(), [UiEvent::Clicked(line)]);
    // The scrollbar still scrolls.
    ui.mouse_down(92.0, 10.0, false, false);
    assert_eq!(ui.dragging(), None);
}

#[test]
fn escape_undoes_a_splitters_drag_and_the_arrow_keys_move_it() {
    let (mut ui, line) = panes();
    let mut clip = Clip::default();
    ui.mouse_down(100.0, 50.0, false, false);
    ui.mouse_move(140.0, 50.0);
    ui.take_events();
    assert_eq!(ui.key(Key::Escape, NONE, &mut clip), [UiEvent::Dragged { id: line, by: 0.0 }, UiEvent::DragEnded(line)]);
    ui.mouse_move(150.0, 50.0);
    assert!(ui.take_events().is_empty() && ui.mouse_up(150.0, 50.0).is_none());

    ui.key(Key::Tab, NONE, &mut clip);
    assert_eq!(ui.focused, Some(line));
    assert_eq!(ui.key(Key::Left, NONE, &mut clip), [UiEvent::Dragged { id: line, by: -8.0 }, UiEvent::DragEnded(line)]);
    assert_eq!(ui.key(Key::Right, SHIFT, &mut clip)[0], UiEvent::Dragged { id: line, by: 32.0 });
    assert_eq!(ui.key(Key::Enter, NONE, &mut clip), [UiEvent::Clicked(line)]);
}

#[test]
fn a_splitter_under_something_open_or_gone_is_not_grabbed() {
    use hyperpane::widgets::{Cursor, Overlay};
    let (mut ui, line) = panes();
    let dialog = ui.overlay(Overlay::dialog(), Style::new().size(120.0, 80.0));
    ui.open(dialog);
    ui.layout();
    assert_eq!(ui.mouse_move(100.0, 5.0), Cursor::Arrow);
    ui.close(dialog);
    ui.mouse_down(100.0, 5.0, false, false);
    assert_eq!(ui.dragging(), Some(line));
    ui.remove(line);
    assert_eq!(ui.dragging(), None);
    ui.layout();
    assert_eq!(ui.mouse_move(100.0, 5.0), Cursor::Arrow);
}

#[test]
fn a_splitters_thick_line_is_repainted_when_it_comes_and_goes() {
    use hyperpane::skia::render_offscreen;
    let (mut ui, _) = panes();
    let (_, calm) = render_offscreen(&mut ui, 300, 200, 1.0);
    ui.take_damage();
    ui.mouse_move(101.0, 50.0);
    ui.layout();
    let d = ui.take_damage();
    assert!(d.iter().any(|r| r.x <= 99.0 && r.right() >= 102.0 && r.h >= 200.0), "{d:?}");
    let (_, hot) = render_offscreen(&mut ui, 300, 200, 1.0);
    assert_ne!(calm.data(), hot.data());
    ui.mouse_move(200.0, 50.0);
    let (_, after) = render_offscreen(&mut ui, 300, 200, 1.0);
    assert_eq!(calm.data(), after.data());
}

/// A list of three paragraphs, the second drawn by the app, and a field below it.
fn reading() -> (Ui, Id, [Id; 3], Id) {
    struct Own(hyperpane::text::TextRun);
    impl hyperpane::select::SelectText for Own {
        fn text(&self) -> &str {
            &self.0.text
        }
        fn byte_at(&self, r: Rect, x: f32, _y: f32) -> usize {
            self.0.byte_at(x - r.x)
        }
        fn rects(&self, r: Rect, from: usize, to: usize) -> Vec<Rect> {
            vec![Rect::new(r.x + self.0.x_of(from), r.y, self.0.x_of(to) - self.0.x_of(from), r.h)]
        }
        /// Its first word is a link.
        fn link_at(&self, r: Rect, x: f32, _y: f32) -> Option<String> {
            (x - r.x < self.0.x_of(5)).then(|| "https://example.com".to_string())
        }
    }
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)));
    let list = ui.list(col, Style::new().w(Len::Fill(1.0)).h(Len::Px(120.0)).gap(10.0));
    let para = |ui: &mut Ui, t: &str| {
        let id = ui.paragraph(list, hyperpane::widgets::Paragraph::new(t, f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)));
        ui.set_selectable(id);
        id
    };
    let a = para(&mut ui, "First words here");
    let run = hyperpane::text::shape(f.sans, 14.0, "drawn by the app");
    let shown = run.clone();
    let b = ui.custom(list, std::rc::Rc::new(move |c, r| c.draw_text(&shown, r.x, r.y + 14.0, screen::INK)), Style::new().w(Len::Fill(1.0)).h(Len::Px(20.0)));
    ui.set_selectable_text(b, std::rc::Rc::new(Own(run)));
    ui.set_copied_as(b, "- ", "\n");
    let c = para(&mut ui, "line one\nline two");
    ui.column(list, Style::new().h(Len::Px(400.0)).w(Len::Px(10.0)));
    ui.select_area(list);
    let field = ui.field(col, Field::new("typed", f.sans, 14.0, screen::INK), Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)));
    ui.size = (400.0, 300.0);
    ui.layout();
    ui.take_damage();
    (ui, list, [a, b, c], field)
}

fn copied(ui: &mut Ui) -> Option<String> {
    let mut clip = Clip::default();
    ui.key(Key::C, CTRL, &mut clip);
    clip.0
}

#[test]
fn a_drag_selects_across_paragraphs_and_ctrl_c_copies_it() {
    let (mut ui, list, [a, b, c], field) = reading();
    let (ra, rb, rc) = (ui.nodes[a].rect, ui.nodes[b].rect, ui.nodes[c].rect);
    assert_eq!(copied(&mut ui), None, "nothing selected, nothing copied");
    assert_eq!(ui.mouse_move(ra.x + 5.0, ra.y + 5.0), hyperpane::widgets::Cursor::IBeam);
    ui.mouse_down(ra.x + 0.5, ra.y + 5.0, false, false);
    assert!(ui.selecting_text());
    assert_eq!(ui.take_events(), [UiEvent::Selection(list)]);
    ui.mouse_move(390.0, ra.y + 5.0);
    assert_eq!(ui.selected_text().as_deref(), Some("First words here"));
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "it is repainted");
    ui.mouse_move(390.0, rc.y + 4.0);
    assert_eq!(ui.mouse_up(390.0, rc.y + 4.0), Some(UiEvent::Selection(list)));
    assert!(!ui.selecting_text());
    assert_eq!(copied(&mut ui).as_deref(), Some("First words here\n\n- drawn by the app\n\nline one"));
    // Backwards, from the middle of the app's own text up past the top.
    ui.mouse_down(rb.x + 360.0, rb.y + 5.0, false, false);
    ui.mouse_move(0.0, -50.0);
    ui.mouse_up(0.0, -50.0);
    assert_eq!(copied(&mut ui).as_deref(), Some("First words here\n\n- drawn by the app"));
    // A field with a selection keeps Ctrl+C; a press on a field clears the other selection.
    let at = center(&ui, field);
    ui.focus(Some(field), true);
    ui.key(Key::A, CTRL, &mut Clip::default());
    assert_eq!(copied(&mut ui).as_deref(), Some("typed"));
    ui.mouse_down(at.0, at.1, false, false);
    ui.mouse_up(at.0, at.1);
    assert_eq!((ui.selected_text(), copied(&mut ui)), (None, None));
}

#[test]
fn a_triple_click_in_a_field_takes_the_line() {
    let sans = screen::fonts().sans;
    let mut ui = Ui::new(screen::theme());
    ui.size = (400.0, 200.0);
    let one = ui.field(ui.root, Field::new("C:\\Facturas\\F 0142.pdf", sans, 14.0, screen::INK), Style::new().w(Len::Px(300.0)).h(Len::Px(30.0)));
    let many = ui.field(ui.root, Field::new("first words\nsecond line", sans, 14.0, screen::INK).multiline(), Style::new().w(Len::Px(300.0)).h(Len::Px(80.0)));
    ui.layout();
    let click = |ui: &mut Ui, id: Id, x: f32, double: bool| {
        let r = ui.nodes[id].rect;
        ui.mouse_down(r.x + x, r.y + 12.0, false, double);
        ui.mouse_up(r.x + x, r.y + 12.0);
    };
    for (id, line) in [(one, "C:\\Facturas\\F 0142.pdf"), (many, "first words")] {
        click(&mut ui, id, 20.0, false);
        click(&mut ui, id, 20.0, true);
        assert_ne!(selected(&ui, id), line, "a double click takes the word");
        click(&mut ui, id, 20.0, false);
        assert_eq!(selected(&ui, id), line);
        // A fourth press is a click again, and so is one elsewhere.
        click(&mut ui, id, 20.0, false);
        assert_eq!(selected(&ui, id), "");
        click(&mut ui, id, 20.0, true);
        click(&mut ui, id, 40.0, false);
        assert_eq!(selected(&ui, id), "");
    }
}

#[test]
fn double_and_triple_clicks_take_the_word_and_the_line_and_shift_extends() {
    let (mut ui, _, [a, _, c], _) = reading();
    let (ra, rc) = (ui.nodes[a].rect, ui.nodes[c].rect);
    ui.mouse_down(rc.x + 5.0, rc.y + 4.0, false, true);
    ui.mouse_up(rc.x + 5.0, rc.y + 4.0);
    assert_eq!(ui.selected_text().as_deref(), Some("line"));
    ui.mouse_down(rc.x + 5.0, rc.y + 4.0, false, false);
    ui.mouse_up(rc.x + 5.0, rc.y + 4.0);
    assert_eq!(ui.selected_text().as_deref(), Some("line one"), "the line, not the whole paragraph");
    // Words, dragged back over the first: both stay whole.
    ui.mouse_down(ra.x + 50.0, ra.y + 5.0, false, true);
    ui.mouse_move(ra.x + 3.0, ra.y + 5.0);
    ui.mouse_up(ra.x + 3.0, ra.y + 5.0);
    assert_eq!(ui.selected_text().as_deref(), Some("First words"));
    // A plain click clears it, Shift+click selects from there.
    std::thread::sleep(std::time::Duration::from_millis(520));
    ui.mouse_down(ra.x + 0.5, ra.y + 5.0, false, false);
    ui.mouse_up(ra.x + 0.5, ra.y + 5.0);
    assert_eq!(ui.selected_text(), None);
    ui.mouse_down(360.0, rc.bottom() - 3.0, true, false);
    ui.mouse_up(360.0, rc.bottom() - 3.0);
    assert!(ui.selected_text().unwrap().ends_with("line one\nline two"));
}

#[test]
fn a_selection_held_past_the_edge_scrolls_and_is_put_back_after_a_rebuild() {
    use hyperpane::select::TextPos;
    let (mut ui, list, [a, _, c], _) = reading();
    let ra = ui.nodes[a].rect;
    assert!(!ui.scroll_selection(0.016), "nothing held");
    ui.mouse_down(ra.x + 0.5, ra.y + 5.0, false, false);
    ui.mouse_move(200.0, 60.0);
    assert!(!ui.scroll_selection(0.016), "inside the list");
    ui.mouse_move(200.0, 220.0);
    assert!(ui.scroll_selection(0.016));
    ui.layout();
    assert!(ui.nodes[a].rect.y < ra.y);
    // The nodes are built again in the middle of the drag.
    let (anchor, focus) = ui.text_selection().unwrap();
    assert_eq!((anchor, focus.node), (TextPos { node: a, byte: 0 }, c));
    ui.clear(list);
    assert_eq!((ui.text_selection(), ui.selected_text()), (None, None));
    let f = screen::fonts();
    let new = ui.paragraph(list, hyperpane::widgets::Paragraph::new("First words here", f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)));
    ui.set_selectable(new);
    ui.layout();
    ui.select_text(list, TextPos { node: new, byte: 0 }, TextPos { node: new, byte: 5 });
    assert_eq!(ui.selected_text().as_deref(), Some("First"));
    assert!(ui.selecting_text(), "still held");
    ui.mouse_move(390.0, ui.nodes[new].rect.y + 5.0);
    ui.mouse_up(390.0, ui.nodes[new].rect.y + 5.0);
    assert_eq!(ui.selected_text().as_deref(), Some("First words here"));
    ui.remove(new);
    assert_eq!(ui.selected_text(), None);
}

#[test]
fn a_link_in_selectable_text_is_hovered_and_clicked_but_a_drag_from_it_selects() {
    use hyperpane::widgets::Cursor;
    let (mut ui, list, [_, b, _], _) = reading();
    let r = ui.nodes[b].rect;
    let y = r.y + 5.0;
    ui.take_events();
    assert!(matches!(ui.mouse_move(r.x + 4.0, y), Cursor::Hand));
    assert_eq!(ui.hovered_link(), Some("https://example.com"));
    assert_eq!(ui.take_events(), [UiEvent::LinkHovered]);
    ui.mouse_down(r.x + 4.0, y, false, false);
    assert_eq!(ui.mouse_up(r.x + 4.0, y), Some(UiEvent::LinkClicked));

    // A drag that begins and ends on the link selects.
    ui.mouse_down(r.x + 1.0, y, false, false);
    ui.mouse_move(r.x + 20.0, y);
    assert_eq!(ui.mouse_up(r.x + 20.0, y), Some(UiEvent::Selection(list)));
    assert!(ui.selected_text().is_some());
    // So does a double click, and a press beside the link is no click.
    ui.mouse_down(r.x + 4.0, y, false, true);
    assert_eq!(ui.mouse_up(r.x + 4.0, y), Some(UiEvent::Selection(list)));
    ui.take_events();
    assert!(matches!(ui.mouse_move(r.x + 90.0, y), Cursor::IBeam));
    assert_eq!(ui.hovered_link(), None);
    assert_eq!(ui.take_events(), [UiEvent::LinkHovered]);
    ui.mouse_down(r.x + 90.0, y, false, false);
    assert_eq!(ui.mouse_up(r.x + 90.0, y), Some(UiEvent::Selection(list)));
    ui.mouse_move(r.x + 4.0, y);
    ui.mouse_leave();
    assert_eq!(ui.hovered_link(), None);
}

/// A paragraph's own width is measured once, and again when its text changes.
#[test]
fn a_paragraph_is_as_wide_as_its_text_after_a_change_too() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let row = ui.row(ui.root, Style::new());
    let p = ui.paragraph(row, hyperpane::widgets::Paragraph::new("Hi", f.sans, 14.0, screen::INK), Style::new());
    ui.size = (400.0, 200.0);
    ui.layout();
    let short = ui.nodes[p].rect;
    ui.set_text(p, "Hi, and a good deal more\nthan that");
    ui.layout();
    let long = ui.nodes[p].rect;
    assert!(long.w > short.w * 3.0 && long.h > short.h * 1.5, "{short:?} {long:?}");
    ui.set_text(p, "Hi");
    ui.layout();
    assert_eq!((ui.nodes[p].rect.w, ui.nodes[p].rect.h), (short.w, short.h));
}
