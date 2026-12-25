//! Accessibility: the `Ui` tree as an AccessKit tree, for screen readers (Narrator, NVDA,
//! JAWS) and anything else that reads UI Automation. Platform-free: the window
//! (`platform/win32.rs`) hands [`tree_update`] to `accesskit_windows` and feeds the requests
//! it gets back to [`apply`]; tests compare [`dump`] with an approved text file.
//!
//! What each node becomes:
//!
//! | Node | Role | Name | Also |
//! |---|---|---|---|
//! | text, paragraph | Label | its text | |
//! | button | Button | [`Ui::set_name`], else its label, else its icon | Click |
//! | field | TextInput, MultilineTextInput, PasswordInput | name, placeholder, or the label beside it | value (dots for a password), SetValue |
//! | choice | ComboBox | name or the label beside it | value, expanded, Expand/Collapse |
//! | toggle | Switch | name or the label beside it | toggled, Click |
//! | swatch | RadioButton | name, else its colour | toggled when picked, Click |
//! | list | ScrollView | | its children |
//! | virtual list | ListBox; rows ListBoxOption | rows: their texts | selected, position in set |
//! | virtual list with [`Ui::set_columns`] | Grid; rows Row; their children GridCell | rows: "header: cell" pairs | row and column count and index; the headers ColumnHeader |
//! | paint | Image, only when named | name | |
//! | row, column | flattened into the parent, unless clickable or named (then Button or Group) | | |
//! | open overlay | Dialog (modal), Menu (context menu), ListBox (a choice's popup) or Group | its first text | |
//!
//! "The label beside it": the first text in the nearest earlier sibling, before any other
//! control (a form row: label then control; a column: caption then field). Set a name with
//! [`Ui::set_name`] where there is none or the guess is wrong; lists get no guessed name.
//!
//! A password field never puts its text in the tree, only one dot per character.
//!
//! The window carries the app's language ([`Ui::set_language`]); a node in another one
//! carries its own ([`Ui::set_node_language`]).

use crate::canvas::Rect;
use crate::widgets::{Icon, Id, Key, Kind, Live, Mods, Split, Ui, UiEvent};
use accesskit::{Action, ActionData, ActionRequest, Node, NodeId, Role, Toggled, TreeId, TreeInfo, TreeUpdate};
use std::fmt::Write;

/// The window: the tree's root.
pub const WINDOW: NodeId = NodeId(0);

/// A node's id in the AccessKit tree.
pub fn node_id(id: Id) -> NodeId {
    NodeId(id as u64 + 1)
}

/// The `Ui` node behind an AccessKit id (`None` for the window).
pub fn ui_id(n: NodeId) -> Option<Id> {
    n.0.checked_sub(1).map(|v| v as usize)
}

/// The whole tree. `scale` turns logical pixels into the window's device pixels (the
/// bounds UI Automation wants, relative to the client area); `title` names the window.
pub fn tree_update(ui: &Ui, scale: f32, title: &str) -> TreeUpdate {
    let mut b = Builder { ui, scale, nodes: Vec::new(), emitted: Vec::new() };
    let mut kids = b.children(ui.root);
    for layer in &ui.open {
        kids.extend(b.layer(layer.root, layer.o.modal));
    }
    let mut win = Node::new(Role::Window);
    win.set_label(title);
    if let Some(l) = &ui.language {
        win.set_language(l.clone());
    }
    win.set_children(kids);
    // Nothing focused, but the app follows a current item (an editor's line): the window
    // announces it (`ui.set_active_descendant(ui.root, Some(line))`).
    if ui.focused.is_none() {
        if let Some(&item) = ui.active.get(&ui.root) {
            win.set_active_descendant(node_id(item));
        }
    }
    b.nodes.push((WINDOW, win));
    // Only now is it known which nodes are in the tree. A relation to one that is not (a
    // hidden list) is left out: AccessKit's reader panics on such a `controls`.
    let missing = |n: &NodeId| !ui_id(*n).is_some_and(|id| b.emitted.contains(&id));
    for (_, node) in &mut b.nodes {
        if node.controls().iter().any(missing) {
            node.clear_controls();
        }
        if node.active_descendant().as_ref().is_some_and(missing) {
            node.clear_active_descendant();
        }
    }
    let top = ui.open.last().map(|l| l.root);
    let modal = ui.open.last().is_some_and(|l| l.o.modal);
    let focus = match (ui.focused, top) {
        // A modal overlay with nothing focusable in it (a history panel) while the focus
        // stayed behind it: the overlay itself, so a screen reader announces it. A popup
        // (suggestions under a field) leaves the focus where it is.
        (Some(f), Some(t)) if modal && ui.layer_of(f) != t && b.emitted.contains(&t) => node_id(t),
        (Some(f), _) if b.emitted.contains(&f) => node_id(f),
        // An open overlay with nothing focusable in it (a history panel): the overlay
        // itself, so a screen reader announces it.
        (None, Some(t)) if b.emitted.contains(&t) => node_id(t),
        _ => WINDOW,
    };
    let mut info = TreeInfo::new(WINDOW);
    info.toolkit_name = Some("Hyperpane".into());
    info.toolkit_version = Some(env!("CARGO_PKG_VERSION").into());
    TreeUpdate { nodes: b.nodes, tree: Some(info), tree_id: TreeId::ROOT, focus }
}

