//! The phone demos (`examples/phone`), used as a person would: a finger on what is there.
//! Runs on any system; the same on a real phone or an emulator is
//! `tests/android_e2e.rs`. It reads the screen as a screen reader does, so it needs `access`.
#![cfg(feature = "access")]

#[path = "../examples/phone/apps.rs"]
#[allow(dead_code)]
mod apps;
#[path = "../examples/common/screen.rs"]
mod screen;

use apps::{Calc, Page, Phone, Shell};
use hyperpane::platform::Insets;
use hyperpane::typing::Piece;
use hyperpane::widgets::{Kind, Ui};

/// A demo and the time its fingers use.
struct Hand {
    ui: Ui,
    phone: Phone,
    t: f64,
}

impl Hand {
    fn open(page: Page) -> Hand {
        let (mut ui, phone) = Phone::new(Shell::Phone, false, page);
        ui.size = (412.0, 892.0);
        let mut h = Hand { ui, phone, t: 1.0 };
        h.settle();
        h
    }

    /// Frames until nothing is left to do.
    fn settle(&mut self) {
        for _ in 0..1000 {
            for e in self.ui.take_events() {
                self.phone.event(&mut self.ui, e);
            }
            self.ui.layout();
            self.t += 1.0 / 60.0;
            if !self.ui.touch_frame(self.t) {
                return;
            }
        }
        panic!("it never rests");
    }

    fn tap(&mut self, x: f32, y: f32) {
        self.t += 1.0;
        self.ui.touch_down(x, y, self.t);
        self.t += 0.05;
        if let Some(e) = self.ui.touch_up(x, y, self.t) {
            self.phone.event(&mut self.ui, e);
        }
        self.settle();
    }

    /// Where the node a screen reader calls `name` is.
    fn find(&self, name: &str) -> (f32, f32) {
        let tree = hyperpane::access::dump(&self.ui, "phone");
        let quoted = format!(" {name:?}");
        let line = tree.lines().find(|l| l.contains(&quoted)).unwrap_or_else(|| panic!("no {name:?} in\n{tree}"));
        let numbers: Vec<f32> = line.rsplit_once('@').unwrap().1.split([',', ' ', 'x']).map(|n| n.parse().unwrap()).collect();
        (numbers[0] + numbers[2] / 2.0, numbers[1] + numbers[3] / 2.0)
    }

    fn tap_on(&mut self, name: &str) {
        let (x, y) = self.find(name);
        self.tap(x, y);
    }

    fn sees(&self, text: &str) -> bool {
        hyperpane::access::dump(&self.ui, "phone").contains(text)
    }
}

#[test]
fn every_demo_opens_from_the_list_and_back_returns() {
    let mut h = Hand::open(Page::Home);
    for (name, page) in [("Tasks", Page::Tasks), ("Chat", Page::Chat), ("Weather", Page::Weather), ("Calculator", Page::Calculator), ("Contacts", Page::Contacts), ("Settings", Page::Settings)] {
        h.tap_on(name);
        assert_eq!(h.phone.page, page);
        if page == Page::Weather {
            h.tap_on("Back");
        } else {
            assert!(h.phone.back(&mut h.ui), "{name}: the system's Back");
            h.settle();
        }
        assert_eq!(h.phone.page, Page::Home, "{name}");
    }
}

/// On a phone each is an app of its own: it starts on its page, and Back there leaves it.
#[test]
fn an_app_of_its_own_starts_on_its_page() {
    for (id, page) in [("dev.hyperpane.tasks", Page::Tasks), ("dev.hyperpane.calculator", Page::Calculator), ("settings", Page::Settings), ("", Page::Home), ("dev.hyperpane.phone", Page::Home)] {
        assert_eq!(Page::of(id), page, "{id}");
        let mut h = Hand::open(page);
        assert_eq!(h.phone.page, page);
        assert!(!h.sees("\"Back\""), "{id}: nothing to go back to");
        assert!(!h.phone.back(&mut h.ui), "{id}");
    }
}

