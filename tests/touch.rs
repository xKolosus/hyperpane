//! Touch, driven through `Ui`'s own calls: taps, long presses, scrolling and momentum. A
//! finger's path is given with its times, so nothing here waits or depends on the machine.

#[path = "../examples/common/screen.rs"]
mod screen;

use hyperpane::widgets::{Field, Id, Kind, Label, Len, Overlay, Style, Ui, UiEvent};
use std::rc::Rc;

/// A column of buttons that scrolls, 300 x 400, each button 60 high.
fn buttons(n: usize) -> (Ui, Id, Vec<Id>) {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let list = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let items = (0..n).map(|i| ui.button(list, screen::button(&format!("Item {i}"), f.sans, 14.0, screen::INK, screen::CHIP), Style::new().w(Len::Fill(1.0)).h(Len::Px(60.0)))).collect();
    ui.size = (300.0, 400.0);
    ui.layout();
    ui.take_damage();
    (ui, list, items)
}

fn scroll(ui: &Ui, list: Id) -> f32 {
    match ui.nodes[list].kind {
        Kind::List { scroll, .. } => scroll,
        _ => panic!("not a list"),
    }
}

/// The finger goes straight from `from` to `to` in `secs`, one report every 8 ms. Returns the
/// time it is at the end, still down.
fn drag(ui: &mut Ui, from: (f32, f32), to: (f32, f32), t0: f64, secs: f64) -> f64 {
    ui.touch_down(from.0, from.1, t0);
    let steps = (secs / 0.008).round().max(1.0) as usize;
    for i in 1..=steps {
        let k = i as f32 / steps as f32;
        ui.touch_move(from.0 + (to.0 - from.0) * k, from.1 + (to.1 - from.1) * k, t0 + secs * k as f64);
        ui.layout();
    }
    t0 + secs
}

/// Frames at `hz` from `t` until nothing moves any more; when that was.
fn coast(ui: &mut Ui, t: f64, hz: f64) -> f64 {
    for i in 1.. {
        let at = t + i as f64 / hz;
        let more = ui.touch_frame(at);
        ui.layout();
        if !more {
            return at;
        }
        assert!(i < 2000, "it never stops");
    }
    unreachable!()
}

#[test]
fn a_tap_clicks_a_button_and_shows_that_it_did() {
    let (mut ui, _, items) = buttons(3);
    ui.touch_down(100.0, 30.0, 1.0);
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "nothing scrolls here, so it looks pressed at once");
    assert_eq!(ui.touch_up(100.0, 30.0, 1.05), Some(UiEvent::Clicked(items[0])));
    assert!(!ui.touch_frame(1.2), "still again");
}

#[test]
fn over_a_list_a_press_waits_before_it_shows_and_a_quick_tap_flashes() {
    let (mut ui, _, items) = buttons(20);
    ui.touch_down(100.0, 30.0, 0.0);
    ui.touch_frame(0.05);
    ui.layout();
    assert!(ui.take_damage().is_empty(), "it may still be a scroll");
    ui.touch_frame(0.11);
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "pressed");
    assert_eq!(ui.touch_up(100.0, 30.0, 0.2), Some(UiEvent::Clicked(items[0])));
    ui.layout();
    ui.take_damage();

    ui.touch_down(100.0, 90.0, 1.0);
    assert_eq!(ui.touch_up(100.0, 90.0, 1.03), Some(UiEvent::Clicked(items[1])));
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "a short one shows after it");
    assert!(ui.touch_frame(1.05), "for a moment");
    assert!(!ui.touch_frame(1.2));
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "and goes");
}

#[test]
fn a_list_follows_the_finger_and_nothing_is_clicked() {
    let (mut ui, list, _) = buttons(20);
    let t = drag(&mut ui, (100.0, 300.0), (100.0, 200.0), 0.0, 0.5);
    assert!((scroll(&ui, list) - 92.0).abs() < 0.5, "100 less the 8 that decide it: {}", scroll(&ui, list));
    // It rests before it leaves: no momentum.
    ui.touch_move(100.0, 200.0, t + 0.2);
    assert_eq!(ui.touch_up(100.0, 200.0, t + 0.3), None);
    assert!(ui.take_events().is_empty());
    assert!((scroll(&ui, list) - 92.0).abs() < 0.5);
}

