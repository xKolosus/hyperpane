//! What a phone's on-screen keyboard asks of the field it types in. It counts in UTF-16 units,
//! and the word it is still composing is part of the text to it.

use crate::widgets::{Field, Id, Kind, Ui, UiEvent};

fn units(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The place `n` units before `from`; never inside a character, which goes whole.
fn back(text: &str, from: usize, n: usize) -> usize {
    let (mut at, mut left) = (from, n);
    for c in text[..from].chars().rev() {
        if left == 0 {
            break;
        }
        at -= c.len_utf8();
        left = left.saturating_sub(c.len_utf16());
    }
    at
}

/// The place `n` units after `from`, in the same way.
fn forward(text: &str, from: usize, n: usize) -> usize {
    let (mut at, mut left) = (from, n);
    for c in text[from..].chars() {
        if left == 0 {
            break;
        }
        at += c.len_utf8();
        left = left.saturating_sub(c.len_utf16());
    }
    at
}

/// A piece of the text, for [`Ui::typing_text`].
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Piece {
    Before,
    After,
    Selected,
}

impl Ui {
    fn typed_in(&mut self) -> Option<(Id, &mut Field)> {
        let id = self.focused_field()?;
        match &mut self.nodes[id].kind {
            Kind::Field(f) => Some((id, f)),
            _ => None,
        }
    }

    /// Where the selection starts and ends (the caret: both the same), and how much just
    /// before the caret is still being composed.
    pub fn typing_at(&self) -> Option<(usize, usize, usize)> {
        let e = &self.field_ref(self.focused_field()?)?.edit;
        let composed = units(&e.preedit);
        if composed > 0 {
            let caret = units(&e.text[..e.caret]) + composed;
            return Some((caret, caret, composed));
        }
        let (a, b) = e.selection();
        Some((units(&e.text[..a]), units(&e.text[..b]), 0))
    }

    /// At most `n` units of the text before or after the selection, or all that is selected.
    /// A password shows as its dots.
    pub fn typing_text(&self, piece: Piece, n: usize) -> String {
        let Some(f) = self.focused_field().and_then(|id| self.field_ref(id)) else { return String::new() };
        let (text, caret) = f.edit.display();
        let (a, b) = if f.edit.preedit.is_empty() { f.edit.selection() } else { (caret, caret) };
        let piece = match piece {
            Piece::Before => &text[back(&text, a, n)..a],
            Piece::After => &text[b..forward(&text, b, n)],
            Piece::Selected => &text[a..b],
        };
        match f.mask {
            Some(dot) => piece.encode_utf16().map(|_| dot).collect(),
            None => piece.to_string(),
        }
    }

    /// Selects from `start` to `end`, with the caret at `end`. Nothing may be being composed.
    pub fn typing_select(&mut self, start: usize, end: usize) {
        let Some((_, f)) = self.typed_in() else { return };
        f.edit.click(forward(&f.edit.text, 0, start), false);
        f.edit.click(forward(&f.edit.text, 0, end), true);
        self.set_preedit("");
    }

    /// Takes out what is between `start` and `end`; the caret stays there.
    pub fn typing_erase(&mut self, start: usize, end: usize) -> Vec<UiEvent> {
        self.typing_select(start, end);
        let Some((id, f)) = self.typed_in() else { return Vec::new() };
        if !f.edit.has_selection() {
            return Vec::new();
        }
        f.edit.backspace(false);
        self.set_preedit("");
        vec![UiEvent::Changed(id)]
    }

    /// Takes out this much before and after the selection, and before what is being composed;
    /// both stay.
    pub fn typing_erase_around(&mut self, before: usize, after: usize) -> Vec<UiEvent> {
        let Some((id, f)) = self.typed_in() else { return Vec::new() };
        let e = &mut f.edit;
        let (a, b) = e.selection();
        let (from, to) = (back(&e.text, a, before), forward(&e.text, b, after));
        if from == a && to == b {
            return Vec::new();
        }
        for (s, t) in [(b, to), (from, a)] {
            if s < t {
                e.click(s, false);
                e.click(t, true);
                e.backspace(false);
            }
        }
        e.click(from, false);
        e.click(from + b - a, true);
        let word = e.preedit.clone();
        self.set_preedit(&word);
        vec![UiEvent::Changed(id)]
    }
}
