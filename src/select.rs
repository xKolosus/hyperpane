//! Selecting text that is not in a field: conversations, documents, logs.
//!
//! An app marks a container with [`Ui::select_area`] and the text nodes inside it with [`Ui::set_selectable`] (paragraphs)
//! or [`Ui::set_selectable_text`] (text a `custom` node draws). A drag then selects across all of them, a double click
//! takes the word, a triple click the line, Shift+click extends, and Ctrl+C copies unless the focused field has a
//! selection of its own. [`UiEvent::Selection`] says when the button went down and came up.

use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use crate::canvas::{Canvas, Color, Rect};
use crate::widgets::{Id, Kind, Ui, UiEvent};

/// Text drawn by an app's own node, told to [`Ui::set_selectable_text`]. `r` is the node's rectangle in the window.
pub trait SelectText {
    /// The text as it is copied.
    fn text(&self) -> &str;
    /// The char boundary nearest to a point.
    fn byte_at(&self, r: Rect, x: f32, y: f32) -> usize;
    /// What the bytes `from..to` cover on screen, a rectangle a line.
    fn rects(&self, r: Rect, from: usize, to: usize) -> Vec<Rect>;
    /// Where the link under a point leads, if there is one there.
    fn link_at(&self, _r: Rect, _x: f32, _y: f32) -> Option<String> {
        None
    }
}

/// A place in a selectable node's text: a byte offset on a char boundary.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextPos {
    pub node: Id,
    pub byte: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Unit {
    #[default]
    Char,
    Word,
    Line,
}

#[derive(Clone, Copy)]
struct Selection {
    area: Id,
    anchor: TextPos,
    focus: TextPos,
}

/// A third press this soon after a double click, this near to it, is a triple click.
const TRIPLE: (Duration, f32) = (Duration::from_millis(500), 4.0);
/// Scrolling while a drag is held outside the area: pixels a second for each pixel outside, and its limits.
const SCROLL: (f32, f32, f32) = (12.0, 120.0, 2400.0);

#[derive(Default)]
pub(crate) struct Selecting {
    areas: Vec<Id>,
    texts: HashMap<Id, Option<Rc<dyn SelectText>>>,
    /// What is copied before a text, and between it and the next.
    joins: HashMap<Id, (String, String)>,
    now: Option<Selection>,
    /// What each node of the selection has selected, for painting.
    marked: HashMap<Id, (usize, usize)>,
    unit: Unit,
    /// The first press's char, word or line: a drag back over it keeps it.
    grab: Option<(TextPos, TextPos)>,
    held: Option<Id>,
    /// The link under the pointer, and the one the button went down on.
    link: Option<(Id, String)>,
    link_pressed: Option<(Id, String)>,
    pointer: (f32, f32),
    pub(crate) doubled: Option<(Instant, f32, f32)>,
    color: Option<Color>,
}

impl Selecting {
    /// `id` is gone: so is the selection when it began or ended there. Returns the nodes it is no longer drawn on.
    pub(crate) fn forget(&mut self, id: Id) -> Vec<Id> {
        let mut left = Vec::new();
        self.link = self.link.take().filter(|l| l.0 != id);
        self.link_pressed = self.link_pressed.take().filter(|l| l.0 != id);
        if self.texts.remove(&id).is_some() {
            self.joins.remove(&id);
            self.marked.remove(&id);
            if self.now.is_some_and(|s| s.anchor.node == id || s.focus.node == id) {
                self.now = None;
                self.grab = None;
                left = self.marked.drain().map(|m| m.0).collect();
            }
        }
        if self.areas.contains(&id) {
            self.areas.retain(|&a| a != id);
            self.held = self.held.filter(|&a| a != id);
        }
        left
    }
}

/// The largest char boundary not after `b`.
fn boundary(s: &str, b: usize) -> usize {
    (0..=b.min(s.len())).rev().find(|&i| s.is_char_boundary(i)).unwrap_or(0)
}

/// The word at `b`: letters, digits and `_`; or the run of spaces or of other signs there.
fn word_at(s: &str, b: usize) -> (usize, usize) {
    let class = |c: char| if c.is_alphanumeric() || c == '_' { 0 } else if c == '\n' { 1 } else if c.is_whitespace() { 2 } else { 3 };
    let b = boundary(s, b);
    let next = s[b..].chars().next();
    let prev = s[..b].chars().next_back();
    // At the end of a word, that word: a click there is nearer to it than to the space after.
    let Some(kind) = (match (prev.map(class), next.map(class)) {
        (Some(0), _) => Some(0),
        (p, None) => p,
        (_, n) => n,
    }) else {
        return (b, b);
    };
    let from = s[..b].char_indices().rev().take_while(|(_, c)| class(*c) == kind).last().map_or(b, |(i, _)| i);
    let to = s[b..].char_indices().find(|(_, c)| class(*c) != kind).map_or(s.len(), |(i, _)| b + i);
    (from, to)
}

