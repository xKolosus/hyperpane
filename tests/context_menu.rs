//! Part 1 context-menu tests: point-anchored edge-flipping placement, right-click events,
//! keyboard triggers (`Menu` and `Shift+F10`), 1-level submenu & arrow navigation, disabled
//! reason tooltips, AccessKit `Menu`/`MenuItem` roles, and `< 16ms` first-frame render timing.

use hyperpane::damage;
use hyperpane::menu::{place_submenu_rect, ContextMenuStyle, MenuEntry, MenuItem};
use hyperpane::skia;
use hyperpane::text::{register_font, Font};
use hyperpane::theme::Theme;
use hyperpane::widgets::{
    place_popup_point, Button, Clipboard, Icon, Id, Key, Label, Len, Mods, Overlay, Style, Ui,
    UiEvent, POPUP_MARGIN,
};
use std::time::Instant;

struct NoClip;
impl Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

fn sans() -> Font {
    static F: std::sync::OnceLock<Font> = std::sync::OnceLock::new();
    *F.get_or_init(|| {
        register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).unwrap()
    })
}

fn sample_ui() -> (Ui, Id, Id) {
    let f = sans();
    let mut ui = Ui::new(Theme::dark(f));
    ui.size = (800.0, 600.0);
    let col = ui.column(
        ui.root,
        Style::new()
            .w(Len::Fill(1.0))
            .h(Len::Fill(1.0))
            .pad_all(24.0)
            .gap(12.0),
    );
    let btn_a = ui.button(
        col,
        Button {
            label: Label::new("Session A", f, 14.0, ui.theme.ink),
            icon: None,
            hover_fill: ui.theme.grid,
            press_fill: ui.theme.selection,
            hover_ink: None,
            focusable: true,
        },
        Style::new().w(Len::Px(140.0)).h(Len::Px(32.0)).radius(6.0),
    );
    let btn_b = ui.button(
        col,
        Button {
            label: Label::new("Session B", f, 14.0, ui.theme.ink),
            icon: None,
            hover_fill: ui.theme.grid,
            press_fill: ui.theme.selection,
            hover_ink: None,
            focusable: true,
        },
        Style::new().w(Len::Px(140.0)).h(Len::Px(32.0)).radius(6.0),
    );
    ui.layout();
    (ui, btn_a, btn_b)
}

fn sample_entries() -> Vec<MenuEntry> {
    vec![
        MenuEntry::Item(MenuItem::new("copy", "Copy message").shortcut("Ctrl+C")),
        MenuEntry::Item(MenuItem::new("copy_id", "Copy ID")),
        MenuEntry::Separator,
        MenuEntry::Item(
            MenuItem::new("pin", "Pin session")
                .disabled("Requires an active workspace"),
        ),
        MenuEntry::Submenu {
            id: "export".into(),
            label: "Export".into(),
            icon: None,
            disabled_reason: None,
            items: vec![
                MenuItem::new("export_md", "Markdown").shortcut("Ctrl+E"),
                MenuItem::new("export_json", "JSON").disabled("Not supported for drafts"),
                MenuItem::new("export_txt", "Plain text"),
            ],
        },
        MenuEntry::Separator,
        MenuEntry::Item(
            MenuItem::new("delete", "Delete")
                .icon(Icon::Close)
                .danger(true),
        ),
    ]
}