struct Builder<'a> {
    ui: &'a Ui,
    scale: f32,
    nodes: Vec<(NodeId, Node)>,
    emitted: Vec<Id>,
}

impl Builder<'_> {
    fn children(&mut self, id: Id) -> Vec<NodeId> {
        let mut out = Vec::new();
        for &k in &self.ui.nodes[id].children {
            out.extend(self.visit(k));
        }
        out
    }

    fn push(&mut self, id: Id, mut node: Node) -> Vec<NodeId> {
        let r = self.ui.nodes[id].rect;
        let s = self.scale as f64;
        node.set_bounds(accesskit::Rect { x0: r.x as f64 * s, y0: r.y as f64 * s, x1: r.right() as f64 * s, y1: r.bottom() as f64 * s });
        if self.ui.is_focusable(id) {
            node.add_action(Action::Focus);
        }
        if inside_list(self.ui, id) {
            node.add_action(Action::ScrollIntoView);
        }
        if let Some(l) = self.ui.live.get(&id) {
            node.set_live(match l {
                Live::Assertive => accesskit::Live::Assertive,
                _ => accesskit::Live::Polite,
            });
            // `Ui::announce`: the same text again is announced only when the name changes,
            // so every other request adds a zero-width space, which readers do not speak.
            if self.ui.announced.get(&id).is_some_and(|n| n % 2 == 1) {
                if let Some(v) = node.value().map(|v| format!("{v}\u{200B}")) {
                    node.set_value(v);
                } else if let Some(l) = node.label().map(|l| format!("{l}\u{200B}")) {
                    node.set_label(l);
                }
            }
        }
        // The current item while this node has the keyboard: a virtual list's selected
        // row, the selected row of the list an input drives, or one the app named.
        let current = match self.ui.active.get(&id) {
            Some(&item) => Some(item),
            None => selected_row(self.ui, self.ui.controls.get(&id).copied().unwrap_or(id)),
        };
        if let Some(item) = current {
            node.set_active_descendant(node_id(item));
        }
        if let Some(&list) = self.ui.controls.get(&id) {
            node.set_controls(vec![node_id(list)]);
        }
        if let Some(l) = self.ui.languages.get(&id) {
            node.set_language(l.clone());
        }
        self.nodes.push((node_id(id), node));
        self.emitted.push(id);
        vec![node_id(id)]
    }

    fn layer(&mut self, root: Id, modal: bool) -> Vec<NodeId> {
        let ui = self.ui;
        let is_menu = ui.menus.contains_key(&root);
        let popup = has_choice_items(ui, root);
        let role = if modal {
            Role::Dialog
        } else if is_menu {
            Role::Menu
        } else if popup {
            Role::ListBox
        } else {
            Role::Group
        };
        let mut node = Node::new(role);
        if modal {
            node.set_modal();
        }
        if let Some(name) = ui.name(root).map(str::to_string).or_else(|| if popup || is_menu { None } else { first_text(ui, root) }) {
            node.set_label(name);
        }
        let kids = if popup {
            // The popup's own scrolling list adds nothing for a listener: options straight in.
            let mut out = Vec::new();
            for &k in &ui.nodes[root].children {
                if matches!(ui.nodes[k].kind, Kind::List { .. }) {
                    out.extend(self.children(k));
                } else {
                    out.extend(self.visit(k));
                }
            }
            out
        } else {
            self.children(root)
        };
        node.set_children(kids);
        self.push(root, node)
    }

    fn visit(&mut self, id: Id) -> Vec<NodeId> {
        let ui = self.ui;
        let n = &ui.nodes[id];
        if !n.visible {
            return Vec::new();
        }
        let named = ui.name(id).map(str::to_string);
        // A table's column header, whatever it is drawn with (a text, a sort button).
        if let Some(col) = ui.columns.values().find_map(|hs| hs.iter().position(|&h| h == id)) {
            let mut node = Node::new(Role::ColumnHeader);
            node.set_label(named.unwrap_or_else(|| header_name(ui, id)));
            node.set_column_index(col);
            if n.style.click || matches!(n.kind, Kind::Button(_)) {
                node.add_action(Action::Click);
            }
            return self.push(id, node);
        }
        match &n.kind {
            Kind::Column | Kind::Row => {
                // A live row, or one an input or the window names as its current item, is
                // kept (named by its texts), so it can be announced.
                let current = ui.active.values().any(|&v| v == id);
                if (ui.live.contains_key(&id) || current) && !n.style.click {
                    // A live row or column (a toast): named by its texts, so a change of
                    // any of them is announced.
                    let mut node = Node::new(Role::Group);
                    node.set_label(named.unwrap_or_else(|| texts(ui, id).join(", ")));
                    node.set_children(self.children(id));
                    self.push(id, node)
                } else if n.style.click {
                    let mut node = Node::new(Role::Button);
                    node.set_label(named.unwrap_or_else(|| texts(ui, id).join(", ")));
                    node.add_action(Action::Click);
                    self.push(id, node)
                } else if let Some(name) = named {
                    let mut node = Node::new(Role::Group);
                    node.set_label(name);
                    node.set_children(self.children(id));
                    self.push(id, node)
                } else {
                    self.children(id)
                }
            }
            Kind::List { virt: None, .. } => {
                let mut node = Node::new(Role::ScrollView);
                if let Some(name) = named {
                    node.set_label(name);
                }
                node.set_clips_children();
                node.set_children(self.children(id));
                self.push(id, node)
            }
            Kind::List { virt: Some(v), .. } if ui.columns.contains_key(&id) => {
                let headers = &ui.columns[&id];
                let names: Vec<String> = headers.iter().map(|&h| ui.name(h).map(str::to_string).unwrap_or_else(|| header_name(ui, h))).collect();
                let mut node = Node::new(Role::Grid);
                if let Some(name) = named {
                    node.set_label(name);
                }
                node.set_row_count(v.count);
                node.set_column_count(headers.len());
                let mut rows: Vec<(Id, usize)> = v.slots.iter().filter_map(|&(r, i)| Some((r, i?))).filter(|&(r, _)| ui.nodes[r].visible).collect();
                rows.sort_by_key(|&(_, i)| i);
                let mut kids = Vec::new();
                for (r, i) in rows {
                    let mut row = Node::new(Role::Row);
                    let mut cells = Vec::new();
                    let mut said = Vec::new();
                    let shown: Vec<Id> = ui.nodes[r].children.iter().copied().filter(|&k| ui.nodes[k].visible).collect();
                    for (c, k) in shown.into_iter().enumerate() {
                        let text = ui.name(k).map(str::to_string).unwrap_or_else(|| texts(ui, k).join(", "));
                        let mut cell = Node::new(Role::GridCell);
                        cell.set_label(text.clone());
                        cell.set_row_index(i);
                        cell.set_column_index(c);
                        cells.extend(self.push(k, cell));
                        if !text.is_empty() {
                            said.push(match names.get(c) {
                                Some(h) if !h.is_empty() => format!("{h}: {text}"),
                                _ => text,
                            });
                        }
                    }
                    row.set_label(ui.name(r).map(str::to_string).unwrap_or_else(|| said.join(", ")));
                    row.set_children(cells);
                    row.set_selected(v.selected == Some(i));
                    row.set_row_index(i);
                    row.set_position_in_set(i + 1);
                    row.set_size_of_set(v.count);
                    row.add_action(Action::Click);
                    row.add_action(Action::ScrollIntoView);
                    kids.extend(self.push(r, row));
                }
                node.set_children(kids);
                self.push(id, node)
            }
            Kind::List { virt: Some(v), .. } => {
                let mut node = Node::new(Role::ListBox);
                if let Some(name) = named {
                    node.set_label(name);
                }
                let mut rows: Vec<(Id, usize)> = v.slots.iter().filter_map(|&(r, i)| Some((r, i?))).filter(|&(r, _)| ui.nodes[r].visible).collect();
                rows.sort_by_key(|&(_, i)| i);
                let mut kids = Vec::new();
                for (r, i) in rows {
                    let mut row = Node::new(Role::ListBoxOption);
                    row.set_label(ui.name(r).map(str::to_string).unwrap_or_else(|| texts(ui, r).join(", ")));
                    row.set_selected(v.selected == Some(i));
                    row.set_position_in_set(i + 1);
                    row.set_size_of_set(v.count);
                    row.add_action(Action::Click);
                    row.add_action(Action::ScrollIntoView);
                    kids.extend(self.push(r, row));
                }
                node.set_children(kids);
                self.push(id, node)
            }
            Kind::Text(l) => {
                if l.run.text.trim().is_empty() && named.is_none() {
                    return Vec::new();
                }
                let mut node = Node::new(Role::Label);
                node.set_value(named.unwrap_or_else(|| l.run.text.clone()));
                self.push(id, node)
            }
            Kind::Paragraph(p) => {
                let mut node = Node::new(Role::Label);
                node.set_value(named.unwrap_or_else(|| p.text().to_string()));
                self.push(id, node)
            }
            Kind::Button(b) => {
                if let Some(mi) = ui.menu_items.get(&id) {
                    let mut node = Node::new(Role::MenuItem);
                    let label = named.or_else(|| Some(b.label.run.text.clone()).filter(|t| !t.trim().is_empty()));
                    if let Some(label) = label {
                        node.set_label(label);
                    }
                    if let Some(reason) = &mi.disabled_reason {
                        node.set_disabled();
                        if !reason.trim().is_empty() {
                            node.set_description(reason.clone());
                        }
                    } else {
                        node.add_action(Action::Click);
                        if mi.submenu_items.is_some() {
                            node.set_expanded(mi.submenu_overlay.is_some_and(|sub| ui.is_open(sub)));
                            node.add_action(Action::Expand);
                            node.add_action(Action::Collapse);
                        }
                    }
                    return self.push(id, node);
                }
                let option = ui.choice_items.get(&id).copied();
                let mut node = Node::new(if option.is_some() { Role::ListBoxOption } else { Role::Button });
                let label = named.or_else(|| Some(b.label.run.text.clone()).filter(|t| !t.trim().is_empty())).or_else(|| b.icon.map(|i| icon_name(ui, i)));
                if let Some(label) = label {
                    node.set_label(label);
                }
                if let Some((choice, i)) = option {
                    node.set_selected(ui.choice_selected(choice) == i);
                }
                node.add_action(Action::Click);
                self.push(id, node)
            }
            Kind::Field(f) => {
                let role = if f.mask.is_some() {
                    Role::PasswordInput
                } else if f.multiline {
                    Role::MultilineTextInput
                } else {
                    Role::TextInput
                };
                let mut node = Node::new(role);
                let placeholder = f.placeholder.as_ref().map(|p| p.text.clone());
                if let Some(label) = named.or_else(|| label_beside(ui, id)).or_else(|| placeholder.clone()) {
                    node.set_label(label);
                }
                if let Some(p) = placeholder {
                    node.set_placeholder(p);
                }
                match f.mask {
                    Some(m) => node.set_value(std::iter::repeat_n(m, f.edit.text.chars().count()).collect::<String>()),
                    None => node.set_value(f.edit.text.clone()),
                }
                if f.invalid {
                    node.set_invalid(accesskit::Invalid::True);
                }
                node.add_action(Action::SetValue);
                node.add_action(Action::ReplaceSelectedText);
                node.add_action(Action::SetTextSelection);
                self.text_runs(id, &mut node);
                self.push(id, node)
            }
            Kind::Choice(c) => {
                let mut node = Node::new(Role::ComboBox);
                if let Some(label) = named.or_else(|| label_beside(ui, id)) {
                    node.set_label(label);
                }
                node.set_value(c.selected_text().to_string());
                node.set_expanded(ui.open.iter().any(|l| has_choice_items_of(ui, l.root, id)));
                node.add_action(Action::Click);
                node.add_action(Action::Expand);
                node.add_action(Action::Collapse);
                self.push(id, node)
            }
            Kind::Toggle(t) => {
                let mut node = Node::new(Role::Switch);
                if let Some(label) = named.or_else(|| label_beside(ui, id)) {
                    node.set_label(label);
                }
                node.set_toggled(if t.on { Toggled::True } else { Toggled::False });
                node.add_action(Action::Click);
                self.push(id, node)
            }
            Kind::Splitter(way) => {
                let mut node = Node::new(Role::Splitter);
                if let Some(name) = named {
                    node.set_label(name);
                }
                // As ARIA's separator: the way its line runs.
                node.set_orientation(if *way == Split::Vertical { accesskit::Orientation::Vertical } else { accesskit::Orientation::Horizontal });
                self.push(id, node)
            }
            Kind::Swatch(s) => {
                let mut node = Node::new(Role::RadioButton);
                let c = s.color;
                node.set_label(named.unwrap_or_else(|| format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)));
                node.set_toggled(if s.selected { Toggled::True } else { Toggled::False });
                node.add_action(Action::Click);
                self.push(id, node)
            }
            Kind::Paint(_) => match named {
                Some(name) => {
                    let mut node = Node::new(Role::Image);
                    node.set_label(name);
                    self.push(id, node)
                }
                None => Vec::new(),
            },
        }
    }
}

