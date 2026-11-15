//! A tiny retained widget set: text, rectangle (any node with a fill), button, single-line
//! text field, choice (one of a few options), scrolling list, custom paint (charts, images),
//! laid out in rows and columns. Nodes live in one arena; the app keeps their ids and changes
//! them through `Ui`. Nodes can be inserted at a position, moved and removed (their slots are
//! reused), so lists of rows can change while the app runs.
//!
//! Damage tracking: every layout compares each node's rectangle with the last one and
//! collects what changed (or was marked dirty) as damaged regions; the window repaints only
//! those, clipped to the region.

use crate::canvas::{Canvas, Color, Rect};
use crate::text::{shape, Font, TextRun};
use crate::textedit::TextEdit;
use crate::theme::Theme;
use std::rc::Rc;

pub type Id = usize;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    /// A share of the free space along the parent's axis (or all of it across).
    Fill(f32),
    /// The content's size.
    Auto,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

#[derive(Clone, Debug)]
pub struct Style {
    pub w: Len,
    pub h: Len,
    /// Left, top, right, bottom.
    pub pad: [f32; 4],
    pub gap: f32,
    pub fill: Option<Color>,
    pub radius: f32,
    pub border: Option<(f32, Color)>,
    /// How children sit across the axis (rows: vertically).
    pub cross: Align,
    /// How children sit along the axis when nothing fills.
    pub main: Align,
    /// A click on the node (or on a text inside it) is reported as `UiEvent::Clicked`, as
    /// for a button, without the node taking the keyboard: rows of a table.
    pub click: bool,
}

impl Default for Style {
    fn default() -> Style {
        Style { w: Len::Auto, h: Len::Auto, pad: [0.0; 4], gap: 0.0, fill: None, radius: 0.0, border: None, cross: Align::Start, main: Align::Start, click: false }
    }
}

impl Style {
    pub fn new() -> Style {
        Style::default()
    }
    pub fn w(mut self, w: Len) -> Self {
        self.w = w;
        self
    }
    pub fn h(mut self, h: Len) -> Self {
        self.h = h;
        self
    }
    pub fn size(self, w: f32, h: f32) -> Self {
        self.w(Len::Px(w)).h(Len::Px(h))
    }
    pub fn pad(mut self, l: f32, t: f32, r: f32, b: f32) -> Self {
        self.pad = [l, t, r, b];
        self
    }
    pub fn pad_all(self, v: f32) -> Self {
        self.pad(v, v, v, v)
    }
    pub fn gap(mut self, g: f32) -> Self {
        self.gap = g;
        self
    }
    pub fn fill(mut self, c: Color) -> Self {
        self.fill = Some(c);
        self
    }
    pub fn radius(mut self, r: f32) -> Self {
        self.radius = r;
        self
    }
    pub fn border(mut self, w: f32, c: Color) -> Self {
        self.border = Some((w, c));
        self
    }
    pub fn cross(mut self, a: Align) -> Self {
        self.cross = a;
        self
    }
    pub fn main(mut self, a: Align) -> Self {
        self.main = a;
        self
    }
    /// Reports clicks on this node (see `click`).
    pub fn clickable(mut self) -> Self {
        self.click = true;
        self
    }
}

pub struct Label {
    pub font: Font,
    pub size: f32,
    pub color: Color,
    pub align: Align,
    pub run: TextRun,
}