#[test]
fn place_popup_point_flips_at_all_edges_and_clamps_tight_windows() {
    // Center: stays at anchor.
    assert_eq!(place_popup_point(300.0, 200.0, 200.0, 150.0, 800.0, 600.0, 4.0), (300.0, 200.0));
    // Right edge: flips left of cursor.
    assert_eq!(place_popup_point(700.0, 200.0, 200.0, 150.0, 800.0, 600.0, 4.0), (500.0, 200.0));
    // Bottom edge: flips above cursor.
    assert_eq!(place_popup_point(300.0, 500.0, 200.0, 150.0, 800.0, 600.0, 4.0), (300.0, 350.0));
    // Bottom-right corner: flips both axes and respects 4px margin.
    assert_eq!(place_popup_point(799.0, 599.0, 200.0, 150.0, 800.0, 600.0, 4.0), (596.0, 446.0));
    // Negative anchor: clamped to margin.
    assert_eq!(place_popup_point(-20.0, -10.0, 200.0, 150.0, 800.0, 600.0, 4.0), (4.0, 4.0));
    // Window smaller than popup: clamped to (0, 0).
    assert_eq!(place_popup_point(100.0, 80.0, 200.0, 150.0, 180.0, 100.0, 4.0), (0.0, 0.0));
    // Tight window with 4px total slack: centered with 2px each side.
    assert_eq!(place_popup_point(50.0, 50.0, 200.0, 150.0, 204.0, 154.0, 4.0), (2.0, 2.0));

    // Submenu placement flips left near right edge.
    let parent = hyperpane::canvas::Rect::new(600.0, 100.0, 180.0, 160.0);
    let item = hyperpane::canvas::Rect::new(605.0, 140.0, 170.0, 30.0);
    let (sx, sy) = place_submenu_rect(parent, item, 160.0, 100.0, 800.0, 600.0, 4.0, 4.0);
    assert_eq!(sx, 444.0, "flips left of parent menu with 4px overlap");
    assert_eq!(sy, 136.0);
}

#[test]
fn right_click_hits_preserves_mods_cancels_drag_and_closes_outside_popup() {
    let (mut ui, btn_a, btn_b) = sample_ui();
    let ra = ui.nodes[btn_a].rect;
    let rb = ui.nodes[btn_b].rect;

    // Right click on btn_a with Shift+Ctrl.
    let mods = Mods { shift: true, ctrl: true, alt: false };
    assert!(ui.right_down(ra.x + 10.0, ra.y + 10.0, mods).is_empty());
    let ev = ui.right_up(ra.x + 12.0, ra.y + 12.0, mods);
    assert_eq!(
        ev,
        vec![UiEvent::ContextMenu {
            target: btn_a,
            x: ra.x + 12.0,
            y: ra.y + 12.0,
            mods,
            from_keyboard: false,
        }]
    );

    // Drag off to another button cancels ContextMenu.
    assert!(ui.right_down(ra.x + 10.0, ra.y + 10.0, Mods::NONE).is_empty());
    assert!(ui.right_up(rb.x + 10.0, rb.y + 10.0, Mods::NONE).is_empty());

    // Open a point-anchored popup; right-clicking outside closes it and does not pass through.
    let popup = ui.overlay(Overlay::popup_at(200.0, 150.0), Style::new().size(120.0, 80.0));
    ui.open(popup);
    ui.layout();
    assert!(ui.is_open(popup));
    let ev = ui.right_down(10.0, 10.0, Mods::NONE);
    assert_eq!(ev, vec![UiEvent::Closed(popup)]);
    assert!(!ui.is_open(popup));
    assert!(ui.right_up(10.0, 10.0, Mods::NONE).is_empty());
}