/// Text runs: a field's text in pieces of at most 255 characters (AccessKit's limit), one
/// or more per visual line, with every character's place and width, so screen readers can
/// move by character, word and line and follow the caret. Ids: [`text_run_id`].
const MAX_RUN: usize = 255;

/// The id of a field's `k`-th text run (never a `Ui` id).
pub fn text_run_id(field: Id, k: usize) -> NodeId {
    NodeId(1 << 62 | (field as u64) << 16 | k as u64)
}

impl Builder<'_> {
    fn text_runs(&mut self, id: Id, field_node: &mut Node) {
        let n = &self.ui.nodes[id];
        let Kind::Field(f) = &n.kind else { return };
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        let lh = f.font.line_height(f.size);
        let s = self.scale;
        // (the line's text as shown, its x and top, a line break after it)
        let mut lines: Vec<(crate::text::TextRun, f32, f32, bool)> = Vec::new();
        if f.multiline {
            let (display, _) = f.edit.display();
            for (i, l) in f.wrapped(content.w.max(1.0)).iter().enumerate() {
                let hard = display[l.end..].starts_with('\n');
                lines.push((l.run.clone(), content.x, content.y + i as f32 * lh - f.scroll_y, hard));
            }
        } else {
            // The committed text as drawn. The field keeps it shaped (with the pre-edit while
            // composing, when it differs). Reshaping it on every tree build made the settings
            // sample's tree ten times slower (0.96 against 0.09 ms in a debug build).
            let shown = f.shown(&f.edit.text);
            let run = if f.run().text == shown { f.run().clone() } else { crate::text::shape(f.font, f.size, &shown) };
            lines.push((run, f.origin(content), content.y + (content.h - lh) / 2.0, false));
        }
        // Each run: its id and the global index of its first character.
        let mut runs: Vec<(NodeId, usize, usize)> = Vec::new();
        let mut kids = Vec::new();
        let mut global = 0usize;
        for (run, x0, top, hard) in &lines {
            let mut chars: Vec<(char, f32, f32)> = run.text.char_indices().map(|(b, c)| {
                let x = run.x_of(b);
                (c, x, run.x_of(b + c.len_utf8()) - x)
            }).collect();
            if *hard {
                chars.push(('\n', run.width, 0.0));
            }
            let pieces: Vec<&[(char, f32, f32)]> = if chars.is_empty() { vec![&chars[..]] } else { chars.chunks(MAX_RUN).collect() };
            for piece in pieces {
                let k = runs.len();
                let rid = text_run_id(id, k);
                let left = piece.first().map_or(0.0, |c| c.1);
                let right = piece.last().map_or(0.0, |c| c.1 + c.2);
                let mut node = Node::new(Role::TextRun);
                node.set_bounds(accesskit::Rect { x0: ((x0 + left) * s) as f64, y0: (top * s) as f64, x1: ((x0 + right.max(left)) * s) as f64, y1: ((top + lh) * s) as f64 });
                node.set_value(piece.iter().map(|c| c.0).collect::<String>());
                node.set_character_lengths(piece.iter().map(|c| c.0.len_utf8() as u8).collect::<Vec<u8>>());
                node.set_character_positions(piece.iter().map(|c| (c.1 - left) * s).collect::<Vec<f32>>());
                node.set_character_widths(piece.iter().map(|c| c.2 * s).collect::<Vec<f32>>());
                let words: Vec<u8> = (0..piece.len()).filter(|&i| !piece[i].0.is_whitespace() && (i == 0 || piece[i - 1].0.is_whitespace())).map(|i| i as u8).collect();
                node.set_word_starts(words);
                node.set_text_direction(accesskit::TextDirection::LeftToRight);
                self.nodes.push((rid, node));
                runs.push((rid, global, piece.len()));
                kids.push(rid);
                global += piece.len();
            }
        }
        field_node.set_children(kids);
        if f.edit.preedit.is_empty() {
            let text = &f.edit.text;
            let at = |b: usize| {
                let c = text.get(..b.min(text.len())).map_or(0, |p| p.chars().count());
                let (rid, start, len) = runs.iter().copied().find(|&(_, st, len)| c < st + len).unwrap_or(*runs.last().unwrap());
                accesskit::TextPosition { node: rid, character_index: (c - start).min(len) }
            };
            field_node.set_text_selection(accesskit::TextSelection { anchor: at(f.edit.anchor), focus: at(f.edit.caret) });
        }
    }
}

