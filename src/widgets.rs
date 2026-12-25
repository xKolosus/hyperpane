//! A tiny retained widget set: text, rectangle (any node with a fill), button, single-line
//! text field, choice (one of a few options), scrolling list, custom paint (charts, images),
//! laid out in rows and columns. Nodes live in one arena; the app keeps their ids and changes
//! them through `Ui`. Nodes can be inserted at a position, moved and removed (their slots are
//! reused), so lists of rows can change while the app runs.
//!
//! Damage tracking: every layout compares each node's rectangle with the last one and
//! collects what changed (or was marked dirty) as damaged regions; the window repaints only
//! those, clipped to the region.

use crate::canvas::{crisp_rect, crisp_width, Canvas, Color, Rect};
use crate::text::{line_of, shape, wrap, Font, TextRun, WrappedLine};
use std::cell::{Ref, RefCell};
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

/// What a label too long for its box shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Ellipsis {
    /// "Northwind Renovati…": the usual way, for names, subjects, descriptions.
    #[default]
    End,
    /// "D:\Facturas\…\F-0142.pdf": keeps both ends, for paths and references whose end tells
    /// them apart.
    Middle,
    /// Cut at the box's edge.
    None,
}

pub struct Label {
    pub font: Font,
    pub size: f32,
    pub color: Color,
    pub align: Align,
    pub run: TextRun,
    /// When the text is wider than its box ([`Ellipsis::End`] unless set).
    pub ellipsis: Ellipsis,
    /// The shortened run last drawn: (box width, full text, shortened run). Boxed: most
    /// labels never need one, and it would otherwise be the largest part of every node.
    fitted: RefCell<Option<Box<(f32, String, TextRun)>>>,
}

impl Label {
    pub fn new(text: &str, font: Font, size: f32, color: Color) -> Label {
        Label { font, size, color, align: Align::Start, run: shape(font, size, text), ellipsis: Ellipsis::End, fitted: RefCell::new(None) }
    }
    pub fn align(mut self, a: Align) -> Label {
        self.align = a;
        self
    }
    /// How the label shortens when its box is too narrow: `Ellipsis::Middle` for paths and
    /// references, `Ellipsis::None` to cut at the edge.
    pub fn ellipsis(mut self, e: Ellipsis) -> Label {
        self.ellipsis = e;
        self
    }
    /// The text as drawn in a box `width` wide: the whole text when it fits, else shortened
    /// with "…". The full text stays in [`Label::text`] (and goes to screen readers).
    pub fn shown(&self, width: f32) -> Shown<'_> {
        if self.run.width <= width + 0.5 || self.ellipsis == Ellipsis::None {
            return Shown::Whole(&self.run);
        }
        let fresh = matches!(&*self.fitted.borrow(), Some(f) if (f.0 - width).abs() < 0.01 && f.1 == self.run.text);
        if !fresh {
            let run = fit(self.font, self.size, &self.run, width, self.ellipsis);
            *self.fitted.borrow_mut() = Some(Box::new((width, self.run.text.clone(), run)));
        }
        Shown::Fitted(Ref::map(self.fitted.borrow(), |f| &f.as_ref().unwrap().2))
    }
    pub fn text(&self) -> &str {
        &self.run.text
    }
    pub(crate) fn draw_as(&self, c: &mut dyn Canvas, r: Rect, color: Color, align: Align) {
        let lh = self.font.line_height(self.size);
        let baseline = r.y + (r.h - lh) / 2.0 + self.font.ascent(self.size);
        let run = self.shown(r.w);
        let x = match align {
            Align::Start => r.x,
            Align::Center => r.x + (r.w - run.width) / 2.0,
            Align::End => r.right() - run.width,
        };
        c.draw_text(&run, x, baseline, color);
    }
}

/// A label's text as drawn: the whole run, or the shortened one ([`Label::shown`]).
pub enum Shown<'a> {
    Whole(&'a TextRun),
    Fitted(Ref<'a, TextRun>),
}

impl std::ops::Deref for Shown<'_> {
    type Target = TextRun;
    fn deref(&self) -> &TextRun {
        match self {
            Shown::Whole(r) => r,
            Shown::Fitted(r) => r,
        }
    }
}

/// The run shortened with "…" to fit `width`: cut after whole characters, spaces next to the
/// "…" dropped; for `Middle`, the room split evenly between both ends.
fn fit(font: Font, size: f32, run: &TextRun, width: f32, how: Ellipsis) -> TextRun {
    const DOTS: &str = "\u{2026}";
    let t = &run.text;
    let bounds: Vec<usize> = t.char_indices().map(|(i, _)| i).chain(std::iter::once(t.len())).collect();
    let room = (width - shape(font, size, DOTS).width).max(0.0);
    let make = |head: usize, tail: usize| format!("{}{DOTS}{}", t[..head].trim_end(), t[tail..].trim_start());
    let mut keep = match how {
        Ellipsis::Middle => bounds.iter().rposition(|&b| run.x_of(b) <= room / 2.0).unwrap_or(0),
        _ => bounds.iter().rposition(|&b| run.x_of(b) <= room).unwrap_or(0),
    };
    // Shaping the shortened text can come out a little wider (kerning): step back until it fits.
    loop {
        let head = bounds[keep];
        let text = match how {
            Ellipsis::Middle => {
                let left = room - run.x_of(head);
                let tail = bounds.iter().copied().find(|&b| b >= head && run.width - run.x_of(b) <= left).unwrap_or(t.len());
                make(head, tail)
            }
            _ => make(head, t.len()),
        };
        let shaped = shape(font, size, &text);
        if shaped.width <= width + 0.5 || keep == 0 {
            return shaped;
        }
        keep -= 1;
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
    /// A password field: every character is drawn as this one, and the text cannot be
    /// copied or cut ([`Field::password`]).
    pub mask: Option<char>,
    pub placeholder_color: Color,
    /// Several lines: wraps to its width, Enter starts a new line (Ctrl+Enter submits),
    /// Up/Down move between lines, pasted line breaks are kept. With an `Auto` height the
    /// field grows with its text; with a fixed one it scrolls to keep the caret in view.
    pub multiline: bool,
    run: TextRun,
    scroll: f32,
    /// Multi-line: how far the text is scrolled up.
    pub(crate) scroll_y: f32,
    /// Multi-line: the wrapped display text, for a width.
    lines: RefCell<Option<(f32, String, Vec<WrappedLine>)>>,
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
            mask: None,
            placeholder_color: color.alpha(130),
            multiline: false,
            run: shape(font, size, text),
            scroll: 0.0,
            scroll_y: 0.0,
            lines: RefCell::new(None),
        }
    }
    /// Makes it a multi-line field (see [`Field::multiline`]).
    pub fn multiline(mut self) -> Field {
        self.multiline = true;
        self
    }
    /// The display text (with the pre-edit) wrapped to `width`, cached.
    pub(crate) fn wrapped(&self, width: f32) -> Ref<'_, Vec<WrappedLine>> {
        let (text, _) = self.edit.display();
        let fresh = matches!(&*self.lines.borrow(), Some((w, t, _)) if (*w - width).abs() < 0.01 && *t == text);
        if !fresh {
            let lines = wrap(self.font, self.size, &text, width.max(1.0));
            *self.lines.borrow_mut() = Some((width, text, lines));
        }
        Ref::map(self.lines.borrow(), |l| &l.as_ref().unwrap().2)
    }
    /// Where a display byte sits in wrapped lines: (line, x from the line's start).
    fn caret_at(&self, width: f32, b: usize) -> (usize, f32) {
        let lines = self.wrapped(width);
        let i = line_of(&lines, b);
        let l = &lines[i];
        (i, l.run.x_of(b.clamp(l.start, l.end) - l.start))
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
    /// A password field: shows a dot for every character; copy and cut do nothing.
    pub fn password(mut self) -> Field {
        self.mask = Some('•');
        // Word jumps and double-click take the whole password, as Windows' own boxes do.
        self.edit.one_word = true;
        self.run = shape(self.font, self.size, &self.shown(&self.edit.text.clone()));
        self
    }
    /// The text as drawn, shaped: kept up to date as the text, caret or pre-edit changes.
    #[cfg(feature = "access")]
    pub(crate) fn run(&self) -> &TextRun {
        &self.run
    }
    /// The text as drawn: itself, or one mask character per character.
    pub(crate) fn shown(&self, text: &str) -> String {
        match self.mask {
            Some(m) => std::iter::repeat_n(m, text.chars().count()).collect(),
            None => text.to_string(),
        }
    }
    /// The x of byte `b` of the displayed text (preedit included) in the drawn run.
    fn x_of(&self, b: usize) -> f32 {
        match self.mask {
            None => self.run.x_of(b),
            Some(m) => {
                let (t, _) = self.edit.display();
                let n = t.get(..b.min(t.len())).map_or(0, |p| p.chars().count());
                self.run.x_of(n * m.len_utf8())
            }
        }
    }
    /// The byte of the text at `x` in the drawn run.
    fn byte_at(&self, x: f32) -> usize {
        match self.mask {
            None => self.run.byte_at(x),
            Some(m) => {
                let n = self.run.byte_at(x) / m.len_utf8();
                self.edit.text.char_indices().nth(n).map_or(self.edit.text.len(), |(i, _)| i)
            }
        }
    }
    /// Left edge of the text in the field's content box.
    pub(crate) fn origin(&self, content: Rect) -> f32 {
        if self.align == Align::End && self.run.width <= content.w {
            content.right() - self.run.width
        } else {
            content.x - self.scroll
        }
    }
}

pub type PaintFn = Rc<dyn Fn(&mut dyn Canvas, Rect)>;

/// Text that wraps to its width: notes, mail bodies, conditions, descriptions. In a column
/// with an `Auto` height it takes as many lines as it needs at the width it is given.
pub struct Paragraph {
    pub font: Font,
    pub size: f32,
    pub color: Color,
    pub align: Align,
    /// Line height as a multiple of the font's (1.0: the font's own).
    pub leading: f32,
    text: String,
    lines: RefCell<Option<(f32, Vec<WrappedLine>)>>,
    /// Its longest line's width without wrapping, and the text size that is for: every layout asks for it.
    natural: std::cell::Cell<Option<(f32, f32)>>,
}

impl Paragraph {
    pub fn new(text: &str, font: Font, size: f32, color: Color) -> Paragraph {
        Paragraph { font, size, color, align: Align::Start, leading: 1.25, text: text.into(), lines: RefCell::new(None), natural: Default::default() }
    }
    pub fn align(mut self, a: Align) -> Paragraph {
        self.align = a;
        self
    }
    pub fn leading(mut self, l: f32) -> Paragraph {
        self.leading = l;
        self
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    fn line_h(&self) -> f32 {
        (self.font.line_height(self.size) * self.leading).round()
    }
    /// The width of its longest line and its height, without wrapping.
    fn natural(&self) -> (f32, f32) {
        let size = self.size * crate::text::text_scale();
        let width = match self.natural.get().filter(|n| n.0 == size) {
            Some((_, w)) => w,
            None => {
                let w = self.text.split('\n').map(|l| shape(self.font, self.size, l).width).fold(0.0, f32::max);
                self.natural.set(Some((size, w)));
                w
            }
        };
        (width, self.text.split('\n').count() as f32 * self.line_h())
    }
    fn wrapped(&self, width: f32) -> Ref<'_, Vec<WrappedLine>> {
        let fresh = matches!(&*self.lines.borrow(), Some((w, _)) if (*w - width).abs() < 0.01);
        if !fresh {
            *self.lines.borrow_mut() = Some((width, wrap(self.font, self.size, &self.text, width.max(1.0))));
        }
        Ref::map(self.lines.borrow(), |l| &l.as_ref().unwrap().1)
    }
    /// Its height at a width.
    pub fn height_at(&self, width: f32) -> f32 {
        self.wrapped(width).len() as f32 * self.line_h()
    }
    /// Where a line begins in a paragraph drawn in `r`.
    fn line_x(&self, r: Rect, line: &WrappedLine) -> f32 {
        match self.align {
            Align::Start => r.x,
            Align::Center => r.x + (r.w - line.run.width) / 2.0,
            Align::End => r.right() - line.run.width,
        }
    }
    /// The byte nearest to a point, for a paragraph drawn in `r`.
    pub(crate) fn select_byte_at(&self, r: Rect, x: f32, y: f32) -> usize {
        let lines = self.wrapped(r.w);
        let i = (((y - r.y) / self.line_h()).floor().max(0.0) as usize).min(lines.len().saturating_sub(1));
        lines.get(i).map_or(0, |l| l.start + l.run.byte_at(x - self.line_x(r, l)))
    }
    /// What the bytes `from..to` cover, a rectangle a line.
    pub(crate) fn select_rects(&self, r: Rect, from: usize, to: usize) -> Vec<Rect> {
        let lh = self.line_h();
        let part = |(i, l): (usize, &WrappedLine)| {
            let (a, b) = (from.max(l.start), to.min(l.end));
            // An empty line inside the selection still shows.
            let empty = l.start == l.end && from <= l.start && to > l.end;
            if a >= b && !empty {
                return None;
            }
            let (x0, x1) = (l.run.x_of(a - l.start), l.run.x_of(b.max(a) - l.start));
            Some(Rect::new(self.line_x(r, l) + x0, r.y + i as f32 * lh, (x1 - x0).max(4.0), lh))
        };
        self.wrapped(r.w).iter().enumerate().filter_map(part).collect()
    }
}

/// Builds the children of an empty pooled row of a virtual list, once per row node.
pub type RowMake = Rc<dyn Fn(&mut Ui, Id)>;
/// Fills a pooled row with the data of item `index` (set its texts, fills, visibility).
/// Called only when the row shows a different item, or after `refresh_virtual`.
pub type RowBind = Rc<dyn Fn(&mut Ui, Id, usize)>;
/// The text of item `index`, for typing to find it ([`Ui::set_row_text`]).
pub type RowText = Rc<dyn Fn(usize) -> String>;

/// Typed letters within this long of each other make one search ("car" finds "Carol").
pub const TYPE_AHEAD_S: f64 = 1.0;

/// What makes a list virtual: `count` items of `row_h` each, of which only the visible
/// ones have nodes. The rows are a pool, rebound as the list scrolls, so memory and
/// layout do not grow with `count`.
pub struct Virtual {
    pub count: usize,
    pub row_h: f32,
    pub selected: Option<usize>,
    make: RowMake,
    bind: RowBind,
    /// The pooled row nodes and the item each shows.
    pub(crate) slots: Vec<(Id, Option<usize>)>,
    /// Rebind every visible row at the next layout.
    stale: bool,
}

/// A drop-down choice: shows the selected option; a click, Enter, Space or F4 opens a popup
/// list of the options (an [`Overlay`]); Up and Down change the selection without opening
/// it, as a Windows combo box does. Picking an option sends `UiEvent::Changed(choice)`.
pub struct Choice {
    pub options: Vec<String>,
    pub selected: usize,
    pub font: Font,
    pub size: f32,
    pub color: Color,
    /// Fill of the hovered choice and of hovered options in the popup; `None`: the theme's
    /// grid colour.
    pub hover_fill: Option<Color>,
    /// The popup's background and border; `None`: the theme's background and axis colours.
    pub popup_fill: Option<Color>,
    pub popup_border: Option<Color>,
    label: TextRun,
    pub(crate) popup: Option<Id>,
    items: Vec<Id>,
}

impl Choice {
    pub fn new(options: &[&str], selected: usize, font: Font, size: f32, color: Color) -> Choice {
        let selected = selected.min(options.len().saturating_sub(1));
        Choice {
            options: options.iter().map(|s| s.to_string()).collect(),
            selected,
            font,
            size,
            color,
            hover_fill: None,
            popup_fill: None,
            popup_border: None,
            label: shape(font, size, options.get(selected).copied().unwrap_or("")),
            popup: None,
            items: Vec::new(),
        }
    }
    pub fn selected_text(&self) -> &str {
        &self.label.text
    }
    /// The next option after the selected one (wrapping) whose text starts with `typed`,
    /// ignoring case: typing "1" in a choice of IVA rates picks "10 %".
    pub fn next_starting_with(&self, typed: &str) -> Option<usize> {
        let t = typed.to_lowercase();
        let n = self.options.len();
        if t.trim().is_empty() || n == 0 {
            return None;
        }
        (1..=n).map(|k| (self.selected + k) % n).find(|&i| self.options[i].to_lowercase().starts_with(&t))
    }
}

/// An on/off switch. A click, Space or Enter flips it and sends `UiEvent::Changed`.
#[derive(Clone, Copy, Debug)]
pub struct Toggle {
    pub on: bool,
    /// Track colours; `None`: the theme's accent (on) and axis (off).
    pub on_color: Option<Color>,
    pub off_color: Option<Color>,
}

impl Toggle {
    pub fn new(on: bool) -> Toggle {
        Toggle { on, on_color: None, off_color: None }
    }
}

/// A colour to pick. Swatches with the same `group` act like radio buttons: picking one
/// (click, Space, Enter, or an arrow key from a neighbour) unselects the others and sends
/// `UiEvent::Changed(picked)`.
#[derive(Clone, Copy, Debug)]
pub struct Swatch {
    pub color: Color,
    pub group: u32,
    pub selected: bool,
}

impl Swatch {
    pub fn new(color: Color, group: u32, selected: bool) -> Swatch {
        Swatch { color, group, selected }
    }
}

/// Where an overlay sits.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    /// Centred in the window (dialogs).
    Center,
    /// Under a node, or above it when there is no room below (popups, menus).
    Below(Id),
    /// Top-left corner at a point, logical pixels (context menus).
    At(f32, f32),
}

/// A layer above the window's tree: a dialog, a popup, a menu. Created hidden with
/// [`Ui::overlay`], filled like any column, shown with [`Ui::open`].
#[derive(Clone, Copy, Debug)]
pub struct Overlay {
    pub place: Place,
    /// Blocks the pointer below it.
    pub modal: bool,
    /// Drawn over everything below the layer.
    pub scrim: Option<Color>,
    pub shadow: bool,
    /// Esc closes it (`UiEvent::Closed`).
    pub close_on_escape: bool,
    /// A press outside closes it (and is not passed on).
    pub close_on_outside: bool,
    /// Up and Down move the focus like Shift+Tab and Tab (lists of options, menus).
    pub arrows_move_focus: bool,
}

