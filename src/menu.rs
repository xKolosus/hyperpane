//! Context menu widget: point-anchored popup menu with icons, shortcut hints, separators,
//! danger styling, disabled items with reason tooltips, and strictly one level of submenu.
//!
//! Built directly on Hyperpane's [`Overlay::popup_at`], [`Kind::Button`], and `Ui` focus/hover
//! machinery so `Esc`, click-outside, arrow-key navigation, focus restoration, and AccessKit
//! roles (`Menu` / `MenuItem`) work natively with zero extra dependencies.

use crate::canvas::{Canvas, Color, Path, Rect};
use crate::text::{shape, Font, TextRun};
use crate::theme::Theme;
use crate::widgets::{
    draw_icon, place_popup_point, Align, Button, Icon, Id, Label, Len, Overlay, Style, Ui,
    UiEvent, POPUP_MARGIN,
};
use std::rc::Rc;

/// A single actionable row inside a context menu or submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    /// Action identifier returned when the item is activated.
    pub id: String,
    /// Visible row label.
    pub label: String,
    /// Optional leading icon (Hyperpane built-in [`Icon`]).
    pub icon: Option<Icon>,
    /// Optional right-aligned muted shortcut hint (e.g. `"Ctrl+C"`).
    pub shortcut: Option<String>,
    /// When `Some(reason)`, the item cannot be activated, renders muted, and hovering it shows
    /// `reason` in a tooltip.
    pub disabled_reason: Option<String>,
    /// Optional danger styling for destructive actions (ink and hover tint).
    pub danger: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<String>, label: impl Into<String>) -> MenuItem {
        MenuItem {
            id: id.into(),
            label: label.into(),
            icon: None,
            shortcut: None,
            disabled_reason: None,
            danger: false,
        }
    }

    pub fn icon(mut self, icon: Icon) -> MenuItem {
        self.icon = Some(icon);
        self
    }

    pub fn shortcut(mut self, shortcut: impl Into<String>) -> MenuItem {
        self.shortcut = Some(shortcut.into());
        self
    }

    pub fn disabled(mut self, reason: impl Into<String>) -> MenuItem {
        self.disabled_reason = Some(reason.into());
        self
    }

    pub fn danger(mut self, danger: bool) -> MenuItem {
        self.danger = danger;
        self
    }
}

/// An entry in a top-level context menu.
///
/// Submenus hold `Vec<MenuItem>`, guaranteeing at the type level that menus are strictly
/// limited to **one level** of submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
    Submenu {
        id: String,
        label: String,
        icon: Option<Icon>,
        disabled_reason: Option<String>,
        items: Vec<MenuItem>,
    },
}

/// Visual style for context menus, submenus, and disabled-reason tooltips.
#[derive(Clone, Copy, Debug)]
pub struct ContextMenuStyle {
    pub bg: Color,
    pub border: Color,
    pub hover_fill: Color,
    pub ink: Color,
    pub muted: Color,
    pub danger_ink: Color,
    pub danger_hover: Color,
    pub separator: Color,
    pub tooltip_bg: Color,
    pub tooltip_border: Color,
    pub tooltip_ink: Color,
    pub radius: f32,
    pub font: Font,
    pub font_size: f32,
    pub shortcut_font: Font,
    pub shortcut_size: f32,
    pub min_width: f32,
    pub row_height: f32,
    pub padding: f32,
}