fn icon_name(ui: &Ui, i: Icon) -> String {
    let c = &ui.captions;
    match i {
        Icon::Minimize => c.minimize.clone(),
        Icon::Maximize => c.maximize.clone(),
        Icon::Restore => c.restore.clone(),
        Icon::Close => c.close.clone(),
    }
}

/// A virtual list's selected row, when it is on screen (so it has a node).
fn selected_row(ui: &Ui, list: Id) -> Option<Id> {
    match &ui.nodes.get(list)?.kind {
        Kind::List { virt: Some(v), .. } => {
            let sel = v.selected?;
            v.slots.iter().find(|s| s.1 == Some(sel)).map(|s| s.0).filter(|&r| ui.nodes[r].visible)
        }
        _ => None,
    }
}

fn inside_list(ui: &Ui, id: Id) -> bool {
    let mut at = ui.nodes[id].parent;
    while let Some(p) = at {
        if matches!(ui.nodes[p].kind, Kind::List { .. }) {
            return true;
        }
        at = ui.nodes[p].parent;
    }
    false
}

/// The layer is a choice's popup.
fn has_choice_items(ui: &Ui, root: Id) -> bool {
    ui.choice_items.values().any(|&(c, _)| has_choice_items_of(ui, root, c))
}

/// The layer is this choice's popup.
fn has_choice_items_of(ui: &Ui, root: Id, choice: Id) -> bool {
    matches!(&ui.nodes[choice].kind, Kind::Choice(c) if c.popup == Some(root))
}