impl Label {
    pub fn new(text: &str, font: Font, size: f32, color: Color) -> Label {
        Label { font, size, color, align: Align::Start, run: shape(font, size, text) }
    }
    pub fn align(mut self, a: Align) -> Label {
        self.align = a;
        self
    }
    pub fn text(&self) -> &str {
        &self.run.text
    }
    fn draw(&self, c: &mut dyn Canvas, r: Rect) {
        self.draw_as(c, r, self.color, self.align);
    }
    fn draw_as(&self, c: &mut dyn Canvas, r: Rect, color: Color, align: Align) {
        let lh = self.font.line_height(self.size);
        let baseline = r.y + (r.h - lh) / 2.0 + self.font.ascent(self.size);
        let x = match align {
            Align::Start => r.x,
            Align::Center => r.x + (r.w - self.run.width) / 2.0,
            Align::End => r.right() - self.run.width,
        };
        c.draw_text(&self.run, x, baseline, color);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    Minimize,
    Maximize,
    Restore,
    Close,
}

pub struct Button {
    pub label: Label,
    pub icon: Option<Icon>,
    pub hover_fill: Color,
    pub press_fill: Color,
    /// Label colour while hovered (the close button turns white).
    pub hover_ink: Option<Color>,
    pub focusable: bool,
}

pub struct Field {
    pub edit: TextEdit,
    pub font: Font,
    pub size: f32,
    pub color: Color,
    pub align: Align,
    pub invalid: bool,
    /// Draw the accent border while focused (off when the app frames the field itself).
    pub focus_ring: bool,
    /// Shown in `placeholder_color` while the field is empty.
    pub placeholder: Option<TextRun>,
    pub placeholder_color: Color,
    run: TextRun,
    scroll: f32,
}

impl Field {
    pub fn new(text: &str, font: Font, size: f32, color: Color) -> Field {
        Field {
            edit: TextEdit::new(text),
            font,
            size,
            color,
            align: Align::Start,
            invalid: false,
            focus_ring: true,
            placeholder: None,
            placeholder_color: color.alpha(130),
            run: shape(font, size, text),
            scroll: 0.0,
        }
    }
    pub fn text(&self) -> &str {
        &self.edit.text
    }
    /// A hint shown while the field is empty ("Añadir línea…").
    pub fn placeholder(mut self, text: &str, color: Color) -> Field {
        self.placeholder = Some(shape(self.font, self.size, text));
        self.placeholder_color = color;
        self
    }
    /// Left edge of the text in the field's content box.
    fn origin(&self, content: Rect) -> f32 {
        if self.align == Align::End && self.run.width <= content.w {
            content.right() - self.run.width
        } else {
            content.x - self.scroll
        }
    }
}

/// One of a few options (an IVA rate, a yes/no): Left/Right or Space change it, typing the
/// first letter or digit of an option picks it, a click moves to the next one. Each change
/// is a `UiEvent::Changed`.
pub struct Choice {
    pub font: Font,
    pub size: f32,
    pub color: Color,
    pub align: Align,
    index: usize,
    runs: Vec<TextRun>,
}

impl Choice {
    pub fn new(options: &[&str], index: usize, font: Font, size: f32, color: Color) -> Choice {
        let runs: Vec<TextRun> = options.iter().map(|o| shape(font, size, o)).collect();
        Choice { font, size, color, align: Align::Start, index: index.min(runs.len().saturating_sub(1)), runs }
    }
    pub fn align(mut self, a: Align) -> Choice {
        self.align = a;
        self
    }
    pub fn index(&self) -> usize {
        self.index
    }
    pub fn len(&self) -> usize {
        self.runs.len()
    }
    pub fn is_empty(&self) -> bool {
        self.runs.is_empty()
    }
    pub fn option(&self, i: usize) -> &str {
        self.runs.get(i).map_or("", |r| r.text.as_str())
    }
    /// Moves by `step` options, wrapping around. True if it changed.
    fn step(&mut self, step: i32) -> bool {
        let n = self.runs.len() as i32;
        if n < 2 {
            return false;
        }
        self.index = (self.index as i32 + step).rem_euclid(n) as usize;
        true
    }
    /// The next option (after the current one, wrapping) whose text starts with `typed`,
    /// ignoring case. True if it changed.
    fn pick_typed(&mut self, typed: &str) -> bool {
        let t = typed.to_lowercase();
        if t.is_empty() {
            return false;
        }
        let n = self.runs.len();
        for k in 1..=n {
            let i = (self.index + k) % n;
            if self.runs[i].text.to_lowercase().starts_with(&t) {
                let changed = i != self.index;
                self.index = i;
                return changed;
            }
        }
        false
    }
    fn widest(&self) -> f32 {
        self.runs.iter().map(|r| r.width).fold(0.0, f32::max)
    }
}

pub type PaintFn = Rc<dyn Fn(&mut dyn Canvas, Rect)>;

pub enum Kind {
    Column,
    Row,
    /// A column that scrolls vertically and clips its children.
    List {
        scroll: f32,
        content: f32,
    },
    Text(Label),
    Button(Button),
    Field(Box<Field>),
    Choice(Choice),
    /// Custom drawing through the canvas: charts, images, diagrams.
    Paint(PaintFn),
}

pub struct Node {
    pub kind: Kind,
    pub style: Style,
    pub children: Vec<Id>,
    pub parent: Option<Id>,
    /// Laid-out rectangle, logical pixels, window coordinates.
    pub rect: Rect,
    /// The part of `rect` not clipped away by a scrolling ancestor.
    pub vis: Rect,
    pub visible: bool,
    dirty: bool,
}

impl Node {
    /// The text of a text, button or field node.
    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Text(l) => l.text(),
            Kind::Button(b) => b.label.text(),
            Kind::Field(f) => f.text(),
            Kind::Choice(c) => c.option(c.index),
            _ => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiEvent {
    Clicked(Id),
    /// A field's text changed (typing, paste, undo).
    Changed(Id),
    Submit(Id),
    Cancel(Id),
}

pub trait Clipboard {
    fn get(&mut self) -> Option<String>;
    fn set(&mut self, s: &str);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    Backspace,
    Delete,
    Tab,
    Enter,
    Escape,
    Space,
    Insert,
    /// Ctrl with A, C, V, X, Y or Z (the editing shortcuts fields handle themselves).
    A,
    C,
    V,
    X,
    Y,
    Z,
    /// A function key, F1 to F24.
    F(u8),
    /// Any other letter (upper case) or digit pressed with Ctrl or Alt: Ctrl K, Ctrl 1.
    /// Without a modifier, letters and digits arrive as typed text instead.
    Char(char),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
    pub const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };
    pub const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    IBeam,
}

pub struct Ui {
    pub nodes: Vec<Node>,
    pub root: Id,
    /// Logical size of the window's client area.
    pub size: (f32, f32),
    pub theme: Theme,
    pub hovered: Option<Id>,
    pub pressed: Option<Id>,
    pub focused: Option<Id>,
    /// Focus came from the keyboard: show the ring on buttons.
    pub focus_visible: bool,
    pub caret_on: bool,
    damage: Vec<Rect>,
    selecting: bool,
    /// Slots of removed nodes, reused by the next `add`.
    free: Vec<Id>,
}

impl Ui {
    pub fn new(theme: Theme) -> Ui {
        let root = Node { kind: Kind::Column, style: Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)), children: Vec::new(), parent: None, rect: Rect::default(), vis: Rect::default(), visible: true, dirty: true };
        Ui { nodes: vec![root], root: 0, size: (0.0, 0.0), theme, hovered: None, pressed: None, focused: None, focus_visible: false, caret_on: true, damage: Vec::new(), selecting: false, free: Vec::new() }
    }

    pub fn add(&mut self, parent: Id, kind: Kind, style: Style) -> Id {
        let at = self.nodes[parent].children.len();
        self.insert(parent, at, kind, style)
    }

    /// Adds a node as the `index`-th child of `parent` (clamped to the end).
    pub fn insert(&mut self, parent: Id, index: usize, kind: Kind, style: Style) -> Id {
        let node = Node { kind, style, children: Vec::new(), parent: Some(parent), rect: Rect::default(), vis: Rect::default(), visible: true, dirty: true };
        let id = match self.free.pop() {
            Some(id) => {
                self.nodes[id] = node;
                id
            }
            None => {
                self.nodes.push(node);
                self.nodes.len() - 1
            }
        };
        let kids = &mut self.nodes[parent].children;
        kids.insert(index.min(kids.len()), id);
        id
    }

    /// Removes a node and everything under it. Its area is repainted, its slots are reused
    /// by later nodes (so the app must forget its ids), and focus, hover or press on it
    /// are dropped.
    pub fn remove(&mut self, id: Id) {
        if id == self.root || self.nodes[id].parent.is_none() {
            return;
        }
        if let Some(p) = self.nodes[id].parent {
            self.nodes[p].children.retain(|&k| k != id);
        }
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let node = &mut self.nodes[n];
            if node.visible && !node.vis.is_empty() {
                self.damage.push(node.vis);
            }
            stack.append(&mut node.children);
            node.kind = Kind::Column;
            node.parent = None;
            node.visible = false;
            node.rect = Rect::default();
            node.vis = Rect::default();
            for slot in [&mut self.focused, &mut self.hovered, &mut self.pressed] {
                if *slot == Some(n) {
                    *slot = None;
                }
            }
            self.free.push(n);
        }
    }

    /// Removes every child of `parent`.
    pub fn clear(&mut self, parent: Id) {
        for k in self.nodes[parent].children.clone() {
            self.remove(k);
        }
    }

    /// Moves the child at `from` to position `to` among its siblings.
    pub fn move_child(&mut self, parent: Id, from: usize, to: usize) {
        let kids = &mut self.nodes[parent].children;
        if from >= kids.len() || to >= kids.len() || from == to {
            return;
        }
        let k = kids.remove(from);
        kids.insert(to, k);
        self.nodes[parent].dirty = true;
    }

    /// The position of `id` among its parent's children.
    pub fn index_in_parent(&self, id: Id) -> Option<usize> {
        let p = self.nodes[id].parent?;
        self.nodes[p].children.iter().position(|&k| k == id)
    }

    /// How many nodes are alive (for tests and memory checks).
    pub fn live_nodes(&self) -> usize {
        self.nodes.len() - self.free.len()
    }
    pub fn row(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::Row, style)
    }
    pub fn column(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::Column, style)
    }
    pub fn list(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::List { scroll: 0.0, content: 0.0 }, style)
    }
    pub fn text(&mut self, parent: Id, label: Label, style: Style) -> Id {
        self.add(parent, Kind::Text(label), style)
    }
    pub fn button(&mut self, parent: Id, b: Button, style: Style) -> Id {
        self.add(parent, Kind::Button(b), style)
    }
    pub fn field(&mut self, parent: Id, f: Field, style: Style) -> Id {
        self.add(parent, Kind::Field(Box::new(f)), style)
    }
    pub fn custom(&mut self, parent: Id, f: PaintFn, style: Style) -> Id {
        self.add(parent, Kind::Paint(f), style)
    }
    pub fn choice(&mut self, parent: Id, c: Choice, style: Style) -> Id {
        self.add(parent, Kind::Choice(c), style)
    }

    /// The selected option of a choice node.
    pub fn choice_index(&self, id: Id) -> Option<usize> {
        match &self.nodes[id].kind {
            Kind::Choice(c) => Some(c.index),
            _ => None,
        }
    }

    pub fn set_choice(&mut self, id: Id, index: usize) {
        if let Kind::Choice(c) = &mut self.nodes[id].kind {
            let i = index.min(c.runs.len().saturating_sub(1));
            if c.index != i {
                c.index = i;
                self.nodes[id].dirty = true;
            }
        }
    }

    /// Changes the colour of a text, button label, field or choice.
    pub fn set_color(&mut self, id: Id, color: Color) {
        let n = &mut self.nodes[id];
        let slot = match &mut n.kind {
            Kind::Text(l) => &mut l.color,
            Kind::Button(b) => &mut b.label.color,
            Kind::Field(f) => &mut f.color,
            Kind::Choice(c) => &mut c.color,
            _ => return,
        };
        if *slot != color {
            *slot = color;
            n.dirty = true;
        }
    }

    pub fn set_border(&mut self, id: Id, border: Option<(f32, Color)>) {
        if self.nodes[id].style.border != border {
            self.nodes[id].style.border = border;
            self.nodes[id].dirty = true;
        }
    }

    pub fn mark_dirty(&mut self, id: Id) {
        self.nodes[id].dirty = true;
    }

    /// Replaces a text's or button's label (reshapes only when it changed).
    pub fn set_text(&mut self, id: Id, text: &str) {
        let n = &mut self.nodes[id];
        let label = match &mut n.kind {
            Kind::Text(l) => l,
            Kind::Button(b) => &mut b.label,
            _ => return,
        };
        if label.run.text != text {
            label.run = shape(label.font, label.size, text);
            n.dirty = true;
        }
    }

    pub fn set_fill(&mut self, id: Id, fill: Option<Color>) {
        if self.nodes[id].style.fill != fill {
            self.nodes[id].style.fill = fill;
            self.nodes[id].dirty = true;
        }
    }

    pub fn set_visible(&mut self, id: Id, v: bool) {
        if self.nodes[id].visible != v {
            self.nodes[id].visible = v;
            let vis = self.nodes[id].vis;
            self.damage.push(vis);
            self.nodes[id].dirty = true;
        }
    }

    pub fn set_icon(&mut self, id: Id, icon: Icon) {
        if let Kind::Button(b) = &mut self.nodes[id].kind {
            if b.icon != Some(icon) {
                b.icon = Some(icon);
                self.nodes[id].dirty = true;
            }
        }
    }

    pub fn field_ref(&self, id: Id) -> Option<&Field> {
        match &self.nodes[id].kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    pub fn field_text(&self, id: Id) -> &str {
        self.field_ref(id).map_or("", |f| f.text())
    }

    pub fn set_invalid(&mut self, id: Id, invalid: bool) {
        if let Kind::Field(f) = &mut self.nodes[id].kind {
            if f.invalid != invalid {
                f.invalid = invalid;
                self.nodes[id].dirty = true;
            }
        }
    }

    /// Everything needs painting (resize, DPI change, first frame).
    pub fn damage_all(&mut self) {
        self.damage.push(Rect::new(0.0, 0.0, self.size.0, self.size.1));
    }

    pub fn damage_rect(&mut self, r: Rect) {
        self.damage.push(r);
    }

    pub fn take_damage(&mut self) -> Vec<Rect> {
        std::mem::take(&mut self.damage)
    }

    // ---- layout -------------------------------------------------------------------------

    pub fn layout(&mut self) {
        let full = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        self.arrange(self.root, full, full);
    }

    fn measure(&self, id: Id) -> (f32, f32) {
        let n = &self.nodes[id];
        let s = &n.style;
        // A button with children lays them out as a column (menu items: label and key).
        let column = matches!(n.kind, Kind::Column) || (matches!(n.kind, Kind::Button(_)) && !n.children.is_empty());
        let (mut w, mut h) = match &n.kind {
            _ if column || matches!(n.kind, Kind::Row) => self.measure_flow(id, matches!(n.kind, Kind::Row)),
            Kind::Text(l) => (l.run.width, l.font.line_height(l.size)),
            Kind::Button(b) => match b.icon {
                Some(_) => (10.0, 10.0),
                None => (b.label.run.width, b.label.font.line_height(b.label.size)),
            },
            Kind::Field(f) => (80.0, f.font.line_height(f.size)),
            Kind::Choice(c) => (c.widest() + CHEVRON_W, c.font.line_height(c.size)),
            _ => (0.0, 0.0),
        };
        w += s.pad[0] + s.pad[2];
        h += s.pad[1] + s.pad[3];
        if let Len::Px(v) = s.w {
            w = v;
        }
        if let Len::Px(v) = s.h {
            h = v;
        }
        (w, h)
    }

    /// Content size of a row or column (without padding).
    fn measure_flow(&self, id: Id, horizontal: bool) -> (f32, f32) {
        let n = &self.nodes[id];
        let s = &n.style;
        {
            {
                let (mut main, mut cross, mut count) = (0.0f32, 0.0f32, 0);
                for &k in &n.children {
                    let kn = &self.nodes[k];
                    if !kn.visible {
                        continue;
                    }
                    count += 1;
                    let need_measure = matches!(kn.style.w, Len::Auto | Len::Fill(_)) || matches!(kn.style.h, Len::Auto | Len::Fill(_));
                    let (mw, mh) = if need_measure { self.measure(k) } else { (0.0, 0.0) };
                    let kw = if let Len::Px(v) = kn.style.w { v } else { mw };
                    let kh = if let Len::Px(v) = kn.style.h { v } else { mh };
                    let (km, kc) = if horizontal { (kw, kh) } else { (kh, kw) };
                    let main_len = if horizontal { kn.style.w } else { kn.style.h };
                    if !matches!(main_len, Len::Fill(_)) {
                        main += km;
                    }
                    cross = cross.max(kc);
                }
                main += s.gap * (count.max(1) - 1) as f32;
                if horizontal {
                    (main, cross)
                } else {
                    (cross, main)
                }
            }
        }
    }

    fn arrange(&mut self, id: Id, r: Rect, clip: Rect) {
        let vis = r.intersect(&clip).unwrap_or(Rect::new(r.x, r.y, 0.0, 0.0));
        {
            let n = &mut self.nodes[id];
            if n.rect != r || n.dirty {
                if !n.vis.is_empty() && n.vis != vis {
                    self.damage.push(n.vis);
                }
                if !vis.is_empty() && n.visible {
                    self.damage.push(vis);
                }
                n.dirty = false;
            }
            n.rect = r;
            n.vis = vis;
        }
        let s = self.nodes[id].style.clone();
        let content = r.inset(s.pad[0], s.pad[1], s.pad[2], s.pad[3]);
        match self.nodes[id].kind {
            Kind::Row => self.flow(id, content, clip, true, 0.0),
            Kind::Column | Kind::Button(_) => self.flow(id, content, clip, false, 0.0),
            Kind::List { scroll, .. } => {
                let total = self.flow_extent(id);
                let max = (total - content.h).max(0.0);
                let scroll = scroll.clamp(0.0, max);
                if let Kind::List { scroll: s, content: c } = &mut self.nodes[id].kind {
                    *s = scroll;
                    *c = total;
                }
                let inner = clip.intersect(&content).unwrap_or(Rect::new(content.x, content.y, 0.0, 0.0));
                self.flow(id, Rect::new(content.x, content.y, content.w, total.max(content.h)), inner, false, -scroll);
            }
            _ => {}
        }
    }

    /// Height of a list's content (its children are fixed or auto height).
    fn flow_extent(&self, id: Id) -> f32 {
        let n = &self.nodes[id];
        let mut total = 0.0;
        let mut count = 0;
        for &k in &n.children {
            let kn = &self.nodes[k];
            if !kn.visible {
                continue;
            }
            count += 1;
            total += match kn.style.h {
                Len::Px(v) => v,
                _ => self.measure(k).1,
            };
        }
        total + n.style.gap * (count.max(1) - 1) as f32
    }

    fn flow(&mut self, id: Id, content: Rect, clip: Rect, horizontal: bool, offset: f32) {
        let kids: Vec<Id> = self.nodes[id].children.iter().copied().filter(|&k| self.nodes[k].visible).collect();
        if kids.is_empty() {
            return;
        }
        let (gap, cross_align, main_align) = {
            let s = &self.nodes[id].style;
            (s.gap, s.cross, s.main)
        };
        let main_avail = if horizontal { content.w } else { content.h };
        let cross_avail = if horizontal { content.h } else { content.w };
        let mut sizes = Vec::with_capacity(kids.len());
        let (mut fixed, mut weights) = (0.0f32, 0.0f32);
        for &k in &kids {
            let st = &self.nodes[k].style;
            let (ml, cl) = if horizontal { (st.w, st.h) } else { (st.h, st.w) };
            let measured = if matches!(ml, Len::Auto) || matches!(cl, Len::Auto) { Some(self.measure(k)) } else { None };
            let pick = |m: Option<(f32, f32)>, main: bool| m.map_or(0.0, |(w, h)| if main == horizontal { w } else { h });
            let main = match ml {
                Len::Px(v) => v,
                Len::Auto => pick(measured, true),
                Len::Fill(f) => {
                    weights += f;
                    0.0
                }
            };
            let cross = match cl {
                Len::Px(v) => v,
                Len::Fill(_) => cross_avail,
                Len::Auto => pick(measured, false),
            };
            fixed += main;
            sizes.push((main, cross, if let Len::Fill(f) = ml { f } else { 0.0 }));
        }
        let free = main_avail - fixed - gap * (kids.len() - 1) as f32;
        let mut pos = (if horizontal { content.x } else { content.y }) + offset;
        if weights == 0.0 && free > 0.0 {
            pos += match main_align {
                Align::Start => 0.0,
                Align::Center => free / 2.0,
                Align::End => free,
            };
        }
        for (i, &k) in kids.iter().enumerate() {
            let (mut main, cross, weight) = sizes[i];
            if weight > 0.0 {
                main = free.max(0.0) * weight / weights;
            }
            let cstart = if horizontal { content.y } else { content.x };
            let coff = match cross_align {
                Align::Start => 0.0,
                Align::Center => (cross_avail - cross) / 2.0,
                Align::End => cross_avail - cross,
            };
            let r = if horizontal { Rect::new(pos, cstart + coff, main, cross) } else { Rect::new(cstart + coff, pos, cross, main) };
            self.arrange(k, r, clip);
            pos += main + gap;
        }
    }

    // ---- painting -----------------------------------------------------------------------

    /// Paints everything that intersects `region` (logical pixels).
    pub fn paint(&self, c: &mut dyn Canvas, region: Rect) {
        c.save();
        c.clip_rect(region);
        c.fill_rect(region, self.theme.bg);
        self.paint_node(self.root, c, region);
        c.restore();
    }

    fn paint_node(&self, id: Id, c: &mut dyn Canvas, region: Rect) {
        let n = &self.nodes[id];
        if !n.visible || n.rect.intersect(&region).is_none() {
            return;
        }
        let s = &n.style;
        let r = n.rect;
        let mut fill = s.fill;
        let mut border = s.border;
        let focused = self.focused == Some(id);
        if let Kind::Button(b) = &n.kind {
            if self.pressed == Some(id) && self.hovered == Some(id) {
                fill = Some(b.press_fill);
            } else if self.hovered == Some(id) {
                fill = Some(b.hover_fill);
            }
        }
        if let Kind::Field(f) = &n.kind {
            if f.invalid {
                border = Some((1.5, self.theme.error));
            } else if focused && f.focus_ring {
                border = Some((1.5, self.theme.accent));
            }
        }
        if matches!(n.kind, Kind::Choice(_)) && focused {
            border = Some((1.5, self.theme.accent));
        }
        if let Some(f) = fill {
            c.fill_round_rect(r, s.radius, f);
        }
        if let Some((w, col)) = border {
            c.stroke_round_rect(r, s.radius, col, w);
        }
        let content = r.inset(s.pad[0], s.pad[1], s.pad[2], s.pad[3]);
        match &n.kind {
            Kind::Text(l) if l.run.width > content.w + 0.5 => {
                // Too long for its box: clipped, never drawn over the next cell.
                c.save();
                c.clip_rect(content);
                l.draw(c, content);
                c.restore();
            }
            Kind::Text(l) => l.draw(c, content),
            Kind::Choice(ch) => paint_choice(c, ch, content),
            Kind::Button(b) => {
                let ink = if self.hovered == Some(id) { b.hover_ink.unwrap_or(b.label.color) } else { b.label.color };
                match b.icon {
                    Some(icon) => draw_icon(c, r, icon, ink),
                    None => b.label.draw_as(c, content, ink, b.label.align),
                }
                if focused && self.focus_visible {
                    c.stroke_round_rect(r.inset(-3.0, -3.0, -3.0, -3.0), s.radius + 3.0, self.theme.ink, 2.0);
                }
            }
            Kind::Field(f) => self.paint_field(c, f, content, focused),
            Kind::Paint(p) => {
                c.save();
                c.clip_rect(r);
                p(c, content);
                c.restore();
            }
            Kind::List { scroll, content: total } => {
                c.save();
                c.clip_rect(content);
                let inner = region.intersect(&content).unwrap_or_default();
                for &k in &n.children {
                    self.paint_node(k, c, inner);
                }
                c.restore();
                if *total > content.h + 0.5 {
                    // A thin scrollbar in the last pixels of the padding.
                    let h = (content.h * content.h / total).max(24.0);
                    let y = content.y + (content.h - h) * (scroll / (total - content.h));
                    c.fill_round_rect(Rect::new(r.right() - 6.0, y, 4.0, h), 2.0, self.theme.scrollbar);
                }
                return;
            }
            _ => {}
        }
        for &k in &n.children {
            self.paint_node(k, c, region);
        }
    }

    fn paint_field(&self, c: &mut dyn Canvas, f: &Field, content: Rect, focused: bool) {
        c.save();
        c.clip_rect(content.inset(-1.0, 0.0, -1.0, 0.0));
        let lh = f.font.line_height(f.size);
        let top = content.y + (content.h - lh) / 2.0;
        let baseline = top + f.font.ascent(f.size);
        let x0 = f.origin(content);
        let e = &f.edit;
        if focused && e.has_selection() && e.preedit.is_empty() {
            let (a, b) = e.selection();
            let (xa, xb) = (x0 + f.run.x_of(a), x0 + f.run.x_of(b));
            c.fill_rect(Rect::new(xa, top, xb - xa, lh), self.theme.selection);
        }
        if e.text.is_empty() && e.preedit.is_empty() {
            if let Some(p) = &f.placeholder {
                c.draw_text(p, content.x, baseline, f.placeholder_color);
            }
        }
        c.draw_text(&f.run, x0, baseline, f.color);
        if !e.preedit.is_empty() {
            let (xa, xb) = (x0 + f.run.x_of(e.caret), x0 + f.run.x_of(e.caret + e.preedit.len()));
            c.fill_rect(Rect::new(xa, baseline + 2.0, xb - xa, 1.0), f.color);
        }
        if focused && self.caret_on {
            let (_, cb) = e.display();
            let x = x0 + f.run.x_of(cb);
            c.fill_rect(Rect::new(x.round() - 0.5, top, 1.0, lh), f.color);
        }
        c.restore();
    }

    // ---- input --------------------------------------------------------------------------

    pub fn hit(&self, x: f32, y: f32) -> Option<Id> {
        self.hit_node(self.root, x, y)
    }

    fn hit_node(&self, id: Id, x: f32, y: f32) -> Option<Id> {
        let n = &self.nodes[id];
        if !n.visible || !n.vis.contains(x, y) {
            return None;
        }
        n.children.iter().rev().find_map(|&k| self.hit_node(k, x, y)).or(Some(id))
    }

    /// The button or field at a point (or containing the node there).
    pub fn interactive_at(&self, x: f32, y: f32) -> Option<Id> {
        let mut at = self.hit(x, y);
        while let Some(id) = at {
            if matches!(self.nodes[id].kind, Kind::Button(_) | Kind::Field(_) | Kind::Choice(_)) || self.nodes[id].style.click {
                return Some(id);
            }
            at = self.nodes[id].parent;
        }
        None
    }

    fn list_at(&self, x: f32, y: f32) -> Option<Id> {
        let mut at = self.hit(x, y);
        while let Some(id) = at {
            if matches!(self.nodes[id].kind, Kind::List { .. }) {
                return Some(id);
            }
            at = self.nodes[id].parent;
        }
        None
    }

    fn is_focusable(&self, id: Id) -> bool {
        match &self.nodes[id].kind {
            Kind::Field(_) | Kind::Choice(_) => true,
            Kind::Button(b) => b.focusable,
            _ => false,
        }
    }

    fn focus_order(&self, id: Id, out: &mut Vec<Id>) {
        if !self.nodes[id].visible {
            return;
        }
        if self.is_focusable(id) {
            out.push(id);
        }
        for &k in &self.nodes[id].children {
            self.focus_order(k, out);
        }
    }

    pub fn focus(&mut self, id: Option<Id>, from_keyboard: bool) {
        if self.focused != id {
            if let Some(old) = self.focused {
                self.nodes[old].dirty = true;
            }
            if let Some(new) = id {
                self.nodes[new].dirty = true;
                if from_keyboard {
                    if let Kind::Field(f) = &mut self.nodes[new].kind {
                        f.edit.select_all();
                    }
                    self.reshape_field(new);
                }
                self.scroll_into_view(new);
            }
            self.focused = id;
        }
        self.focus_visible = from_keyboard;
        self.caret_on = true;
    }

    /// Scrolls the list holding `id` so it is fully visible.
    pub fn scroll_into_view(&mut self, id: Id) {
        let r = self.nodes[id].rect;
        let mut at = self.nodes[id].parent;
        while let Some(p) = at {
            let pr = self.nodes[p].rect;
            let pad = self.nodes[p].style.pad;
            if let Kind::List { scroll, .. } = &mut self.nodes[p].kind {
                let view = pr.inset(pad[0], pad[1], pad[2], pad[3]);
                if r.y < view.y {
                    *scroll -= view.y - r.y;
                } else if r.bottom() > view.bottom() {
                    *scroll += r.bottom() - view.bottom();
                }
                return;
            }
            at = self.nodes[p].parent;
        }
    }

    fn tab(&mut self, back: bool) {
        let mut order = Vec::new();
        self.focus_order(self.root, &mut order);
        if order.is_empty() {
            return;
        }
        let i = self.focused.and_then(|f| order.iter().position(|&o| o == f));
        let next = match (i, back) {
            (None, false) => 0,
            (None, true) => order.len() - 1,
            (Some(i), false) => (i + 1) % order.len(),
            (Some(i), true) => (i + order.len() - 1) % order.len(),
        };
        self.focus(Some(order[next]), true);
    }

    /// Reshapes a field after its text, caret or pre-edit changed and keeps the caret in view.
    fn reshape_field(&mut self, id: Id) {
        let n = &mut self.nodes[id];
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        if let Kind::Field(f) = &mut n.kind {
            let (text, caret) = f.edit.display();
            if f.run.text != text {
                f.run = shape(f.font, f.size, &text);
            }
            let cx = f.run.x_of(caret);
            let w = content.w.max(1.0);
            if cx - f.scroll > w - 1.0 {
                f.scroll = cx - w + 1.0;
            }
            if cx < f.scroll {
                f.scroll = cx;
            }
            f.scroll = f.scroll.min((f.run.width - w + 1.0).max(0.0)).max(0.0);
            n.dirty = true;
        }
        self.caret_on = true;
    }

    fn field_mut(&mut self, id: Id) -> Option<&mut Field> {
        match &mut self.nodes[id].kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    /// Byte offset under a window x in a field.
    fn field_byte_at(&self, id: Id, x: f32) -> usize {
        let n = &self.nodes[id];
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        match &n.kind {
            Kind::Field(f) if f.edit.preedit.is_empty() => f.run.byte_at(x - f.origin(content)),
            Kind::Field(f) => f.edit.caret,
            _ => 0,
        }
    }

    /// Replaces a field's text from the app.
    pub fn set_field_text(&mut self, id: Id, text: &str) {
        if let Some(f) = self.field_mut(id) {
            f.edit.set_text(text);
        }
        self.reshape_field(id);
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> Cursor {
        if self.selecting {
            if let Some(id) = self.focused {
                let b = self.field_byte_at(id, x);
                if let Some(f) = self.field_mut(id) {
                    f.edit.click(b, true);
                }
                self.reshape_field(id);
            }
        }
        let target = self.interactive_at(x, y);
        if target != self.hovered {
            for id in [self.hovered, target].into_iter().flatten() {
                if matches!(self.nodes[id].kind, Kind::Button(_)) {
                    self.nodes[id].dirty = true;
                }
            }
            self.hovered = target;
        }
        match target.map(|t| &self.nodes[t].kind) {
            Some(Kind::Field(_)) => Cursor::IBeam,
            _ => Cursor::Arrow,
        }
    }

    pub fn mouse_leave(&mut self) {
        if let Some(h) = self.hovered.take() {
            self.nodes[h].dirty = true;
        }
    }

    /// Sets hover on a node directly (the maximise button lives in the non-client area).
    pub fn set_hover(&mut self, id: Option<Id>) {
        if self.hovered != id {
            for h in [self.hovered, id].into_iter().flatten() {
                self.nodes[h].dirty = true;
            }
            self.hovered = id;
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, shift: bool, double: bool) {
        let target = self.interactive_at(x, y);
        self.pressed = target;
        let Some(id) = target else { return };
        self.nodes[id].dirty = true;
        match &self.nodes[id].kind {
            Kind::Field(_) => {
                self.focus(Some(id), false);
                let b = self.field_byte_at(id, x);
                if let Some(f) = self.field_mut(id) {
                    if double {
                        f.edit.select_word(b);
                    } else {
                        f.edit.click(b, shift);
                    }
                }
                self.selecting = !double;
                self.reshape_field(id);
            }
            Kind::Button(b) if b.focusable => self.focus(Some(id), false),
            Kind::Choice(_) => self.focus(Some(id), false),
            _ => {}
        }
    }

    pub fn mouse_up(&mut self, x: f32, y: f32) -> Option<UiEvent> {
        self.selecting = false;
        let pressed = self.pressed.take()?;
        self.nodes[pressed].dirty = true;
        if self.interactive_at(x, y) == Some(pressed) {
            if let Kind::Choice(c) = &mut self.nodes[pressed].kind {
                return c.step(1).then_some(UiEvent::Changed(pressed));
            }
        }
        let clickable = matches!(self.nodes[pressed].kind, Kind::Button(_)) || self.nodes[pressed].style.click;
        (clickable && self.interactive_at(x, y) == Some(pressed)).then_some(UiEvent::Clicked(pressed))
    }

    /// Wheel over a list: `lines` notches (positive scrolls up, like Windows).
    pub fn wheel(&mut self, x: f32, y: f32, notches: f32) -> bool {
        let Some(id) = self.list_at(x, y) else { return false };
        if let Kind::List { scroll, .. } = &mut self.nodes[id].kind {
            *scroll -= notches * 3.0 * 31.0;
        }
        true
    }

    pub fn key(&mut self, key: Key, m: Mods, clip: &mut dyn Clipboard) -> Vec<UiEvent> {
        let mut ev = Vec::new();
        if key == Key::Tab {
            self.tab(m.shift);
            return ev;
        }
        let Some(id) = self.focused else { return ev };
        if matches!(self.nodes[id].kind, Kind::Button(_)) {
            if matches!(key, Key::Enter | Key::Space) {
                ev.push(UiEvent::Clicked(id));
            }
            return ev;
        }
        if let Kind::Choice(c) = &mut self.nodes[id].kind {
            let changed = match key {
                Key::Left => c.step(-1),
                Key::Right | Key::Space => c.step(1),
                Key::Enter => {
                    ev.push(UiEvent::Submit(id));
                    false
                }
                Key::Escape => {
                    ev.push(UiEvent::Cancel(id));
                    false
                }
                _ => false,
            };
            if changed {
                self.nodes[id].dirty = true;
                ev.push(UiEvent::Changed(id));
            }
            return ev;
        }
        let Some(f) = self.field_mut(id) else { return ev };
        let e = &mut f.edit;
        let (s, w) = (m.shift, m.ctrl);
        let changed = match key {
            Key::Left => {
                e.left(s, w);
                false
            }
            Key::Right => {
                e.right(s, w);
                false
            }
            Key::Home | Key::Up => {
                e.home(s);
                false
            }
            Key::End | Key::Down => {
                e.end(s);
                false
            }
            Key::Backspace => e.backspace(w),
            Key::Delete => e.delete(w),
            Key::A if w => {
                e.select_all();
                false
            }
            Key::C if w => {
                if e.has_selection() {
                    clip.set(e.selected_text());
                }
                false
            }
            Key::X if w => match e.cut() {
                Some(t) => {
                    clip.set(&t);
                    true
                }
                None => false,
            },
            Key::V if w => match clip.get() {
                Some(t) => e.paste(&t),
                None => false,
            },
            Key::Z if w && s => e.redo(),
            Key::Z if w => e.undo(),
            Key::Y if w => e.redo(),
            Key::Enter => {
                ev.push(UiEvent::Submit(id));
                false
            }
            Key::Escape => {
                ev.push(UiEvent::Cancel(id));
                false
            }
            _ => false,
        };
        self.reshape_field(id);
        if changed {
            ev.push(UiEvent::Changed(id));
        }
        ev
    }

    /// Typed characters (after dead keys) or an IME result.
    pub fn insert_text(&mut self, s: &str) -> Vec<UiEvent> {
        let Some(id) = self.focused else { return Vec::new() };
        if let Kind::Choice(c) = &mut self.nodes[id].kind {
            let changed = if s == " " { c.step(1) } else { c.pick_typed(s) };
            if !changed {
                return Vec::new();
            }
            self.nodes[id].dirty = true;
            return vec![UiEvent::Changed(id)];
        }
        let Some(f) = self.field_mut(id) else { return Vec::new() };
        f.edit.preedit.clear();
        let changed = f.edit.insert(s);
        self.reshape_field(id);
        if changed {
            vec![UiEvent::Changed(id)]
        } else {
            Vec::new()
        }
    }

    pub fn set_preedit(&mut self, s: &str) {
        let Some(id) = self.focused else { return };
        if let Some(f) = self.field_mut(id) {
            f.edit.preedit = s.to_string();
            self.reshape_field(id);
        }
    }

    /// The focused field or choice: what typed text goes to.
    pub fn focused_input(&self) -> Option<Id> {
        self.focused.filter(|&f| matches!(self.nodes[f].kind, Kind::Field(_) | Kind::Choice(_)))
    }

    pub fn focused_field(&self) -> Option<Id> {
        self.focused.filter(|&f| matches!(self.nodes[f].kind, Kind::Field(_)))
    }

    /// Caret rectangle of the focused field, for the IME windows.
    pub fn caret_rect(&self) -> Option<Rect> {
        let id = self.focused_field()?;
        let n = &self.nodes[id];
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        let Kind::Field(f) = &n.kind else { return None };
        let x = f.origin(content) + f.run.x_of(f.edit.caret);
        Some(Rect::new(x, n.rect.y, 1.0, n.rect.h))
    }

    /// Caret blink: flips the caret and damages the focused field.
    pub fn blink(&mut self) {
        if let Some(id) = self.focused_field() {
            self.caret_on = !self.caret_on;
            self.nodes[id].dirty = true;
        }
    }
}

/// Room for the small chevron at a choice's right edge.
const CHEVRON_W: f32 = 14.0;

fn paint_choice(c: &mut dyn Canvas, ch: &Choice, content: Rect) {
    let Some(run) = ch.runs.get(ch.index) else { return };
    let text = Rect::new(content.x, content.y, (content.w - CHEVRON_W).max(0.0), content.h);
    let label = Label { font: ch.font, size: ch.size, color: ch.color, align: ch.align, run: run.clone() };
    label.draw(c, text);
    // A small down chevron says "there are other options".
    let (x, y) = (content.right() - 7.0, content.y + content.h / 2.0);
    let mut p = crate::canvas::Path::new();
    p.move_to(x - 3.0, y - 1.5).line_to(x, y + 1.5).line_to(x + 3.0, y - 1.5);
    c.stroke_path(&p, ch.color.alpha(150), 1.2);
}

fn draw_icon(c: &mut dyn Canvas, r: Rect, icon: Icon, color: Color) {
    let (cx, cy) = ((r.x + r.w / 2.0).round(), (r.y + r.h / 2.0).round());
    let (x, y) = (cx - 5.0 + 0.5, cy - 5.0 + 0.5);
    match icon {
        Icon::Minimize => c.line(x, cy + 0.5, x + 10.0, cy + 0.5, color, 1.0),
        Icon::Maximize => {
            c.stroke_path(&crate::canvas::Path::rect(Rect::new(x, y, 9.0, 9.0)), color, 1.0);
        }
        Icon::Restore => {
            c.stroke_path(&crate::canvas::Path::rect(Rect::new(x, y + 2.0, 7.0, 7.0)), color, 1.0);
            let mut p = crate::canvas::Path::new();
            p.move_to(x + 2.0, y + 2.0).line_to(x + 2.0, y).line_to(x + 9.0, y).line_to(x + 9.0, y + 7.0).line_to(x + 7.0, y + 7.0);
            c.stroke_path(&p, color, 1.0);
        }
        Icon::Close => {
            c.line(x, y, x + 9.0, y + 9.0, color, 1.0);
            c.line(x + 9.0, y, x, y + 9.0, color, 1.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoClip;
    impl Clipboard for NoClip {
        fn get(&mut self) -> Option<String> {
            Some("12".into())
        }
        fn set(&mut self, _: &str) {}
    }

    #[test]
    fn rows_share_free_space_and_track_damage() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (300.0, 100.0);
        let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(40.0)).gap(10.0));
        let a = ui.column(row, Style::new().w(Len::Px(50.0)).h(Len::Fill(1.0)));
        let b = ui.column(row, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
        let c = ui.column(row, Style::new().w(Len::Fill(1.0)).h(Len::Px(20.0)));
        ui.layout();
        assert_eq!(ui.nodes[a].rect, Rect::new(0.0, 0.0, 50.0, 40.0));
        assert_eq!(ui.nodes[b].rect, Rect::new(60.0, 0.0, 115.0, 40.0));
        assert_eq!(ui.nodes[c].rect, Rect::new(185.0, 0.0, 115.0, 20.0));
        assert!(!ui.take_damage().is_empty());
        ui.layout();
        assert!(ui.take_damage().is_empty(), "nothing changed, nothing to repaint");
        ui.set_fill(b, Some(Color::hex(0x16181D)));
        ui.layout();
        assert_eq!(ui.take_damage(), vec![Rect::new(60.0, 0.0, 115.0, 40.0)]);
    }

    #[test]
    fn choice_changes_by_keys_typing_and_click() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (200.0, 100.0);
        let rates = ["21 %", "10 %", "4 %", "0 %"];
        let c = ui.choice(ui.root, Choice::new(&rates, 0, crate::text::tests::tab(), 13.0, Color::hex(0)), Style::new().w(Len::Px(80.0)).h(Len::Px(26.0)));
        ui.layout();
        ui.take_damage();
        ui.key(Key::Tab, Mods::NONE, &mut NoClip);
        assert_eq!(ui.focused, Some(c), "a choice takes the keyboard");
        assert_eq!(ui.key(Key::Right, Mods::NONE, &mut NoClip), vec![UiEvent::Changed(c)]);
        assert_eq!(ui.choice_index(c), Some(1));
        assert_eq!(ui.nodes[c].text(), "10 %");
        ui.key(Key::Left, Mods::NONE, &mut NoClip);
        ui.key(Key::Left, Mods::NONE, &mut NoClip);
        assert_eq!(ui.choice_index(c), Some(3), "wraps around");
        // Typing the first character picks the option: "4" is 4 %, "2" is 21 %.
        assert_eq!(ui.insert_text("4"), vec![UiEvent::Changed(c)]);
        assert_eq!(ui.choice_index(c), Some(2));
        ui.insert_text("2");
        assert_eq!(ui.choice_index(c), Some(0));
        assert!(ui.insert_text("x").is_empty(), "no option starts with x");
        ui.layout();
        assert!(!ui.take_damage().is_empty(), "a change repaints it");
        // A click moves to the next option.
        let r = ui.nodes[c].rect;
        ui.mouse_down(r.x + 5.0, r.y + 5.0, false, false);
        assert_eq!(ui.mouse_up(r.x + 5.0, r.y + 5.0), Some(UiEvent::Changed(c)));
        assert_eq!(ui.choice_index(c), Some(1));
        ui.set_choice(c, 3);
        assert_eq!(ui.nodes[c].text(), "0 %");
    }

    #[test]
    fn nodes_insert_move_and_remove_with_slots_reused() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (200.0, 300.0);
        let list = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
        let label = |s: &str| Label::new(s, crate::text::tests::tab(), 13.0, Color::hex(0));
        let a = ui.text(list, label("a"), Style::new().h(Len::Px(20.0)));
        let c = ui.text(list, label("c"), Style::new().h(Len::Px(20.0)));
        let b = ui.insert(list, 1, Kind::Text(label("b")), Style::new().h(Len::Px(20.0)));
        assert_eq!(ui.nodes[list].children, vec![a, b, c]);
        ui.layout();
        assert_eq!(ui.nodes[b].rect.y, 20.0);
        ui.take_damage();
        // A row with a field in it, focused, then removed: focus goes, its area repaints.
        let row = ui.insert(list, 0, Kind::Row, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)));
        let f = ui.field(row, Field::new("x", crate::text::tests::tab(), 13.0, Color::hex(0)), Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
        ui.layout();
        assert_eq!(ui.nodes[a].rect.y, 30.0, "the rows below moved down");
        ui.focus(Some(f), true);
        let live = ui.live_nodes();
        ui.take_damage();
        ui.remove(row);
        assert_eq!(ui.focused, None);
        assert_eq!(ui.live_nodes(), live - 2);
        ui.layout();
        assert_eq!(ui.nodes[a].rect.y, 0.0);
        let damage = ui.take_damage();
        assert!(damage.iter().any(|r| r.y == 0.0 && r.h >= 30.0), "the removed row's area repaints: {damage:?}");
        // The freed slots are reused.
        let d = ui.text(list, label("d"), Style::new().h(Len::Px(20.0)));
        assert!(d == row || d == f);
        ui.move_child(list, 3, 0);
        assert_eq!(ui.nodes[list].children, vec![d, a, b, c]);
        assert_eq!(ui.index_in_parent(b), Some(2));
        ui.clear(list);
        assert!(ui.nodes[list].children.is_empty());
        assert_eq!(ui.live_nodes(), 2, "root and list");
    }

    #[test]
    fn clickable_rows_report_clicks_and_placeholders_show_when_empty() {
        use crate::skia::render_offscreen;
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)).clickable());
        ui.text(row, Label::new("Enfoscado", crate::text::tests::sans(), 14.0, Color::hex(0)), Style::new());
        let f = Field::new("", crate::text::tests::sans(), 14.0, Color::hex(0)).placeholder("Añadir línea", Color::hex(0x888888));
        let f = ui.field(ui.root, f, Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)));
        ui.size = (200.0, 60.0);
        ui.layout();
        ui.mouse_down(10.0, 15.0, false, false);
        assert_eq!(ui.mouse_up(10.0, 15.0), Some(UiEvent::Clicked(row)), "a click on the text inside is the row's");
        assert_eq!(ui.focused, None, "the row does not take the keyboard");
        let ink = |pm: &tiny_skia::Pixmap| (0..200).any(|x| (30..60).any(|y| pm.pixel(x, y).unwrap().red() < 200));
        let (_, pm) = render_offscreen(&mut ui, 200, 60, 1.0);
        assert!(ink(&pm), "the placeholder shows");
        ui.focus(Some(f), false);
        ui.insert_text("x");
        ui.key(Key::Backspace, Mods::NONE, &mut NoClip);
        ui.focused = None;
        let (_, pm2) = render_offscreen(&mut ui, 200, 60, 1.0);
        assert_eq!(pm.data(), pm2.data(), "empty again: the same placeholder");
        ui.set_field_text(f, "Pintura");
        let (_, pm3) = render_offscreen(&mut ui, 200, 60, 1.0);
        assert_ne!(pm.data(), pm3.data());
    }

    #[test]
    fn long_labels_are_clipped_to_their_box() {
        use crate::skia::render_offscreen;
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        let row = ui.row(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)));
        let long = "Demolición de tabiquería existente con medios manuales y retirada de escombros";
        ui.text(row, Label::new(long, crate::text::tests::sans(), 14.0, Color::hex(0)), Style::new().w(Len::Px(60.0)).h(Len::Fill(1.0)));
        ui.column(row, Style::new().w(Len::Fill(1.0)));
        let (_, pm) = render_offscreen(&mut ui, 200, 30, 1.0);
        let ink_at = |x: u32| (0..30).any(|y| pm.pixel(x, y).unwrap().red() < 200);
        assert!((0..60).any(ink_at), "the text is drawn");
        assert!(!(62..200).any(ink_at), "nothing past its 60 px box");
    }

    #[test]
    fn lists_scroll_clip_and_tab_reaches_fields() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (200.0, 100.0);
        let list = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)));
        let mut fields = Vec::new();
        for i in 0..10 {
            let f = Field::new(&i.to_string(), crate::text::tests::tab(), 13.0, Color::hex(0));
            fields.push(ui.field(list, f, Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0))));
        }
        ui.layout();
        assert!(ui.nodes[fields[5]].vis.is_empty(), "below the fold");
        for _ in 0..6 {
            ui.key(Key::Tab, Mods::default(), &mut NoClip);
        }
        assert_eq!(ui.focused, Some(fields[5]));
        ui.layout();
        assert!(!ui.nodes[fields[5]].vis.is_empty(), "tabbing scrolled it into view");
        // Keyboard focus selects all; typing replaces, Ctrl+V pastes, Ctrl+Z undoes.
        let ev = ui.insert_text("7");
        assert_eq!(ev, vec![UiEvent::Changed(fields[5])]);
        assert_eq!(ui.field_text(fields[5]), "7");
        ui.key(Key::V, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_text(fields[5]), "712");
        ui.key(Key::Z, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_text(fields[5]), "7");
    }
}