impl ContextMenuStyle {
    /// Derives a context menu style from a Hyperpane [`Theme`].
    /// Dark themes get Calm Charcoal surface tones matching Hearth's house style.
    pub fn from_theme(theme: &Theme) -> ContextMenuStyle {
        if theme.is_dark() {
            ContextMenuStyle {
                bg: Color::hex(0x1E2127),
                border: Color::hex(0x323741),
                hover_fill: Color::hex(0x2D333E),
                ink: theme.ink,
                muted: theme.muted,
                danger_ink: theme.error,
                danger_hover: theme.error.alpha(42),
                separator: Color::hex(0x2E333C),
                tooltip_bg: Color::hex(0x14161A),
                tooltip_border: Color::hex(0x3A404B),
                tooltip_ink: theme.ink,
                radius: 8.0,
                font: theme.font,
                font_size: 13.0,
                shortcut_font: theme.font_numeric,
                shortcut_size: 12.0,
                min_width: 196.0,
                row_height: 30.0,
                padding: 5.0,
            }
        } else {
            ContextMenuStyle {
                bg: theme.bg,
                border: theme.axis,
                hover_fill: theme.grid,
                ink: theme.ink,
                muted: theme.muted,
                danger_ink: theme.error,
                danger_hover: theme.error.alpha(28),
                separator: theme.grid,
                tooltip_bg: Color::hex(0x1E2127),
                tooltip_border: Color::hex(0x323741),
                tooltip_ink: Color::WHITE,
                radius: 8.0,
                font: theme.font,
                font_size: 13.0,
                shortcut_font: theme.font_numeric,
                shortcut_size: 12.0,
                min_width: 196.0,
                row_height: 30.0,
                padding: 5.0,
            }
        }
    }

    /// Calm Charcoal dark preset (rounded surface, muted shortcuts, warm danger tint).
    pub fn calm_charcoal(font: Font) -> ContextMenuStyle {
        ContextMenuStyle::from_theme(&Theme::dark(font))
    }
}

/// Handle to an opened context menu overlay chain.
///
/// Pass events from `Ui::mouse_up`, `Ui::key`, or `platform::App::event` into
/// [`ContextMenuHandle::handle_event`] to receive the activated item's `id` and clean up
/// overlay nodes once the menu closes.
#[derive(Clone, Debug)]
pub struct ContextMenuHandle {
    pub root: Id,
    cleaned: bool,
}

impl ContextMenuHandle {
    /// Whether this context menu overlay is still open.
    pub fn is_open(&self, ui: &Ui) -> bool {
        !self.cleaned && ui.is_open(self.root)
    }

    /// Maps a [`UiEvent`] produced by this context menu.
    ///
    /// - Returns `Some(item_id)` and cleans up overlay nodes when a leaf item is activated.
    /// - Cleans up overlay nodes and returns `None` when the root menu closes.
    /// - Returns `None` for unrelated events.
    pub fn handle_event(&mut self, ui: &mut Ui, ev: &UiEvent) -> Option<String> {
        if self.cleaned {
            return None;
        }
        match *ev {
            UiEvent::Clicked(id) => {
                let action = ui.menu_items.get(&id).and_then(|mi| {
                    let belongs = mi.menu == self.root
                        || ui.menus.get(&mi.menu).is_some_and(|m| m.parent == Some(self.root));
                    if belongs && mi.disabled_reason.is_none() && mi.submenu_items.is_none() {
                        Some(mi.action_id.clone())
                    } else {
                        None
                    }
                });
                if action.is_some() {
                    self.cleanup(ui);
                }
                action
            }
            UiEvent::Closed(id) if id == self.root => {
                self.cleanup(ui);
                None
            }
            _ => None,
        }
    }

    /// Closes this context menu (if still open) and frees all of its overlay nodes.
    pub fn cleanup(&mut self, ui: &mut Ui) {
        if self.cleaned {
            return;
        }
        self.cleaned = true;
        ui.remove_overlay(self.root);
    }
}

/// Internal metadata for a context-menu overlay root (top-level or 1-level submenu).
#[derive(Clone, Debug)]
pub(crate) struct MenuOverlayMeta {
    /// Parent menu overlay root, if this is a 1-level submenu.
    pub(crate) parent: Option<Id>,
    /// Parent submenu trigger button node id, if this is a 1-level submenu.
    pub(crate) parent_trigger: Option<Id>,
    /// Currently open child submenu overlay root, if any.
    pub(crate) open_submenu: Option<Id>,
    /// Style used to draw disabled-reason tooltips for items in this menu.
    pub(crate) style: ContextMenuStyle,
}