/// The visible texts under `id`, in tree order.
fn texts(ui: &Ui, id: Id) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![id];
    while let Some(n) = stack.pop() {
        let node = &ui.nodes[n];
        if !node.visible {
            continue;
        }
        match &node.kind {
            Kind::Text(l) if !l.run.text.trim().is_empty() => out.push(l.run.text.clone()),
            Kind::Paragraph(p) => out.push(p.text().to_string()),
            _ => {}
        }
        stack.extend(node.children.iter().rev());
    }
    out
}

/// A column header's name: its texts, or its button's label.
fn header_name(ui: &Ui, id: Id) -> String {
    match &ui.nodes[id].kind {
        Kind::Button(b) => b.label.run.text.clone(),
        _ => texts(ui, id).join(" "),
    }
}

fn first_text(ui: &Ui, id: Id) -> Option<String> {
    texts(ui, id).into_iter().next()
}

/// The first text in the nearest earlier sibling, unless another control comes first.
fn label_beside(ui: &Ui, id: Id) -> Option<String> {
    let parent = ui.nodes[id].parent?;
    let kids = &ui.nodes[parent].children;
    let at = kids.iter().position(|&k| k == id)?;
    for &k in kids[..at].iter().rev() {
        if ui.is_focusable(k) || has_control(ui, k) {
            return None;
        }
        if let Some(t) = first_text(ui, k) {
            return Some(t);
        }
    }
    None
}