/// Margin kept between an edge-flipped point-anchored popup and the window edge.
pub const POPUP_MARGIN: f32 = 4.0;

/// Places a popup of size `(popup_w, popup_h)` anchored at `(px, py)` inside a window
/// of size `(win_w, win_h)`, keeping `margin` logical pixels from every edge.
///
/// Default: top-left at `(px, py)`. If it would overflow the right edge
/// (`px + popup_w + margin > win_w`), flips horizontally to `px - popup_w`.
/// If it would overflow the bottom edge (`py + popup_h + margin > win_h`),
/// flips vertically to `py - popup_h`. Both axes are clamped inside the window bounds.
pub fn place_popup_point(
    px: f32,
    py: f32,
    popup_w: f32,
    popup_h: f32,
    win_w: f32,
    win_h: f32,
    margin: f32,
) -> (f32, f32) {
    let place_axis = |p: f32, size: f32, win: f32| -> f32 {
        let m = margin.max(0.0);
        let avail = win - size;
        if avail <= 0.0 {
            return 0.0;
        }
        let lo = m.min(avail * 0.5);
        let hi = (win - size - m).max(lo);
        let raw = if p + size + m > win { p - size } else { p };
        raw.clamp(lo, hi)
    };
    (place_axis(px, popup_w, win_w), place_axis(py, popup_h, win_h))
}

impl Overlay {
    /// Centred, modal, with a scrim; Esc closes it.
    pub fn dialog() -> Overlay {
        Overlay { place: Place::Center, modal: true, scrim: Some(Color { r: 16, g: 18, b: 22, a: 96 }), shadow: true, close_on_escape: true, close_on_outside: false, arrows_move_focus: false }
    }
    /// Under `anchor`; Esc or a press outside closes it; arrows move between its items.
    pub fn popup(anchor: Id) -> Overlay {
        Overlay { place: Place::Below(anchor), modal: false, scrim: None, shadow: true, close_on_escape: true, close_on_outside: true, arrows_move_focus: true }
    }
    /// Top-left at `(x, y)` (logical pixels), flipping near window edges; Esc or a press
    /// outside closes it; arrows move between its items; restores focus on close.
    pub fn popup_at(x: f32, y: f32) -> Overlay {
        Overlay { place: Place::At(x, y), modal: false, scrim: None, shadow: true, close_on_escape: true, close_on_outside: true, arrows_move_focus: true }
    }
}

pub(crate) struct Layer {
    pub(crate) root: Id,
    pub(crate) o: Overlay,
    /// Focus before it opened, given back when it closes.
    restore: Option<Id>,
}

/// How much of the theme's ink lies over a node under a finger (of 255).
const PRESSED: u8 = 20;

/// How far an overlay's shadow reaches outside its rectangle.
const SHADOW: f32 = 10.0;

pub enum Kind {
    Column,
    Row,
    /// A column that scrolls vertically and clips its children.
    List {
        scroll: f32,
        content: f32,
        /// Where the scrollbar thumb was drawn (empty when the content fits), so a scroll
        /// repaints its old place too.
        thumb: Rect,
        /// Set for a virtual list ([`Ui::virtual_list`]).
        virt: Option<Box<Virtual>>,
    },
    Text(Label),
    Button(Button),
    Field(Box<Field>),
    /// Custom drawing through the canvas: charts, images, diagrams.
    Paint(PaintFn),
    Choice(Box<Choice>),
    Toggle(Toggle),
    Swatch(Swatch),
    Paragraph(Paragraph),
    /// A line between two panes that is dragged to resize them ([`Ui::splitter`]).
    Splitter(Split),
}

/// Which way a splitter's line runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Split {
    /// Between a left and a right pane: it moves sideways.
    Vertical,
    /// Between an upper and a lower pane: it moves up and down.
    Horizontal,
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
    /// The rectangle inside the padding.
    pub(crate) fn content(&self) -> Rect {
        let p = self.style.pad;
        self.rect.inset(p[0], p[1], p[2], p[3])
    }
    /// The text of a text, button or field node.
    pub fn text(&self) -> &str {
        match &self.kind {
            Kind::Text(l) => l.text(),
            Kind::Button(b) => b.label.text(),
            Kind::Field(f) => f.text(),
            Kind::Choice(c) => c.selected_text(),
            Kind::Toggle(_) | Kind::Swatch(_) => "",
            Kind::Paragraph(p) => p.text(),
            _ => "",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum UiEvent {
    Clicked(Id),
    /// A field's text changed (typing, paste, undo).
    Changed(Id),
    Submit(Id),
    Cancel(Id),
    /// An overlay closed itself (Esc, or a press outside it); not sent for [`Ui::close`].
    Closed(Id),
    /// A shortcut bound to `ShortcutTarget::Action(n)` was pressed.
    Action(u32),
    /// A splitter was moved by `by` logical pixels (right or down) since it was grabbed, not since the last event:
    /// the app adds it to the pane's size at that moment, within its own limits.
    Dragged { id: Id, by: f32 },
    /// The splitter was let go: the time to save the size. Sent only after a `Dragged`.
    DragEnded(Id),
    /// The button went down on, or was let go of, text in a [`Ui::select_area`]: [`Ui::selecting_text`] says which.
    Selection(Id),
    /// The link under the pointer changed, maybe to none: [`Ui::hovered_link`].
    LinkHovered,
    /// The link under the pointer was clicked: [`Ui::hovered_link`].
    LinkClicked,
    /// A context menu was requested via right-click, `Key::Menu`, or `Shift+F10`.
    ContextMenu {
        target: Id,
        x: f32,
        y: f32,
        mods: Mods,
        from_keyboard: bool,
    },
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
    /// Context-menu key (Windows `VK_APPS`).
    Menu,
    F4,
    /// Ctrl with A, C, V, X, Y or Z (the editing shortcuts fields handle themselves).
    A,
    C,
    V,
    X,
    Y,
    Z,
    /// Another letter, upper case, pressed with Ctrl or Alt (shortcuts). Ctrl+A/C/V/X/Y/Z
    /// keep their own variants above.
    Letter(char),
    /// A digit key, pressed with Ctrl or Alt.
    Digit(u8),
    /// F1 to F24 (F4 is `Key::F4`).
    F(u8),
    /// A punctuation key, pressed with Ctrl or Alt, named by what it types unshifted on a US
    /// layout: `.` `,` `-` `=` `;` `/` `` ` `` `[` `\` `]` `'` (Windows' VK_OEM_PERIOD, COMMA,
    /// MINUS, PLUS and 1-7). The key is the same physical key on other layouts, whatever it
    /// types there.
    Punct(char),
}

/// A key with modifiers, to bind to a button or an action: `Shortcut::parse("Ctrl+Shift+K")`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Shortcut {
    pub key: Key,
    pub mods: Mods,
}

impl Shortcut {
    /// Parses `Ctrl+S`, `Ctrl+Shift+Z`, `Alt+1`, `F5`, `Ctrl+Enter`, `Esc`, `Ctrl+.`,
    /// `Ctrl+Plus` (case-insensitive). Punctuation by its character or its name (`period`,
    /// `comma`, `minus`, `plus` or `equals`, `semicolon`, `slash`, `backquote`, `bracketleft`,
    /// `backslash`, `bracketright`, `quote`); `+` itself only as `Plus`, since `+` joins the parts.
    pub fn parse(s: &str) -> Option<Shortcut> {
        let mut mods = Mods::default();
        let mut key = None;
        for part in s.split('+').map(str::trim) {
            match part.to_ascii_lowercase().as_str() {
                "ctrl" | "control" => mods.ctrl = true,
                "shift" => mods.shift = true,
                "alt" => mods.alt = true,
                p => key = Some(Shortcut::key_named(p)?),
            }
        }
        Some(Shortcut { key: key?, mods })
    }

    fn key_named(p: &str) -> Option<Key> {
        Some(match p {
            "left" => Key::Left,
            "right" => Key::Right,
            "up" => Key::Up,
            "down" => Key::Down,
            "home" => Key::Home,
            "end" => Key::End,
            "pageup" | "pgup" => Key::PageUp,
            "pagedown" | "pgdn" => Key::PageDown,
            "backspace" => Key::Backspace,
            "delete" | "del" => Key::Delete,
            "tab" => Key::Tab,
            "enter" | "return" => Key::Enter,
            "escape" | "esc" => Key::Escape,
            "space" => Key::Space,
            "menu" | "apps" => Key::Menu,
            "a" => Key::A,
            "c" => Key::C,
            "v" => Key::V,
            "x" => Key::X,
            "y" => Key::Y,
            "z" => Key::Z,
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphabetic() => Key::Letter(p.as_bytes()[0].to_ascii_uppercase() as char),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_digit() => Key::Digit(p.as_bytes()[0] - b'0'),
            "." | "period" | "dot" => Key::Punct('.'),
            "," | "comma" => Key::Punct(','),
            "-" | "minus" => Key::Punct('-'),
            "=" | "plus" | "equals" | "equal" => Key::Punct('='),
            ";" | "semicolon" => Key::Punct(';'),
            "/" | "slash" => Key::Punct('/'),
            "`" | "backquote" | "grave" => Key::Punct('`'),
            "[" | "bracketleft" => Key::Punct('['),
            "\\" | "backslash" => Key::Punct('\\'),
            "]" | "bracketright" => Key::Punct(']'),
            "'" | "quote" | "apostrophe" => Key::Punct('\''),
            p if p.starts_with('f') && p.len() > 1 => match p[1..].parse::<u8>().ok()? {
                4 => Key::F4,
                n @ 1..=24 => Key::F(n),
                _ => return None,
            },
            _ => return None,
        })
    }
}

/// What a shortcut does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShortcutTarget {
    /// Clicks a button (it must be shown and in the top layer): `UiEvent::Clicked(id)`.
    Click(Id),
    /// An app action, `UiEvent::Action(n)`, while no modal overlay is open.
    Action(u32),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

impl Mods {
    pub const NONE: Mods = Mods { shift: false, ctrl: false, alt: false };
    pub const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false };
    pub const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false };
    pub const CTRL_SHIFT: Mods = Mods { shift: true, ctrl: true, alt: false };
    pub const ALT: Mods = Mods { shift: false, ctrl: false, alt: true };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cursor {
    Arrow,
    IBeam,
    /// Over what a click acts on, when the app asks for it ([`Ui::hand_cursor`]).
    Hand,
    /// Over a splitter that moves sideways.
    ResizeH,
    /// Over a splitter that moves up and down.
    ResizeV,
}

pub struct Ui {
    pub nodes: Vec<Node>,
    pub root: Id,
    /// Logical size of the window's client area.
    pub size: (f32, f32),
    pub theme: Theme,
    pub hovered: Option<Id>,
    pub pressed: Option<Id>,
    /// Node where the right mouse button went down.
    right_pressed: Option<Id>,
    pub focused: Option<Id>,
    /// Focus came from the keyboard: show the ring on buttons.
    pub focus_visible: bool,
    pub caret_on: bool,
    damage: Vec<Rect>,
    selecting: bool,
    /// Slots of removed nodes, reused by the next `add`.
    free: Vec<Id>,
    /// The list whose scrollbar is under the pointer (drawn wider).
    bar_hover: Option<Id>,
    /// While laying out: the damage an ancestor recorded, which covers its descendants.
    cover: Option<Rect>,
    /// Dragging a list's scrollbar thumb: the list, and where in the thumb it was grabbed.
    bar_drag: Option<(Id, f32)>,
    /// Every splitter there is, so finding the one under the pointer costs nothing without any.
    splitters: Vec<Id>,
    /// A splitter being dragged: it, where it was grabbed along its way, and how far it was last reported (`None`: not moved yet).
    split_drag: Option<(Id, f32, Option<f32>)>,
    pub(crate) select: crate::select::Selecting,
    /// The finger on the screen, and the list that goes on after it ([`crate::touch`]).
    pub(crate) touch: crate::touch::Touch,
    overlays: Vec<(Id, Overlay)>,
    pub(crate) open: Vec<Layer>,
    /// Option buttons of choice popups: (choice, index).
    pub(crate) choice_items: std::collections::HashMap<Id, (Id, usize)>,
    /// Overlay roots that are context menus (top-level or 1-level submenu).
    pub(crate) menus: std::collections::HashMap<Id, crate::menu::MenuOverlayMeta>,
    /// Menu item buttons of open/built context menus.
    pub(crate) menu_items: std::collections::HashMap<Id, crate::menu::MenuItemMeta>,
    /// Active disabled-menu-item tooltip: (item node id, window-space rect).
    pub(crate) menu_tooltip: Option<(Id, Rect)>,
    /// Events raised while handling input that returns none (a press that closed a popup),
    /// for the platform to collect with [`Ui::take_events`].
    events: Vec<UiEvent>,
    shortcuts: Vec<(Shortcut, ShortcutTarget)>,
    /// Names for screen readers set with [`Ui::set_name`] (otherwise derived: see `access`).
    pub(crate) names: std::collections::HashMap<Id, String>,
    /// Nodes whose changes screen readers announce ([`Ui::set_live`]).
    pub(crate) live: std::collections::HashMap<Id, Live>,
    /// An input and the list it drives ([`Ui::set_controls`]).
    pub(crate) controls: std::collections::HashMap<Id, Id>,
    /// The app's language ([`Ui::set_language`]) and per-node ones ([`Ui::set_node_language`]).
    pub(crate) language: Option<String>,
    pub(crate) languages: std::collections::HashMap<Id, String>,
    /// A virtual list shown as a table, and its column headers ([`Ui::set_columns`]).
    pub(crate) columns: std::collections::HashMap<Id, Vec<Id>>,
    /// The text cursor's width in logical pixels ([`Ui::set_caret_width`]).
    pub(crate) caret_width: f32,
    /// Virtual lists' item texts for type-ahead ([`Ui::set_row_text`]).
    row_text: std::collections::HashMap<Id, RowText>,
    /// The search being typed: (list, letters so far, when the last one came).
    typed: Option<(Id, String, std::time::Instant)>,
    /// An input and the node announced as its current item ([`Ui::set_active_descendant`]).
    pub(crate) active: std::collections::HashMap<Id, Id>,
    /// What screen readers call the title-bar buttons ([`Ui::set_caption_names`]).
    pub(crate) captions: CaptionNames,
    pub(crate) captions_set: bool,
    /// Shows the hand over buttons, choices, toggles, clickable nodes and list rows, as web apps do. Off by default:
    /// Windows' own programs keep the arrow there.
    pub hand_cursor: bool,
    /// The left mouse button is a finger ([`crate::touch`]): for trying a phone's screen in a
    /// window. Off by default.
    pub mouse_is_finger: bool,
    /// High contrast: focus rings always shown, controls always outlined.
    pub(crate) high_contrast: bool,
    /// Times each node was asked to announce itself again ([`Ui::announce`]).
    pub(crate) announced: std::collections::HashMap<Id, u32>,
    /// Paint nodes' hints ([`Ui::set_render`]).
    pub(crate) render: std::collections::HashMap<Id, crate::layers::Render>,
    /// CPU milliseconds each paint node took in the frame being drawn.
    paint_ms: RefCell<std::collections::HashMap<Id, f32>>,
    /// Nanoseconds of rasterising thread time per repainted device pixel, learned from the large
    /// frames drawn so far (zero until one was); sizes the next frame's thread count
    /// ([`crate::skia::render_rects`]).
    pub(crate) raster_cost: std::cell::Cell<f32>,
    /// Each paint node's last frames and where it stands ([`crate::layers`]).
    tracks: std::collections::HashMap<Id, crate::layers::Track>,
    /// The frame budget and the GPU device, for the layer policy.
    pub(crate) layer_cx: crate::layers::Context,
    /// Paint nodes on the GPU that need drawing this frame (the CPU drew only their
    /// background); the window draws them into their layers ([`Ui::take_gpu_pending`]).
    gpu_pending: RefCell<Vec<Id>>,
    /// Ink for text drawn on the selection colour ([`Ui::set_selection_ink`]).
    pub(crate) selection_ink: Option<Color>,
    /// Per-node high-contrast outline overrides ([`Ui::set_outline`]).
    outline: std::collections::HashMap<Id, bool>,
}

/// One paint node's standing in the layer policy ([`Ui::layer_report`]).
#[derive(Clone, Debug, PartialEq)]
pub struct LayerInfo {
    pub id: Id,
    pub state: crate::layers::LayerState,
    /// Median CPU milliseconds on the frames it was drawn.
    pub median_ms: f32,
    /// Frames it was drawn on, of the last `layers::WINDOW`.
    pub drawn: usize,
}

/// How a screen reader announces a node's changes ([`Ui::set_live`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Live {
    #[default]
    Off,
    /// When the reader is idle: toasts, a save state, totals.
    Polite,
    /// At once, interrupting: errors that need attention now.
    Assertive,
}

/// The title-bar buttons' names for screen readers, in one language.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CaptionNames {
    pub minimize: String,
    pub maximize: String,
    pub restore: String,
    pub close: String,
}

impl Default for CaptionNames {
    fn default() -> CaptionNames {
        CaptionNames::for_language("en")
    }
}