#[test]
fn menu_key_and_shift_f10_anchor_at_focused_widget_or_root_center() {
    let (mut ui, btn_a, _) = sample_ui();
    let ra = ui.nodes[btn_a].rect;

    // Unfocused: anchored at root center.
    let ev = ui.key(Key::Menu, Mods::NONE, &mut NoClip);
    assert_eq!(
        ev,
        vec![UiEvent::ContextMenu {
            target: ui.root,
            x: 400.0,
            y: 300.0,
            mods: Mods::NONE,
            from_keyboard: true,
        }]
    );

    // Focused: Shift+F10 and Menu anchor at bottom-left of focused widget.
    ui.focus(Some(btn_a), true);
    let ev = ui.key(Key::F(10), Mods::SHIFT, &mut NoClip);
    assert_eq!(
        ev,
        vec![UiEvent::ContextMenu {
            target: btn_a,
            x: ra.x,
            y: ra.bottom(),
            mods: Mods::SHIFT,
            from_keyboard: true,
        }]
    );
    let ev = ui.key(Key::Menu, Mods::NONE, &mut NoClip);
    assert_eq!(
        ev,
        vec![UiEvent::ContextMenu {
            target: btn_a,
            x: ra.x,
            y: ra.bottom(),
            mods: Mods::NONE,
            from_keyboard: true,
        }]
    );

    // Plain F10 and Ctrl+Shift+F10 do NOT emit ContextMenu.
    assert!(ui.key(Key::F(10), Mods::NONE, &mut NoClip).is_empty());
    assert!(ui.key(Key::F(10), Mods::CTRL_SHIFT, &mut NoClip).is_empty());
}

#[test]
fn context_menu_keyboard_nav_submenu_disabled_and_focus_restore() {
    let (mut ui, btn_a, _) = sample_ui();
    ui.focus(Some(btn_a), true);
    let style = ContextMenuStyle::from_theme(&ui.theme);
    let mut handle = ui.open_context_menu(100.0, 100.0, &sample_entries(), style);

    // Focus starts on first enabled item ("Copy message").
    let first = ui.focused.unwrap();
    assert_eq!(ui.name(first), Some("Copy message"));

    // Down -> "Copy ID".
    ui.key(Key::Down, Mods::NONE, &mut NoClip);
    assert_eq!(ui.name(ui.focused.unwrap()), Some("Copy ID"));

    // Down skips Separator AND disabled "Pin session" -> lands on "Export".
    ui.key(Key::Down, Mods::NONE, &mut NoClip);
    let export_id = ui.focused.unwrap();
    assert_eq!(ui.name(export_id), Some("Export"));

    // Right opens 1-level submenu and focuses first enabled item ("Markdown").
    ui.key(Key::Right, Mods::NONE, &mut NoClip);
    assert_eq!(ui.open_count(), 2, "parent menu + 1-level submenu open");
    assert_eq!(ui.name(ui.focused.unwrap()), Some("Markdown"));

    // Down skips disabled "JSON" -> lands on "Plain text".
    ui.key(Key::Down, Mods::NONE, &mut NoClip);
    assert_eq!(ui.name(ui.focused.unwrap()), Some("Plain text"));

    // Left closes submenu only and restores focus to "Export".
    ui.key(Key::Left, Mods::NONE, &mut NoClip);
    assert_eq!(ui.open_count(), 1);
    assert_eq!(ui.focused, Some(export_id));

    // Reopen submenu with Right, then Esc closes submenu only first.
    ui.key(Key::Right, Mods::NONE, &mut NoClip);
    assert_eq!(ui.open_count(), 2);
    ui.key(Key::Escape, Mods::NONE, &mut NoClip);
    assert_eq!(ui.open_count(), 1);
    assert_eq!(ui.focused, Some(export_id));

    // Reopen submenu and activate "Markdown" with Enter -> closes BOTH menus & restores focus to btn_a.
    ui.key(Key::Right, Mods::NONE, &mut NoClip);
    let ev = ui.key(Key::Enter, Mods::NONE, &mut NoClip);
    assert_eq!(ev.len(), 1);
    assert_eq!(handle.handle_event(&mut ui, &ev[0]), Some("export_md".to_string()));
    assert!(!handle.is_open(&ui));
    assert_eq!(ui.open_count(), 0);
    assert_eq!(ui.focused, Some(btn_a));
}

