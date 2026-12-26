//! Picture tests: each scene is rendered offscreen with the CPU backend and compared with an
//! approved PNG in `tests/golden`.
//!
//! - A pixel differs when any channel differs by more than `CHANNEL_TOLERANCE`; a scene
//!   fails when more than `MAX_DIFFERENT` of its pixels differ (rounding in anti-aliased
//!   edges may vary between CPUs; layout, colour or text changes do not stay under it).
//! - On failure the actual picture and a diff (changed pixels in red over a faded copy) are
//!   written to `target/golden/`, and the message names them.
//! - `UPDATE_GOLDEN=1 cargo test --release --test golden` approves the current pictures:
//!   look at every changed PNG before committing it.

#[path = "../examples/common/screen.rs"]
mod screen;
#[path = "../examples/common/settings.rs"]
mod settings;
#[path = "../examples/common/dashboard.rs"]
mod dashboard;
#[path = "../examples/phone/apps.rs"]
#[allow(dead_code)]
mod apps;

use hyperpane::canvas::{Canvas, Color, Rect, Transform};
use hyperpane::chart;
use hyperpane::skia::{render_offscreen, SkiaCanvas};
use hyperpane::text::shape;
use hyperpane::widgets::{Align, Field, Key, Label, Len, Mods, Style, Swatch, Ui};
use std::path::PathBuf;

const CHANNEL_TOLERANCE: u8 = 2;
const MAX_DIFFERENT: f64 = 0.0005;
/// See `partial_repaints_match_full_repaints`.
const LEFTOVER: u8 = 24;
/// The same for rings around rings, whose soft edges lie over each other: those differ by up
/// to 42 levels, a ring that is wiped by more than 100.
const LEFTOVER_RINGS: u8 = 70;

fn root() -> PathBuf {
    // Asked at run time first (Cargo sets it): the program may have been built on another system.
    std::env::var_os("CARGO_MANIFEST_DIR").map_or_else(|| env!("CARGO_MANIFEST_DIR").into(), PathBuf::from)
}

fn write_png(path: &std::path::Path, w: u32, h: u32, rgba: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::High);
    enc.write_header().unwrap().write_image_data(rgba).unwrap();
}

fn read_png(path: &std::path::Path) -> Option<(u32, u32, Vec<u8>)> {
    let img = hyperpane::image::decode_png(&std::fs::read(path).ok()?).ok()?;
    Some((img.width, img.height, img.rgba))
}

/// tiny-skia keeps premultiplied pixels; PNGs are straight alpha. Every scene is opaque, so
/// this only checks that.
fn rgba(pm: &tiny_skia::Pixmap) -> Vec<u8> {
    debug_assert!(pm.data().chunks(4).all(|p| p[3] == 255), "scenes must be opaque");
    pm.data().to_vec()
}