impl CaptionNames {
    /// The names Windows itself uses, for a language tag ("es", "es-ES", "fr-CA"…); English
    /// when the language is not in the table (en, es, ca, fr, de, it, pt, nl, ro, pl).
    pub fn for_language(tag: &str) -> CaptionNames {
        let lang = tag.split(['-', '_']).next().unwrap_or("en").to_ascii_lowercase();
        let [a, b, c, d] = match lang.as_str() {
            "es" => ["Minimizar", "Maximizar", "Restaurar", "Cerrar"],
            "ca" => ["Minimitza", "Maximitza", "Restaura", "Tanca"],
            "fr" => ["Réduire", "Agrandir", "Restaurer", "Fermer"],
            "de" => ["Minimieren", "Maximieren", "Wiederherstellen", "Schließen"],
            "it" => ["Riduci a icona", "Ingrandisci", "Ripristina", "Chiudi"],
            "pt" => ["Minimizar", "Maximizar", "Restaurar", "Fechar"],
            "nl" => ["Minimaliseren", "Maximaliseren", "Vorig formaat", "Sluiten"],
            "ro" => ["Minimizare", "Maximizare", "Restabilire", "Închidere"],
            "pl" => ["Minimalizuj", "Maksymalizuj", "Przywróć", "Zamknij"],
            _ => ["Minimize", "Maximize", "Restore", "Close"],
        };
        CaptionNames { minimize: a.into(), maximize: b.into(), restore: c.into(), close: d.into() }
    }
}

/// How far a control's focus ring is drawn outside its rectangle (swatches: 6.5 px plus the
/// stroke); 0 for nodes without one.
fn ring_reach(kind: &Kind) -> f32 {
    match kind {
        Kind::Button(_) | Kind::Choice(_) | Kind::Toggle(_) => 5.0,
        Kind::Swatch(_) => 8.0,
        Kind::Field(_) | Kind::Splitter(_) => 2.0,
        _ => 0.0,
    }
}

/// How far a node draws outside its rectangle: its ring, or a border, which is stroked across
/// the edge.
fn reach(n: &Node) -> f32 {
    match ring_reach(&n.kind) {
        r if r > 0.0 => r,
        _ if n.style.border.is_some() => 1.0,
        _ => 0.0,
    }
}
/// The most that [`reach`] can be.
const REACH_MOST: f32 = 8.0;