#[test]
fn a_flick_goes_on_by_itself_the_same_at_any_frame_rate() {
    let ends: Vec<f32> = [30.0, 60.0, 120.0, 144.0]
        .into_iter()
        .map(|hz| {
            let (mut ui, list, _) = buttons(400);
            let t = drag(&mut ui, (100.0, 350.0), (100.0, 150.0), 0.0, 0.1);
            assert_eq!(ui.touch_up(100.0, 150.0, t), None);
            let left = scroll(&ui, list);
            let stopped = coast(&mut ui, t, hz);
            assert!(scroll(&ui, list) > left + 300.0, "2000 a second goes far: {}", scroll(&ui, list) - left);
            assert!(stopped - t < 2.0, "and stops within two seconds: {}", stopped - t);
            scroll(&ui, list)
        })
        .collect();
    assert!(ends.iter().all(|e| (e - ends[0]).abs() < 0.5), "{ends:?}");
}

#[test]
fn a_flick_stops_at_the_end_and_then_asks_for_no_frames() {
    let (mut ui, list, _) = buttons(10);
    let t = drag(&mut ui, (100.0, 350.0), (100.0, 50.0), 0.0, 0.06);
    ui.touch_up(100.0, 50.0, t);
    coast(&mut ui, t, 60.0);
    assert_eq!(scroll(&ui, list), 200.0, "10 x 60 less the 400 that show");
    // Pushed further, there is nothing to start.
    let t = drag(&mut ui, (100.0, 350.0), (100.0, 50.0), 5.0, 0.06);
    ui.touch_up(100.0, 50.0, t);
    assert_eq!(scroll(&ui, list), 200.0);
    assert!(!ui.touch_frame(t + 0.2));
}

#[test]
fn a_finger_on_a_moving_list_stops_it_without_a_tap() {
    let (mut ui, list, _) = buttons(400);
    let t = drag(&mut ui, (100.0, 350.0), (100.0, 150.0), 0.0, 0.1);
    ui.touch_up(100.0, 150.0, t);
    ui.touch_frame(t + 0.1);
    ui.layout();
    let at = scroll(&ui, list);
    ui.touch_down(100.0, 200.0, t + 0.11);
    ui.touch_frame(t + 0.2);
    assert_eq!(scroll(&ui, list), at, "held");
    assert_eq!(ui.touch_up(100.0, 200.0, t + 0.3), None);
    assert!(ui.take_events().is_empty());
}

#[test]
fn the_app_moving_a_list_ends_its_momentum() {
    let (mut ui, list, _) = buttons(400);
    let t = drag(&mut ui, (100.0, 350.0), (100.0, 150.0), 0.0, 0.1);
    ui.touch_up(100.0, 150.0, t);
    ui.touch_frame(t + 0.05);
    ui.wheel(100.0, 100.0, -20.0);
    ui.layout();
    let at = scroll(&ui, list);
    assert!(!ui.touch_frame(t + 0.1));
    assert_eq!(scroll(&ui, list), at);
}

#[test]
fn a_list_taken_away_while_it_moves_is_forgotten() {
    let (mut ui, list, items) = buttons(400);
    let t = drag(&mut ui, (100.0, 350.0), (100.0, 150.0), 0.0, 0.1);
    ui.touch_up(100.0, 150.0, t);
    ui.remove(list);
    ui.layout();
    assert!(!ui.touch_frame(t + 0.1));
    let _ = items;
}

#[test]
fn sideways_and_off_the_button_is_no_tap_and_no_scroll() {
    let (mut ui, list, _) = buttons(20);
    let t = drag(&mut ui, (50.0, 30.0), (250.0, 34.0), 0.0, 0.2);
    assert_eq!(scroll(&ui, list), 0.0);
    // Back on the button it is a tap still, as with the mouse; let go of another, it is not.
    ui.touch_move(250.0, 65.0, t + 0.01);
    assert_eq!(ui.touch_up(250.0, 65.0, t + 0.02), None);
    assert!(ui.take_events().is_empty());
}

#[test]
fn a_cancelled_touch_does_nothing() {
    let (mut ui, _, _) = buttons(20);
    ui.touch_down(100.0, 30.0, 0.0);
    ui.touch_cancel();
    assert_eq!(ui.touch_up(100.0, 30.0, 0.05), None);
    assert!(ui.take_events().is_empty());
}