/// Internal metadata for a menu item row button.
#[derive(Clone, Debug)]
pub(crate) struct MenuItemMeta {
    /// Overlay root that owns this row.
    pub(crate) menu: Id,
    /// Action id (or submenu id).
    pub(crate) action_id: String,
    /// When `Some`, the row is disabled and hovering shows this text in a tooltip.
    pub(crate) disabled_reason: Option<String>,
    /// Strictly 1-level submenu items (only on top-level submenu trigger rows).
    pub(crate) submenu_items: Option<Vec<MenuItem>>,
    /// Built child submenu overlay root, cached for fast reopen.
    pub(crate) submenu_overlay: Option<Id>,
    /// Accessible submenu label for the child overlay.
    pub(crate) submenu_label: Option<String>,
}

const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
const ICON_SLOT_W: f32 = 16.0;
const CHEVRON_SLOT_W: f32 = 12.0;
const ROW_PAD_X: f32 = 10.0;
const ROW_GAP: f32 = 8.0;
const SHORTCUT_GAP: f32 = 20.0;
const SUBMENU_OVERLAP: f32 = 4.0;
const TOOLTIP_PAD_X: f32 = 8.0;
const TOOLTIP_PAD_Y: f32 = 4.0;
const TOOLTIP_GAP_Y: f32 = 4.0;

/// Places a 1-level submenu of size `(sub_w, sub_h)` beside a trigger row `item_rect` inside
/// `parent_rect`, keeping `margin` logical pixels from every window edge.
///
/// Opens to the right by default (`parent_rect.right() - overlap`); flips to the left
/// (`parent_rect.x - sub_w + overlap`) if it would overflow the right edge.
#[allow(clippy::too_many_arguments)]
pub fn place_submenu_rect(
    parent_rect: Rect,
    item_rect: Rect,
    sub_w: f32,
    sub_h: f32,
    win_w: f32,
    win_h: f32,
    margin: f32,
    overlap: f32,
) -> (f32, f32) {
    let m = margin.max(0.0);
    let avail_x = win_w - sub_w;
    let x = if avail_x <= 0.0 {
        0.0
    } else {
        let lo = m.min(avail_x * 0.5);
        let hi = (win_w - sub_w - m).max(lo);
        let right = parent_rect.right() - overlap;
        let raw = if right + sub_w + m > win_w {
            parent_rect.x - sub_w + overlap
        } else {
            right
        };
        raw.clamp(lo, hi)
    };
    let avail_y = win_h - sub_h;
    let y = if avail_y <= 0.0 {
        0.0
    } else {
        let lo = m.min(avail_y * 0.5);
        let hi = (win_h - sub_h - m).max(lo);
        (item_rect.y - 4.0).clamp(lo, hi)
    };
    (x, y)
}

/// Computes the window-space rectangle for a disabled-item tooltip below (or flipped above)
/// `row_rect`, clamped inside the window bounds.
pub(crate) fn place_tooltip_rect(
    row_rect: Rect,
    text_run: &TextRun,
    font: Font,
    font_size: f32,
    win_w: f32,
    win_h: f32,
) -> Rect {
    let w = (text_run.width + TOOLTIP_PAD_X * 2.0).ceil().min(win_w.max(1.0));
    let h = (font.line_height(font_size) + TOOLTIP_PAD_Y * 2.0).ceil().min(win_h.max(1.0));
    let (x, y) = place_popup_point(
        row_rect.x + ROW_PAD_X,
        row_rect.bottom() + TOOLTIP_GAP_Y,
        w,
        h,
        win_w,
        win_h,
        POPUP_MARGIN,
    );
    Rect::new(x.round(), y.round(), w, h)
}