fn line_at(s: &str, b: usize) -> (usize, usize) {
    let b = boundary(s, b);
    (s[..b].rfind('\n').map_or(0, |i| i + 1), s[b..].find('\n').map_or(s.len(), |i| b + i))
}

impl Ui {
    /// Text marked with [`Ui::set_selectable`] inside `id` (a column or a list) can be selected with the mouse.
    pub fn select_area(&mut self, id: Id) {
        if !self.select.areas.contains(&id) {
            self.select.areas.push(id);
        }
    }

    /// A paragraph whose text can be selected, inside a [`Ui::select_area`].
    pub fn set_selectable(&mut self, id: Id) {
        self.select.texts.insert(id, None);
    }

    /// The text a `custom` node draws, so that it can be selected.
    pub fn set_selectable_text(&mut self, id: Id, text: Rc<dyn SelectText>) {
        self.select.texts.insert(id, Some(text));
    }

    /// How a selectable node is copied together with others: `lead` before it when it is copied from its start (a list's
    /// "- "), and `gap` between it and the next text when that one says the same. Without this, a blank line between.
    pub fn set_copied_as(&mut self, id: Id, lead: &str, gap: &str) {
        self.select.joins.insert(id, (lead.into(), gap.into()));
    }

    /// The colour laid over selected text: see-through, as the text is under it. By default the theme's accent.
    pub fn set_text_selection_color(&mut self, c: Color) {
        self.select.color = Some(c);
    }

    /// Whether the button is held on a selection: the time to run the frame clock and call [`Ui::scroll_selection`].
    pub fn selecting_text(&self) -> bool {
        self.select.held.is_some()
    }

    /// Where the selection was begun and where it ends, in that order, which may be backwards.
    pub fn text_selection(&self) -> Option<(TextPos, TextPos)> {
        self.select.now.filter(|s| s.anchor != s.focus).map(|s| (s.anchor, s.focus))
    }

    /// Selects from `anchor` to `focus`: to put a selection back after rebuilding the nodes, also in the middle of a drag.
    pub fn select_text(&mut self, area: Id, anchor: TextPos, focus: TextPos) {
        self.select.now = Some(Selection { area, anchor, focus });
        self.select.grab = Some((anchor, anchor));
        self.remark();
    }

    pub fn clear_text_selection(&mut self) {
        self.select.now = None;
        self.select.grab = None;
        self.remark();
    }

    /// The text of a selectable node.
    pub fn selectable_text(&self, id: Id) -> &str {
        match self.select.texts.get(&id) {
            Some(Some(t)) => t.text(),
            _ => self.nodes[id].text(),
        }
    }

    /// The selectable nodes inside `area` (itself too), in reading order.
    pub fn selectable_in(&self, area: Id) -> Vec<Id> {
        let mut out = Vec::new();
        let mut stack = vec![area];
        while let Some(id) = stack.pop() {
            let n = &self.nodes[id];
            if !n.visible {
                continue;
            }
            if self.select.texts.contains_key(&id) {
                out.push(id);
            }
            stack.extend(n.children.iter().rev());
        }
        out
    }

    /// The selection's nodes in reading order with the bytes selected in each.
    fn sel_ranges(&self) -> Vec<(Id, usize, usize)> {
        let Some(s) = self.select.now else { return Vec::new() };
        let order = self.selectable_in(s.area);
        let at = |p: TextPos| order.iter().position(|&n| n == p.node).map(|i| (i, p.byte));
        let (Some(a), Some(b)) = (at(s.anchor), at(s.focus)) else { return Vec::new() };
        let (a, b) = if a <= b { (a, b) } else { (b, a) };
        (a.0..=b.0)
            .map(|i| {
                let t = self.selectable_text(order[i]);
                let from = if i == a.0 { boundary(t, a.1) } else { 0 };
                let to = if i == b.0 { boundary(t, b.1) } else { t.len() };
                (order[i], from, to.max(from))
            })
            .collect()
    }

    /// Works out what is selected in each node and repaints the ones where it changed.
    fn remark(&mut self) {
        let new: HashMap<Id, (usize, usize)> = self.sel_ranges().into_iter().filter(|r| r.1 < r.2).map(|(id, a, b)| (id, (a, b))).collect();
        let old = std::mem::replace(&mut self.select.marked, new);
        let changed: Vec<Id> = old
            .keys()
            .chain(self.select.marked.keys())
            .copied()
            .filter(|id| old.get(id) != self.select.marked.get(id))
            .collect();
        for id in changed {
            self.mark_dirty(id);
        }
    }