#[test]
fn a_long_press_asks_for_the_menu_and_is_a_tap_only_when_nothing_opened() {
    let (mut ui, _, items) = buttons(20);
    let menu = ui.overlay(Overlay::popup_at(100.0, 30.0), Style::new().size(80.0, 80.0));
    let asked = |e: &[UiEvent]| matches!(e, [UiEvent::ContextMenu { target, .. }] if *target == items[0]);

    ui.touch_down(100.0, 30.0, 0.0);
    assert!(ui.touch_frame(0.2), "it still waits");
    assert!(ui.take_events().is_empty());
    ui.touch_frame(0.41);
    assert!(asked(&ui.take_events()));
    assert_eq!(ui.touch_up(100.0, 30.0, 0.6), Some(UiEvent::Clicked(items[0])), "nobody took it");

    ui.touch_down(100.0, 30.0, 2.0);
    ui.touch_frame(2.41);
    assert!(asked(&ui.take_events()));
    ui.open(menu);
    ui.layout();
    assert_eq!(ui.touch_up(100.0, 30.0, 2.6), None, "a menu opened");

    // A tap beside the menu closes it and does nothing else.
    ui.touch_down(100.0, 330.0, 3.0);
    assert_eq!(ui.touch_up(100.0, 330.0, 3.05), None);
    assert_eq!(ui.take_events(), vec![UiEvent::Closed(menu)]);
}

#[test]
fn moving_a_finger_a_little_keeps_it_a_tap_but_a_long_press_must_rest() {
    let (mut ui, _, items) = buttons(3);
    ui.touch_down(100.0, 30.0, 0.0);
    ui.touch_move(112.0, 30.0, 0.1);
    ui.touch_frame(0.5);
    assert!(ui.take_events().is_empty(), "12 is too far for a long press");
    assert_eq!(ui.touch_up(112.0, 30.0, 0.6), Some(UiEvent::Clicked(items[0])));
}

#[test]
fn a_field_takes_the_caret_from_a_tap_and_a_word_from_two_or_a_long_one() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let field = ui.field(ui.root, Field::new("Northwind Traders", f.sans, 14.0, screen::INK), Style::new().w(Len::Px(300.0)).h(Len::Px(48.0)));
    ui.size = (300.0, 400.0);
    ui.layout();
    let selected = |ui: &Ui| ui.field_ref(field).unwrap().edit.selected_text().to_string();
    ui.touch_down(20.0, 24.0, 0.0);
    ui.touch_up(20.0, 24.0, 0.05);
    assert_eq!(ui.focused, Some(field));
    assert_eq!(selected(&ui), "");
    ui.touch_down(20.0, 24.0, 0.2);
    ui.touch_up(20.0, 24.0, 0.25);
    assert_eq!(selected(&ui).trim_end(), "Northwind");
    ui.touch_down(20.0, 24.0, 2.0);
    ui.touch_up(20.0, 24.0, 2.05);
    assert_eq!(selected(&ui), "");
    ui.touch_down(20.0, 24.0, 4.0);
    ui.touch_frame(4.5);
    ui.touch_up(20.0, 24.0, 4.6);
    assert!(ui.touched_field());
    assert_eq!(selected(&ui).trim_end(), "Northwind");
    ui.touch_down(20.0, 24.0, 4.7);
    ui.touch_up(20.0, 24.0, 4.75);
    assert_eq!(selected(&ui), "", "three clicks take the line only with a mouse");
}

/// A row opens with one tap, as a double click does with the mouse; scrolling opens nothing.
#[test]
fn a_tap_opens_a_virtual_lists_row_and_a_scroll_opens_none() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let make = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.text(row, Label::new("", f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)));
    });
    let bind = Rc::new(|ui: &mut Ui, row: Id, i: usize| {
        let text = ui.nodes[row].children[0];
        ui.set_text(text, &format!("Row {i}"));
    });
    let list = ui.virtual_list(ui.root, 1000, 50.0, make, bind, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    ui.size = (300.0, 400.0);
    ui.layout();

    ui.touch_down(100.0, 125.0, 1.0);
    let mut events: Vec<UiEvent> = ui.touch_up(100.0, 125.0, 1.05).into_iter().collect();
    events.extend(ui.take_events());
    assert_eq!(events.len(), 2, "{events:?}");
    assert!(events.contains(&UiEvent::Changed(list)) && events.contains(&UiEvent::Submit(list)), "{events:?}");
    assert_eq!(ui.virtual_selected(list), Some(2));
    coast(&mut ui, 1.05, 60.0);

    let t = drag(&mut ui, (100.0, 350.0), (100.0, 50.0), 2.0, 0.1);
    assert_eq!(ui.touch_up(100.0, 50.0, t), None);
    coast(&mut ui, t, 60.0);
    assert!(scroll(&ui, list) > 300.0, "it went on");
    assert!(ui.take_events().is_empty());
    assert_eq!(ui.virtual_selected(list), Some(2));
}