fn measure_menu_width(entries: &[MenuEntry], style: &ContextMenuStyle, has_icons: bool) -> f32 {
    let mut max_w = style.min_width;
    let icon_w = if has_icons { ICON_SLOT_W + ROW_GAP } else { 0.0 };
    for entry in entries {
        let (label, shortcut, is_sub) = match entry {
            MenuEntry::Separator => continue,
            MenuEntry::Item(it) => (it.label.as_str(), it.shortcut.as_deref(), false),
            MenuEntry::Submenu { label, .. } => (label.as_str(), None, true),
        };
        let lw = shape(style.font, style.font_size, label).width;
        let tail_w = if is_sub {
            SHORTCUT_GAP + CHEVRON_SLOT_W
        } else if let Some(sc) = shortcut {
            SHORTCUT_GAP + shape(style.shortcut_font, style.shortcut_size, sc).width
        } else {
            0.0
        };
        let row_w = style.padding * 2.0 + ROW_PAD_X * 2.0 + icon_w + lw + tail_w;
        max_w = max_w.max(row_w.ceil());
    }
    max_w
}

impl Ui {
    /// Opens a point-anchored context menu at logical window coordinates `(x, y)`.
    ///
    /// Uses [`Overlay::popup_at`] so the menu flips cleanly near window edges, closes on `Esc`
    /// or outside press, navigates with arrow keys (skipping separators and disabled items),
    /// supports one level of submenu via pointer hover or `Right`/`Left`, and restores focus
    /// when closed.
    pub fn open_context_menu(
        &mut self,
        x: f32,
        y: f32,
        entries: &[MenuEntry],
        style: ContextMenuStyle,
    ) -> ContextMenuHandle {
        let menu_id = self.build_menu_overlay(Overlay::popup_at(x, y), entries, style, None, None, "Context menu");
        self.open(menu_id);
        self.layout();
        ContextMenuHandle { root: menu_id, cleaned: false }
    }

    /// Returns the disabled reason tooltip text for a menu item node, if it is disabled.
    pub fn menu_disabled_reason(&self, id: Id) -> Option<&str> {
        self.menu_items.get(&id).and_then(|m| m.disabled_reason.as_deref())
    }

    /// Returns the active disabled-item tooltip `(item_id, rect)`, if one is currently shown.
    pub fn menu_tooltip(&self) -> Option<(Id, Rect)> {
        self.menu_tooltip
    }

    fn build_menu_overlay(
        &mut self,
        overlay: Overlay,
        entries: &[MenuEntry],
        style: ContextMenuStyle,
        parent: Option<Id>,
        parent_trigger: Option<Id>,
        accessible_name: &str,
    ) -> Id {
        let has_icons = entries.iter().any(|e| match e {
            MenuEntry::Item(it) => it.icon.is_some(),
            MenuEntry::Submenu { icon, .. } => icon.is_some(),
            MenuEntry::Separator => false,
        });
        let menu_w = measure_menu_width(entries, &style, has_icons);
        let root_style = Style::new()
            .w(Len::Px(menu_w))
            .pad_all(style.padding)
            .gap(2.0)
            .radius(style.radius)
            .fill(style.bg)
            .border(1.0, style.border);
        let menu_id = self.overlay(overlay, root_style);
        self.set_name(menu_id, accessible_name);
        self.menus.insert(
            menu_id,
            MenuOverlayMeta {
                parent,
                parent_trigger,
                open_submenu: None,
                style,
            },
        );

        for entry in entries {
            match entry {
                MenuEntry::Separator => {
                    let sep_wrap = self.column(
                        menu_id,
                        Style::new()
                            .w(Len::Fill(1.0))
                            .h(Len::Px(9.0))
                            .pad(ROW_PAD_X, 4.0, ROW_PAD_X, 4.0),
                    );
                    self.column(
                        sep_wrap,
                        Style::new()
                            .w(Len::Fill(1.0))
                            .h(Len::Px(1.0))
                            .fill(style.separator),
                    );
                }
                MenuEntry::Item(item) => {
                    self.add_menu_row(
                        menu_id,
                        &item.id,
                        &item.label,
                        item.icon,
                        item.shortcut.as_deref(),
                        item.disabled_reason.as_deref(),
                        item.danger,
                        None,
                        has_icons,
                        style,
                    );
                }
                MenuEntry::Submenu {
                    id,
                    label,
                    icon,
                    disabled_reason,
                    items,
                } => {
                    self.add_menu_row(
                        menu_id,
                        id,
                        label,
                        *icon,
                        None,
                        disabled_reason.as_deref(),
                        false,
                        Some(items.clone()),
                        has_icons,
                        style,
                    );
                }
            }
        }
        menu_id
    }