fn check(name: &str, pm: &tiny_skia::Pixmap) {
    let (w, h, actual) = (pm.width(), pm.height(), rgba(pm));
    let golden = root().join("tests/golden").join(format!("{name}.png"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        write_png(&golden, w, h, &actual);
        return;
    }
    let out = root().join("target/golden");
    let Some((gw, gh, expected)) = read_png(&golden) else {
        write_png(&out.join(format!("{name}.actual.png")), w, h, &actual);
        panic!("{name}: no approved picture at {}; the rendering is in target/golden/{name}.actual.png (approve with UPDATE_GOLDEN=1)", golden.display());
    };
    assert_eq!((gw, gh), (w, h), "{name}: size changed");
    let mut diff = vec![0u8; actual.len()];
    let mut different = 0usize;
    for (i, (a, e)) in actual.chunks(4).zip(expected.chunks(4)).enumerate() {
        let bad = a.iter().zip(e).any(|(x, y)| x.abs_diff(*y) > CHANNEL_TOLERANCE);
        let px = &mut diff[i * 4..i * 4 + 4];
        if bad {
            different += 1;
            px.copy_from_slice(&[230, 0, 0, 255]);
        } else {
            let g = (e[0] as u16 + e[1] as u16 + e[2] as u16) / 3;
            let v = (180 + g / 4) as u8;
            px.copy_from_slice(&[v, v, v, 255]);
        }
    }
    let share = different as f64 / (w * h) as f64;
    if share > MAX_DIFFERENT {
        write_png(&out.join(format!("{name}.actual.png")), w, h, &actual);
        write_png(&out.join(format!("{name}.diff.png")), w, h, &diff);
        panic!("{name}: {different} pixels ({:.3} %) differ from tests/golden/{name}.png; see target/golden/{name}.actual.png and .diff.png", share * 100.0);
    }
}

/// The phone demos on a screen of 412 x 892 at two pixels each, between a phone's bars.
#[test]
fn phone_demos() {
    use apps::Page;
    use hyperpane::platform::Insets;
    for (page, dark, name, text) in [
        (Page::Home, false, "phone_home", 1.0),
        (Page::Tasks, false, "phone_tasks", 1.0),
        (Page::Chat, false, "phone_chat", 1.0),
        (Page::Weather, false, "phone_weather", 1.0),
        (Page::Weather, true, "phone_weather_dark", 1.0),
        (Page::Calculator, true, "phone_calculator_dark", 1.0),
        (Page::Contacts, false, "phone_contacts", 1.0),
        (Page::Settings, true, "phone_settings_dark", 1.0),
        (Page::Tasks, false, "phone_tasks_large_text", 2.0),
        (Page::Weather, false, "phone_weather_large_text", 2.0),
        (Page::Contacts, false, "phone_contacts_large_text", 2.0),
        (Page::Settings, false, "phone_settings_large_text", 2.0),
    ] {
        hyperpane::text::set_text_scale(text);
        let (mut ui, mut phone) = apps::Phone::new(apps::Shell::Phone, dark, page);
        phone.keep_clear(&mut ui, Insets { top: 40.0, bottom: 24.0, ..Insets::default() });
        ui.size = (412.0, 892.0);
        ui.layout();
        if page == Page::Tasks {
            // A finger rests on the second one.
            ui.touch_down(200.0, 190.0, 0.0);
            ui.touch_frame(0.2);
        }
        let (_, pm) = render_offscreen(&mut ui, 824, 1784, 2.0);
        hyperpane::text::set_text_scale(1.0);
        check(name, &pm);
    }
}

#[test]
fn sample_screen_1366x768() {
    let (mut ui, _, _) = screen::build(24);
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("screen_1366x768", &pm);
}

#[test]
fn sample_screen_at_150_percent() {
    // 1280×720 logical at 150 %: the fonts, lines and images at a fractional scale.
    let (mut ui, _, _) = screen::build(24);
    let (_, pm) = render_offscreen(&mut ui, 1920, 1080, 1.5);
    check("screen_1280x720_150pct", &pm);
}

#[test]
fn sample_screen_scrolled_with_focus() {
    // Keyboard focus on the quantity field (all selected), the list scrolled by the wheel,
    // the save button hovered.
    let (mut ui, ids, _) = screen::build(60);
    ui.size = (1366.0, 768.0);
    ui.layout();
    let order = [ids.customer, ids.reference, ids.qty];
    while ui.focused != Some(ids.qty) {
        ui.key(Key::Tab, Mods::default(), &mut NoClip);
        assert!(ui.focused.is_some_and(|f| order.contains(&f) || ui.nodes[f].text() != ""), "tab stays on focusable nodes");
    }
    let r = ui.nodes[ids.list].rect;
    assert!(ui.wheel(r.x + 40.0, r.y + 40.0, -3.0));
    let s = ui.nodes[ids.save].rect;
    ui.mouse_move(s.x + 4.0, s.y + 4.0);
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("screen_focus_scroll_hover", &pm);
}

struct NoClip;
impl hyperpane::widgets::Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

/// The states of a field: plain, focused with a selection, invalid, a pre-edit, a long text
/// scrolled to its caret, right-aligned numbers.
fn field_states() -> Ui {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(16.0).gap(10.0));
    let style = || Style::new().w(Len::Px(260.0)).h(Len::Px(34.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, screen::LINE);
    let add = |ui: &mut Ui, label: &str, text: &str, right: bool| {
        let row = ui.row(col, Style::new().gap(12.0).cross(Align::Center));
        ui.text(row, Label::new(label, f.sans_med, 12.0, screen::MUTED), Style::new().w(Len::Px(110.0)));
        let mut fld = Field::new(text, if right { f.tab } else { f.sans }, 14.0, screen::INK);
        if right {
            fld.align = Align::End;
        }
        ui.field(row, fld, style())
    };
    let _plain = add(&mut ui, "Plain", "Añadir línea · 1.234,56 €", false);
    let selected = add(&mut ui, "Focused, selection", "Kitchen, 2nd floor", false);
    let invalid = add(&mut ui, "Invalid", "12,5x", true);
    let preedit = add(&mut ui, "Pre-edit", "Espa", false);
    let long = add(&mut ui, "Long, scrolled", "A very long description that does not fit in the field at all", false);
    let _numbers = add(&mut ui, "Numbers", "1,234.50", true);
    ui.size = (420.0, 300.0);
    ui.layout();
    ui.set_invalid(invalid, true);
    // A pre-edit (dead key or IME composition) is drawn underlined at the caret; it stays
    // after focus leaves, as Windows keeps the composition string.
    ui.focus(Some(preedit), false);
    ui.key(Key::End, Mods::default(), &mut NoClip);
    ui.set_preedit("ña");
    // A long text keeps its caret in view.
    ui.focus(Some(long), false);
    ui.key(Key::End, Mods::default(), &mut NoClip);
    // Focused last: a mouse click, then Ctrl+Shift+Right selects a word.
    let r = ui.nodes[selected].rect;
    ui.mouse_down(r.x + 11.0, r.y + 10.0, false, false);
    ui.mouse_up(r.x + 11.0, r.y + 10.0);
    ui.key(Key::Right, Mods::CTRL_SHIFT, &mut NoClip);
    ui
}

#[test]
fn field_states_1x_and_2x() {
    let mut ui = field_states();
    let (_, pm) = render_offscreen(&mut ui, 420, 300, 1.0);
    check("fields_1x", &pm);
    let (_, pm) = render_offscreen(&mut ui, 840, 600, 2.0);
    check("fields_2x", &pm);
}

#[test]
fn text_sizes_and_alignment() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(16.0).gap(6.0));
    for (font, size) in [(f.sans, 11.0), (f.sans, 13.5), (f.sans_med, 16.0), (f.sans_semi, 20.0), (f.serif, 28.0), (f.tab_bold, 22.0)] {
        ui.text(col, Label::new("Añadir línea — 1.234,56 € · ½ · ¿Qué? «sí»", font, size, screen::INK), Style::new());
    }
    for a in [Align::Start, Align::Center, Align::End] {
        ui.text(col, Label::new("Aligned", f.sans, 13.0, screen::BODY).align(a), Style::new().w(Len::Fill(1.0)).h(Len::Px(22.0)).fill(screen::CHIP));
    }
    let (_, pm) = render_offscreen(&mut ui, 520, 330, 1.0);
    check("text", &pm);
}

#[test]
fn chart_and_canvas_shapes_at_2x() {
    let th = screen::theme();
    let data = screen::chart_data();
    let mut pm = tiny_skia::Pixmap::new(784, 640).unwrap();
    {
        let mut c = SkiaCanvas::new(pm.as_mut(), Transform::scale(2.0, 2.0), false);
        c.clear(Color::WHITE);
        chart::draw(&mut c, Rect::new(0.0, 0.0, 392.0, 210.0), &data, &th);
        // Shapes, a clip and a rotated label below the chart.
        c.fill_round_rect(Rect::new(10.0, 220.0, 80.0, 30.0), 8.0, screen::ACCENT);
        c.stroke_round_rect(Rect::new(100.5, 220.5, 80.0, 30.0), 8.0, screen::INK, 1.0);
        c.save();
        c.clip_rect(Rect::new(190.0, 220.0, 40.0, 30.0));
        c.fill_round_rect(Rect::new(190.0, 220.0, 80.0, 30.0), 15.0, screen::BAR);
        c.restore();
        c.line(240.0, 220.0, 300.0, 250.0, screen::MUTED, 1.5);
        c.save();
        c.concat(&Transform::translate(330.0, 240.0).then(&Transform::rotate(-0.4)));
        let run = shape(th.font, 12.0, "rotated");
        c.draw_text(&run, 0.0, 0.0, screen::INK);
        c.restore();
        c.draw_image(&screen::thumb(), Rect::new(10.0, 260.0, 120.0, 52.0));
    }
    check("chart_shapes_2x", &pm);
}