#[test]
fn a_task_is_ticked_off_and_added_and_is_there_the_next_time() {
    let mut h = Hand::open(Page::Tasks);
    h.tap_on("Call the electrician, to do");
    assert!(h.sees("Call the electrician, done"));
    h.tap_on("New task");
    assert!(h.ui.focused_field().is_some(), "the keyboard comes up");
    h.ui.insert_text("Buy screws");
    h.tap_on("Add");
    assert!(h.sees("Buy screws, to do"));

    let mut next = Hand::open(Page::Tasks);
    assert!(!next.sees("Buy screws"));
    next.phone.restore(&mut next.ui, &h.phone.saved());
    next.settle();
    assert!(next.sees("Buy screws, to do") && next.sees("Call the electrician, done"));
    assert_eq!(next.phone.saved(), h.phone.saved());
    next.phone.restore(&mut next.ui, "nonsense\nsize\t99\nswitches\t1\n\t\n");
    next.settle();
}

#[test]
fn what_is_being_typed_survives_the_phone_going_dark() {
    let mut h = Hand::open(Page::Tasks);
    h.tap_on("New task");
    h.ui.insert_text("Screws");
    h.phone.recolour(&mut h.ui, true);
    h.settle();
    assert!(h.sees("value=\"Screws\""));
    assert!(h.ui.focused_field().is_some(), "the keyboard stays");
    h.ui.insert_text(" 4 mm");
    assert!(h.sees("value=\"Screws 4 mm\""), "typing goes on at the end");
}

#[test]
fn settings_change_and_go_back_to_the_first_ones_when_confirmed() {
    let mut h = Hand::open(Page::Settings);
    let first = h.phone.saved();
    h.tap_on("Only on Wi-Fi");
    assert_ne!(h.phone.saved(), first);
    h.tap_on("Set everything back");
    assert!(h.sees("how they were at first"));
    h.tap_on("Set back");
    assert_eq!(h.phone.saved(), first);
    assert!(!h.sees("how they were at first"), "the dialog closed");
}

#[test]
fn a_message_is_sent_and_answered_above_the_keyboard() {
    let mut h = Hand::open(Page::Chat);
    h.phone.keep_clear(&mut h.ui, Insets { top: 40.0, bottom: 24.0, keyboard: 320.0, ..Insets::default() });
    h.settle();
    h.tap_on("Message");
    h.ui.insert_text("At eight?");
    h.tap_on("Send");
    assert!(h.sees("At eight?"));
    assert!(h.ui.focused_field().is_some(), "the keyboard stays for the next message");
    assert!(!h.sees("blue folder"), "the answer takes a moment");
    assert!(h.find("Send").1 < 892.0 - 320.0, "the field stands on the keyboard");
    let mut ticks = 0;
    while h.phone.tick_ms() > 0 {
        h.phone.tick(&mut h.ui);
        ticks += 1;
        assert!(ticks < 10);
    }
    h.settle();
    assert!(h.sees("blue folder"));
}

/// A phone's keyboard finishes a word only at a space: tapping "Send" before that sends it too.
#[test]
fn a_word_still_being_composed_is_sent_too() {
    let mut h = Hand::open(Page::Chat);
    h.tap_on("Message");
    h.ui.insert_text("See you at ");
    h.ui.set_preedit("nine");
    h.tap_on("Send");
    assert!(h.sees("See you at nine"));
    let field = h.ui.field_ref(h.ui.focused_field().unwrap()).unwrap();
    assert_eq!((field.edit.text.as_str(), field.edit.preedit.as_str()), ("", ""));
}