    /// The selected text as it is copied.
    pub fn selected_text(&self) -> Option<String> {
        let ranges: Vec<_> = self.sel_ranges().into_iter().filter(|r| r.1 < r.2).collect();
        let join = |id: Id| self.select.joins.get(&id).map_or(("", "\n\n"), |j| (j.0.as_str(), j.1.as_str()));
        let mut out = String::new();
        for (i, &(id, a, b)) in ranges.iter().enumerate() {
            if i > 0 {
                let before = join(ranges[i - 1].0).1;
                out.push_str(if before == join(id).1 { before } else { "\n\n" });
            }
            if a == 0 && ranges.len() > 1 {
                out.push_str(join(id).0);
            }
            out.push_str(&self.selectable_text(id)[a..b]);
        }
        (!out.is_empty()).then_some(out)
    }

    fn area_at(&self, x: f32, y: f32) -> Option<Id> {
        if self.select.areas.is_empty() {
            return None;
        }
        let mut at = self.hit(x, y);
        while let Some(id) = at {
            if self.select.areas.contains(&id) {
                return Some(id);
            }
            at = self.nodes[id].parent;
        }
        None
    }

    /// Whether a point is on text that can be selected.
    pub(crate) fn on_selectable(&self, x: f32, y: f32) -> bool {
        !self.select.areas.is_empty() && self.hit(x, y).is_some_and(|id| self.select.texts.contains_key(&id)) && self.area_at(x, y).is_some()
    }

    /// Where the link under the pointer leads; [`UiEvent::LinkHovered`] says when that changes.
    pub fn hovered_link(&self) -> Option<&str> {
        self.select.link.as_ref().map(|l| l.1.as_str())
    }

    fn link_under(&self, x: f32, y: f32) -> Option<(Id, String)> {
        let id = self.hit(x, y)?;
        let link = self.select.texts.get(&id)?.as_ref()?.link_at(self.nodes[id].rect, x, y)?;
        self.area_at(x, y).map(|_| (id, link))
    }

    /// The pointer is at a point, over text only if `text`. Whether it is on a link.
    pub(crate) fn hover_link(&mut self, text: bool, x: f32, y: f32) -> bool {
        let link = if text { self.link_under(x, y) } else { None };
        if link != self.select.link {
            self.select.link = link;
            self.push_event(UiEvent::LinkHovered);
        }
        self.select.link.is_some()
    }