#[test]
fn dialog_over_the_screen() {
    let (mut ui, ids, _) = screen::build(24);
    ui.size = (1366.0, 768.0);
    ui.layout();
    ui.open(ids.dialog);
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("screen_dialog", &pm);
}

#[test]
fn choice_popup_open_with_keyboard_focus() {
    let (mut ui, ids, _) = screen::build(24);
    ui.size = (1366.0, 768.0);
    ui.layout();
    while ui.focused != Some(ids.tax) {
        ui.key(Key::Tab, Mods::default(), &mut NoClip);
    }
    ui.key(Key::Down, Mods::default(), &mut NoClip);
    ui.key(Key::Space, Mods::default(), &mut NoClip);
    ui.key(Key::Down, Mods::default(), &mut NoClip);
    // Only the form's corner: the popup and what is around it.
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let crop = tiny_skia::Pixmap::from_vec(
        full.data().chunks(1366 * 4).skip(60).take(240).flat_map(|row| row[880 * 4..1366 * 4].to_vec()).collect(),
        tiny_skia::IntSize::from_wh(486, 240).unwrap(),
    )
    .unwrap();
    check("choice_popup", &crop);
}

#[test]
fn dark_screen_dialog_and_popup() {
    let (mut ui, ids, _) = screen::build_with(24, &screen::DARK);
    assert!(ui.theme.is_dark());
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("dark_screen_1366x768", &pm);
    ui.size = (1366.0, 768.0);
    ui.layout();
    ui.open(ids.dialog);
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("dark_screen_dialog", &pm);
    ui.close(ids.dialog);
    while ui.focused != Some(ids.tax) {
        ui.key(Key::Tab, Mods::default(), &mut NoClip);
    }
    ui.key(Key::Space, Mods::default(), &mut NoClip);
    ui.key(Key::Down, Mods::default(), &mut NoClip);
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let crop = tiny_skia::Pixmap::from_vec(
        full.data().chunks(1366 * 4).skip(60).take(240).flat_map(|row| row[880 * 4..1366 * 4].to_vec()).collect(),
        tiny_skia::IntSize::from_wh(486, 240).unwrap(),
    )
    .unwrap();
    check("dark_choice_popup", &crop);
}

/// Repaints only the damaged regions into `pm`, as the window does.
fn repaint_damage(ui: &mut Ui, pm: &mut tiny_skia::Pixmap) -> usize {
    hyperpane::skia::repaint_damage(ui, pm, 1.0).0
}

/// Pixels of the partly repainted `pm` that differ from the full repaint `full` by more
/// than `most` levels; when there are any, both pictures go to `target/golden/<name>.partial.*`.
fn leftovers(name: &str, pm: &tiny_skia::Pixmap, full: &tiny_skia::Pixmap, most: u8) -> usize {
    let bad = pm.data().chunks(4).zip(full.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > most)).count();
    if bad > 0 {
        write_png(&root().join(format!("target/golden/{name}.partial.actual.png")), pm.width(), pm.height(), pm.data());
        write_png(&root().join(format!("target/golden/{name}.partial.full.png")), full.width(), full.height(), full.data());
    }
    bad
}

/// After every step, the partly repainted picture must equal a full repaint: anything drawn
/// outside a node's damaged rectangle (focus rings, shadows) would be left behind on screen.
/// A pixel left behind differs from a full repaint by far more than `LEFTOVER` (a focus ring
/// or a scrollbar thumb on the background: 100+ levels). Smaller differences are rasterising:
/// a partial repaint draws into a scratch buffer with an offset transform, a full one with the
/// identity, and tiny-skia anti-aliases a few rounded-corner pixels by up to ~13 levels
/// differently.
#[test]
fn partial_repaints_match_full_repaints() {
    // Once with every large frame on the calling thread alone (the bands drawn in turn, a
    // full repaint in place), once as the thread policy decides: on every core here.
    for slice in [Some(1.0e6), None] {
        hyperpane::skia::set_thread_slice_ms(slice);
        partial_repaints_match_full_repaints_once();
    }
    hyperpane::skia::set_thread_slice_ms(None);
}