fn has_control(ui: &Ui, id: Id) -> bool {
    ui.nodes[id].children.iter().any(|&k| ui.is_focusable(k) || has_control(ui, k))
}

/// A clipboard for actions that edit text through the field's own key handling.
struct NoClip;
impl crate::widgets::Clipboard for NoClip {
    fn get(&mut self) -> Option<String> {
        None
    }
    fn set(&mut self, _: &str) {}
}

/// Does what a screen reader asked, as the matching click or key would, and returns the
/// events the app should get (the window dispatches them like any other).
pub fn apply(ui: &mut Ui, req: &ActionRequest) -> Vec<UiEvent> {
    let Some(id) = ui_id(req.target_node) else {
        return Vec::new();
    };
    if id >= ui.nodes.len() || (!ui.nodes[id].visible && ui.nodes[id].parent.is_none() && !ui.open.iter().any(|l| l.root == id)) {
        return Vec::new();
    }
    let mut ev = Vec::new();
    match req.action {
        Action::Focus => {
            if ui.is_focusable(id) {
                ui.focus(Some(id), true);
                ui.scroll_into_view(id);
            } else if let Some((list, i)) = virtual_row(ui, id) {
                ui.focus(Some(list), true);
                select(ui, list, i, &mut ev);
            }
        }
        Action::ScrollIntoView => match virtual_row(ui, id) {
            Some((list, i)) => ui.scroll_to_row(list, i),
            None => ui.scroll_into_view(id),
        },
        Action::Click => {
            if let Some((list, i)) = virtual_row(ui, id) {
                select(ui, list, i, &mut ev);
            } else if ui.menu_items.contains_key(&id) {
                ev.extend(ui.activate_opt(id));
            } else if ui.choice_items.contains_key(&id) {
                // An option of an open popup: pick it as Enter on it would.
                ui.focus(Some(id), true);
                ev.extend(ui.key(Key::Enter, Mods::NONE, &mut NoClip));
            } else {
                match &ui.nodes[id].kind {
                    Kind::Button(_) => ev.push(UiEvent::Clicked(id)),
                    Kind::Column | Kind::Row if ui.nodes[id].style.click => ev.push(UiEvent::Clicked(id)),
                    Kind::Toggle(t) => {
                        let on = !t.on;
                        ui.set_toggle(id, on);
                        ev.push(UiEvent::Changed(id));
                    }
                    Kind::Swatch(_) => {
                        if ui.select_swatch(id) {
                            ev.push(UiEvent::Changed(id));
                        }
                    }
                    Kind::Choice(_) => {
                        ui.focus(Some(id), true);
                        ui.open_choice(id);
                    }
                    _ => {}
                }
            }
        }
        Action::Expand => {
            if ui.menu_items.get(&id).is_some_and(|mi| mi.submenu_items.is_some() && mi.disabled_reason.is_none()) {
                ui.open_submenu_for(id);
            } else if matches!(ui.nodes[id].kind, Kind::Choice(_)) && !ui.open.iter().any(|l| has_choice_items_of(ui, l.root, id)) {
                ui.focus(Some(id), true);
                ui.open_choice(id);
            }
        }
        Action::Collapse => {
            if let Some(sub) = ui.menu_items.get(&id).and_then(|mi| mi.submenu_overlay) {
                if ui.is_open(sub) {
                    ui.close(sub);
                }
            } else if let Some(root) = ui.open.iter().find(|l| has_choice_items_of(ui, l.root, id)).map(|l| l.root) {
                ui.close(root);
            }
        }
        Action::SetValue => {
            if let (Kind::Field(_), Some(ActionData::Value(v))) = (&ui.nodes[id].kind, &req.data) {
                ui.set_field_text(id, v);
                ev.push(UiEvent::Changed(id));
            }
        }
        Action::SetTextSelection => {
            if let (Kind::Field(_), Some(ActionData::SetTextSelection(sel))) = (&ui.nodes[id].kind, &req.data) {
                // The runs as the reader saw them: where each starts, in characters.
                let mut b = Builder { ui, scale: 1.0, nodes: Vec::new(), emitted: Vec::new() };
                let mut scratch = Node::new(Role::TextInput);
                b.text_runs(id, &mut scratch);
                let mut starts = std::collections::HashMap::new();
                let mut total = 0usize;
                for &k in scratch.children() {
                    starts.insert(k, total);
                    total += b.nodes.iter().find(|(n, _)| *n == k).and_then(|(_, n)| n.value()).map_or(0, |v| v.chars().count());
                }
                let byte = |p: &accesskit::TextPosition| -> Option<usize> {
                    let c = starts.get(&p.node)? + p.character_index;
                    let Kind::Field(f) = &ui.nodes[id].kind else { return None };
                    Some(f.edit.text.char_indices().nth(c).map_or(f.edit.text.len(), |(i, _)| i))
                };
                if let (Some(a), Some(c)) = (byte(&sel.anchor), byte(&sel.focus)) {
                    if ui.focused != Some(id) {
                        ui.focus(Some(id), true);
                    }
                    ui.set_field_selection(id, a, c);
                }
            }
        }
        Action::ReplaceSelectedText => {
            if let (Kind::Field(_), Some(ActionData::Value(v))) = (&ui.nodes[id].kind, &req.data) {
                if ui.focused != Some(id) {
                    ui.focus(Some(id), true);
                }
                ev.extend(ui.insert_text(v));
            }
        }
        _ => {}
    }
    ev
}