/// A phone's keyboard, sent away while its field keeps the focus, comes back for the field only.
#[test]
fn only_a_touch_on_the_field_itself_is_for_the_field() {
    let (mut ui, list, items) = buttons(12);
    let f = screen::fonts();
    let field = ui.field(list, Field::new("", f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)).h(Len::Px(48.0)));
    ui.move_child(list, 12, 0);
    ui.layout();
    assert!(!ui.touched_field());
    ui.touch_down(100.0, 24.0, 1.0);
    ui.touch_up(100.0, 24.0, 1.05);
    assert!(ui.touched_field() && ui.focused == Some(field));
    // A button: the field keeps the focus.
    ui.touch_down(100.0, 80.0, 2.0);
    assert_eq!(ui.touch_up(100.0, 80.0, 2.05), Some(UiEvent::Clicked(items[0])));
    assert!(!ui.touched_field() && ui.focused == Some(field));
    // A swipe that starts on the field.
    ui.touch_down(100.0, 24.0, 3.0);
    ui.touch_move(100.0, 4.0, 3.05);
    ui.touch_up(100.0, 0.0, 3.1);
    assert!(!ui.touched_field() && ui.focused == Some(field));
}

/// A virtual list shows other rows in the same nodes.
#[test]
fn a_row_that_scrolls_in_under_a_finger_is_not_opened_with_it() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let make = Rc::new(move |ui: &mut Ui, row: Id| {
        ui.text(row, Label::new("", f.sans, 14.0, screen::INK), Style::new().w(Len::Fill(1.0)));
    });
    let list = ui.virtual_list(ui.root, 1000, 50.0, make, Rc::new(|_: &mut Ui, _: Id, _: usize| {}), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    ui.size = (300.0, 400.0);
    ui.layout();
    let at = |ui: &Ui, i: usize| ui.virtual_rows(list).into_iter().find(|r| r.1 == Some(i)).map(|r| r.0);
    let node = at(&ui, 2);
    // To where the same node has come round to the finger again, for another row.
    ui.touch_down(100.0, 125.0, 1.0);
    let row = (8..200).find(|&last| {
        ui.scroll_to_row(list, last);
        ui.layout();
        at(&ui, last - 5) == node
    });
    assert!(row.is_some(), "the node is used again");
    assert_eq!(ui.touch_up(100.0, 125.0, 1.3), None);
    assert!(ui.take_events().is_empty());
    assert_eq!(ui.virtual_selected(list), None);
}

#[test]
fn what_moves_in_under_a_finger_is_not_tapped_with_it() {
    let (mut ui, list, items) = buttons(3);
    let new = |ui: &mut Ui| {
        let f = screen::fonts();
        let b = ui.button(list, screen::button("Allow", f.sans, 14.0, screen::INK, screen::CHIP), Style::new().w(Len::Fill(1.0)).h(Len::Px(60.0)));
        ui.layout();
        b
    };
    // On nothing, and then a button comes there.
    ui.touch_down(100.0, 210.0, 1.0);
    let came = new(&mut ui);
    assert_eq!(ui.touch_up(100.0, 210.0, 1.9), None);
    // On one that goes, whose place and number the next one gets.
    ui.touch_down(100.0, 210.0, 3.0);
    ui.remove(came);
    let next = new(&mut ui);
    assert_eq!(ui.touch_up(100.0, 210.0, 3.9), None);
    // Nor held, nor drawn as pressed.
    ui.touch_down(100.0, 210.0, 4.0);
    ui.remove(next);
    let next = new(&mut ui);
    ui.take_damage();
    ui.touch_frame(4.2);
    ui.layout();
    assert!(ui.take_damage().is_empty(), "it does not look pressed");
    ui.touch_frame(4.5);
    assert!(ui.take_events().is_empty());
    assert_eq!(ui.touch_up(100.0, 210.0, 4.6), None);
    ui.touch_down(100.0, 210.0, 5.0);
    ui.layout();
    assert!(!ui.take_damage().is_empty(), "this one does");
    assert_eq!(ui.touch_up(100.0, 210.0, 5.05), Some(UiEvent::Clicked(next)));
    assert_eq!(items.len(), 3);
}