fn partial_repaints_match_full_repaints_once() {
    let (mut ui, ids, mut data) = screen::build(24);
    ui.size = (1366.0, 768.0);
    let (_, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    let mut clip = NoClip;
    type Step = Box<dyn Fn(&mut Ui, &screen::Ids, &mut Vec<screen::Line>, &mut NoClip)>;
    let steps: Vec<(&str, Step)> = vec![
        ("tab to a field", Box::new(|ui, _, _, c| { ui.key(Key::Tab, Mods::NONE, c); })),
        ("tab on", Box::new(|ui, _, _, c| { for _ in 0..3 { ui.key(Key::Tab, Mods::NONE, c); } })),
        ("tab to a button", Box::new(|ui, ids, _, c| { while ui.focused != Some(ids.cancel) { ui.key(Key::Tab, Mods::NONE, c); } })),
        ("tab off the button", Box::new(|ui, _, _, c| { ui.key(Key::Tab, Mods::NONE, c); })),
        ("open the dialog", Box::new(|ui, ids, _, _| ui.open(ids.dialog))),
        ("close the dialog", Box::new(|ui, ids, _, _| ui.close(ids.dialog))),
        ("open the choice", Box::new(|ui, ids, _, c| { ui.focus(Some(ids.tax), true); ui.key(Key::Space, Mods::NONE, c); })),
        ("move in the popup", Box::new(|ui, _, _, c| { ui.key(Key::Down, Mods::NONE, c); })),
        ("pick", Box::new(|ui, ids, data, c| { for e in ui.key(Key::Enter, Mods::NONE, c) { screen::handle(ui, ids, data, e); } })),
        ("type", Box::new(|ui, ids, data, _| { ui.focus(Some(ids.qty), false); for e in ui.insert_text("5") { screen::handle(ui, ids, data, e); } })),
        ("scroll", Box::new(|ui, ids, _, _| { let r = ui.nodes[ids.list].rect; ui.wheel(r.x + 20.0, r.y + 20.0, -2.0); })),
    ];
    for (name, step) in steps {
        step(&mut ui, &ids, &mut data, &mut clip);
        repaint_damage(&mut ui, &mut pm);
        let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
        let bad = pm.data().chunks(4).zip(full.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).count();
        if bad > 0 {
            write_png(&root().join("target/golden/partial.actual.png"), 1366, 768, pm.data());
            write_png(&root().join("target/golden/partial.full.png"), 1366, 768, full.data());
        }
        assert_eq!(bad, 0, "after '{name}', {bad} pixels differ from a full repaint (target/golden/partial.*.png)");
    }
}

/// A ring is drawn outside its control, where a neighbour that repaints clears the background.
#[test]
fn a_neighbour_that_repaints_leaves_focus_rings_whole() {
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let page = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(20.0).gap(24.0));
    let button = |ui: &mut Ui, parent| ui.button(parent, screen::button("OK", f.sans, 13.0, screen::INK, screen::CHIP), Style::new().size(80.0, 30.0));
    let row = ui.row(page, Style::new().gap(8.0));
    let (a, b) = (button(&mut ui, row), button(&mut ui, row));
    // Each in a box of its own, so the ring also leaves the box.
    let row = ui.row(page, Style::new().gap(8.0));
    let boxes = [0; 2].map(|_| ui.column(row, Style::new()));
    let (c, d) = (button(&mut ui, boxes[0]), button(&mut ui, boxes[1]));
    let row = ui.row(page, Style::new().gap(8.0));
    let dot = ui.swatch(row, Swatch::new(screen::INK, 1, true), Style::new().size(24.0, 24.0));
    let e = button(&mut ui, row);
    ui.size = (260.0, 200.0);
    let mut wiped = Vec::new();
    for (name, ring, beside) in [("same row", b, a), ("same row, back", a, b), ("other box", c, d), ("other box, back", d, c), ("swatch", dot, e)] {
        ui.focus(Some(ring), true);
        let (_, mut pm) = render_offscreen(&mut ui, 260, 200, 1.0);
        ui.layout();
        ui.take_damage();
        let r = ui.nodes[beside].rect;
        for (step, x, y) in [("over", r.x + 4.0, r.y + 4.0), ("away", 1.0, 1.0)] {
            ui.mouse_move(x, y);
            assert!(repaint_damage(&mut ui, &mut pm) > 0, "{name}: the neighbour repaints with the pointer {step}");
            let (_, full) = render_offscreen(&mut ui, 260, 200, 1.0);
            let bad = leftovers("focus_ring", &pm, &full, LEFTOVER_RINGS);
            if bad > 0 {
                wiped.push(format!("{name}, pointer {step}: {bad} pixels"));
            }
        }
    }
    assert!(wiped.is_empty(), "rings are not whole (the last one: target/golden/focus_ring.partial.*.png): {wiped:#?}");
}

#[test]
fn settings_light_and_dark() {
    for (name, dark) in [("settings_light", false), ("settings_dark", true)] {
        let st = settings::State { dark, ..Default::default() };
        let (mut ui, ids) = settings::build(&st);
        ui.size = (900.0, 760.0);
        ui.layout();
        // Keyboard focus on the third swatch, so the ring shows; one toggle hovered.
        ui.focus(Some(ids.swatches[2]), true);
        let t = ui.nodes[ids.notify_desktop].rect;
        ui.mouse_move(t.x + 4.0, t.y + 4.0);
        let (_, pm) = render_offscreen(&mut ui, 900, 760, 1.0);
        check(name, &pm);
    }
}

#[test]
fn dashboard_light_and_dark_after_live_ticks() {
    for (name, pal) in [("dashboard_light", &screen::LIGHT), ("dashboard_dark", &screen::DARK)] {
        let (mut ui, ids, data) = dashboard::build(pal);
        for _ in 0..45 {
            dashboard::tick(&mut ui, &ids, &data);
        }
        let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
        check(name, &pm);
    }
}