/// A pooled row of a virtual list: (the list, the item it shows).
fn virtual_row(ui: &Ui, id: Id) -> Option<(Id, usize)> {
    let list = ui.nodes[id].parent?;
    if let (Some(p), true) = (ui.nodes[list].parent, !matches!(ui.nodes[list].kind, Kind::List { .. })) {
        // A table's cell: its row's.
        if ui.columns.contains_key(&p) {
            return virtual_row(ui, list);
        }
    }
    match &ui.nodes[list].kind {
        Kind::List { virt: Some(v), .. } => v.slots.iter().find(|s| s.0 == id).and_then(|s| s.1).map(|i| (list, i)),
        _ => None,
    }
}

fn select(ui: &mut Ui, list: Id, i: usize, ev: &mut Vec<UiEvent>) {
    if ui.virtual_selected(list) != Some(i) {
        ui.select_row(list, Some(i));
        ev.push(UiEvent::Changed(list));
    }
}

/// The tree as indented text, one node per line: role, name, value and states, with bounds
/// in logical pixels. Tests compare it with an approved file, like a picture.
pub fn dump(ui: &Ui, title: &str) -> String {
    let up = tree_update(ui, 1.0, title);
    let map: std::collections::HashMap<NodeId, &Node> = up.nodes.iter().map(|(id, n)| (*id, n)).collect();
    let mut out = String::new();
    fn line(out: &mut String, map: &std::collections::HashMap<NodeId, &Node>, id: NodeId, focus: NodeId, depth: usize) {
        let n = map[&id];
        let _ = write!(out, "{}{:?}", "  ".repeat(depth), n.role());
        if let Some(l) = n.label() {
            let _ = write!(out, " {l:?}");
        }
        if let Some(v) = n.value() {
            let _ = write!(out, " value={v:?}");
        }
        if let Some(p) = n.placeholder() {
            let _ = write!(out, " placeholder={p:?}");
        }
        match n.toggled() {
            Some(Toggled::True) => out.push_str(" on"),
            Some(Toggled::False) => out.push_str(" off"),
            _ => {}
        }
        if n.is_selected() == Some(true) {
            out.push_str(" selected");
        }
        if let Some(e) = n.is_expanded() {
            out.push_str(if e { " expanded" } else { " collapsed" });
        }
        if let (Some(p), Some(s)) = (n.position_in_set(), n.size_of_set()) {
            let _ = write!(out, " {p}/{s}");
        }
        if let (Some(r), Some(c)) = (n.row_count(), n.column_count()) {
            let _ = write!(out, " rows={r} cols={c}");
        }
        if let Some(c) = n.column_index() {
            let _ = write!(out, " col={c}");
        }
        if let Some(l) = n.language() {
            let _ = write!(out, " lang={l}");
        }
        if let Some(sel) = n.text_selection() {
            let at = |p: accesskit::TextPosition| format!("{:?}:{}", p.node, p.character_index).replace(&format!("{:?}", text_run_id(ui_id(id).unwrap_or(0), 0)), "run0");
            if sel.anchor == sel.focus {
                let _ = write!(out, " caret={}", at(sel.focus));
            } else {
                let _ = write!(out, " selection={}..{}", at(sel.anchor), at(sel.focus));
            }
        }
        if let Some(cur) = n.active_descendant() {
            let label = map.get(&cur).and_then(|c| c.label().map(str::to_string).or_else(|| c.value().map(str::to_string))).unwrap_or_default();
            let short: String = label.chars().take(24).collect();
            let _ = write!(out, " current={short:?}");
        }
        if let Some(l) = n.live() {
            let _ = write!(out, " live={l:?}");
        }
        if n.invalid().is_some() {
            out.push_str(" invalid");
        }
        if n.is_disabled() {
            out.push_str(" disabled");
        }
        if let Some(d) = n.description() {
            let _ = write!(out, " desc={d:?}");
        }
        if n.is_modal() {
            out.push_str(" modal");
        }
        if id == focus {
            out.push_str(" FOCUSED");
        }
        if let Some(b) = n.bounds() {
            let r = Rect::new(b.x0 as f32, b.y0 as f32, (b.x1 - b.x0) as f32, (b.y1 - b.y0) as f32);
            let _ = write!(out, " @{},{} {}x{}", r.x.round(), r.y.round(), r.w.round(), r.h.round());
        }
        out.push('\n');
        for &k in n.children() {
            line(out, map, k, focus, depth + 1);
        }
    }
    line(&mut out, &map, WINDOW, up.focus, 0);
    out
}