impl Ui {
    pub fn new(theme: Theme) -> Ui {
        let root = Node { kind: Kind::Column, style: Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)), children: Vec::new(), parent: None, rect: Rect::default(), vis: Rect::default(), visible: true, dirty: true };
        Ui { nodes: vec![root], root: 0, size: (0.0, 0.0), theme, hovered: None, pressed: None, right_pressed: None, focused: None, focus_visible: false, caret_on: true, damage: Vec::new(), selecting: false, free: Vec::new(), bar_hover: None, cover: None, bar_drag: None, splitters: Vec::new(), split_drag: None, select: Default::default(), touch: Default::default(), overlays: Vec::new(), open: Vec::new(), choice_items: Default::default(), menus: Default::default(), menu_items: Default::default(), menu_tooltip: None, events: Vec::new(), shortcuts: Vec::new(), names: Default::default(), live: Default::default(), controls: Default::default(), active: Default::default(), captions: CaptionNames::default(), captions_set: false, hand_cursor: false, mouse_is_finger: false, high_contrast: false, announced: Default::default(), render: Default::default(), paint_ms: Default::default(), raster_cost: Default::default(), tracks: Default::default(), layer_cx: Default::default(), gpu_pending: Default::default(), selection_ink: None, outline: Default::default(), language: None, languages: Default::default(), columns: Default::default(), caret_width: 1.0, row_text: Default::default(), typed: None }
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
        self.free_tree(id);
    }

    /// Removes an overlay for good (closing it first if open): its nodes are reused. Use it
    /// for overlays built per use; reopen long-lived ones instead.
    pub fn remove_overlay(&mut self, id: Id) {
        if !self.overlays.iter().any(|e| e.0 == id) {
            return;
        }
        self.remove_menu_submenus(id);
        self.close(id);
        self.overlays.retain(|e| e.0 != id);
        self.free_tree(id);
    }

    /// Frees a subtree's nodes; a choice's popup goes with it.
    fn free_tree(&mut self, id: Id) {
        let mut popups = Vec::new();
        let mut stack = vec![id];
        while let Some(n) = stack.pop() {
            let node = &mut self.nodes[n];
            if node.visible && !node.vis.is_empty() {
                self.damage.push(node.vis);
            }
            stack.append(&mut node.children);
            if let Kind::Choice(c) = &node.kind {
                popups.extend(c.popup);
            }
            if matches!(node.kind, Kind::Splitter(_)) {
                self.splitters.retain(|&s| s != n);
                self.split_drag = self.split_drag.filter(|d| d.0 != n);
            }
            if matches!(node.kind, Kind::Paint(_)) {
                crate::skia::forget_cache_scope(n as u64);
            }
            node.kind = Kind::Column;
            node.parent = None;
            node.visible = false;
            node.rect = Rect::default();
            node.vis = Rect::default();
            for slot in [&mut self.focused, &mut self.hovered, &mut self.pressed, &mut self.right_pressed] {
                if *slot == Some(n) {
                    *slot = None;
                }
            }
            if self.bar_hover == Some(n) {
                self.bar_hover = None;
            }
            if self.bar_drag.is_some_and(|(l, _)| l == n) {
                self.bar_drag = None;
            }
            self.touch.forget(n);
            self.choice_items.remove(&n);
            self.menus.remove(&n);
            self.menu_items.remove(&n);
            if self.menu_tooltip.is_some_and(|(it, _)| it == n) {
                self.clear_menu_tooltip();
            }
            for left in self.select.forget(n) {
                self.nodes[left].dirty = true;
            }
            self.names.remove(&n);
            self.live.remove(&n);
            self.controls.remove(&n);
            self.controls.retain(|_, list| *list != n);
            self.active.remove(&n);
            self.active.retain(|_, item| *item != n);
            self.announced.remove(&n);
            self.render.remove(&n);
            self.tracks.remove(&n);
            // Tables, languages and type-ahead belong to this node: a reused id starts clean.
            self.columns.remove(&n);
            self.columns.values_mut().for_each(|hs| hs.retain(|&h| h != n));
            self.languages.remove(&n);
            self.row_text.remove(&n);
            if self.typed.as_ref().is_some_and(|t| t.0 == n) {
                self.typed = None;
            }
            self.free.push(n);
        }
        for p in popups {
            self.remove_overlay(p);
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

    /// The name a screen reader announces for `id` ("Email", "Close", "Revenue by month"),
    /// instead of the one derived from its text or the label beside it. Use it for icon
    /// buttons, fields without a label to their left, charts and pictures.
    pub fn set_name(&mut self, id: Id, name: &str) {
        self.names.insert(id, name.to_string());
    }

    /// Screen readers announce this node's changes: a text's new text, or a row's or
    /// column's texts (a toast, the save state, a total). `Live::Off` stops it.
    pub fn set_live(&mut self, id: Id, live: Live) {
        if live == Live::Off {
            self.live.remove(&id);
        } else {
            self.live.insert(id, live);
        }
    }

    /// `input` drives `list` (a search field over a virtual list, a picker): while the input
    /// has the keyboard, screen readers announce the list's selected row as the current item.
    pub fn set_controls(&mut self, input: Id, list: Id) {
        self.controls.insert(input, list);
    }

    /// The language the app's text is in, as a BCP 47 tag ("es-ES", "en-GB"): screen readers
    /// pick their voice and pronunciation from it. `None` leaves it to the reader (the
    /// system's language).
    pub fn set_language(&mut self, lang: Option<&str>) {
        self.language = lang.map(str::to_string);
    }

    /// A node (and what is under it) in another language than the app's: a quote, a
    /// language picker's "Deutsch". `None` goes back to the app's.
    pub fn set_node_language(&mut self, id: Id, lang: Option<&str>) {
        match lang {
            Some(l) => self.languages.insert(id, l.to_string()),
            None => self.languages.remove(&id),
        };
    }

    /// Shows a virtual list to screen readers as a table: `headers` are the nodes naming
    /// its columns, left to right (the texts or sort buttons of a header row above it).
    /// They become column headers; each row's children become its cells, in order, and
    /// readers announce "row 12 of 4,000" and each cell with its column's name. An empty
    /// `headers` makes it a plain list again.
    pub fn set_columns(&mut self, list: Id, headers: &[Id]) {
        if headers.is_empty() {
            self.columns.remove(&list);
        } else {
            self.columns.insert(list, headers.to_vec());
        }
    }

    /// Lets typing find items in a virtual list, as in Windows' own lists: letters typed
    /// within [`TYPE_AHEAD_S`] of each other select the next item whose text starts with
    /// them (case-insensitive), from the selected one; the same letter again moves on to
    /// the next item starting with it. `text(i)` is item `i`'s text (its first column).
    pub fn set_row_text(&mut self, list: Id, text: RowText) {
        self.row_text.insert(list, text);
    }

    /// Type-ahead in a virtual list: see [`Ui::set_row_text`].
    fn type_ahead(&mut self, list: Id, s: &str) -> Vec<UiEvent> {
        let now = std::time::Instant::now();
        let mut typed = match self.typed.take() {
            Some((l, t, at)) if l == list && now.duration_since(at).as_secs_f64() < TYPE_AHEAD_S => t,
            _ => String::new(),
        };
        // A space only inside a search ("New York"), never to start one.
        if typed.is_empty() && s.trim().is_empty() {
            return Vec::new();
        }
        typed.push_str(&s.to_lowercase());
        self.typed = Some((list, typed.clone(), now));
        let (Some(v), Some(text)) = (self.virt(list), self.row_text.get(&list).cloned()) else { return Vec::new() };
        let (count, sel) = (v.count, v.selected);
        if count == 0 {
            return Vec::new();
        }
        // One letter, or the same letter again and again: the next item starting with it.
        // Longer: the selected item stays while it still matches.
        let first = typed.chars().next().unwrap();
        let repeat = typed.chars().all(|c| c == first);
        let (prefix, start) = if repeat { (first.to_string(), sel.map_or(0, |s| s + 1)) } else { (typed, sel.unwrap_or(0)) };
        let found = (0..count).map(|k| (start + k) % count).find(|&i| text(i).to_lowercase().starts_with(&prefix));
        match found {
            Some(i) if Some(i) != sel => {
                self.select_row(list, Some(i));
                vec![UiEvent::Changed(list)]
            }
            _ => Vec::new(),
        }
    }

    /// The text cursor's width in logical pixels (at least 1). The window sets the
    /// system's ("Text cursor thickness" in Windows' accessibility settings).
    pub fn set_caret_width(&mut self, w: f32) {
        let w = w.max(1.0);
        if self.caret_width != w {
            self.caret_width = w;
            if let Some(f) = self.focused {
                let r = self.nodes[f].rect;
                self.damage_rect(r);
            }
        }
    }

    /// The node screen readers announce as `input`'s current item while it has the keyboard
    /// (a picker made of plain rows); `None` clears it. Virtual lists do this themselves.
    pub fn set_active_descendant(&mut self, input: Id, item: Option<Id>) {
        match item {
            Some(i) => self.active.insert(input, i),
            None => self.active.remove(&input),
        };
    }

    /// What a paint node asks of the layer policy: `Render::Auto` (the default: decided from
    /// measured frame times), `Render::Cpu` (always the CPU), `Render::Gpu` (needs a GPU).
    pub fn set_render(&mut self, id: Id, r: crate::layers::Render) {
        self.render.insert(id, r);
    }

    /// The hint set with [`Ui::set_render`] (`Render::Auto` when none).
    pub fn render_hint(&self, id: Id) -> crate::layers::Render {
        self.render.get(&id).copied().unwrap_or_default()
    }

    /// The display's frame budget in milliseconds (16.7 at 60 Hz) and the GPU device's
    /// state, as the platform knows them.
    pub fn set_layer_context(&mut self, budget_ms: f32, device: crate::layers::Device) {
        self.layer_cx.budget_ms = budget_ms;
        self.layer_cx.device = device;
    }

    /// Ends a drawn frame: each paint node's CPU time (or that it was not drawn) goes into
    /// its history, and the policy updates where it should be drawn. The window calls it
    /// after rendering a frame, `skia::repaint_damage` too.
    pub fn end_frame(&mut self) {
        let drawn = std::mem::take(&mut *self.paint_ms.borrow_mut());
        let top = self.open.last().map(|l| self.nodes[l.root].rect);
        for id in 0..self.nodes.len() {
            if !matches!(self.nodes[id].kind, Kind::Paint(_)) || !self.nodes[id].visible {
                continue;
            }
            let covered = top.is_some_and(|t| t.intersect(&self.nodes[id].vis).is_some());
            let hint = self.render.get(&id).copied().unwrap_or_default();
            let cx = crate::layers::Context { covered, ..self.layer_cx };
            let gpu_drawn = self.gpu_pending.borrow().contains(&id);
            let t = self.tracks.entry(id).or_default();
            // On the GPU it is judged by what the CPU would pay (see `Track::cpu_ms`): a
            // scratch draw ([`Ui::estimate_gpu_costs`]) or a frozen frame measures it anew.
            let on_gpu = matches!(t.state, crate::layers::LayerState::Gpu | crate::layers::LayerState::Frozen);
            if let (true, Some(&measured)) = (on_gpu, drawn.get(&id)) {
                t.estimated(measured);
            }
            let ms = if t.state == crate::layers::LayerState::Gpu { gpu_drawn.then_some(t.cpu_ms) } else { drawn.get(&id).copied() };
            let was = t.state;
            t.push(ms);
            t.state = crate::layers::decide(t, hint, cx);
            if was != t.state && (was == crate::layers::LayerState::Gpu || t.state == crate::layers::LayerState::Gpu) {
                // Moving between the CPU and a layer: repaint it from the next frame.
                let r = self.nodes[id].vis;
                self.nodes[id].dirty = true;
                self.damage.push(r);
            }
        }
    }

    /// Adds to a paint node's CPU cost this frame: a rasterising thread's share of its
    /// pixels (`skia::render_rects`), on top of what its closure took to record.
    pub(crate) fn add_paint_ms(&self, id: Id, ms: f32) {
        *self.paint_ms.borrow_mut().entry(id).or_insert(0.0) += ms;
    }

    /// Measures again what each GPU node drawn this frame would cost the CPU, when it is
    /// due ([`crate::layers::ESTIMATE_EVERY`] drawn frames since the last time): the node is
    /// drawn into a scratch bitmap of its device size, timed, and the time goes to the
    /// policy with this frame ([`Ui::end_frame`]). So a node that got cheaper comes back
    /// to the CPU; before, its cost was frozen at promotion. The window calls it after the
    /// CPU frame, before `end_frame`.
    pub fn estimate_gpu_costs(&self, scale: f32) {
        let pending = self.gpu_pending.borrow();
        for (&id, t) in &self.tracks {
            if !t.needs_estimate() || !pending.contains(&id) || !self.nodes[id].visible {
                continue;
            }
            let r = self.nodes[id].rect;
            let (w, h) = (((r.w * scale).ceil() as u32).max(1), ((r.h * scale).ceil() as u32).max(1));
            let Some(mut pm) = tiny_skia::Pixmap::new(w, h) else { continue };
            let base = crate::canvas::Transform::translate(-r.x * scale, -r.y * scale).then(&crate::canvas::Transform::scale(scale, scale));
            let t0 = std::time::Instant::now();
            {
                let mut c = crate::skia::SkiaCanvas::new(pm.as_mut(), base, false);
                self.paint_gpu(id, &mut c);
            }
            *self.paint_ms.borrow_mut().entry(id).or_insert(0.0) += t0.elapsed().as_secs_f32() * 1000.0;
        }
    }

    /// Whether a paint node is drawn by its GPU layer now.
    pub fn on_gpu(&self, id: Id) -> bool {
        self.tracks.get(&id).is_some_and(|t| t.state == crate::layers::LayerState::Gpu)
    }

    /// GPU nodes to draw into their layers this frame, taken (the window calls it after
    /// the CPU frame and [`Ui::end_frame`]).
    pub fn take_gpu_pending(&self) -> Vec<Id> {
        std::mem::take(&mut *self.gpu_pending.borrow_mut())
    }

    /// Paint nodes on the GPU now, with their rectangle and the part not clipped away by a
    /// scrolling ancestor (logical pixels), for the window to place their layers.
    pub fn gpu_nodes(&self) -> Vec<(Id, Rect, Rect)> {
        let mut v: Vec<(Id, Rect, Rect)> = self.tracks.iter().filter(|(_, t)| t.state == crate::layers::LayerState::Gpu).map(|(&id, _)| (id, self.nodes[id].rect, self.nodes[id].vis)).filter(|(id, _, _)| self.nodes[*id].visible).collect();
        v.sort_by_key(|g| g.0);
        v
    }

    /// Draws one paint node's own drawing (no background, no siblings) onto `c`, which
    /// maps the node's logical coordinates (a GPU layer's canvas).
    pub fn paint_gpu(&self, id: Id, c: &mut dyn Canvas) {
        let n = &self.nodes[id];
        if let Kind::Paint(p) = &n.kind {
            let s = &n.style;
            let content = n.rect.inset(s.pad[0], s.pad[1], s.pad[2], s.pad[3]);
            c.save();
            c.clip_rect(n.rect);
            c.cache_scope(id as u64);
            p(c, content);
            c.cache_scope(0);
            c.restore();
        }
    }

    /// Every paint node's standing: where the policy puts it, its median CPU time and how
    /// often it is drawn (for benchmarks and a debug overlay).
    pub fn layer_report(&self) -> Vec<LayerInfo> {
        let mut v: Vec<LayerInfo> = self.tracks.iter().map(|(&id, t)| LayerInfo { id, state: t.state, median_ms: t.median_ms(), drawn: t.drawn() }).collect();
        v.sort_by_key(|i| i.id);
        v
    }

    /// Says a live node's text again even when it has not changed (the same toast twice).
    /// Makes the node live (polite) if it was not.
    pub fn announce(&mut self, id: Id) {
        self.live.entry(id).or_insert(Live::Polite);
        *self.announced.entry(id).or_insert(0) += 1;
        self.mark_dirty(id);
    }

    /// High contrast (Windows' contrast themes): the focus ring shows on any focused control,
    /// mouse or keyboard, and controls without a border get a 1 px one in the theme's ink,
    /// so every control is visible against any background. The window sets it from the
    /// system; tests and apps may too. Use it with [`Theme::system_contrast`].
    pub fn set_high_contrast(&mut self, on: bool) {
        if self.high_contrast != on {
            self.high_contrast = on;
            self.damage_all();
        }
    }

    /// The ink of text drawn on the selection colour: selected text in a field, the chosen
    /// option of a drop-down, labels in a selected row. `None` (the default) keeps each
    /// text's own colour; the window sets the system's highlight text in high contrast
    /// (white on cyan would be about 1.5:1).
    pub fn set_selection_ink(&mut self, ink: Option<Color>) {
        if self.selection_ink != ink {
            self.selection_ink = ink;
            self.damage_all();
        }
    }

    /// Whether this node gets the high-contrast outline, overriding the default (controls
    /// outlined; clickable rows only while hovered, so long lists stay calm).
    pub fn set_outline(&mut self, id: Id, on: bool) {
        self.outline.insert(id, on);
    }

    /// The node or its nearest ancestor with a fill is filled with the selection colour.
    fn on_selection(&self, id: Id) -> bool {
        let mut at = Some(id);
        while let Some(n) = at {
            if let Some(f) = self.nodes[n].style.fill {
                return f == self.theme.selection;
            }
            at = self.nodes[n].parent;
        }
        false
    }

    /// For apps that rebuild their screen into a fresh `Ui`: keeps what the window applied
    /// to the old one (high contrast, selection ink, the title-bar buttons' names), so a
    /// rebuild does not drop it.
    pub fn keep_system_from(&mut self, old: &Ui) {
        self.high_contrast = old.high_contrast;
        self.selection_ink = old.selection_ink;
        self.caret_width = old.caret_width;
        if old.captions_set && !self.captions_set {
            self.captions = old.captions.clone();
            self.captions_set = true;
        }
    }

    /// Whether high contrast is on.
    pub fn high_contrast(&self) -> bool {
        self.high_contrast
    }

    /// Reshapes every text after [`crate::text::set_text_scale`] changed, so labels, fields,
    /// choices and paragraphs take the new size, and lays out again (`Auto` sizes grow).
    pub fn text_scale_changed(&mut self) {
        for id in 0..self.nodes.len() {
            match &mut self.nodes[id].kind {
                Kind::Text(l) => {
                    l.run = shape(l.font, l.size, &l.run.text.clone());
                    *l.fitted.borrow_mut() = None;
                }
                Kind::Button(b) => {
                    let l = &mut b.label;
                    l.run = shape(l.font, l.size, &l.run.text.clone());
                    *l.fitted.borrow_mut() = None;
                }
                Kind::Choice(c) => {
                    c.label = shape(c.font, c.size, &c.label.text.clone());
                }
                Kind::Paragraph(p) => {
                    *p.lines.borrow_mut() = None;
                }
                Kind::Field(f) => {
                    if let Some(p) = &f.placeholder {
                        f.placeholder = Some(shape(f.font, f.size, &p.text.clone()));
                    }
                    *f.lines.borrow_mut() = None;
                    f.run = shape(f.font, f.size, "");
                }
                _ => {}
            }
            self.nodes[id].dirty = true;
            if matches!(self.nodes[id].kind, Kind::Field(_)) {
                self.reshape_field(id);
            }
        }
        self.damage_all();
    }

    /// The title-bar buttons' names for screen readers (by default the system's language,
    /// set by the window when the app has not set them).
    pub fn set_caption_names(&mut self, names: CaptionNames) {
        self.captions = names;
        self.captions_set = true;
    }

    /// The name set with [`Ui::set_name`], if any.
    pub fn name(&self, id: Id) -> Option<&str> {
        self.names.get(&id).map(|s| s.as_str())
    }

    /// How many nodes are alive (for tests and memory checks).
    pub fn live_nodes(&self) -> usize {
        self.nodes.len() - self.free.len()
    }

    /// Gives back the room the node list grew ahead of itself: a `Vec` doubles when full, so
    /// a tree of 2,563 nodes sits in room for 4,096 (0.36 MB unused at 248 bytes a node).
    /// Keeps an eighth spare, so the nodes added next (a row, a dialog) cost no copy, and
    /// does nothing while less than a quarter is unused. The copy it makes (a tenth of a
    /// millisecond per megabyte of nodes) is why it is not done while the tree is built:
    /// the window calls it once the app has been still for a second, an app without a
    /// window (a test, a server drawing pictures) may call it after building.
    pub fn shrink(&mut self) {
        let n = self.nodes.len();
        if self.nodes.capacity() > n + n / 4 {
            self.nodes.shrink_to(n + n / 8);
        }
        let f = self.free.len();
        if self.free.capacity() > 2 * f + 16 {
            self.free.shrink_to(f + f / 8);
        }
    }
    pub fn row(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::Row, style)
    }
    pub fn column(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::Column, style)
    }
    pub fn list(&mut self, parent: Id, style: Style) -> Id {
        self.add(parent, Kind::List { scroll: 0.0, content: 0.0, thumb: Rect::default(), virt: None }, style)
    }

    /// A 1 px line in `ink` between two panes of a row ([`Split::Vertical`]) or a column, dragged to resize them. It
    /// takes the pointer [`SPLIT_REACH`] pixels to each side, and thickens in the theme's accent while it can be or
    /// is moved. Sends `Dragged` while it moves, by mouse or with the arrow keys (8 px, 32 with Shift), `DragEnded` when it
    /// is let go, and `Clicked` for a double click or Enter: put the size back to its default. Esc during a drag
    /// sends `Dragged` by 0. The splitter moves nothing itself: the app sets the pane's `style.w` or `style.h`.
    pub fn splitter(&mut self, parent: Id, way: Split, ink: Color) -> Id {
        let style = match way {
            Split::Vertical => Style::new().w(Len::Px(1.0)).h(Len::Fill(1.0)),
            Split::Horizontal => Style::new().w(Len::Fill(1.0)).h(Len::Px(1.0)),
        };
        let id = self.add(parent, Kind::Splitter(way), style.fill(ink));
        self.splitters.push(id);
        id
    }

    /// The splitter being dragged.
    pub fn dragging(&self) -> Option<Id> {
        self.split_drag.map(|d| d.0)
    }

    /// The splitter under the pointer, unless something open lies over it.
    pub(crate) fn splitter_at(&self, x: f32, y: f32) -> Option<Id> {
        let near = |id: &Id| {
            let n = &self.nodes[*id];
            let (dx, dy) = if matches!(n.kind, Kind::Splitter(Split::Vertical)) { (SPLIT_REACH, 0.0) } else { (0.0, SPLIT_REACH) };
            !n.vis.is_empty() && n.vis.inset(-dx, -dy, -dx, -dy).contains(x, y) && self.is_shown(*id)
        };
        let id = *self.splitters.iter().find(|id| near(id))?;
        let on_top = self.open.iter().rev().find(|l| l.o.modal || self.nodes[l.root].vis.contains(x, y));
        let base = on_top.map_or(self.root, |l| l.root);
        (self.layer_of(id) == base).then_some(id)
    }

    /// Where the pointer is along the way splitter `id` moves.
    fn along(&self, id: Id, x: f32, y: f32) -> f32 {
        if matches!(self.nodes[id].kind, Kind::Splitter(Split::Horizontal)) { y } else { x }
    }

    /// Ends a splitter's drag, back where it started for `undo`.
    fn end_split(&mut self, undo: bool) -> Vec<UiEvent> {
        let Some((id, _, by)) = self.split_drag.take() else { return Vec::new() };
        self.nodes[id].dirty = true;
        let Some(by) = by else { return Vec::new() };
        let back = (undo && by != 0.0).then_some(UiEvent::Dragged { id, by: 0.0 });
        back.into_iter().chain([UiEvent::DragEnded(id)]).collect()
    }

    /// The thick line over a splitter in the tree at `base` that is under the pointer, held or focused by keyboard.
    /// Drawn after both panes, which would cover it.
    fn paint_active_splitter(&self, base: Id, c: &mut dyn Canvas) {
        for &id in &self.splitters {
            let held = self.dragging() == Some(id);
            let focused = self.focused == Some(id) && (self.focus_visible || self.high_contrast);
            if !(held || focused || self.hovered == Some(id)) || !self.is_shown(id) || self.layer_of(id) != base {
                continue;
            }
            let ink = if held || focused { self.theme.accent } else { self.theme.accent.alpha(150) };
            let r = self.nodes[id].vis;
            let (dx, dy) = if matches!(self.nodes[id].kind, Kind::Splitter(Split::Vertical)) { (1.0, 0.0) } else { (0.0, 1.0) };
            c.fill_rect(crisp_rect(c, r.inset(-dx, -dy, -dx, -dy)), ink);
        }
    }

    /// A list of `count` rows of `row_h` logical pixels that only has nodes for the rows on
    /// screen. `make` builds a pooled row's children once; `bind` fills it for an item.
    /// The list is focusable: Up, Down, Page Up/Down, Home and End move the selection
    /// (`Changed(list)`), Enter or a double click sends `Submit(list)`. Rows should not hold
    /// focusable widgets: the list itself takes the keyboard.
    pub fn virtual_list(&mut self, parent: Id, count: usize, row_h: f32, make: RowMake, bind: RowBind, style: Style) -> Id {
        let v = Virtual { count, row_h: row_h.max(1.0), selected: None, make, bind, slots: Vec::new(), stale: true };
        self.add(parent, Kind::List { scroll: 0.0, content: 0.0, thumb: Rect::default(), virt: Some(Box::new(v)) }, style)
    }

    fn virt(&self, id: Id) -> Option<&Virtual> {
        match &self.nodes[id].kind {
            Kind::List { virt: Some(v), .. } => Some(v),
            _ => None,
        }
    }

    fn virt_mut(&mut self, id: Id) -> Option<&mut Virtual> {
        match &mut self.nodes[id].kind {
            Kind::List { virt: Some(v), .. } => Some(v),
            _ => None,
        }
    }

    /// Changes the number of items (rows added, removed or filtered); every visible row
    /// is rebound.
    pub fn set_virtual_count(&mut self, id: Id, count: usize) {
        if let Some(v) = self.virt_mut(id) {
            v.count = count;
            v.stale = true;
            if v.selected.is_some_and(|s| s >= count) {
                v.selected = count.checked_sub(1);
            }
        }
    }

    /// The items' data changed: rebind the visible rows at the next layout.
    pub fn refresh_virtual(&mut self, id: Id) {
        if let Some(v) = self.virt_mut(id) {
            v.stale = true;
        }
    }

    pub fn virtual_selected(&self, id: Id) -> Option<usize> {
        self.virt(id).and_then(|v| v.selected)
    }

    /// The pooled row nodes of a virtual list and the item each shows (for tests and for
    /// finding a row on screen).
    pub fn virtual_rows(&self, id: Id) -> Vec<(Id, Option<usize>)> {
        self.virt(id).map_or(Vec::new(), |v| v.slots.clone())
    }

    /// Selects an item (no event) and scrolls it into view.
    pub fn select_row(&mut self, id: Id, row: Option<usize>) {
        if let Some(v) = self.virt_mut(id) {
            v.selected = row.filter(|&r| r < v.count);
            v.stale = true;
        }
        if let Some(r) = row {
            self.scroll_to_row(id, r);
        }
    }

    /// Scrolls the least needed to show item `row` whole.
    pub fn scroll_to_row(&mut self, id: Id, row: usize) {
        let Some(v) = self.virt(id) else { return };
        let row_h = v.row_h;
        let (view, _) = self.list_extent(id);
        let now = match self.nodes[id].kind {
            Kind::List { scroll, .. } => scroll,
            _ => return,
        };
        let (top, bottom) = (row as f32 * row_h, (row + 1) as f32 * row_h);
        let to = if top < now { top } else if bottom > now + view { bottom - view } else { now };
        if let Kind::List { scroll, .. } = &mut self.nodes[id].kind {
            *scroll = to;
        }
    }

    /// Makes sure enough pooled rows exist for the view and binds each to its item.
    fn bind_virtual(&mut self, id: Id, scroll: f32, view_h: f32) {
        let Some(v) = self.virt_mut(id) else { return };
        let (count, row_h, selected, stale) = (v.count, v.row_h, v.selected, v.stale);
        let (make, bind) = (v.make.clone(), v.bind.clone());
        let mut slots = std::mem::take(&mut v.slots);
        v.stale = false;
        let first = (scroll / row_h).floor().max(0.0) as usize;
        let need = ((view_h / row_h).ceil() as usize + 1).min(count);
        while slots.len() < need {
            let r = self.add(id, Kind::Row, Style::new().w(Len::Fill(1.0)).h(Len::Px(row_h)));
            make(self, r);
            slots.push((r, None));
        }
        let sel_fill = self.theme.selection;
        for (i, slot) in slots.iter_mut().enumerate() {
            let idx = first + i;
            if i < need && idx < count {
                if slot.1 != Some(idx) || stale {
                    bind(self, slot.0, idx);
                    slot.1 = Some(idx);
                    self.nodes[slot.0].dirty = true;
                }
                self.set_visible(slot.0, true);
                self.set_fill(slot.0, (selected == Some(idx)).then_some(sel_fill));
            } else {
                self.set_visible(slot.0, false);
                slot.1 = None;
            }
        }
        if let Some(v) = self.virt_mut(id) {
            v.slots = slots;
        }
    }

    /// The virtual list and item under a point, if a pooled row is there.
    pub(crate) fn virtual_row_at(&self, x: f32, y: f32) -> Option<(Id, usize)> {
        let mut at = self.hit(x, y);
        while let Some(n) = at {
            let parent = self.nodes[n].parent?;
            if let Some(v) = self.virt(parent) {
                return v.slots.iter().find(|s| s.0 == n).and_then(|s| s.1).map(|i| (parent, i));
            }
            at = Some(parent);
        }
        None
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
    /// Wrapped text (see [`Paragraph`]).
    pub fn paragraph(&mut self, parent: Id, p: Paragraph, style: Style) -> Id {
        self.add(parent, Kind::Paragraph(p), style)
    }

    pub fn choice(&mut self, parent: Id, c: Choice, style: Style) -> Id {
        self.add(parent, Kind::Choice(Box::new(c)), style)
    }
    /// An on/off switch; its natural size is 36×20.
    pub fn toggle(&mut self, parent: Id, t: Toggle, style: Style) -> Id {
        self.add(parent, Kind::Toggle(t), style)
    }
    /// A colour swatch; its natural size is 24×24.
    pub fn swatch(&mut self, parent: Id, sw: Swatch, style: Style) -> Id {
        self.add(parent, Kind::Swatch(sw), style)
    }

    pub fn toggle_on(&self, id: Id) -> bool {
        matches!(self.nodes[id].kind, Kind::Toggle(Toggle { on: true, .. }))
    }

    /// Sets a toggle from the app (no event).
    pub fn set_toggle(&mut self, id: Id, on: bool) {
        if let Kind::Toggle(t) = &mut self.nodes[id].kind {
            if t.on != on {
                t.on = on;
                self.nodes[id].dirty = true;
            }
        }
    }

    /// The swatches of a group, in tree order of creation.
    pub fn swatch_group(&self, group: u32) -> Vec<Id> {
        (0..self.nodes.len()).filter(|&i| matches!(self.nodes[i].kind, Kind::Swatch(Swatch { group: g, .. }) if g == group)).collect()
    }

    /// The selected swatch of a group.
    pub fn swatch_selected(&self, group: u32) -> Option<Id> {
        self.swatch_group(group).into_iter().find(|&i| matches!(self.nodes[i].kind, Kind::Swatch(Swatch { selected: true, .. })))
    }

    /// Selects a swatch and unselects the rest of its group (no event). Returns whether
    /// the selection changed.
    pub fn select_swatch(&mut self, id: Id) -> bool {
        let Kind::Swatch(sw) = self.nodes[id].kind else { return false };
        if sw.selected {
            return false;
        }
        for other in self.swatch_group(sw.group) {
            if let Kind::Swatch(o) = &mut self.nodes[other].kind {
                if o.selected != (other == id) {
                    o.selected = other == id;
                    self.nodes[other].dirty = true;
                }
            }
        }
        true
    }

    pub fn choice_ref(&self, id: Id) -> Option<&Choice> {
        match &self.nodes[id].kind {
            Kind::Choice(c) => Some(c),
            _ => None,
        }
    }

    /// The selected option of a choice (0 for other nodes).
    pub fn choice_selected(&self, id: Id) -> usize {
        self.choice_ref(id).map_or(0, |c| c.selected)
    }

    /// Selects an option from the app (no event).
    pub fn set_choice_selected(&mut self, id: Id, i: usize) {
        if let Kind::Choice(c) = &mut self.nodes[id].kind {
            let i = i.min(c.options.len().saturating_sub(1));
            let text = c.options.get(i).map_or("", |s| s.as_str());
            if c.selected != i || c.label.text != text {
                c.selected = i;
                c.label = shape(c.font, c.size, text);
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
    // ---- shortcuts ------------------------------------------------------------------

    /// Binds a shortcut (`"Ctrl+S"`, `"F5"`, `"Alt+1"`). Returns false if it does not parse.
    /// A later binding of the same keys replaces the earlier one.
    pub fn add_shortcut(&mut self, keys: &str, target: ShortcutTarget) -> bool {
        let Some(sc) = Shortcut::parse(keys) else { return false };
        self.shortcuts.retain(|(s, _)| *s != sc);
        self.shortcuts.push((sc, target));
        true
    }

    pub fn remove_shortcut(&mut self, keys: &str) {
        if let Some(sc) = Shortcut::parse(keys) {
            self.shortcuts.retain(|(s, _)| *s != sc);
        }
    }

    /// Whether a key would trigger a shortcut now (the window asks before taking an Alt key
    /// from Windows, so Alt+F4 and the system menu keep working).
    pub fn has_shortcut(&self, key: Key, m: Mods) -> bool {
        self.shortcut_for(key, m).is_some()
    }

    fn shortcut_for(&self, key: Key, m: Mods) -> Option<UiEvent> {
        let sc = Shortcut { key, mods: m };
        let (_, target) = self.shortcuts.iter().find(|(s, _)| *s == sc)?;
        let top = self.top_overlay().unwrap_or(self.root);
        let modal = self.open.iter().any(|l| l.o.modal);
        match *target {
            ShortcutTarget::Click(id) => (self.is_shown(id) && self.layer_of(id) == top).then_some(UiEvent::Clicked(id)),
            ShortcutTarget::Action(n) => (!modal).then_some(UiEvent::Action(n)),
        }
    }

    /// Keys a focused text field uses itself; they reach the field before any shortcut.
    fn field_uses(key: Key, m: Mods) -> bool {
        if m.alt {
            return false;
        }
        match key {
            Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End | Key::Backspace | Key::Delete => true,
            Key::Z => m.ctrl,
            // With Shift too they are the app's, if it has a shortcut on them.
            Key::A | Key::C | Key::V | Key::X | Key::Y => m.ctrl && !m.shift,
            Key::Space | Key::Letter(_) | Key::Digit(_) | Key::Punct(_) => !m.ctrl,
            Key::Enter | Key::Escape => !m.ctrl && !m.shift,
            _ => false,
        }
    }

    // ---- overlays -------------------------------------------------------------------

    /// Creates a hidden overlay; its root is a column styled by `style` (fill, radius,
    /// border, padding, a fixed or auto size). Add children to the returned id.
    pub fn overlay(&mut self, o: Overlay, style: Style) -> Id {
        let id = self.nodes.len();
        self.nodes.push(Node { kind: Kind::Column, style, children: Vec::new(), parent: None, rect: Rect::default(), vis: Rect::default(), visible: true, dirty: true });
        self.overlays.push((id, o));
        id
    }

    pub fn set_overlay(&mut self, id: Id, o: Overlay) {
        if let Some(e) = self.overlays.iter_mut().find(|e| e.0 == id) {
            e.1 = o;
        }
    }

    pub fn is_open(&self, id: Id) -> bool {
        self.open.iter().any(|l| l.root == id)
    }

    /// The topmost open overlay.
    pub fn top_overlay(&self) -> Option<Id> {
        self.open.last().map(|l| l.root)
    }

    /// Number of currently open overlay layers (dialogs, popups, menus, submenus).
    pub fn open_count(&self) -> usize {
        self.open.len()
    }

    /// Shows an overlay above the others and focuses its first focusable node.
    pub fn open(&mut self, id: Id) {
        if self.is_open(id) {
            return;
        }
        let Some(&(_, o)) = self.overlays.iter().find(|e| e.0 == id) else { return };
        self.open.push(Layer { root: id, o, restore: self.focused });
        self.nodes[id].dirty = true;
        if o.scrim.is_some() {
            self.damage_all();
        }
        self.pressed = None;
        self.selecting = false;
        let mut order = Vec::new();
        self.focus_order(id, &mut order);
        let kb = self.focus_visible;
        self.focus(order.first().copied(), kb);
    }

    /// Hides an overlay; the focus goes back to where it was before it opened.
    pub fn close(&mut self, id: Id) {
        let Some(i) = self.open.iter().position(|l| l.root == id) else { return };
        let l = self.open.remove(i);
        self.on_overlay_closed(id);
        let r = self.nodes[id].vis;
        if !r.is_empty() {
            self.damage.push(r.inset(-SHADOW, -SHADOW, -SHADOW, -SHADOW));
        }
        if l.o.scrim.is_some() {
            self.damage_all();
        }
        if self.hovered.is_some_and(|h| self.layer_of(h) == id) {
            self.hovered = None;
        }
        if self.pressed.is_some_and(|h| self.layer_of(h) == id) {
            self.pressed = None;
        }
        if self.focused.is_none_or(|f| self.layer_of(f) == id) {
            let back = l.restore.filter(|&r| self.is_shown(r));
            let kb = self.focus_visible;
            self.focus(back, kb);
        }
    }

    /// The root (the window's or an overlay's) a node belongs to.
    pub fn layer_of(&self, mut id: Id) -> Id {
        while let Some(p) = self.nodes[id].parent {
            id = p;
        }
        id
    }

    /// Visible, and in the window or an open overlay.
    pub(crate) fn is_shown(&self, mut id: Id) -> bool {
        loop {
            if !self.nodes[id].visible {
                return false;
            }
            match self.nodes[id].parent {
                Some(p) => id = p,
                None => return id == self.root || self.is_open(id),
            }
        }
    }

    /// Events raised while handling input that returns none (a press that closed a popup).
    /// The platform collects them after each input.
    pub fn take_events(&mut self) -> Vec<UiEvent> {
        std::mem::take(&mut self.events)
    }

    pub(crate) fn open_choice(&mut self, id: Id) {
        let Kind::Choice(c) = &self.nodes[id].kind else { return };
        let th = &self.theme;
        let (n, sel, font, size, color) = (c.options.len(), c.selected, c.font, c.size, c.color);
        let (hover, fill, border) = (c.hover_fill.unwrap_or(th.grid), c.popup_fill.unwrap_or(th.bg), c.popup_border.unwrap_or(th.axis));
        if n == 0 {
            return;
        }
        let popup = match c.popup {
            Some(p) => p,
            None => {
                let opts = c.options.clone();
                let p = self.overlay(Overlay::popup(id), Style::new().pad_all(4.0).radius(8.0).fill(fill).border(1.0, border));
                let row_h = (font.line_height(size) + 12.0).round();
                let list = self.list(p, Style::new().w(Len::Fill(1.0)).h(Len::Px(row_h * n.min(10) as f32)));
                let mut items = Vec::new();
                for (i, o) in opts.iter().enumerate() {
                    let b = Button { label: Label::new(o, font, size, color), icon: None, hover_fill: hover, press_fill: hover, hover_ink: None, focusable: true };
                    let item = self.button(list, b, Style::new().w(Len::Fill(1.0)).h(Len::Px(row_h)).pad(10.0, 0.0, 10.0, 0.0).radius(5.0));
                    self.choice_items.insert(item, (id, i));
                    items.push(item);
                }
                if let Kind::Choice(c) = &mut self.nodes[id].kind {
                    c.popup = Some(p);
                    c.items = items;
                }
                p
            }
        };
        let w = self.nodes[id].rect.w.max(120.0);
        self.nodes[popup].style.w = Len::Px(w);
        let items = match &self.nodes[id].kind {
            Kind::Choice(c) => c.items.clone(),
            _ => return,
        };
        let sel_fill = self.theme.selection;
        for (i, &it) in items.iter().enumerate() {
            self.set_fill(it, (i == sel).then_some(sel_fill));
        }
        self.open(popup);
        // Lay the popup out now, so the selected option can be scrolled into view.
        self.layout();
        if let Some(&it) = items.get(sel) {
            let kb = self.focus_visible;
            self.focus(Some(it), kb);
        }
    }

    /// A toggle flips; a swatch is picked. `Changed` when something changed.
    fn flip(&mut self, id: Id) -> Option<UiEvent> {
        match &mut self.nodes[id].kind {
            Kind::Toggle(t) => {
                t.on = !t.on;
                self.nodes[id].dirty = true;
                Some(UiEvent::Changed(id))
            }
            Kind::Swatch(_) => self.select_swatch(id).then_some(UiEvent::Changed(id)),
            _ => None,
        }
    }

    /// A button was activated: an option of a choice popup picks it; a menu item closes the
    /// menu chain (or opens a submenu / ignores disabled items); anything else is a click.
    pub(crate) fn activate_opt(&mut self, id: Id) -> Option<UiEvent> {
        if let Some(mi) = self.menu_items.get(&id).cloned() {
            if mi.disabled_reason.is_some() {
                return None;
            }
            if mi.submenu_items.is_some() {
                self.open_submenu_for(id);
                return None;
            }
            self.close_menu_chain(mi.menu);
            return Some(UiEvent::Clicked(id));
        }
        Some(self.activate(id))
    }

    fn activate(&mut self, id: Id) -> UiEvent {
        if let Some(&(choice, i)) = self.choice_items.get(&id) {
            let popup = self.layer_of(id);
            self.set_choice_selected(choice, i);
            self.close(popup);
            let kb = self.focus_visible;
            self.focus(Some(choice), kb);
            return UiEvent::Changed(choice);
        }
        UiEvent::Clicked(id)
    }

    pub fn mark_dirty(&mut self, id: Id) {
        self.nodes[id].dirty = true;
    }

    /// Replaces a text's or button's label (reshapes only when it changed).
    pub fn set_text(&mut self, id: Id, text: &str) {
        let n = &mut self.nodes[id];
        if let Kind::Paragraph(p) = &mut n.kind {
            if p.text != text {
                p.text = text.into();
                *p.lines.borrow_mut() = None;
                p.natural.set(None);
                n.dirty = true;
            }
            return;
        }
        let label = match &mut n.kind {
            Kind::Text(l) => l,
            Kind::Button(b) => &mut b.label,
            _ => return,
        };
        if label.run.text != text {
            label.run = shape(label.font, label.size, text);
            *label.fitted.borrow_mut() = None;
            n.dirty = true;
        }
    }

    pub fn set_fill(&mut self, id: Id, fill: Option<Color>) {
        if self.nodes[id].style.fill != fill {
            self.nodes[id].style.fill = fill;
            self.nodes[id].dirty = true;
        }
    }

    /// Changes a node's padding (left, top, right, bottom).
    pub fn set_pad(&mut self, id: Id, pad: [f32; 4]) {
        if self.nodes[id].style.pad != pad {
            self.nodes[id].style.pad = pad;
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
    /// Something waits to be repainted ([`Ui::take_damage`]).
    pub fn has_damage(&self) -> bool {
        !self.damage.is_empty()
    }

    /// The top overlay is one that Esc closes: a phone's Back closes it too.
    pub fn top_overlay_closes(&self) -> bool {
        self.open.last().is_some_and(|l| l.o.close_on_escape)
    }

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
        self.cover = None;
        self.arrange(self.root, full, full);
        for i in 0..self.open.len() {
            let (root, place) = (self.open[i].root, self.open[i].o.place);
            let (mw, mh) = self.measure(root);
            let st = &self.nodes[root].style;
            let w = if matches!(st.w, Len::Fill(_)) { full.w } else { mw }.min(full.w);
            // The height at the width it gets: wrapped text (a fixed width, or a window
            // narrower than the text) is taller than its unwrapped measure, as in `flow`.
            let h = match st.h {
                Len::Fill(_) => full.h,
                Len::Px(_) => mh,
                Len::Auto => self.height_at(root, w),
            }
            .min(full.h);
            let (x, y) = match place {
                Place::Center => ((full.w - w) / 2.0, (full.h - h) / 2.0),
                Place::At(px, py) => place_popup_point(px, py, w, h, full.w, full.h, POPUP_MARGIN),
                Place::Below(a) => {
                    let ar = self.nodes[a].rect;
                    let below = ar.bottom() + 4.0;
                    (ar.x, if below + h <= full.h { below } else { (ar.y - 4.0 - h).max(0.0) })
                }
            };
            let r = Rect::new(x.clamp(0.0, (full.w - w).max(0.0)).round(), y.clamp(0.0, (full.h - h).max(0.0)).round(), w, h);
            let (old, moved) = (self.nodes[root].rect, self.nodes[root].rect != r || self.nodes[root].dirty);
            self.arrange(root, r, full);
            if moved {
                // The shadow reaches outside the rectangle.
                for d in [old, r] {
                    if !d.is_empty() {
                        self.damage.push(d.inset(-SHADOW, -SHADOW, -SHADOW, -SHADOW));
                    }
                }
            }
        }
    }

    /// Measures an overlay root using the same rules as `Ui::layout`.
    pub(crate) fn measure_overlay_size(&self, root: Id) -> (f32, f32) {
        let full = Rect::new(0.0, 0.0, self.size.0, self.size.1);
        let (mw, mh) = self.measure(root);
        let st = &self.nodes[root].style;
        let w = if matches!(st.w, Len::Fill(_)) { full.w } else { mw }.min(full.w);
        let h = match st.h {
            Len::Fill(_) => full.h,
            Len::Px(_) => mh,
            Len::Auto => self.height_at(root, w),
        }
        .min(full.h);
        (w, h)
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
            Kind::Paragraph(p) => p.natural(),
            Kind::Choice(c) => (c.label.width + 22.0, c.font.line_height(c.size)),
            Kind::Toggle(_) => (36.0, 20.0),
            Kind::Swatch(_) => (24.0, 24.0),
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

    /// Height of a node given its width: wrapped text and what holds it get taller as they
    /// get narrower. Other nodes answer `measure`.
    fn height_at(&self, id: Id, w: f32) -> f32 {
        let n = &self.nodes[id];
        let s = &n.style;
        if let Len::Px(h) = s.h {
            return h;
        }
        let inner = (w - s.pad[0] - s.pad[2]).max(1.0);
        let pads = s.pad[1] + s.pad[3];
        match &n.kind {
            Kind::Paragraph(p) => p.height_at(inner) + pads,
            Kind::Field(f) if f.multiline => f.wrapped(inner).len() as f32 * f.font.line_height(f.size) + pads,
            Kind::Column => {
                let kids: Vec<Id> = n.children.iter().copied().filter(|&k| self.nodes[k].visible).collect();
                let mut h = 0.0;
                for &k in &kids {
                    let kw = match self.nodes[k].style.w {
                        Len::Px(v) => v,
                        Len::Fill(_) => inner,
                        Len::Auto => self.measure(k).0.min(inner),
                    };
                    h += self.height_at(k, kw);
                }
                h + s.gap * (kids.len().max(1) - 1) as f32 + pads
            }
            Kind::Row => {
                // Children's widths as the row would give them (fixed and auto first, the rest
                // shared by weight), then the tallest.
                let kids: Vec<Id> = n.children.iter().copied().filter(|&k| self.nodes[k].visible).collect();
                let (mut fixed, mut weights) = (0.0f32, 0.0f32);
                for &k in &kids {
                    match self.nodes[k].style.w {
                        Len::Px(v) => fixed += v,
                        Len::Auto => fixed += self.measure(k).0,
                        Len::Fill(f) => weights += f,
                    }
                }
                let free = (inner - fixed - s.gap * (kids.len().max(1) - 1) as f32).max(0.0);
                kids.iter()
                    .map(|&k| {
                        let kw = match self.nodes[k].style.w {
                            Len::Px(v) => v,
                            Len::Auto => self.measure(k).0,
                            Len::Fill(f) => free * f / weights.max(1e-6),
                        };
                        self.height_at(k, kw)
                    })
                    .fold(0.0, f32::max)
                    + pads
            }
            _ => self.measure(id).1,
        }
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
        let entry_cover;
        {
            let n = &mut self.nodes[id];
            let reach = reach(n);
            let grow = |v: Rect| if reach > 0.0 { v.inset(-reach, -reach, -reach, -reach) } else { v };
            // Damage inside what an ancestor already damaged is not recorded again (a
            // rebound row of a virtual list damaged itself and each cell: 214 rectangles).
            let cover = self.cover;
            entry_cover = cover;
            let inside = |d: &Rect| cover.is_some_and(|c| c.x <= d.x && c.y <= d.y && c.right() >= d.right() && c.bottom() >= d.bottom());
            if n.rect != r || n.dirty {
                if !n.vis.is_empty() && n.vis != vis && !inside(&grow(n.vis)) {
                    self.damage.push(grow(n.vis));
                }
                if !vis.is_empty() && n.visible && !inside(&grow(vis)) {
                    self.damage.push(grow(vis));
                    self.cover = Some(grow(vis));
                }
                n.dirty = false;
            }
            n.rect = r;
            n.vis = vis;
        }
        let cover_before = entry_cover;
        let s = self.nodes[id].style.clone();
        let content = r.inset(s.pad[0], s.pad[1], s.pad[2], s.pad[3]);
        match self.nodes[id].kind {
            Kind::Row => self.flow(id, content, clip, true, 0.0),
            Kind::Column | Kind::Button(_) => self.flow(id, content, clip, false, 0.0),
            Kind::List { scroll, .. } => {
                let virt = self.virt(id).map(|v| (v.count, v.row_h));
                let total = match virt {
                    Some((n, h)) => n as f32 * h,
                    None => self.flow_extent(id),
                };
                let max = (total - content.h).max(0.0);
                let scroll = scroll.clamp(0.0, max);
                let wide = self.bar_hover == Some(id) || self.bar_drag.is_some_and(|d| d.0 == id);
                let thumb = list_thumb(r, content.h, scroll, total, wide);
                if let Kind::List { scroll: s, content: c, thumb: t, .. } = &mut self.nodes[id].kind {
                    *s = scroll;
                    *c = total;
                    if *t != thumb {
                        for d in [*t, thumb] {
                            if let Some(d) = d.inset(-1.0, -1.0, -1.0, -1.0).intersect(&clip) {
                                self.damage.push(d);
                            }
                        }
                        *t = thumb;
                    }
                }
                let inner = clip.intersect(&content).unwrap_or(Rect::new(content.x, content.y, 0.0, 0.0));
                if let Some((_, row_h)) = virt {
                    // Only the pooled rows, from the first visible item down.
                    self.bind_virtual(id, scroll, content.h);
                    let first = (scroll / row_h).floor().max(0.0);
                    self.flow(id, Rect::new(content.x, content.y, content.w, content.h.max(row_h)), inner, false, first * row_h - scroll);
                } else {
                    self.flow(id, Rect::new(content.x, content.y, content.w, total.max(content.h)), inner, false, -scroll);
                }
            }
            _ => {}
        }
        self.cover = cover_before;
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
            let width = (n.rect.w - n.style.pad[0] - n.style.pad[2]).max(1.0);
            let kw = match kn.style.w {
                Len::Px(v) => v,
                Len::Fill(_) => width,
                Len::Auto => self.measure(k).0.min(width),
            };
            total += match kn.style.h {
                Len::Px(v) => v,
                _ => self.height_at(k, kw),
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
                Len::Auto => pick(measured, false).min(if horizontal { f32::MAX } else { cross_avail }),
            };
            // A column gives its children their width first: wrapped text is as tall as it
            // needs at that width.
            let main = if !horizontal && matches!(ml, Len::Auto) { self.height_at(k, cross) } else { main };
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
            let (mut main, mut cross, weight) = sizes[i];
            if weight > 0.0 {
                main = free.max(0.0) * weight / weights;
            }
            // In a row, an Auto height follows the width just given (wrapped text).
            if horizontal && matches!(self.nodes[k].style.h, Len::Auto) && matches!(self.nodes[k].kind, Kind::Paragraph(_) | Kind::Column | Kind::Field(_)) {
                cross = self.height_at(k, main).min(cross_avail.max(0.0)).max(cross.min(cross_avail));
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
        self.paint_active_splitter(self.root, c);
        for l in &self.open {
            if let Some(s) = l.o.scrim {
                c.fill_rect(region, s);
            }
            let n = &self.nodes[l.root];
            if l.o.shadow && !n.rect.is_empty() {
                draw_shadow(c, n.rect, n.style.radius);
            }
            self.paint_node(l.root, c, region);
            self.paint_active_splitter(l.root, c);
        }
        self.paint_menu_tooltip(c);
        c.restore();
    }

    fn paint_node(&self, id: Id, c: &mut dyn Canvas, region: Rect) {
        let n = &self.nodes[id];
        if !n.visible {
            return;
        }
        if n.rect.intersect(&region).is_none() {
            // What it draws outside its rectangle may still be there: a neighbour that repaints
            // must not wipe a part of its focus ring. Out of view, nothing of it is.
            let near = |by: f32| by > 0.0 && !n.vis.is_empty() && n.rect.inset(-by, -by, -by, -by).intersect(&region).is_some();
            if !near(reach(n)) {
                // Nor a part of a ring that sticks out of this one; a list cuts those.
                if !n.children.is_empty() && !matches!(n.kind, Kind::List { .. }) && near(REACH_MOST) {
                    for &k in &n.children {
                        self.paint_node(k, c, region);
                    }
                }
                return;
            }
        }
        let s = &n.style;
        let r = n.rect;
        let mut fill = s.fill;
        let mut border = s.border;
        let focused = self.focused == Some(id);
        if let Kind::Button(b) = &n.kind {
            if (self.pressed == Some(id) && self.hovered == Some(id)) || self.touch.look == Some(id) {
                fill = Some(b.press_fill);
            } else if self.hovered == Some(id) {
                fill = Some(b.hover_fill);
            }
        }
        // Options in a choice popup or context menu show focus as a highlight, like native lists:
        // a ring would be cut by the list's clip or look noisy inside a menu frame.
        let option = self.choice_items.contains_key(&id) || self.menu_items.contains_key(&id);
        let active_submenu = self.menu_items.get(&id).is_some_and(|mi| mi.submenu_overlay.is_some_and(|sub| self.is_open(sub)));
        if (option && focused && self.hovered != Some(id) && fill.is_none()) || (active_submenu && fill.is_none()) {
            if let Kind::Button(b) = &n.kind {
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
        // The box on whole pixels: one between two would smear each side of its border over both.
        let edge = crisp_rect(c, r);
        if let Some(f) = fill {
            c.fill_round_rect(edge, s.radius, f);
        }
        // Under a finger: a clickable node or a row darkens (lightens, in a dark theme).
        if self.touch.look == Some(id) && matches!(n.kind, Kind::Column | Kind::Row) {
            c.fill_round_rect(edge, s.radius, self.theme.ink.alpha(PRESSED));
        }
        // High contrast: every control outlined, so none relies on a fill colour alone.
        // (Not toggles and swatches, which draw their own shapes, nor title-bar icon buttons.)
        let own_shape = matches!(&n.kind, Kind::Toggle(_) | Kind::Swatch(_)) || matches!(&n.kind, Kind::Button(b) if b.icon.is_some());
        let outlined = match self.outline.get(&id) {
            Some(&on) => on,
            None => !own_shape && (self.is_focusable(id) || matches!(n.kind, Kind::Button(_)) || (s.click && self.hovered == Some(id))),
        };
        if border.is_none() && self.high_contrast && outlined {
            border = Some((1.0, self.theme.ink));
        }
        if let Some((w, col)) = border {
            c.stroke_round_rect(edge, s.radius, col, crisp_width(c, w));
        }
        let content = r.inset(s.pad[0], s.pad[1], s.pad[2], s.pad[3]);
        match &n.kind {
            Kind::Text(l) => {
                let ink = match self.selection_ink {
                    Some(ink) if self.on_selection(id) => ink,
                    _ => l.color,
                };
                // Too long for its box: clipped, never drawn over the next cell.
                c.save();
                c.clip_rect(content);
                l.draw_as(c, content, ink, l.align);
                c.restore();
            }
            Kind::Button(b) => {
                let ink = if self.hovered == Some(id) { b.hover_ink.unwrap_or(b.label.color) } else { b.label.color };
                let ink = match self.selection_ink {
                    Some(sel) if self.on_selection(id) => sel,
                    _ => ink,
                };
                match b.icon {
                    Some(icon) => draw_icon(c, r, icon, ink),
                    None => b.label.draw_as(c, content, ink, b.label.align),
                }
                if focused && (self.focus_visible || self.high_contrast) && !option {
                    c.stroke_round_rect(r.inset(-3.0, -3.0, -3.0, -3.0), s.radius + 3.0, self.theme.ink, 2.0);
                }
            }
            Kind::Field(f) if f.multiline => self.paint_multiline(c, f, content, focused),
            Kind::Field(f) => self.paint_field(c, f, content, focused),
            Kind::Paragraph(p) => {
                let lines = p.wrapped(content.w);
                let lh = p.line_h();
                let pad = (lh - p.font.line_height(p.size)) / 2.0;
                let first = (((region.y - content.y) / lh).floor().max(0.0)) as usize;
                for (i, l) in lines.iter().enumerate().skip(first) {
                    let top = content.y + i as f32 * lh;
                    if top > region.bottom() {
                        break;
                    }
                    c.draw_text(&l.run, p.line_x(content, l), top + pad + p.font.ascent(p.size), p.color);
                }
                self.paint_selection(id, c);
            }
            Kind::Toggle(t) => {
                let th = &self.theme;
                let track = Rect::new(content.x, content.y + (content.h - 20.0) / 2.0, 36.0f32.min(content.w), 20.0);
                let kx = if t.on { track.right() - 18.0 } else { track.x + 2.0 };
                let knob = Rect::new(kx, track.y + 2.0, 16.0, 16.0);
                if self.high_contrast {
                    // System colours only: off is an outline with an ink knob, on a highlight
                    // track with a background-coloured knob (contrast with both).
                    if t.on {
                        c.fill_round_rect(track, 10.0, th.accent);
                        c.fill_round_rect(knob, 8.0, th.bg);
                    } else {
                        c.stroke_round_rect(track.inset(0.75, 0.75, 0.75, 0.75), 9.25, th.ink, 1.5);
                        c.fill_round_rect(knob.inset(1.0, 1.0, 1.0, 1.0), 7.0, th.ink);
                    }
                } else {
                    let col = if t.on { t.on_color.unwrap_or(th.accent) } else { t.off_color.unwrap_or(th.axis) };
                    c.fill_round_rect(track, 10.0, col);
                    if self.hovered == Some(id) {
                        c.fill_round_rect(track, 10.0, th.ink.alpha(18));
                    }
                    c.fill_round_rect(knob, 8.0, Color::WHITE);
                }
                if focused && (self.focus_visible || self.high_contrast) {
                    c.stroke_round_rect(track.inset(-3.0, -3.0, -3.0, -3.0), 13.0, th.ink, 2.0);
                }
            }
            Kind::Swatch(sw) => {
                let th = &self.theme;
                let d = content.w.min(content.h);
                let dot = Rect::new(content.x + (content.w - d) / 2.0, content.y + (content.h - d) / 2.0, d, d);
                if sw.selected {
                    c.stroke_round_rect(dot.inset(-3.5, -3.5, -3.5, -3.5), d / 2.0 + 3.5, th.ink, 2.0);
                }
                c.fill_round_rect(dot, d / 2.0, sw.color);
                // A hairline so white on white (or black on black) still shows.
                c.stroke_round_rect(dot.inset(0.5, 0.5, 0.5, 0.5), d / 2.0 - 0.5, th.ink.alpha(40), 1.0);
                if focused && (self.focus_visible || self.high_contrast) {
                    c.stroke_round_rect(dot.inset(-6.5, -6.5, -6.5, -6.5), d / 2.0 + 6.5, th.accent, 2.0);
                }
            }
            Kind::Choice(ch) => {
                if self.hovered == Some(id) {
                    c.fill_round_rect(edge, s.radius, ch.hover_fill.unwrap_or(self.theme.grid));
                    if let Some((w, col)) = border {
                        c.stroke_round_rect(edge, s.radius, col, crisp_width(c, w));
                    }
                }
                let lh = ch.font.line_height(ch.size);
                let baseline = content.y + (content.h - lh) / 2.0 + ch.font.ascent(ch.size);
                c.save();
                let room = (content.w - 18.0).max(0.0);
                c.clip_rect(Rect::new(content.x, r.y, room, r.h));
                // Too long (a big text size in a fixed width): ends with "…", like a label.
                if ch.label.width > room + 0.5 {
                    c.draw_text(&fit(ch.font, ch.size, &ch.label, room, Ellipsis::End), content.x, baseline, ch.color);
                } else {
                    c.draw_text(&ch.label, content.x, baseline, ch.color);
                }
                c.restore();
                // A chevron at the right.
                let (cx, cy) = ((content.right() - 6.0).round() + 0.5, (content.y + content.h / 2.0).round());
                let mut p = crate::canvas::Path::new();
                p.move_to(cx - 4.0, cy - 2.0).line_to(cx, cy + 2.0).line_to(cx + 4.0, cy - 2.0);
                c.stroke_path(&p, ch.color, 1.3);
                if focused && (self.focus_visible || self.high_contrast) {
                    c.stroke_round_rect(r.inset(-3.0, -3.0, -3.0, -3.0), s.radius + 3.0, self.theme.ink, 2.0);
                }
            }
            Kind::Paint(_) if self.on_gpu(id) => {
                // On the GPU: its layer draws it; the CPU drew only its background.
                let mut pending = self.gpu_pending.borrow_mut();
                if !pending.contains(&id) {
                    pending.push(id);
                }
            }
            Kind::Paint(p) => {
                c.save();
                c.clip_rect(r);
                // Timed for the layer policy: what this node costs the CPU each frame.
                let t = std::time::Instant::now();
                c.cache_scope(id as u64);
                p(c, content);
                c.cache_scope(0);
                self.paint_selection(id, c);
                *self.paint_ms.borrow_mut().entry(id).or_insert(0.0) += t.elapsed().as_secs_f32() * 1000.0;
                c.restore();
            }
            Kind::List { thumb, .. } => {
                c.save();
                c.clip_rect(content);
                let inner = region.intersect(&content).unwrap_or_default();
                for &k in &n.children {
                    self.paint_node(k, c, inner);
                }
                c.restore();
                if focused && (self.focus_visible || self.high_contrast) {
                    c.stroke_round_rect(r.inset(1.0, 1.0, 1.0, 1.0), s.radius, self.theme.accent, 2.0);
                }
                if !thumb.is_empty() {
                    let active = self.bar_hover == Some(id) || self.bar_drag.is_some_and(|d| d.0 == id);
                    let col = if active { self.theme.scrollbar.alpha(self.theme.scrollbar.a.saturating_add(60)) } else { self.theme.scrollbar };
                    c.fill_round_rect(*thumb, thumb.w / 2.0, col);
                }
                return;
            }
            _ => {}
        }
        for &k in &n.children {
            self.paint_node(k, c, region);
        }
    }

    fn paint_multiline(&self, c: &mut dyn Canvas, f: &Field, content: Rect, focused: bool) {
        c.save();
        c.clip_rect(content.inset(-1.0, 0.0, -1.0, 0.0));
        let lh = f.font.line_height(f.size);
        let lines = f.wrapped(content.w);
        let e = &f.edit;
        let top_of = |i: usize| content.y + i as f32 * lh - f.scroll_y;
        let (sel_a, sel_b) = if focused && e.has_selection() && e.preedit.is_empty() { e.selection() } else { (0, 0) };
        if e.text.is_empty() && e.preedit.is_empty() {
            if let Some(p) = &f.placeholder {
                c.draw_text(p, content.x, content.y + f.font.ascent(f.size), f.placeholder_color);
            }
        }
        for (i, l) in lines.iter().enumerate() {
            let top = top_of(i);
            if top + lh < content.y || top > content.bottom() {
                continue;
            }
            if sel_a < sel_b && sel_a <= l.end && sel_b >= l.start {
                let (a, b) = (sel_a.max(l.start), sel_b.min(l.end));
                let (xa, mut xb) = (l.run.x_of(a - l.start), l.run.x_of(b - l.start));
                if sel_b > l.end {
                    xb += f.size * 0.3; // the selected line break
                }
                c.fill_rect(Rect::new(content.x + xa, top, xb - xa, lh), self.theme.selection);
                c.draw_text(&l.run, content.x, top + f.font.ascent(f.size), f.color);
                if let Some(ink) = self.selection_ink {
                    c.save();
                    c.clip_rect(Rect::new(content.x + xa, top, xb - xa, lh));
                    c.draw_text(&l.run, content.x, top + f.font.ascent(f.size), ink);
                    c.restore();
                }
                continue;
            }
            c.draw_text(&l.run, content.x, top + f.font.ascent(f.size), f.color);
        }
        drop(lines);
        if !e.preedit.is_empty() {
            let (i, xa) = f.caret_at(content.w, e.caret);
            let (_, xb) = f.caret_at(content.w, e.caret + e.preedit.len());
            c.fill_rect(Rect::new(content.x + xa, top_of(i) + f.font.ascent(f.size) + 2.0, (xb - xa).max(0.0), 1.0), f.color);
        }
        if focused && self.caret_on {
            let (_, cb) = e.display();
            let (i, x) = f.caret_at(content.w, cb);
            // Whole pixels: a 1-pixel caret at x - 0.5 was two half-grey columns.
            let cw = self.caret_width;
            c.fill_rect(Rect::new((content.x + x - cw / 2.0).round(), top_of(i), cw, lh), f.color);
        }
        c.restore();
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
            let (xa, xb) = (x0 + f.x_of(a), x0 + f.x_of(b));
            c.fill_rect(Rect::new(xa, top, xb - xa, lh), self.theme.selection);
        }
        if e.text.is_empty() && e.preedit.is_empty() {
            if let Some(p) = &f.placeholder {
                c.draw_text(p, content.x, baseline, f.placeholder_color);
            }
        }
        c.draw_text(&f.run, x0, baseline, f.color);
        if let (Some(ink), true) = (self.selection_ink, focused && e.has_selection() && e.preedit.is_empty()) {
            let (a, b) = e.selection();
            let (xa, xb) = (x0 + f.x_of(a), x0 + f.x_of(b));
            c.save();
            c.clip_rect(Rect::new(xa, top, xb - xa, lh));
            c.draw_text(&f.run, x0, baseline, ink);
            c.restore();
        }
        if !e.preedit.is_empty() {
            let (xa, xb) = (x0 + f.x_of(e.caret), x0 + f.x_of(e.caret + e.preedit.len()));
            c.fill_rect(Rect::new(xa, baseline + 2.0, xb - xa, 1.0), f.color);
        }
        if focused && self.caret_on {
            let (_, cb) = e.display();
            let x = x0 + f.x_of(cb);
            // Whole pixels: a 1-pixel caret at x - 0.5 was two half-grey columns.
            let cw = self.caret_width;
            c.fill_rect(Rect::new((x - cw / 2.0).round(), top, cw, lh), f.color);
        }
        c.restore();
    }

    // ---- input --------------------------------------------------------------------------

    pub fn hit(&self, x: f32, y: f32) -> Option<Id> {
        for l in self.open.iter().rev() {
            if let Some(h) = self.hit_node(l.root, x, y) {
                return Some(h);
            }
            if l.o.modal {
                return None;
            }
        }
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
            if matches!(self.nodes[id].kind, Kind::Button(_) | Kind::Field(_) | Kind::Choice(_) | Kind::Toggle(_) | Kind::Swatch(_)) || self.nodes[id].style.click {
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

    pub(crate) fn is_focusable(&self, id: Id) -> bool {
        match &self.nodes[id].kind {
            Kind::Field(_) | Kind::Choice(_) | Kind::Toggle(_) | Kind::Swatch(_) | Kind::Splitter(_) => true,
            Kind::Button(b) => b.focusable,
            Kind::List { virt: Some(_), .. } => true,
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

    /// Scrolls the list holding `id` so it is fully visible, its focus ring included (the
    /// ring is drawn outside the node's rectangle and the list clips at its content edge).
    pub fn scroll_into_view(&mut self, id: Id) {
        let reach = ring_reach(&self.nodes[id].kind);
        let r = self.nodes[id].rect.inset(0.0, -reach, 0.0, -reach);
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
        let base = self.top_overlay().unwrap_or(self.root);
        self.focus_order(base, &mut order);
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
            if f.multiline {
                let (_, caret) = f.edit.display();
                let lh = f.font.line_height(f.size);
                let (line, _) = f.caret_at(content.w.max(1.0), caret);
                let total = f.wrapped(content.w.max(1.0)).len() as f32 * lh;
                let (top, bottom) = (line as f32 * lh, (line + 1) as f32 * lh);
                if n.rect.h > 0.0 {
                    if top < f.scroll_y {
                        f.scroll_y = top;
                    } else if bottom > f.scroll_y + content.h {
                        f.scroll_y = bottom - content.h;
                    }
                }
                f.scroll_y = f.scroll_y.min((total - content.h).max(0.0)).max(0.0);
                n.dirty = true;
                self.caret_on = true;
                return;
            }
            let (text, caret) = f.edit.display();
            let shown = f.shown(&text);
            if f.run.text != shown {
                f.run = shape(f.font, f.size, &shown);
            }
            let cx = f.x_of(caret);
            let w = content.w.max(1.0);
            if n.rect.w <= 0.0 {
                // Not laid out yet (just added, or inside a panel being opened): scrolling
                // to the caret would push the text out of a box that has no width yet.
                f.scroll = 0.0;
            } else if cx - f.scroll > w - 1.0 {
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

    /// Sets a field's selection by byte offsets in its text (the caret at `caret`).
    #[cfg_attr(not(feature = "access"), allow(dead_code))]
    pub(crate) fn set_field_selection(&mut self, id: Id, anchor: usize, caret: usize) {
        if let Some(f) = self.field_mut(id) {
            let len = f.edit.text.len();
            let fix = |b: usize, t: &str| (0..=b.min(len)).rev().find(|&i| t.is_char_boundary(i)).unwrap_or(0);
            let (a, c) = (fix(anchor, &f.edit.text), fix(caret, &f.edit.text));
            f.edit.anchor = a;
            f.edit.caret = c;
        }
        self.reshape_field(id);
    }

    fn field_mut(&mut self, id: Id) -> Option<&mut Field> {
        match &mut self.nodes[id].kind {
            Kind::Field(f) => Some(f),
            _ => None,
        }
    }

    /// Byte offset under a window x in a field.
    fn field_byte_at(&self, id: Id, x: f32, y: f32) -> usize {
        let n = &self.nodes[id];
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        match &n.kind {
            Kind::Field(f) if f.multiline && f.edit.preedit.is_empty() => {
                let lh = f.font.line_height(f.size);
                let lines = f.wrapped(content.w);
                let i = (((y - content.y + f.scroll_y) / lh).floor().max(0.0) as usize).min(lines.len() - 1);
                let l = &lines[i];
                l.start + l.run.byte_at(x - content.x)
            }
            Kind::Field(f) if f.edit.preedit.is_empty() => f.byte_at(x - f.origin(content)),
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

    /// The list with a scrollbar whose strip contains the point.
    fn bar_at(&self, x: f32, y: f32) -> Option<Id> {
        // Too thin for a finger, which moves the list itself.
        if self.touch.is_down() {
            return None;
        }
        let id = self.list_at(x, y)?;
        let n = &self.nodes[id];
        match n.kind {
            Kind::List { thumb, .. } if !thumb.is_empty() && list_track(n.vis).contains(x, y) => Some(id),
            _ => None,
        }
    }

    /// The scroll range of a list: (visible height, content height).
    pub(crate) fn list_extent(&self, id: Id) -> (f32, f32) {
        let n = &self.nodes[id];
        let view = n.rect.h - n.style.pad[1] - n.style.pad[3];
        match n.kind {
            Kind::List { content, .. } => (view, content),
            _ => (view, view),
        }
    }

    pub(crate) fn set_scroll(&mut self, id: Id, to: f32) {
        let (view, total) = self.list_extent(id);
        if let Kind::List { scroll, .. } = &mut self.nodes[id].kind {
            *scroll = to.clamp(0.0, (total - view).max(0.0));
        }
    }

    /// Scrolls list `id` by `by` pixels; whether it moved.
    pub(crate) fn scroll_by(&mut self, id: Id, by: f32) -> bool {
        let at = |ui: &Ui| if let Kind::List { scroll, .. } = ui.nodes[id].kind { scroll } else { 0.0 };
        let was = at(self);
        self.set_scroll(id, was + by);
        at(self) != was
    }

    pub(crate) fn push_event(&mut self, e: UiEvent) {
        self.events.push(e);
    }

    pub fn mouse_move(&mut self, x: f32, y: f32) -> Cursor {
        if let Some((id, from, last)) = self.split_drag {
            let by = self.along(id, x, y) - from;
            if by != last.unwrap_or(0.0) {
                self.split_drag = Some((id, from, Some(by)));
                self.events.push(UiEvent::Dragged { id, by });
            }
            return self.split_cursor(id);
        }
        if self.selecting_text() {
            self.select_move(x, y);
            return Cursor::IBeam;
        }
        if let Some((id, grab)) = self.bar_drag {
            let r = self.nodes[id].rect;
            let thumb = match self.nodes[id].kind {
                Kind::List { thumb, .. } => thumb,
                _ => Rect::default(),
            };
            let track = list_track(r);
            let (view, total) = self.list_extent(id);
            let travel = (track.h - thumb.h).max(1.0);
            self.set_scroll(id, (y - grab - track.y) / travel * (total - view));
            return Cursor::Arrow;
        }
        let split = if self.selecting { None } else { self.splitter_at(x, y) };
        let bar = if split.is_some() { None } else { self.bar_at(x, y) };
        if bar != self.bar_hover {
            self.bar_hover = bar;
        }
        if self.selecting {
            if let Some(id) = self.focused {
                let b = self.field_byte_at(id, x, y);
                if let Some(f) = self.field_mut(id) {
                    f.edit.click(b, true);
                }
                self.reshape_field(id);
            }
        }
        let target = if bar.is_some() { None } else { split.or_else(|| self.interactive_at(x, y)) };
        if target != self.hovered {
            let old = self.hovered;
            // Everything with a hover look repaints (buttons, choices, toggles).
            for id in [old, target].into_iter().flatten() {
                if matches!(self.nodes[id].kind, Kind::Button(_) | Kind::Choice(_) | Kind::Toggle(_) | Kind::Swatch(_) | Kind::Splitter(_)) {
                    self.nodes[id].dirty = true;
                }
            }
            self.hovered = target;
            self.update_menu_hover(old, target);
        }
        let on_text = target.is_none() && bar.is_none() && self.on_selectable(x, y);
        let on_link = self.hover_link(on_text, x, y);
        match target.map(|t| &self.nodes[t].kind) {
            Some(Kind::Field(_)) => Cursor::IBeam,
            Some(Kind::Splitter(_)) => split.map_or(Cursor::Arrow, |id| self.split_cursor(id)),
            Some(_) if self.hand_cursor => Cursor::Hand,
            None if self.hand_cursor && bar.is_none() && self.virtual_row_at(x, y).is_some() => Cursor::Hand,
            None if on_link => Cursor::Hand,
            None if on_text => Cursor::IBeam,
            _ => Cursor::Arrow,
        }
    }

    fn split_cursor(&self, id: Id) -> Cursor {
        if matches!(self.nodes[id].kind, Kind::Splitter(Split::Horizontal)) { Cursor::ResizeV } else { Cursor::ResizeH }
    }

    pub fn mouse_leave(&mut self) {
        self.hover_link(false, 0.0, 0.0);
        if let Some(h) = self.hovered.take() {
            self.nodes[h].dirty = true;
        }
        self.clear_menu_tooltip();
        if self.bar_drag.is_none() {
            self.bar_hover = None;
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

    /// Handles a press outside the top overlay. Returns `(consumed, events)`.
    /// Clicking outside a submenu+parent context-menu chain closes the whole chain at once;
    /// clicking inside the parent menu closes only the submenu so the parent click proceeds.
    pub(crate) fn handle_outside_press(&mut self, x: f32, y: f32) -> (bool, Vec<UiEvent>) {
        let mut ev = Vec::new();
        let Some(l) = self.open.last() else {
            return (false, ev);
        };
        if !l.o.close_on_outside || self.nodes[l.root].vis.contains(x, y) {
            return (false, ev);
        }
        let top = l.root;
        if let Some(parent) = self.menus.get(&top).and_then(|m| m.parent) {
            if self.is_open(parent) && self.nodes[parent].vis.contains(x, y) {
                self.close(top);
                ev.push(UiEvent::Closed(top));
                return (false, ev);
            }
        }
        let root = self.close_menu_chain(top).unwrap_or(top);
        ev.push(UiEvent::Closed(root));
        (true, ev)
    }

    /// Right mouse button pressed at `(x, y)` (logical pixels) with modifiers.
    /// Closes any open outside-closing popup and records the pressed target node.
    pub fn right_down(&mut self, x: f32, y: f32, _mods: Mods) -> Vec<UiEvent> {
        let (consumed, ev) = self.handle_outside_press(x, y);
        if consumed {
            self.right_pressed = None;
            return ev;
        }
        self.right_pressed = self.hit(x, y);
        ev
    }

    /// Right mouse button released at `(x, y)` (logical pixels) with modifiers.
    /// Emits `UiEvent::ContextMenu` when released on the same target node that was pressed.
    pub fn right_up(&mut self, x: f32, y: f32, mods: Mods) -> Vec<UiEvent> {
        let Some(pressed) = self.right_pressed.take() else {
            return Vec::new();
        };
        if !self.is_shown(pressed) {
            return Vec::new();
        }
        if self.hit(x, y) == Some(pressed) {
            vec![UiEvent::ContextMenu { target: pressed, x, y, mods, from_keyboard: false }]
        } else {
            Vec::new()
        }
    }

    pub fn mouse_down(&mut self, x: f32, y: f32, shift: bool, double: bool) {
        let (consumed, outside_ev) = self.handle_outside_press(x, y);
        if !outside_ev.is_empty() {
            self.events.extend(outside_ev);
        }
        if consumed {
            return;
        }
        if let Some(id) = self.splitter_at(x, y) {
            self.nodes[id].dirty = true;
            if double {
                self.events.push(UiEvent::Clicked(id));
            } else {
                self.split_drag = Some((id, self.along(id, x, y), None));
            }
            return;
        }
        if let Some(id) = self.bar_at(x, y) {
            let thumb = match self.nodes[id].kind {
                Kind::List { thumb, .. } => thumb,
                _ => Rect::default(),
            };
            if y >= thumb.y && y < thumb.bottom() {
                self.bar_drag = Some((id, y - thumb.y));
            } else {
                // A press on the track pages towards it.
                let (view, _) = self.list_extent(id);
                let now = match self.nodes[id].kind {
                    Kind::List { scroll, .. } => scroll,
                    _ => 0.0,
                };
                self.set_scroll(id, if y < thumb.y { now - view * 0.9 } else { now + view * 0.9 });
            }
            self.bar_hover = Some(id);
            return;
        }
        let target = self.interactive_at(x, y);
        if target.is_none() {
            if let Some((list, row)) = self.virtual_row_at(x, y) {
                self.focus(Some(list), false);
                if self.virtual_selected(list) != Some(row) {
                    self.select_row(list, Some(row));
                    self.events.push(UiEvent::Changed(list));
                }
                if double {
                    self.events.push(UiEvent::Submit(list));
                }
                return;
            }
            if self.select_down(x, y, shift, double) {
                return;
            }
        }
        self.pressed = target;
        let Some(id) = target else { return };
        self.nodes[id].dirty = true;
        match &self.nodes[id].kind {
            Kind::Field(_) => {
                self.clear_text_selection();
                self.focus(Some(id), false);
                let b = self.field_byte_at(id, x, y);
                let triple = self.is_triple(x, y, double) && !shift;
                if let Some(f) = self.field_mut(id) {
                    if triple {
                        f.edit.select_line(b);
                    } else if double {
                        f.edit.select_word(b);
                    } else {
                        f.edit.click(b, shift);
                    }
                }
                self.selecting = !double && !triple;
                self.reshape_field(id);
            }
            Kind::Button(b) if b.focusable => self.focus(Some(id), false),
            Kind::Choice(_) | Kind::Toggle(_) | Kind::Swatch(_) => self.focus(Some(id), false),
            _ => {}
        }
    }

    pub fn mouse_up(&mut self, x: f32, y: f32) -> Option<UiEvent> {
        self.selecting = false;
        if let Some(e) = self.select_up(x, y) {
            return Some(e);
        }
        if self.split_drag.is_some() {
            return self.end_split(false).pop();
        }
        if self.bar_drag.take().is_some() {
            self.bar_hover = self.bar_at(x, y);
            return None;
        }
        let pressed = self.pressed.take()?;
        self.nodes[pressed].dirty = true;
        if self.interactive_at(x, y) != Some(pressed) {
            return None;
        }
        match self.nodes[pressed].kind {
            Kind::Button(_) => self.activate_opt(pressed),
            Kind::Choice(_) => {
                self.open_choice(pressed);
                None
            }
            Kind::Toggle(_) | Kind::Swatch(_) => self.flip(pressed),
            _ if self.nodes[pressed].style.click => Some(UiEvent::Clicked(pressed)),
            _ => None,
        }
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
        if key == Key::Escape && self.split_drag.is_some() {
            return self.end_split(true);
        }
        if key == Key::Tab && !m.ctrl && !m.alt {
            self.tab(m.shift);
            return ev;
        }
        let in_field = self.focused.and_then(|f| self.field_ref(f)).is_some_and(|f| f.edit.selection().0 != f.edit.selection().1);
        if key == Key::C && m == Mods::CTRL && !in_field {
            if let Some(text) = self.selected_text() {
                clip.set(&text);
                return ev;
            }
        }
        // A focused field keeps its editing keys; a focused button or choice keeps Enter and
        // Space (as a default button yields to the focused one on Windows).
        let control_first = self.focused.is_some_and(|f| matches!(self.nodes[f].kind, Kind::Button(_) | Kind::Choice(_) | Kind::Toggle(_) | Kind::Swatch(_) | Kind::List { virt: Some(_), .. })) && matches!(key, Key::Enter | Key::Space) && m == Mods::NONE;
        let field_first = (self.focused_field().is_some() && Ui::field_uses(key, m)) || control_first;
        if !field_first {
            if let Some(e) = self.shortcut_for(key, m) {
                ev.push(e);
                return ev;
            }
        }
        if let Some(l) = self.open.last() {
            let (root, o) = (l.root, l.o);
            if key == Key::Escape && o.close_on_escape {
                self.close(root);
                ev.push(UiEvent::Closed(root));
                return ev;
            }
            if key == Key::Left && self.menus.get(&root).is_some_and(|mm| mm.parent.is_some()) {
                self.close(root);
                ev.push(UiEvent::Closed(root));
                return ev;
            }
            let in_field = self.focused_field().is_some();
            if o.arrows_move_focus && !in_field && matches!(key, Key::Up | Key::Down) {
                self.tab(key == Key::Up);
                return ev;
            }
        }
        let is_context_key = key == Key::Menu || (key == Key::F(10) && m.shift && !m.ctrl && !m.alt);
        if is_context_key {
            let (target, x, y) = match self.focused {
                Some(f) if self.is_shown(f) => {
                    let r = self.nodes[f].rect;
                    (f, r.x, r.bottom())
                }
                _ => {
                    let r = self.nodes[self.root].rect;
                    (self.root, r.x + r.w * 0.5, r.y + r.h * 0.5)
                }
            };
            ev.push(UiEvent::ContextMenu { target, x, y, mods: m, from_keyboard: true });
            return ev;
        }
        let Some(id) = self.focused else { return ev };
        if key == Key::Right && self.menu_items.get(&id).is_some_and(|mi| mi.submenu_items.is_some() && mi.disabled_reason.is_none()) {
            self.open_submenu_for(id);
            return ev;
        }
        if let Some(v) = self.virt(id) {
            let (count, sel, row_h) = (v.count, v.selected, v.row_h);
            let (view, _) = self.list_extent(id);
            let page = ((view / row_h).floor() as usize).max(1);
            let to = match key {
                Key::Down => Some(sel.map_or(0, |s| s + 1)),
                Key::Up => Some(sel.map_or(0, |s| s.saturating_sub(1))),
                Key::PageDown => Some(sel.map_or(0, |s| s + page)),
                Key::PageUp => Some(sel.map_or(0, |s| s.saturating_sub(page))),
                Key::Home => Some(0),
                Key::End => Some(count.saturating_sub(1)),
                Key::Enter if sel.is_some() => {
                    ev.push(UiEvent::Submit(id));
                    None
                }
                _ => None,
            };
            if let Some(to) = to.filter(|_| count > 0).map(|t| t.min(count - 1)) {
                if Some(to) != sel {
                    self.select_row(id, Some(to));
                    ev.push(UiEvent::Changed(id));
                }
            }
            return ev;
        }
        if matches!(self.nodes[id].kind, Kind::Button(_)) {
            if matches!(key, Key::Enter | Key::Space) {
                if let Some(e) = self.activate_opt(id) {
                    ev.push(e);
                }
            }
            return ev;
        }
        match self.nodes[id].kind {
            Kind::Splitter(way) => {
                let (less, more) = if way == Split::Vertical { (Key::Left, Key::Right) } else { (Key::Up, Key::Down) };
                let step = if m.shift { 32.0 } else { 8.0 };
                if key == less || key == more {
                    ev.push(UiEvent::Dragged { id, by: if key == less { -step } else { step } });
                    ev.push(UiEvent::DragEnded(id));
                } else if key == Key::Enter {
                    ev.push(UiEvent::Clicked(id));
                }
                return ev;
            }
            Kind::Toggle(_) => {
                if matches!(key, Key::Space | Key::Enter) {
                    ev.extend(self.flip(id));
                }
                return ev;
            }
            Kind::Swatch(sw) => {
                match key {
                    Key::Space | Key::Enter => ev.extend(self.flip(id)),
                    Key::Left | Key::Right | Key::Up | Key::Down => {
                        let group = self.swatch_group(sw.group);
                        let i = group.iter().position(|&g| g == id).unwrap_or(0);
                        let to = if matches!(key, Key::Left | Key::Up) { (i + group.len() - 1) % group.len() } else { (i + 1) % group.len() };
                        let next = group[to];
                        let kb = self.focus_visible;
                        self.focus(Some(next), kb);
                        ev.extend(self.flip(next));
                    }
                    _ => {}
                }
                return ev;
            }
            _ => {}
        }
        if let Kind::Choice(c) = &self.nodes[id].kind {
            let (sel, n) = (c.selected, c.options.len());
            match key {
                Key::Enter | Key::Space | Key::F4 => self.open_choice(id),
                // Left and Right too: in a table row, Up and Down usually move between rows.
                Key::Up | Key::Down | Key::Left | Key::Right | Key::Home | Key::End if n > 0 => {
                    let to = match key {
                        Key::Up | Key::Left => sel.saturating_sub(1),
                        Key::Down | Key::Right => (sel + 1).min(n - 1),
                        Key::Home => 0,
                        _ => n - 1,
                    };
                    if to != sel {
                        self.set_choice_selected(id, to);
                        ev.push(UiEvent::Changed(id));
                    }
                }
                _ => {}
            }
            return ev;
        }
        if self.field_ref(id).is_some_and(|f| f.multiline) {
            if let Some(handled) = self.multiline_key(id, key, m, clip) {
                return handled;
            }
        }
        let Some(f) = self.field_mut(id) else { return ev };
        let masked = f.mask.is_some();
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
                if e.has_selection() && !masked {
                    clip.set(e.selected_text());
                }
                false
            }
            Key::X if w && masked => false,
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

    /// The keys a multi-line field handles differently from a single-line one: moving between
    /// lines, Enter, and pasting with line breaks. None: the usual handling.
    fn multiline_key(&mut self, id: Id, key: Key, m: Mods, clip: &mut dyn Clipboard) -> Option<Vec<UiEvent>> {
        let n = &self.nodes[id];
        let content = n.rect.inset(n.style.pad[0], n.style.pad[1], n.style.pad[2], n.style.pad[3]);
        let Kind::Field(f) = &n.kind else { return None };
        let lh = f.font.line_height(f.size);
        let w = content.w.max(1.0);
        let caret = f.edit.caret;
        let (line, x) = f.caret_at(w, caret);
        let page = ((content.h / lh).floor() as usize).max(1);
        let target = |f: &Field, to: usize| {
            let lines = f.wrapped(w);
            let l = &lines[to.min(lines.len() - 1)];
            l.start + l.run.byte_at(x)
        };
        let count = f.wrapped(w).len();
        let to = match key {
            Key::Up if line == 0 => Some(0),
            Key::Up => Some(target(f, line - 1)),
            Key::Down if line + 1 >= count => Some(f.edit.text.len()),
            Key::Down => Some(target(f, line + 1)),
            Key::PageUp => Some(target(f, line.saturating_sub(page))),
            Key::PageDown => Some(target(f, line + page)),
            Key::Home if m.ctrl => Some(0),
            Key::End if m.ctrl => Some(f.edit.text.len()),
            Key::Home => Some(f.wrapped(w)[line].start),
            Key::End => Some(f.wrapped(w)[line].end),
            _ => None,
        };
        let mut ev = Vec::new();
        if let Some(to) = to {
            let shift = m.shift;
            if let Some(f) = self.field_mut(id) {
                f.edit.click(to, shift);
            }
            self.reshape_field(id);
            return Some(ev);
        }
        let changed = match key {
            Key::Enter if m.ctrl => {
                ev.push(UiEvent::Submit(id));
                return Some(ev);
            }
            Key::Enter if !m.alt => self.field_mut(id).is_some_and(|f| f.edit.insert_newline()),
            Key::V if m.ctrl && !m.shift => match clip.get() {
                Some(t) => self.field_mut(id).is_some_and(|f| f.edit.paste_lines(&t)),
                None => false,
            },
            _ => return None,
        };
        self.reshape_field(id);
        if changed {
            ev.push(UiEvent::Changed(id));
        }
        Some(ev)
    }

    /// Typed characters (after dead keys) or an IME result.
    pub fn insert_text(&mut self, s: &str) -> Vec<UiEvent> {
        let Some(id) = self.focused else { return Vec::new() };
        if self.virt(id).is_some() && self.row_text.contains_key(&id) {
            return self.type_ahead(id, s);
        }
        if let Kind::Choice(c) = &self.nodes[id].kind {
            // Typing the first character of an option picks it (closed or open).
            return match c.next_starting_with(s) {
                Some(i) => {
                    self.set_choice_selected(id, i);
                    vec![UiEvent::Changed(id)]
                }
                None => Vec::new(),
            };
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

    /// The focused node takes typed text: a field, a drop-down, or a virtual list with
    /// item texts for type-ahead ([`Ui::set_row_text`]). Otherwise the app gets it.
    pub fn focused_takes_text(&self) -> bool {
        self.focused_input().is_some() || self.focused.is_some_and(|f| self.virt(f).is_some() && self.row_text.contains_key(&f))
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
        if f.multiline {
            let lh = f.font.line_height(f.size);
            let (i, x) = f.caret_at(content.w, f.edit.caret);
            return Some(Rect::new(content.x + x, content.y + i as f32 * lh - f.scroll_y, 1.0, lh));
        }
        let x = f.origin(content) + f.x_of(f.edit.caret);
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

/// The scrollbar thumb of a list: a thin bar in the last pixels of its padding, empty
/// when the content fits.
/// The scrollbar's track: the list's right edge, inset from its corners.
fn list_track(r: Rect) -> Rect {
    Rect::new(r.right() - BAR_ZONE, r.y + 4.0, BAR_ZONE, (r.h - 8.0).max(0.0))
}

/// How far to each side of its line a splitter takes the pointer.
pub const SPLIT_REACH: f32 = 4.0;

/// The width of the strip at a list's right edge where the scrollbar takes the pointer.
const BAR_ZONE: f32 = 14.0;

/// The scrollbar thumb of a list (empty when the content fits): 6 px wide, 9 px while
/// hovered or dragged, 4 px from the edge.
fn list_thumb(r: Rect, view_h: f32, scroll: f32, total: f32, wide: bool) -> Rect {
    if total <= view_h + 0.5 || view_h <= 0.0 {
        return Rect::default();
    }
    let track = list_track(r);
    let h = (track.h * view_h / total).max(28.0).min(track.h);
    let y = track.y + (track.h - h) * (scroll / (total - view_h));
    let w = if wide { 9.0 } else { 6.0 };
    Rect::new(r.right() - 4.0 - w, y, w, h)
}

/// A soft shadow under an overlay: rings of low alpha, a little lower than the rectangle.
fn draw_shadow(c: &mut dyn Canvas, r: Rect, radius: f32) {
    let steps = 5;
    for i in (1..=steps).rev() {
        let d = i as f32 * SHADOW / steps as f32;
        let a = (36 / steps) as u8 + 1;
        c.fill_round_rect(Rect::new(r.x - d * 0.8, r.y - d * 0.5 + 2.0, r.w + d * 1.6, r.h + d * 1.3), radius + d, Color { r: 0, g: 0, b: 0, a });
    }
}

pub(crate) fn draw_icon(c: &mut dyn Canvas, r: Rect, icon: Icon, color: Color) {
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

    /// A node is a `Vec` slot: its size is paid by every node, used or not (and up to twice
    /// over, in the vector's spare capacity). The budget is what fits in four cache lines;
    /// the sizes are printed (`--nocapture`) so a growth is easy to place.
    #[test]
    fn a_node_fits_in_four_cache_lines() {
        use std::mem::size_of;
        for (name, size) in [
            ("Node", size_of::<Node>()),
            ("Kind", size_of::<Kind>()),
            ("Style", size_of::<Style>()),
            ("Label", size_of::<Label>()),
            ("Button", size_of::<Button>()),
            ("Paragraph", size_of::<Paragraph>()),
            ("Toggle", size_of::<Toggle>()),
            ("Swatch", size_of::<Swatch>()),
            ("TextRun", size_of::<TextRun>()),
            ("Glyph", size_of::<crate::text::Glyph>()),
            ("Field (boxed)", size_of::<Field>()),
            ("Choice (boxed)", size_of::<Choice>()),
        ] {
            println!("{name:14} {size:4} bytes");
        }
        assert!(size_of::<Node>() <= 256, "Node is {} bytes", size_of::<Node>());
    }

    #[test]
    fn shrink_gives_back_the_node_list_s_spare_room_and_keeps_some() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        let col = ui.column(ui.root, Style::new());
        let ids: Vec<Id> = (0..2600).map(|_| ui.column(col, Style::new())).collect();
        let (n, before) = (ui.nodes.len(), ui.nodes.capacity());
        assert!(before >= 4096, "a Vec doubles: {before}");
        ui.shrink();
        let after = ui.nodes.capacity();
        assert!(after >= n + n / 8 && after < n + n / 4, "an eighth spare: {after} for {n}");
        // Nothing moved as far as the tree can tell, and adding goes on without a copy.
        assert!(ids.iter().all(|&id| ui.nodes[id].parent == Some(col)));
        ui.column(col, Style::new());
        assert_eq!(ui.nodes.capacity(), after);
        // Little to give back: left alone.
        ui.shrink();
        assert_eq!(ui.nodes.capacity(), after);
    }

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
    fn choice_changes_by_left_right_and_typing_its_first_character() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (200.0, 100.0);
        let rates = ["21 %", "10 %", "4 %", "0 %"];
        let root = ui.root;
        let c = ui.choice(root, Choice::new(&rates, 0, crate::text::tests::tab(), 13.0, Color::hex(0)), Style::new().w(Len::Px(80.0)).h(Len::Px(26.0)));
        ui.layout();
        ui.focus(Some(c), true);
        // In a table row Up and Down move between rows, so Left and Right change it too.
        assert_eq!(ui.key(Key::Right, Mods::NONE, &mut NoClip), vec![UiEvent::Changed(c)]);
        assert_eq!(ui.nodes[c].text(), "10 %");
        ui.key(Key::Left, Mods::NONE, &mut NoClip);
        assert_eq!(ui.choice_selected(c), 0);
        // Typing the first character picks the option: "4" is 4 %, "1" is 10 %.
        assert_eq!(ui.insert_text("4"), vec![UiEvent::Changed(c)]);
        assert_eq!(ui.choice_selected(c), 2);
        ui.insert_text("1");
        assert_eq!(ui.nodes[c].text(), "10 %");
        assert!(ui.insert_text("x").is_empty(), "no option starts with x");
        assert_eq!(ui.choice_selected(c), 1);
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
    fn password_fields_draw_dots_and_keep_the_text_off_the_clipboard() {
        struct Clip(Option<String>);
        impl Clipboard for Clip {
            fn get(&mut self) -> Option<String> {
                self.0.clone()
            }
            fn set(&mut self, s: &str) {
                self.0 = Some(s.to_string());
            }
        }
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        let f = Field::new("ab", crate::text::tests::sans(), 14.0, Color::hex(0)).password();
        let f = ui.field(ui.root, f, Style::new().w(Len::Px(200.0)).h(Len::Px(30.0)));
        ui.size = (200.0, 60.0);
        ui.layout();
        ui.focus(Some(f), false);
        ui.insert_text("ñ1");
        ui.layout();
        assert_eq!(ui.field_text(f), "abñ1", "the field keeps what was typed");
        let Kind::Field(fd) = &ui.nodes[f].kind else { panic!() };
        assert_eq!(fd.run.text, "••••", "and draws a dot per character");
        let caret = fd.x_of(fd.edit.caret);
        assert!((caret - fd.run.width).abs() < 0.01, "the caret is after the last dot");
        assert_eq!(fd.byte_at(fd.run.width + 5.0), "abñ1".len(), "a click past the end is the end");
        let mut clip = Clip(None);
        ui.key(Key::A, Mods::CTRL, &mut clip);
        ui.key(Key::C, Mods::CTRL, &mut clip);
        ui.key(Key::X, Mods::CTRL, &mut clip);
        assert_eq!(clip.0, None, "copy and cut do nothing");
        assert_eq!(ui.field_text(f), "abñ1");
        ui.key(Key::Backspace, Mods::NONE, &mut clip);
        assert_eq!(ui.field_text(f), "", "the selection is deleted as usual");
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
    fn a_field_focused_before_its_first_layout_shows_its_text() {
        let mut ui = Ui::new(Theme::neutral(crate::text::tests::tab()));
        ui.size = (300.0, 60.0);
        let root = ui.root;
        let f = ui.field(root, Field::new("Rehabilitación de fachada", crate::text::tests::sans(), 14.0, Color::hex(0)), Style::new().w(Len::Px(260.0)).h(Len::Px(30.0)));
        ui.focus(Some(f), true); // a panel opening: focus first, layout after
        ui.layout();
        assert_eq!(ui.field_ref(f).unwrap().scroll, 0.0, "the text starts at the left edge");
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
    #[test]
    fn tabbing_to_a_control_scrolls_its_focus_ring_into_view_too() {
        let font = crate::text::tests::tab();
        let mut ui = Ui::new(Theme::neutral(font));
        ui.size = (200.0, 100.0);
        let list = ui.list(ui.root, Style::new().w(Len::Fill(1.0)).h(Len::Fill(1.0)).gap(10.0));
        let choices: Vec<Id> = (0..10).map(|_| ui.choice(list, Choice::new(&["a", "b"], 0, font, 13.0, Color::hex(0)), Style::new().w(Len::Fill(1.0)).h(Len::Px(30.0)))).collect();
        ui.layout();
        let view = ui.nodes[list].rect;
        // Down: the fourth choice ends below the fold; its ring's bottom edge must show.
        for _ in 0..4 {
            ui.key(Key::Tab, Mods::default(), &mut NoClip);
        }
        assert_eq!(ui.focused, Some(choices[3]));
        ui.layout();
        let r = ui.nodes[choices[3]].rect;
        assert!(r.bottom() + 5.0 <= view.bottom() + 0.01, "the ring's bottom is inside the list: {} + 5 > {}", r.bottom(), view.bottom());
        // Back up: the ring's top edge must show.
        for _ in 0..2 {
            ui.key(Key::Tab, Mods::SHIFT, &mut NoClip);
        }
        assert_eq!(ui.focused, Some(choices[1]));
        ui.layout();
        let r = ui.nodes[choices[1]].rect;
        assert!(r.y - 5.0 >= view.y - 0.01, "the ring's top is inside the list: {} - 5 < {}", r.y, view.y);
        // The first control cannot scroll past the start: the list's own padding is the app's.
        ui.key(Key::Tab, Mods::SHIFT, &mut NoClip);
        ui.layout();
        assert_eq!(ui.nodes[choices[0]].rect.y, view.y);
    }

    #[test]
    fn labels_too_long_for_their_box_end_with_an_ellipsis() {
        let font = crate::text::tests::sans();
        let l = Label::new("Northwind Renovations Ltd.", font, 14.0, Color::hex(0));
        // Fits: drawn whole.
        assert_eq!(l.shown(400.0).text, "Northwind Renovations Ltd.");
        // Too long: cut after whole characters, the space before the dots dropped, and it fits.
        let s = l.shown(150.0);
        assert!(s.text.ends_with('\u{2026}') && s.text.starts_with("Northwind"), "{}", s.text);
        assert!(!s.text.contains(" \u{2026}"), "{}", s.text);
        assert!(s.width <= 150.5, "{}", s.width);
        drop(s);
        // The full text is still the label's (screen readers read it).
        assert_eq!(l.text(), "Northwind Renovations Ltd.");
        // Middle keeps both ends.
        let m = Label::new(r"D:\Facturas\2026\Northwind\F-0142.pdf", font, 14.0, Color::hex(0)).ellipsis(Ellipsis::Middle);
        let s = m.shown(170.0);
        assert!(s.text.starts_with("D:") && s.text.ends_with(".pdf") && s.text.contains('\u{2026}'), "{}", s.text);
        assert!(s.width <= 170.5);
        drop(s);
        // None: unchanged, clipped at the box as before.
        let n = Label::new("Northwind Renovations Ltd.", font, 14.0, Color::hex(0)).ellipsis(Ellipsis::None);
        assert_eq!(n.shown(150.0).text, "Northwind Renovations Ltd.");
        // A box narrower than the dots: just the dots.
        assert_eq!(l.shown(4.0).text, "\u{2026}");
    }

    #[test]
    fn set_text_redraws_the_ellipsis_for_the_new_text() {
        use crate::skia::render_offscreen;
        let font = crate::text::tests::sans();
        let mut ui = Ui::new(Theme::neutral(font));
        let t = ui.text(ui.root, Label::new("Humongous Insurance Company", font, 14.0, Color::hex(0)), Style::new().w(Len::Px(120.0)));
        ui.size = (300.0, 50.0);
        let (_, _) = render_offscreen(&mut ui, 300, 50, 1.0);
        ui.set_text(t, "Fourth Coffee Fitouts and Interiors");
        let (_, _) = render_offscreen(&mut ui, 300, 50, 1.0);
        let Kind::Text(l) = &ui.nodes[t].kind else { panic!() };
        assert!(l.shown(120.0).text.starts_with("Fourth"), "{}", l.shown(120.0).text);
    }

    #[test]
    fn a_password_is_one_word_for_word_jumps_double_click_and_word_deletes() {
        let font = crate::text::tests::sans();
        let mut ui = Ui::new(Theme::neutral(font));
        let pw = ui.field(ui.root, Field::new("correct horse battery", font, 14.0, Color::hex(0)).password(), Style::new().w(Len::Px(260.0)).h(Len::Px(30.0)));
        ui.size = (300.0, 50.0);
        ui.layout();
        ui.focus(Some(pw), true);
        // Ctrl+Left from the end goes to the start, not to the start of "battery".
        ui.key(Key::End, Mods::NONE, &mut NoClip);
        ui.key(Key::Left, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_ref(pw).unwrap().edit.caret, 0);
        ui.key(Key::Right, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_ref(pw).unwrap().edit.caret, 21);
        // A double-click in the middle selects all of it.
        let r = ui.nodes[pw].rect;
        ui.mouse_down(r.x + 70.0, r.y + 15.0, false, true);
        ui.mouse_up(r.x + 70.0, r.y + 15.0);
        assert_eq!(ui.field_ref(pw).unwrap().edit.selection(), (0, 21));
        // Ctrl+Backspace from the end clears it all.
        ui.key(Key::End, Mods::NONE, &mut NoClip);
        ui.key(Key::Backspace, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_text(pw), "");
        // An ordinary field still stops at words.
        let f = ui.field(ui.root, Field::new("correct horse battery", font, 14.0, Color::hex(0)), Style::new().w(Len::Px(260.0)).h(Len::Px(30.0)));
        ui.layout();
        ui.focus(Some(f), true);
        ui.key(Key::End, Mods::NONE, &mut NoClip);
        ui.key(Key::Left, Mods::CTRL, &mut NoClip);
        assert_eq!(ui.field_ref(f).unwrap().edit.caret, 14);
    }
}