#[test]
fn dashboard_ticks_repaint_only_numbers_and_charts_and_match_a_full_repaint() {
    let (mut ui, ids, data) = dashboard::build(&screen::LIGHT);
    ui.size = (1366.0, 768.0);
    let (_, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    for _ in 0..5 {
        dashboard::tick(&mut ui, &ids, &data);
        repaint_damage(&mut ui, &mut pm);
    }
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let bad = pm.data().chunks(4).zip(full.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).count();
    assert_eq!(bad, 0, "partial repaints left {bad} pixels behind");
    dashboard::tick(&mut ui, &ids, &data);
    ui.layout();
    let area: f32 = ui.take_damage().iter().map(Rect::area).sum();
    let share = area / (1366.0 * 768.0);
    assert!(share > 0.2 && share < 0.75, "a tick repaints the charts and numbers, not the window: {:.0} %", share * 100.0);
}

#[path = "../examples/common/ledger.rs"]
mod ledger;

#[test]
fn ledger_light_and_dark_with_a_selection() {
    for (name, pal) in [("ledger_light", &screen::LIGHT), ("ledger_dark", &screen::DARK)] {
        let (mut ui, ids, data) = ledger::build(100_000, pal);
        ui.size = (1366.0, 768.0);
        ui.layout();
        ui.focus(Some(ids.list), true);
        for _ in 0..4 {
            for e in ui.key(Key::Down, Mods::NONE, &mut NoClip) {
                ledger::handle(&mut ui, &ids, &data, e);
            }
        }
        let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
        check(name, &pm);
    }
}

#[test]
fn ledger_scrolling_matches_a_full_repaint() {
    let (mut ui, ids, data) = ledger::build(100_000, &screen::LIGHT);
    ui.size = (1366.0, 768.0);
    let (_, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    let r = ui.nodes[ids.list].rect;
    ui.focus(Some(ids.list), true);
    for step in 0..12 {
        match step % 3 {
            0 => {
                ui.wheel(r.x + 50.0, r.y + 50.0, -1.0);
            }
            1 => {
                for e in ui.key(Key::PageDown, Mods::NONE, &mut NoClip) {
                    ledger::handle(&mut ui, &ids, &data, e);
                }
            }
            _ => {
                for e in ui.key(Key::Down, Mods::NONE, &mut NoClip) {
                    ledger::handle(&mut ui, &ids, &data, e);
                }
            }
        }
        repaint_damage(&mut ui, &mut pm);
        let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
        let bad = pm.data().chunks(4).zip(full.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).count();
        assert_eq!(bad, 0, "step {step}: {bad} pixels left behind");
    }
}

#[path = "../examples/common/monitor.rs"]
mod monitor;

#[test]
fn patient_monitor_in_alarm_and_its_sweep_matches_a_full_repaint() {
    let (mut ui, ids, data) = monitor::build();
    ui.size = (1366.0, 768.0);
    let (_, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    // About 12 s of sweep: the heart rate climbs past 120 and the alarm shows.
    for i in 0..700 {
        monitor::tick(&mut ui, &ids, &data);
        if i % 97 == 0 || i > 680 {
            repaint_damage(&mut ui, &mut pm);
        } else {
            ui.layout();
            let d = ui.take_damage();
            for r in d {
                ui.damage_rect(r);
            }
        }
    }
    repaint_damage(&mut ui, &mut pm);
    assert!(data.borrow().hr > 120.0, "in alarm: {}", data.borrow().hr);
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let bad = leftovers("monitor", &pm, &full, LEFTOVER);
    assert_eq!(bad, 0, "the sweep left {bad} pixels behind (target/golden/monitor.partial.*.png)");
    check("monitor", &full);
}

#[path = "../examples/common/mail.rs"]
mod mail;

#[test]
fn mail_reading_pane_and_reply_light_and_dark() {
    for (name, pal) in [("mail_light", &screen::LIGHT), ("mail_dark", &screen::DARK)] {
        let (mut ui, _) = mail::build(pal);
        ui.size = (1366.0, 768.0);
        ui.layout();
        let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
        check(name, &pm);
    }
    // The reply dialog with a multi-line body: three typed lines, the last one wrapping,
    // and a selection across two of them.
    let (mut ui, ids) = mail::build(&screen::LIGHT);
    ui.size = (1366.0, 768.0);
    ui.layout();
    mail::handle(&mut ui, &ids, hyperpane::widgets::UiEvent::Clicked(ids.reply));
    ui.layout();
    ui.insert_text("Thanks Laura,");
    ui.key(Key::Enter, Mods::NONE, &mut NoClip);
    ui.key(Key::Enter, Mods::NONE, &mut NoClip);
    ui.insert_text("Thursday is fine. Pedro will be on site from 7:30 to sign for the pallets, and the driveway will be clear. Grouting on Friday works too if the adhesive has cured.");
    ui.key(Key::Up, Mods::SHIFT, &mut NoClip);
    ui.layout();
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("mail_reply", &pm);
}

#[test]
fn wrapped_text_reflows_when_its_pane_narrows() {
    let (mut ui, ids) = mail::build(&screen::LIGHT);
    ui.size = (1366.0, 768.0);
    ui.layout();
    let wide = ui.nodes[ids.body].rect;
    ui.size = (1000.0, 768.0);
    ui.layout();
    let narrow = ui.nodes[ids.body].rect;
    assert!(narrow.w < wide.w && narrow.h > wide.h, "narrower and taller: {wide:?} -> {narrow:?}");
    let (_, mut pm) = render_offscreen(&mut ui, 1000, 768, 1.0);
    ui.layout();
    ui.take_damage();
    // Scrolling the reading pane repaints correctly.
    let r = ui.nodes[ids.body].rect;
    ui.wheel(r.x + 20.0, r.y + 20.0, -2.0);
    repaint_damage(&mut ui, &mut pm);
    let (_, full) = render_offscreen(&mut ui, 1000, 768, 1.0);
    let bad = pm.data().chunks(4).zip(full.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).count();
    assert_eq!(bad, 0);
}

#[path = "../examples/common/motion.rs"]
mod motion;

#[test]
fn motion_lab_after_two_seconds_and_frames_repaint_cleanly() {
    let (mut ui, ids, state) = motion::build();
    ui.size = (1366.0, 768.0);
    let (_, mut pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    for _ in 0..120 {
        motion::frame(&mut ui, &ids, &state, 1.0 / 60.0);
        repaint_damage(&mut ui, &mut pm);
    }
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let bad = leftovers("motion", &pm, &full, LEFTOVER);
    assert_eq!(bad, 0, "{bad} pixels left behind after 120 frames (target/golden/motion.partial.*.png)");
    check("motion", &full);
}

/// Noto subsets (SIL OFL 1.1, `tests/fonts/noto/`, cut to the characters this file draws) as the
/// app's fallbacks, tried before the system's: the picture then needs no font the machine may
/// lack or have in another version, so it holds byte for byte on CI's runner as here. Only
/// `font_fallback_draws_every_script` draws characters Figtree lacks, so registering them in
/// any order leaves the other pictures as they are.
fn noto_fallbacks() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        for bytes in [
            &include_bytes!("fonts/noto/NotoSans-Regular.subset.ttf")[..],
            &include_bytes!("fonts/noto/NotoSansSymbols2-Regular.subset.ttf")[..],
            &include_bytes!("fonts/noto/NotoSansMath-Regular.subset.ttf")[..],
            &include_bytes!("fonts/noto/NotoSansSC-Regular.subset.ttf")[..],
            &include_bytes!("fonts/noto/NotoSansKR-Regular.subset.ttf")[..],
        ] {
            hyperpane::text::add_fallback(hyperpane::text::register_font(bytes).expect("a Noto subset"));
        }
    });
}

#[test]
fn font_fallback_draws_every_script() {
    noto_fallbacks();
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).pad_all(16.0).gap(8.0));
    for line in ["Japanese  東京の工事現場 · 見積書", "Chinese  厨房瓷砖 · 发票", "Korean  주방 타일 · 견적서", "Greek  Ωμέγα · Αθήνα", "Cyrillic  Москва · счёт", "Hindi  नमस्ते · चालान", "Symbols  ⚠ ✓ ★ → ← ↑ ↓ ☎ ✉ ⌘ ∑ ≈ ≠ ∞"] {
        ui.text(col, Label::new(line, f.sans, 16.0, screen::INK), Style::new());
    }
    // An IME pre-edit in Japanese, the case the first field picture could not show.
    let fld = ui.field(col, Field::new("Obra en ", f.sans, 16.0, screen::INK), Style::new().w(Len::Px(360.0)).h(Len::Px(36.0)).pad(10.0, 0.0, 10.0, 0.0).radius(7.0).border(1.0, screen::LINE));
    ui.size = (560.0, 340.0);
    ui.layout();
    ui.focus(Some(fld), false);
    ui.key(Key::End, Mods::NONE, &mut NoClip);
    ui.set_preedit("とうきょう");
    let (_, pm) = render_offscreen(&mut ui, 560, 340, 1.0);
    check("fallback", &pm);
}