/// A phone's keyboard counts in UTF-16 units, sees the text around the caret, and takes a word
/// back to correct it.
#[test]
fn a_keyboard_corrects_what_it_typed() {
    let mut h = Hand::open(Page::Chat);
    assert_eq!(h.ui.typing_at(), None);
    h.tap_on("Message");
    assert_eq!(h.ui.typing_at(), Some((0, 0, 0)));
    h.ui.insert_text("Año 🎄 helo ");
    assert_eq!(h.ui.typing_at(), Some((12, 12, 0)));
    let text = |h: &Hand| h.ui.field_ref(h.ui.focused_field().unwrap()).unwrap().edit.text.clone();

    // "helo" becomes "hello", and is composed on.
    assert_eq!(h.ui.typing_erase(7, 11).len(), 1);
    h.ui.set_preedit("hello");
    assert_eq!((h.ui.typing_at(), h.ui.typing_text(Piece::Before, 7).as_str(), h.ui.typing_text(Piece::After, 9).as_str()), (Some((12, 12, 5)), "🎄 hello", " "));
    // What is composed stays while the text around it goes.
    h.ui.typing_erase_around(1, 1);
    assert_eq!((h.ui.typing_at(), text(&h).as_str()), (Some((11, 11, 5)), "Año 🎄"));
    h.ui.insert_text("hello");
    assert_eq!(text(&h), "Año 🎄hello");

    // A character of two units is never split.
    h.ui.typing_select(6, 6);
    assert_eq!(h.ui.typing_text(Piece::Before, 1), "🎄");
    h.ui.typing_erase_around(1, 0);
    assert_eq!((h.ui.typing_at(), text(&h).as_str()), (Some((4, 4, 0)), "Año hello"));

    h.ui.typing_select(4, 9);
    assert_eq!((h.ui.typing_at(), h.ui.typing_text(Piece::Selected, 0).as_str()), (Some((4, 9, 0)), "hello"));
    h.ui.typing_erase_around(1, 5);
    assert_eq!((h.ui.typing_at(), text(&h).as_str()), (Some((3, 8, 0)), "Añohello"));
    assert!(h.ui.typing_erase(99, 99).is_empty(), "beyond the end there is nothing");
}

#[test]
fn contacts_fly_past_and_a_tap_opens_one() {
    let mut h = Hand::open(Page::Contacts);
    let list = h.ui.nodes.iter().position(|n| n.visible && matches!(n.kind, Kind::List { virt: Some(_), .. })).unwrap();
    let at = |h: &Hand| if let Kind::List { scroll, .. } = h.ui.nodes[list].kind { scroll } else { 0.0 };
    for _ in 0..3 {
        h.t += 1.0;
        h.ui.touch_down(200.0, 800.0, h.t);
        for i in 1..=8 {
            h.t += 0.01;
            h.ui.touch_move(200.0, 800.0 - 70.0 * i as f32, h.t);
        }
        h.ui.touch_up(200.0, 240.0, h.t);
        h.settle();
    }
    assert!(at(&h) > 10_000.0, "three flicks go far: {}", at(&h));
    assert_eq!(h.phone.page, Page::Contacts);
    h.tap(200.0, 400.0);
    assert!(h.sees("@example.com") && !h.sees("ListBox"), "one person's page");
    assert!(h.phone.back(&mut h.ui));
    h.settle();
    assert!(h.sees("ListBox"));
}

#[test]
fn everything_a_finger_can_press_is_large_enough_for_one() {
    let mut h = Hand::open(Page::Home);
    for name in ["", "Tasks", "Chat", "Weather", "Calculator", "Contacts", "Settings"] {
        if !name.is_empty() {
            h.tap_on(name);
        }
        for n in h.ui.nodes.iter().filter(|n| n.visible && !n.vis.is_empty()) {
            let press = n.style.click || matches!(n.kind, Kind::Button(_) | Kind::Field(_) | Kind::Choice(_));
            assert!(!press || (n.rect.h >= 48.0 && n.rect.w >= 48.0), "{name}: {:?}", n.rect);
        }
        if !name.is_empty() {
            h.phone.back(&mut h.ui);
            h.settle();
        }
    }
}