#[test]
fn disabled_item_cannot_activate_and_shows_tooltip_on_hover() {
    let (mut ui, btn_a, _) = sample_ui();
    ui.focus(Some(btn_a), true);
    let style = ContextMenuStyle::from_theme(&ui.theme);
    let mut handle = ui.open_context_menu(120.0, 120.0, &sample_entries(), style);

    let pin_id = (0..ui.nodes.len())
        .find(|&id| ui.menu_disabled_reason(id) == Some("Requires an active workspace"))
        .expect("disabled item present");
    let pr = ui.nodes[pin_id].rect;

    // Hover shows tooltip with non-empty rect inside the window.
    ui.mouse_move(pr.x + 10.0, pr.y + 10.0);
    let (tip_id, tip_rect) = ui.menu_tooltip().expect("tooltip active on hover");
    assert_eq!(tip_id, pin_id);
    assert!(!tip_rect.is_empty());
    assert!(tip_rect.right() <= ui.size.0 - POPUP_MARGIN + 1.0);
    assert!(tip_rect.bottom() <= ui.size.1 - POPUP_MARGIN + 1.0);

    // Click does NOT activate disabled item or close the menu.
    ui.mouse_down(pr.x + 10.0, pr.y + 10.0, false, false);
    assert!(ui.mouse_up(pr.x + 10.0, pr.y + 10.0).is_none());
    assert!(handle.is_open(&ui));

    // Leaving hover clears tooltip.
    ui.mouse_leave();
    assert!(ui.menu_tooltip().is_none());

    // Esc closes menu and restores focus.
    let ev = ui.key(Key::Escape, Mods::NONE, &mut NoClip);
    assert_eq!(handle.handle_event(&mut ui, &ev[0]), None);
    assert_eq!(ui.focused, Some(btn_a));
}

#[test]
fn submenu_opens_on_hover_and_closes_when_moving_to_sibling() {
    let (mut ui, _, _) = sample_ui();
    let style = ContextMenuStyle::from_theme(&ui.theme);
    let mut handle = ui.open_context_menu(100.0, 100.0, &sample_entries(), style);

    let export_id = (0..ui.nodes.len())
        .find(|&id| ui.name(id) == Some("Export"))
        .unwrap();
    let copy_id = (0..ui.nodes.len())
        .find(|&id| ui.name(id) == Some("Copy message"))
        .unwrap();

    let er = ui.nodes[export_id].rect;
    ui.mouse_move(er.x + 10.0, er.y + 10.0);
    assert_eq!(ui.open_count(), 2, "hovering Export opens its submenu");

    let cr = ui.nodes[copy_id].rect;
    ui.mouse_move(cr.x + 10.0, cr.y + 10.0);
    assert_eq!(ui.open_count(), 1, "moving hover to sibling closes submenu");

    handle.cleanup(&mut ui);
}

#[cfg(feature = "access")]
#[test]
fn accesskit_tree_exposes_menu_menuitem_disabled_and_description() {
    use accesskit::{Action, ActionRequest, Role, TreeId};
    use hyperpane::access::{apply, dump, node_id, tree_update};

    let (mut ui, _, _) = sample_ui();
    let style = ContextMenuStyle::from_theme(&ui.theme);
    let mut handle = ui.open_context_menu(120.0, 120.0, &sample_entries(), style);

    let update = tree_update(&ui, 1.0, "Hearth");
    let menu_node = update
        .nodes
        .iter()
        .find(|(id, _)| *id == node_id(handle.root))
        .map(|(_, n)| n)
        .expect("menu root in AccessKit tree");
    assert_eq!(menu_node.role(), Role::Menu);

    let menu_items: Vec<_> = update
        .nodes
        .iter()
        .filter(|(_, n)| n.role() == Role::MenuItem)
        .collect();
    assert_eq!(menu_items.len(), 5, "3 leaf items + 1 disabled + 1 submenu trigger");

    let pin_entry = menu_items
        .iter()
        .find(|(_, n)| n.label() == Some("Pin session"))
        .expect("Pin session MenuItem");
    assert!(pin_entry.1.is_disabled());
    assert_eq!(pin_entry.1.description(), Some("Requires an active workspace"));

    // Clicking disabled item through AccessKit does nothing.
    let ev = apply(
        &mut ui,
        &ActionRequest {
            action: Action::Click,
            target_tree: TreeId::ROOT,
            target_node: pin_entry.0,
            data: None,
        },
    );
    assert!(ev.is_empty());
    assert!(handle.is_open(&ui));

    let text = dump(&ui, "Hearth");
    assert!(text.contains("Menu \"Context menu\""), "{text}");
    assert!(text.contains("MenuItem \"Pin session\" disabled desc=\"Requires an active workspace\""), "{text}");

    handle.cleanup(&mut ui);
}