#[test]
fn labels_too_long_for_their_box_end_with_an_ellipsis() {
    use hyperpane::widgets::Ellipsis;
    let f = screen::fonts();
    let mut ui = Ui::new(screen::theme());
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad_all(12.0).gap(6.0).fill(Color::WHITE));
    let cell = Style::new().w(Len::Px(170.0)).h(Len::Px(22.0)).pad(6.0, 0.0, 6.0, 0.0).border(1.0, screen::LINE);
    for t in ["Northwind Renovations Ltd.", "Humongous Insurance Company", "Fourth Coffee Fitouts and Interiors", "Fits in the box"] {
        ui.text(col, Label::new(t, f.sans, 14.0, screen::INK), cell.clone());
    }
    ui.text(col, Label::new("Right-aligned and far too long", f.sans, 14.0, screen::INK).align(Align::End), cell.clone());
    ui.text(col, Label::new(r"D:\Facturas\2026\Northwind\F-0142.pdf", f.sans, 14.0, screen::INK).ellipsis(Ellipsis::Middle), cell.clone());
    ui.text(col, Label::new("Cut at the edge, as before", f.sans, 14.0, screen::INK).ellipsis(Ellipsis::None), cell);
    let (_, pm) = render_offscreen(&mut ui, 400, 440, 2.0);
    check("ellipsis_2x", &pm);
}

/// Text as the screen draws it with ClearType on (sub-pixel, RGB stripes) and light hinting,
/// next to grayscale; the picture tests otherwise keep the fixed default (grayscale), so they
/// are the same on every machine whatever its settings.
#[test]
fn subpixel_text_has_coloured_edges_and_a_change_draws_new_glyphs() {
    use hyperpane::skia::{glyph_cache_len, set_text_rendering, Subpixel, TextRendering};
    let f = screen::fonts();
    let build = || {
        let mut ui = Ui::new(screen::theme());
        let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad_all(10.0).gap(4.0).fill(Color::WHITE));
        for (t, size) in [("Northwind Renovations Ltd. 17,028.18", 12.0), ("Northwind Renovations Ltd. 17,028.18", 14.0), ("Añadir línea — ¿Qué? «sí»", 17.0)] {
            ui.text(col, Label::new(t, f.sans, size, screen::INK), Style::new());
        }
        ui.text(col, Label::new("Light on dark: Tile adhesive C2TE", f.sans, 14.0, Color::WHITE), Style::new().fill(screen::BAR).pad(6.0, 3.0, 6.0, 3.0));
        ui
    };
    let _ = render_offscreen(&mut build(), 330, 110, 1.0);
    assert!(glyph_cache_len() > 0);
    // The glyph cache is shared by every rasterising thread and keyed by the settings, so
    // glyphs drawn the old way are never reused; a change drops them (its count cannot be
    // asserted here: other tests draw on their threads meanwhile).
    set_text_rendering(TextRendering { subpixel: Subpixel::Rgb, ..TextRendering::default() });
    let mut ui = build();
    let (_, pm) = render_offscreen(&mut ui, 330, 110, 1.0);
    // Sub-pixel coverage: some text pixels are coloured (red and blue differ).
    let fringe = pm.data().chunks(4).filter(|p| p[0].abs_diff(p[2]) > 40).count();
    assert!(fringe > 100, "coloured edges: {fringe}");
    set_text_rendering(TextRendering::default());
    check("text_subpixel", &pm);
}

#[path = "../examples/common/car.rs"]
mod car;

/// The car dashboard 15 s into its scripted drive (cruising, the right indicator lit),
/// in Comfort and then in Sport; two seconds of frames repainted from damage only must
/// equal a full repaint.
#[test]
fn car_dashboard_while_cruising_in_comfort_and_sport() {
    let (mut ui, ids, state) = car::build();
    for _ in 0..900 {
        car::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    }
    assert!(state.borrow().signal_lit(), "15 s in, the right indicator is lit");
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("car_comfort", &pm);

    // Sport: the accent turns red, the gear shows S and its number, the needles move faster.
    let sport = ids.modes[2];
    assert!(car::handle_click(&mut ui, &ids, &state, sport));
    car::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    assert!(ui.nodes[ids.gear].text().starts_with('S'), "{}", ui.nodes[ids.gear].text());
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("car_sport", &pm);

    // Partial repaints over 2 s of driving match a full repaint.
    ui.size = (1366.0, 768.0);
    let (_, mut part) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    for _ in 0..120 {
        car::frame(&mut ui, &ids, &state, 1.0 / 60.0);
        repaint_damage(&mut ui, &mut part);
    }
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let bad: Vec<(usize, usize)> = part.data().chunks(4).zip(full.data().chunks(4)).enumerate().filter(|(_, (a, b))| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).map(|(i, _)| (i % 1366, i / 1366)).collect();
    assert!(bad.is_empty(), "partial repaints left {} pixels behind, first at {:?}", bad.len(), bad.first());
}