    #[allow(clippy::too_many_arguments)]
    fn add_menu_row(
        &mut self,
        menu_id: Id,
        action_id: &str,
        label: &str,
        icon: Option<Icon>,
        shortcut: Option<&str>,
        disabled_reason: Option<&str>,
        danger: bool,
        submenu_items: Option<Vec<MenuItem>>,
        has_icons: bool,
        style: ContextMenuStyle,
    ) -> Id {
        let disabled = disabled_reason.is_some();
        let is_submenu = submenu_items.is_some();
        let ink = if disabled {
            style.muted.alpha(160)
        } else if danger {
            style.danger_ink
        } else {
            style.ink
        };
        let (hover_fill, press_fill, hover_ink) = if disabled {
            (TRANSPARENT, TRANSPARENT, Some(ink))
        } else if danger {
            (style.danger_hover, style.danger_hover, Some(style.danger_ink))
        } else {
            (style.hover_fill, style.hover_fill, Some(style.ink))
        };

        let btn = Button {
            label: Label::new("", style.font, style.font_size, ink),
            icon: None,
            hover_fill,
            press_fill,
            hover_ink,
            focusable: !disabled,
        };
        let btn_id = self.button(
            menu_id,
            btn,
            Style::new()
                .w(Len::Fill(1.0))
                .h(Len::Px(style.row_height))
                .radius(5.0)
                .main(Align::Center),
        );
        self.set_name(btn_id, label);

        let row = self.row(
            btn_id,
            Style::new()
                .w(Len::Fill(1.0))
                .h(Len::Px(style.row_height))
                .pad(ROW_PAD_X, 0.0, ROW_PAD_X, 0.0)
                .gap(ROW_GAP)
                .cross(Align::Center),
        );

        if has_icons {
            if let Some(ic) = icon {
                let ic_color = ink;
                self.custom(
                    row,
                    Rc::new(move |c, r| draw_icon(c, r, ic, ic_color)),
                    Style::new().w(Len::Px(ICON_SLOT_W)).h(Len::Px(ICON_SLOT_W)),
                );
            } else {
                self.column(row, Style::new().w(Len::Px(ICON_SLOT_W)).h(Len::Px(ICON_SLOT_W)));
            }
        }

        self.text(
            row,
            Label::new(label, style.font, style.font_size, ink),
            Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)),
        );

        if is_submenu {
            let chev_color = if disabled { ink } else { style.muted };
            self.custom(
                row,
                Rc::new(move |c, r| draw_submenu_chevron(c, r, chev_color)),
                Style::new().w(Len::Px(CHEVRON_SLOT_W)).h(Len::Px(ICON_SLOT_W)),
            );
        } else if let Some(sc) = shortcut {
            let sc_color = if disabled { style.muted.alpha(140) } else { style.muted };
            self.text(
                row,
                Label::new(sc, style.shortcut_font, style.shortcut_size, sc_color)
                    .align(Align::End),
                Style::new().h(Len::Fill(1.0)),
            );
        }

        self.menu_items.insert(
            btn_id,
            MenuItemMeta {
                menu: menu_id,
                action_id: action_id.to_string(),
                disabled_reason: disabled_reason.map(str::to_string),
                submenu_label: submenu_items.as_ref().map(|_| label.to_string()),
                submenu_items,
                submenu_overlay: None,
            },
        );
        btn_id
    }

    /// Opens the 1-level submenu for `trigger_id`, placing it beside the parent menu and
    /// flipping left if near the right edge of the window.
    pub(crate) fn open_submenu_for(&mut self, trigger_id: Id) -> Option<Id> {
        let meta = self.menu_items.get(&trigger_id)?.clone();
        if meta.disabled_reason.is_some() {
            return None;
        }
        let items = meta.submenu_items?;
        let parent_id = meta.menu;
        let parent_meta = self.menus.get(&parent_id)?.clone();
        // Enforce strictly 1 level: submenus cannot open further submenus.
        if parent_meta.parent.is_some() {
            return None;
        }

        if let Some(open_sub) = parent_meta.open_submenu {
            if Some(open_sub) == meta.submenu_overlay && self.is_open(open_sub) {
                return Some(open_sub);
            }
            self.close(open_sub);
        }

        let entries: Vec<MenuEntry> = items.into_iter().map(MenuEntry::Item).collect();
        let sub_name = meta.submenu_label.as_deref().unwrap_or("Submenu");
        let sub_id = match meta.submenu_overlay {
            Some(existing) => existing,
            None => {
                let id = self.build_menu_overlay(
                    Overlay::popup_at(0.0, 0.0),
                    &entries,
                    parent_meta.style,
                    Some(parent_id),
                    Some(trigger_id),
                    sub_name,
                );
                if let Some(m) = self.menu_items.get_mut(&trigger_id) {
                    m.submenu_overlay = Some(id);
                }
                id
            }
        };

        // Compute edge-aware submenu position using parent menu & trigger row rects.
        let parent_rect = self.nodes[parent_id].rect;
        let item_rect = self.nodes[trigger_id].rect;
        let (sub_w, sub_h) = self.measure_overlay_size(sub_id);
        let (sx, sy) = place_submenu_rect(
            parent_rect,
            item_rect,
            sub_w,
            sub_h,
            self.size.0,
            self.size.1,
            POPUP_MARGIN,
            SUBMENU_OVERLAP,
        );
        self.set_overlay(sub_id, Overlay::popup_at(sx, sy));
        if let Some(pm) = self.menus.get_mut(&parent_id) {
            pm.open_submenu = Some(sub_id);
        }
        self.mark_dirty(trigger_id);
        self.open(sub_id);
        self.layout();
        Some(sub_id)
    }

    /// Closes a menu overlay and any open child submenu (child first so focus restores to the
    /// original widget before the menu opened). Returns the root menu id that was closed.
    pub(crate) fn close_menu_chain(&mut self, menu_id: Id) -> Option<Id> {
        if !self.menus.contains_key(&menu_id) {
            self.close(menu_id);
            return Some(menu_id);
        }
        let root_id = self.menus.get(&menu_id).and_then(|m| m.parent).unwrap_or(menu_id);
        if let Some(sub) = self.menus.get(&root_id).and_then(|m| m.open_submenu) {
            self.close(sub);
        }
        self.close(root_id);
        Some(root_id)
    }

    /// Updates submenu hover-to-open and disabled-item tooltip tracking when `self.hovered`
    /// changes.
    pub(crate) fn update_menu_hover(&mut self, old: Option<Id>, new: Option<Id>) {
        if old == new {
            return;
        }
        // Clear old tooltip damage if leaving a disabled menu item.
        if let Some((_, rect)) = self.menu_tooltip.take() {
            self.damage_rect(rect);
        }
        if let Some(id) = new {
            if let Some(mi) = self.menu_items.get(&id).cloned() {
                // Moving onto a different item in the parent menu switches/closes its submenu.
                if let Some(open_sub) = self.menus.get(&mi.menu).and_then(|m| m.open_submenu) {
                    if self.menus.get(&open_sub).and_then(|m| m.parent_trigger) != Some(id) {
                        self.close(open_sub);
                    }
                }
                // Hovering an enabled submenu trigger opens its 1-level submenu.
                if mi.submenu_items.is_some() && mi.disabled_reason.is_none() {
                    self.open_submenu_for(id);
                }
                // Hovering a disabled item displays its reason tooltip.
                if let Some(reason) = mi.disabled_reason {
                    if !reason.trim().is_empty() {
                        if let Some(style) = self.menus.get(&mi.menu).map(|m| m.style) {
                            let run = shape(style.font, style.shortcut_size, &reason);
                            let rect = place_tooltip_rect(
                                self.nodes[id].rect,
                                &run,
                                style.font,
                                style.shortcut_size,
                                self.size.0,
                                self.size.1,
                            );
                            self.damage_rect(rect);
                            self.menu_tooltip = Some((id, rect));
                        }
                    }
                }
            }
        }
    }

    /// Clears any active disabled-item tooltip and damages its previous rectangle.
    pub(crate) fn clear_menu_tooltip(&mut self) {
        if let Some((_, rect)) = self.menu_tooltip.take() {
            self.damage_rect(rect);
        }
    }

    /// Paints the disabled-item reason tooltip above all overlays.
    pub(crate) fn paint_menu_tooltip(&self, c: &mut dyn Canvas) {
        let Some((item_id, rect)) = self.menu_tooltip else {
            return;
        };
        let Some(mi) = self.menu_items.get(&item_id) else {
            return;
        };
        let Some(reason) = mi.disabled_reason.as_deref() else {
            return;
        };
        let Some(menu_meta) = self.menus.get(&mi.menu) else {
            return;
        };
        let style = menu_meta.style;
        let run = shape(style.font, style.shortcut_size, reason);
        let r = rect;
        c.fill_round_rect(r, 6.0, style.tooltip_bg);
        c.stroke_round_rect(r, 6.0, style.tooltip_border, 1.0);
        let lh = style.font.line_height(style.shortcut_size);
        let baseline = r.y + (r.h - lh) / 2.0 + style.font.ascent(style.shortcut_size);
        c.draw_text(&run, r.x + TOOLTIP_PAD_X, baseline, style.tooltip_ink);
    }

    /// Removes any cached 1-level submenu overlays owned by `menu_id` before removing it.
    pub(crate) fn remove_menu_submenus(&mut self, menu_id: Id) {
        if !self.menus.contains_key(&menu_id) {
            return;
        }
        let subs: Vec<Id> = self
            .menu_items
            .values()
            .filter(|mi| mi.menu == menu_id)
            .filter_map(|mi| mi.submenu_overlay)
            .collect();
        for sub in subs {
            self.remove_overlay(sub);
        }
    }

    /// Called when an overlay closes so menu bookkeeping stays consistent.
    pub(crate) fn on_overlay_closed(&mut self, overlay_id: Id) {
        if self.menu_tooltip.is_some_and(|(id, _)| self.layer_of(id) == overlay_id) {
            self.clear_menu_tooltip();
        }
        if let Some(parent_id) = self.menus.get(&overlay_id).and_then(|m| m.parent) {
            if let Some(pm) = self.menus.get_mut(&parent_id) {
                if pm.open_submenu == Some(overlay_id) {
                    pm.open_submenu = None;
                }
            }
            if let Some(trigger) = self.menus.get(&overlay_id).and_then(|m| m.parent_trigger) {
                self.mark_dirty(trigger);
            }
        }
    }
}

fn draw_submenu_chevron(c: &mut dyn Canvas, r: Rect, color: Color) {
    let cx = (r.x + r.w / 2.0).round() + 0.5;
    let cy = (r.y + r.h / 2.0).round();
    let mut p = Path::new();
    p.move_to(cx - 2.0, cy - 3.5)
        .line_to(cx + 2.0, cy)
        .line_to(cx - 2.0, cy + 3.5);
    c.stroke_path(&p, color, 1.3);
}