#[test]
fn context_menu_open_and_first_frame_under_16ms() {
    let (mut ui, btn_a, _) = sample_ui();
    let style = ContextMenuStyle::from_theme(&ui.theme);
    let ra = ui.nodes[btn_a].rect;

    let mut entries = Vec::with_capacity(14);
    for i in 0..5 {
        entries.push(MenuEntry::Item(
            MenuItem::new(format!("a{i}"), format!("Action {i}")).shortcut("Ctrl+K"),
        ));
    }
    entries.push(MenuEntry::Separator);
    entries.push(MenuEntry::Submenu {
        id: "more".into(),
        label: "More actions".into(),
        icon: None,
        disabled_reason: None,
        items: (0..4)
            .map(|i| MenuItem::new(format!("sub{i}"), format!("Sub item {i}")))
            .collect(),
    });
    entries.push(MenuEntry::Separator);
    for i in 5..10 {
        entries.push(MenuEntry::Item(MenuItem::new(
            format!("a{i}"),
            format!("Secondary {i}"),
        )));
    }
    entries.push(MenuEntry::Item(
        MenuItem::new("delete", "Delete")
            .icon(Icon::Close)
            .danger(true),
    ));

    // Warm first frame (exact path of a running app before the user right-clicks).
    let (_, pm) = skia::render_offscreen(&mut ui, 800, 600, 1.0);
    let mut dib = pm.data().to_vec();
    let mut scratch = Vec::new();
    let _ = ui.take_damage();

    // Measure right-click -> open 12-item menu with submenu -> layout -> damaged-rect paint.
    let mut samples_ms = Vec::new();
    for _ in 0..5 {
        let t0 = Instant::now();
        ui.right_down(ra.x + 10.0, ra.y + 10.0, Mods::NONE);
        let ev = ui.right_up(ra.x + 10.0, ra.y + 10.0, Mods::NONE);
        let (x, y) = match ev.first().copied() {
            Some(UiEvent::ContextMenu { x, y, .. }) => (x, y),
            other => panic!("expected ContextMenu, got {other:?}"),
        };
        let mut handle = ui.open_context_menu(x, y, &entries, style);
        ui.layout();
        let rects = damage::merge(ui.take_damage(), damage::MAX_RECTS);
        let dev: Vec<(i32, i32, i32, i32)> = rects
            .iter()
            .map(|r| skia::device_rect(r, 1.0, 800, 600))
            .collect();
        skia::render_rects(&ui, &mut dib, 800, 600, &dev, 1.0, true, &mut scratch);
        let elapsed_ms = t0.elapsed().as_secs_f64() * 1000.0;
        samples_ms.push(elapsed_ms);
        handle.cleanup(&mut ui);
        let _ = ui.take_damage();
    }
    samples_ms.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let median_ms = samples_ms[samples_ms.len() / 2];
    println!("context_menu open+first-frame samples (ms): {samples_ms:.3?}, median={median_ms:.3} ms");

    let budget_ms = if cfg!(debug_assertions) { 150.0 } else { 16.0 };
    assert!(
        median_ms < budget_ms,
        "median context menu open + first frame {median_ms:.3} ms exceeded {budget_ms:.1} ms budget"
    );
}