/// Text as large as Android makes it still says all it said: nothing ends in "…" but an address
/// in the list of contacts, whose own page has it whole.
#[test]
fn large_text_is_not_cut() {
    let cut = |h: &Hand, addresses: bool| -> Vec<String> {
        let nodes = h.ui.nodes.iter().filter(|n| n.visible && !n.vis.is_empty());
        nodes.filter_map(|n| {
            let room = n.rect.w - n.style.pad[0] - n.style.pad[2] + 0.5;
            let (text, wide, high) = match &n.kind {
                Kind::Text(l) => (l.text(), l.run.width, if n.style.fill.is_none() { l.font.line_height(l.size) } else { 0.0 }),
                Kind::Button(b) => (b.label.text(), b.label.run.width, b.label.font.line_height(b.label.size)),
                Kind::Choice(c) => {
                    let widest = ["Small", "Usual", "Large"].map(|t| hyperpane::text::shape(c.font, c.size, t).width).into_iter().fold(0.0, f32::max);
                    ("the choice", widest + 22.0, c.font.line_height(c.size))
                }
                _ => return None,
            };
            let fits = text.is_empty() || (wide <= room || !addresses && text.contains('@')) && high <= n.rect.h + 0.5;
            (!fits).then(|| format!("{text:?}: {wide:.0}x{high:.0} in {room:.0}x{:.0}", n.rect.h))
        }).collect()
    };
    let mut bad = Vec::new();
    for (w, h, scale) in [(412.0, 892.0, 1.0), (412.0, 892.0, 1.3), (412.0, 892.0, 2.0), (412.0, 892.0, 2.25), (360.0, 740.0, 1.0), (360.0, 740.0, 1.3)] {
        for page in [Page::Home, Page::Tasks, Page::Chat, Page::Weather, Page::Calculator, Page::Contacts, Page::Settings] {
            let mut hand = Hand::open(page);
            hand.ui.size = (w, h);
            // As the window does when the setting changes while the app runs.
            hyperpane::text::set_text_scale(scale);
            hand.ui.text_scale_changed();
            hand.phone.recolour(&mut hand.ui, false);
            hand.settle();
            let mut look = |hand: &Hand, what: &str| bad.extend(cut(hand, hand.phone.page != Page::Contacts || !hand.sees("ListBox")).into_iter().map(|c| format!("{page:?}{what} {w}, text x{scale}: {c}")));
            look(&hand, "");
            match page {
                Page::Calculator => {
                    for _ in 0..12 {
                        hand.tap_on("8");
                    }
                    look(&hand, ", twelve digits");
                    assert!(hand.sees("888888888888"));
                    hand.phone.recolour(&mut hand.ui, true);
                    hand.settle();
                    look(&hand, ", twelve digits, gone dark");
                }
                Page::Contacts => {
                    hand.tap(200.0, 300.0);
                    assert!(!hand.sees("ListBox"));
                    look(&hand, ", a person");
                }
                Page::Settings => {
                    hand.tap_on("Set everything back");
                    look(&hand, ", the dialog");
                }
                _ => {}
            }
            hyperpane::text::set_text_scale(1.0);
        }
    }
    assert!(bad.is_empty(), "cut:\n{}", bad.join("\n"));
}

#[test]
fn the_calculator_counts() {
    let run = |keys: &str| {
        let mut c = Calc::default();
        keys.chars().for_each(|k| c.press(k));
        c.shown
    };
    for (keys, shown) in [
        ("12+30=", "42"),
        ("0.1+0.2=", "0.3"),
        ("2+3×4=", "20"),
        ("7−9=", "−2"),
        ("5±", "−5"),
        ("50%", "0.5"),
        ("1÷0=", "Error"),
        ("1÷0=4", "4"),
        ("123⌫⌫⌫", "0"),
        ("5+−3=", "2"),
        ("8÷4=+1=", "3"),
        ("..5", "0.5"),
        ("007", "7"),
        ("5±6", "−56"),
    ] {
        assert_eq!(run(keys), shown, "{keys}");
    }
    let mut h = Hand::open(Page::Calculator);
    for k in ["7", "Times", "6", "Equals"] {
        h.tap_on(k);
    }
    assert!(h.sees("\"42\""));
}