    /// The place in the area's text nearest to a point. Above a text is its start and below it its end.
    fn text_pos(&self, area: Id, x: f32, y: f32) -> Option<TextPos> {
        let away = |lo: f32, hi: f32, v: f32| (lo - v).max(v - hi).max(0.0);
        let far = |id: &Id| {
            let r = self.nodes[*id].rect;
            (away(r.y, r.bottom(), y), away(r.x, r.right(), x))
        };
        let node = self.selectable_in(area).into_iter().filter(|&id| !self.nodes[id].rect.is_empty()).min_by(|a, b| {
            let (a, b) = (far(a), far(b));
            a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1))
        })?;
        let r = self.nodes[node].rect;
        let byte = if y < r.y {
            0
        } else if y > r.bottom() {
            self.selectable_text(node).len()
        } else {
            match (&self.select.texts[&node], &self.nodes[node].kind) {
                (Some(t), _) => t.byte_at(r, x, y),
                (None, Kind::Paragraph(p)) => p.select_byte_at(self.nodes[node].content(), x, y),
                _ => 0,
            }
        };
        Some(TextPos { node, byte: boundary(self.selectable_text(node), byte) })
    }

    fn unit_at(&self, p: TextPos) -> (TextPos, TextPos) {
        let t = self.selectable_text(p.node);
        let (a, b) = match self.select.unit {
            Unit::Char => (p.byte, p.byte),
            Unit::Word => word_at(t, p.byte),
            Unit::Line => line_at(t, p.byte),
        };
        (TextPos { byte: a, ..p }, TextPos { byte: b, ..p })
    }

    /// Whether a press is the third of a triple click: soon after a double click, in the same place.
    pub(crate) fn is_triple(&mut self, x: f32, y: f32, double: bool) -> bool {
        let last = std::mem::replace(&mut self.select.doubled, double.then(|| (Instant::now(), x, y)));
        !double && last.is_some_and(|(at, dx, dy)| at.elapsed() < TRIPLE.0 && (dx - x).abs() <= TRIPLE.1 && (dy - y).abs() <= TRIPLE.1)
    }

    /// A press nothing else took. Whether it was on an area.
    pub(crate) fn select_down(&mut self, x: f32, y: f32, shift: bool, double: bool) -> bool {
        let Some(area) = self.area_at(x, y) else { return false };
        let triple = self.is_triple(x, y, double);
        self.select.unit = if double { Unit::Word } else if triple { Unit::Line } else { Unit::Char };
        self.select.held = Some(area);
        self.select.pointer = (x, y);
        self.select.link_pressed = if shift || double || triple { None } else { self.link_under(x, y) };
        if shift && self.select.now.is_some_and(|s| s.area == area) {
            self.select_to(x, y);
        } else {
            self.select.grab = self.text_pos(area, x, y).map(|p| self.unit_at(p));
            self.select.now = self.select.grab.map(|(anchor, focus)| Selection { area, anchor, focus });
            self.remark();
        }
        self.push_event(UiEvent::Selection(area));
        true
    }

    /// The pointer moved with the button held.
    pub(crate) fn select_move(&mut self, x: f32, y: f32) {
        self.select.pointer = (x, y);
        self.select_to(x, y);
    }

    /// Selects from the first press to the point, in whole words or lines after a double or triple click.
    fn select_to(&mut self, x: f32, y: f32) {
        let (Some(s), Some((from, to))) = (self.select.now, self.select.grab) else { return };
        // What is scrolled out of view is reached by scrolling, not by pointing past the edge.
        let v = self.nodes[s.area].vis;
        let y = y.clamp(v.y, (v.bottom() - 1.0).max(v.y));
        let Some((a, b)) = self.text_pos(s.area, x, y).map(|p| self.unit_at(p)) else { return };
        let order = self.selectable_in(s.area);
        let at = |p: TextPos| (order.iter().position(|&n| n == p.node), p.byte);
        let (anchor, focus) = if at(a) < at(from) { (to, a) } else { (from, if at(b) < at(to) { to } else { b }) };
        if (anchor, focus) != (s.anchor, s.focus) {
            self.select.now = Some(Selection { anchor, focus, ..s });
            self.remark();
        }
    }

    /// The button came up. On the link it went down on, with nothing selected in between, that is a click.
    pub(crate) fn select_up(&mut self, x: f32, y: f32) -> Option<UiEvent> {
        let done = UiEvent::Selection(self.select.held.take()?);
        let pressed = self.select.link_pressed.take().filter(|_| self.select.now.is_none_or(|s| s.anchor == s.focus));
        if pressed.is_none() || pressed != self.link_under(x, y) {
            return Some(done);
        }
        self.push_event(done);
        self.select.link = pressed;
        Some(UiEvent::LinkClicked)
    }

    /// Scrolls the area while a selection is held above or below it: call it once a frame, `dt` seconds apart, while
    /// [`Ui::selecting_text`]. Whether it scrolled.
    pub fn scroll_selection(&mut self, dt: f32) -> bool {
        let Some(area) = self.select.held else { return false };
        let ((x, y), v) = (self.select.pointer, self.nodes[area].vis);
        let past = (y - v.bottom()).max(0.0) - (v.y - y).max(0.0);
        if past == 0.0 || !matches!(self.nodes[area].kind, Kind::List { .. }) {
            return false;
        }
        self.select_to(x, y);
        let by = past.signum() * (past.abs() * SCROLL.0).clamp(SCROLL.1, SCROLL.2) * dt;
        self.scroll_by(area, by)
    }

    /// Lays the selection over node `id`, after what it draws.
    pub(crate) fn paint_selection(&self, id: Id, c: &mut dyn Canvas) {
        let Some(&(from, to)) = self.select.marked.get(&id) else { return };
        let n = &self.nodes[id];
        let rects = match (self.select.texts.get(&id), &n.kind) {
            (Some(Some(t)), _) => t.rects(n.rect, from, to),
            (_, Kind::Paragraph(p)) => p.select_rects(n.content(), from, to),
            _ => return,
        };
        let color = self.select.color.unwrap_or(self.theme.accent.alpha(80));
        for r in rects {
            c.fill_rect(r, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_is_letters_or_the_signs_or_spaces_there() {
        let s = "let añb_1 = f(x);\nend";
        let at = |w: &str| s.find(w).unwrap();
        assert_eq!(word_at(s, at("ñ")), (4, 4 + "añb_1".len()));
        assert_eq!(word_at(s, 3), (0, 3), "the end of a word is that word");
        assert_eq!(&s[word_at(s, at(");") + 1).0..word_at(s, at(");") + 1).1], ");");
        assert_eq!(word_at("", 0), (0, 0));
        assert_eq!(line_at(s, 6), (0, at("\n")));
        assert_eq!(line_at(s, s.len()), (at("end"), s.len()));
        assert_eq!(boundary("ñ", 1), 0, "never inside a char");
    }
}