/// A picture drawn through `Canvas::draw_cached` looks like the same picture drawn directly,
/// at a fractional position and scale, clipped to a repaint region; a new key draws again.
#[test]
fn cached_pictures_match_direct_drawing_and_follow_their_key() {
    use hyperpane::canvas::{Fill, Path};
    use hyperpane::skia::{clear_layer_cache, layer_cache_size};
    use std::cell::Cell;
    use std::rc::Rc;
    let f = screen::fonts();
    let draws = Rc::new(Cell::new(0));
    let picture = move |c: &mut dyn Canvas, r: Rect, hue: u32| {
        c.fill_path_with(&Path::round_rect(r, 18.0), &Fill::Radial { center: (r.x + r.w / 2.0, r.y + r.h / 2.0), radius: r.w / 2.0, stops: vec![(0.0, Color::hex(hue)), (1.0, Color::hex(0x05070B))] });
        c.draw_text(&shape(f.sans_med, 15.0, "Cached face 120 km/h"), r.x + 14.0, r.y + 30.0, Color::WHITE);
    };
    let scene = |cached: bool, key: u64, hue: u32| {
        let d = draws.clone();
        let mut ui = Ui::new(screen::theme());
        ui.custom(ui.root, Rc::new(move |c: &mut dyn Canvas, r: Rect| {
            let r = Rect::new(r.x + 10.3, r.y + 7.6, 220.0, 120.0);
            if cached {
                c.draw_cached(key, r, &|c, r| { d.set(d.get() + 1); picture(c, r, hue) });
            } else {
                picture(c, r, hue);
            }
        }), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
        ui
    };
    clear_layer_cache();
    let (_, direct) = render_offscreen(&mut scene(false, 0, 0x2F5BD3), 375, 210, 1.5);
    let mut ui = scene(true, 7, 0x2F5BD3);
    let (_, cached) = render_offscreen(&mut ui, 375, 210, 1.5);
    let bad = direct.data().chunks(4).zip(cached.data().chunks(4)).filter(|(a, b)| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > 3)).count();
    assert!(bad < 40, "cached and direct differ in {bad} pixels");
    // Drawn again from the cache: the picture function did not run.
    let before = draws.get();
    let _ = render_offscreen(&mut ui, 375, 210, 1.5);
    assert_eq!(draws.get(), before, "the second frame copies the cached picture");
    let (n, bytes) = layer_cache_size();
    assert_eq!(n, 1);
    assert!(bytes > 0);
    // A new key draws again.
    let _ = render_offscreen(&mut scene(true, 8, 0xFF5A6E), 375, 210, 1.5);
    assert_eq!(draws.get(), before + 1);
}

/// Two nodes may use the same cache key: each keeps its own picture (keys are scoped by
/// the paint node), and a removed node's pictures go with it.
#[test]
fn cached_pictures_are_per_node_and_go_with_the_node() {
    use hyperpane::skia::{clear_layer_cache, layer_cache_size};
    use std::rc::Rc;
    clear_layer_cache();
    let mut ui = Ui::new(screen::theme());
    let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
    let mut ids = Vec::new();
    for hue in [0x2F5BD3u32, 0xFF5A6E] {
        ids.push(ui.custom(row, Rc::new(move |c: &mut dyn Canvas, r: Rect| c.draw_cached(7, r, &|c, r| c.fill_rect(r, Color::hex(hue)))), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0))));
    }
    let (_, pm) = render_offscreen(&mut ui, 200, 100, 1.0);
    let px = |x: u32, y: u32| {
        let i = ((y * 200 + x) * 4) as usize;
        (pm.data()[i], pm.data()[i + 1], pm.data()[i + 2])
    };
    assert_eq!(px(50, 50), (0x2F, 0x5B, 0xD3), "the first node's own picture");
    assert_eq!(px(150, 50), (0xFF, 0x5A, 0x6E), "the second node's, not the first's");
    assert_eq!(layer_cache_size().0, 2);
    ui.remove(ids[0]);
    assert_eq!(layer_cache_size().0, 1, "a removed node's pictures go with it");
}

#[path = "../examples/common/trading.rs"]
mod trading;

/// The trading terminal 6 s into its simulated market (flashes fading on changed prices),
/// then with another symbol charted after a click; 2 s of partial repaints equal a full one.
#[test]
fn trading_terminal_after_six_seconds_and_a_click() {
    let (mut ui, ids, state) = trading::build();
    for _ in 0..360 {
        trading::frame(&mut ui, &ids, &state, 1.0 / 60.0);
    }
    assert!(state.borrow().updates > 2000, "about 400 updates a second: {}", state.borrow().updates);
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    check("trading", &pm);

    let row = ids.rows[5].row;
    assert!(trading::handle_click(&mut ui, &ids, &state, row));
    assert_eq!(state.borrow().sel, 5);
    assert_eq!(ui.nodes[ids.chart_title].text(), state.borrow().selected().name);

    ui.size = (1366.0, 768.0);
    let (_, mut part) = render_offscreen(&mut ui, 1366, 768, 1.0);
    ui.layout();
    ui.take_damage();
    for _ in 0..120 {
        trading::frame(&mut ui, &ids, &state, 1.0 / 60.0);
        repaint_damage(&mut ui, &mut part);
    }
    let (_, full) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let bad: Vec<(usize, usize)> = part.data().chunks(4).zip(full.data().chunks(4)).enumerate().filter(|(_, (a, b))| a.iter().zip(b.iter()).any(|(x, y)| x.abs_diff(*y) > LEFTOVER)).map(|(i, _)| (i % 1366, i / 1366)).collect();
    assert!(bad.is_empty(), "partial repaints left {} pixels behind, first at {:?}", bad.len(), bad.first());
}

/// Windows' high contrast black theme: the page in the system's colours, every control
/// outlined, and the focus ring shown after a mouse click too.
#[test]
fn settings_in_high_contrast() {
    let st = settings::State { contrast: Some(hyperpane::SystemColors::high_contrast_black()), ..Default::default() };
    let (mut ui, ids) = settings::build(&st);
    ui.set_high_contrast(true);
    ui.size = (900.0, 760.0);
    ui.layout();
    ui.focus(Some(ids.name), false); // from the mouse: no ring normally, a ring here
    assert_eq!(ui.theme.bg, Color::hex(0x000000));
    let (_, pm) = render_offscreen(&mut ui, 900, 760, 1.0);
    check("settings_high_contrast", &pm);
}

/// Windows' "Make text bigger" at 150 %: text is shaped bigger and the page's Auto rows,
/// fields and buttons grow with it instead of clipping it.
#[test]
fn settings_with_text_at_150_percent_grows_instead_of_clipping() {
    let (mut ui, ids) = settings::build(&settings::State::default());
    ui.size = (900.0, 760.0);
    ui.layout();
    let (before_field, before_reset) = (ui.nodes[ids.name].rect.h, ui.nodes[ids.reset].rect.h);
    hyperpane::text::set_text_scale(1.5);
    ui.text_scale_changed();
    ui.layout();
    let (field, reset) = (ui.nodes[ids.name].rect.h, ui.nodes[ids.reset].rect.h);
    assert!(field > before_field * 1.25 && reset > before_reset * 1.25, "grew: field {before_field} -> {field}, button {before_reset} -> {reset}");
    let label = ui.nodes[ids.name].children.first().copied();
    let _ = label;
    let (_, pm) = render_offscreen(&mut ui, 900, 760, 1.0);
    hyperpane::text::set_text_scale(1.0);
    check("settings_text_150", &pm);
}

/// High contrast: text on the selection colour takes the system's highlight text (white on
/// cyan would be about 1.5:1); clickable rows are outlined only while hovered; a drop-down
/// too narrow for its text ends it with "…".
#[test]
fn high_contrast_selection_ink_row_outlines_and_choice_ellipsis() {
    use hyperpane::widgets::{Choice, Key, Mods};
    let c = hyperpane::SystemColors::high_contrast_black();
    let f = screen::fonts();
    let mut ui = Ui::new(hyperpane::Theme::system_contrast(&c, f.sans));
    ui.set_high_contrast(true);
    ui.set_selection_ink(Some(c.highlight_text));
    let col = ui.column(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).pad_all(10.0).gap(8.0).fill(c.window));
    let field = ui.field(col, Field::new("Northwind", f.sans, 16.0, c.window_text), Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)).pad(6.0, 0.0, 6.0, 0.0));
    let row = ui.row(col, Style::new().w(Len::Px(200.0)).h(Len::Px(26.0)).pad(6.0, 0.0, 6.0, 0.0).clickable().fill(c.highlight));
    ui.text(row, Label::new("Selected row", f.sans, 14.0, c.window_text), Style::new());
    let plain = ui.row(col, Style::new().w(Len::Px(200.0)).h(Len::Px(26.0)).pad(6.0, 0.0, 6.0, 0.0).clickable());
    ui.text(plain, Label::new("Another row", f.sans, 14.0, c.window_text), Style::new());
    let choice = ui.choice(col, Choice::new(&["Fourth Coffee Fitouts and Interiors"], 0, f.sans, 14.0, c.window_text), Style::new().w(Len::Px(150.0)).h(Len::Px(30.0)).pad(8.0, 0.0, 8.0, 0.0));
    let _ = choice;
    ui.size = (260.0, 160.0);
    ui.layout();
    ui.focus(Some(field), true);
    ui.key(Key::A, Mods::CTRL, &mut NoClip);
    let (_, pm) = render_offscreen(&mut ui, 260, 160, 1.0);
    let px = |x: u32, y: u32| { let p = pm.pixel(x, y).unwrap(); (p.red(), p.green(), p.blue()) };
    // Inside the selected text: dark ink pixels on cyan, no white ones.
    let fr = ui.nodes[field].rect;
    let ink_dark = (fr.x as u32 + 8..fr.x as u32 + 60).any(|x| (fr.y as u32 + 8..fr.bottom() as u32 - 8).any(|y| px(x, y).0 < 60 && px(x, y).2 < 60));
    assert!(ink_dark, "selected text in highlight-text ink");
    // The plain clickable row has no outline (its left edge is the window colour).
    let pr = ui.nodes[plain].rect;
    assert_eq!(px(pr.x as u32, (pr.y + pr.h / 2.0) as u32), (0, 0, 0), "no outline on a row that is not hovered");
    check("high_contrast_selection", &pm);
}

/// The motion lab's easing balls stay inside their panel through a whole cycle, overshoots
/// included (out back and out elastic used to leave the track and land on the labels), and
/// a picture at out back's peak keeps it so.
#[test]
fn easing_balls_stay_in_their_panel_and_out_back_at_its_peak() {
    use hyperpane::anim::Ease;
    let (mut ui, ids, state) = motion::build();
    ui.size = (1366.0, 768.0);
    ui.layout();
    let panel = ui.nodes[ids.panels[0]].rect;
    let mut peak = (0.0f64, f32::MIN);
    for i in 0..=192 {
        let t = i as f64 / 60.0;
        for e in Ease::ALL {
            let (x, _, _) = motion::easing_x(panel, e, t);
            assert!(x - 7.0 >= panel.x + 96.0 - 0.01 && x + 7.0 <= panel.right() + 0.01, "{} at t {t:.2}: ball at {x} outside {:?}", e.name(), panel);
            if e == Ease::OutBack && x > peak.1 {
                peak = (t, x);
            }
        }
    }
    // Draw the lab at out back's peak.
    let dt = peak.0 - state.borrow().t;
    state.borrow_mut().step(dt);
    for &p in &ids.panels {
        ui.mark_dirty(p);
    }
    let (_, pm) = render_offscreen(&mut ui, 1366, 768, 1.0);
    let crop = tiny_skia::Pixmap::from_vec(
        pm.data().chunks(1366 * 4).skip(panel.y as usize).take(panel.h as usize).flat_map(|row| row[panel.x as usize * 4..panel.right() as usize * 4].to_vec()).collect(),
        tiny_skia::IntSize::from_wh(panel.w as u32, panel.h as u32).unwrap(),
    )
    .unwrap();
    check("easing_out_back_peak", &crop);
}
