//! Editable tables made of rows of nodes: the columns (title, width, alignment) and where
//! the keyboard goes between cells. The rows themselves are ordinary `Row` nodes in a
//! `List`, so a row shows labels until it is edited and fields (or choices) while it is;
//! the app swaps them with `Ui::clear` and adds the inputs, and rows come and go with
//! `Ui::insert` / `Ui::remove`.
//!
//! Navigation is a pure function ([`step`]), the same in every table: Tab and Shift+Tab
//! walk the cells and wrap to the next or previous row, Enter goes to the next cell and
//! leaves the table after the last one, ↑ ↓ keep the column when the other row has it.

use crate::text::{Font, TextRun};
use crate::widgets::{Align, Id, Key, Label, Len, Mods, Style, Ui};
use crate::Color;

#[derive(Clone, Debug)]
pub struct Column {
    pub title: String,
    /// Logical width; 0 takes the free space.
    pub width: f32,
    pub align: Align,
}

impl Column {
    pub fn new(title: &str, width: f32, align: Align) -> Column {
        Column { title: title.into(), width, align }
    }
    /// The size of a cell in this column (its height is the caller's).
    pub fn style(&self) -> Style {
        if self.width == 0.0 {
            Style::new().w(Len::Fill(1.0))
        } else {
            Style::new().w(Len::Px(self.width))
        }
    }
}

/// Adds a header row with each column's title, laid out like the rows: pass the same
/// `row` style (padding and gap) the rows use.
pub fn header(ui: &mut Ui, parent: Id, cols: &[Column], row: Style, font: Font, size: f32, color: Color) -> Id {
    let h = ui.row(parent, row);
    for c in cols {
        ui.text(h, Label::new(&c.title, font, size, color).align(c.align), c.style());
    }
    h
}

/// Where a key moves the keyboard from cell (`row`, `col`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Cell { row: usize, col: usize },
    /// Leaves the table after its last cell (Tab, Enter or ↓ there): the app's next input.
    After,
    /// Leaves before the first cell (Shift+Tab or ↑ there).
    Before,
    /// Enter on a row's last cell: done with this row (an "add line" field takes over).
    RowDone,
}

/// The cell a navigation key leads to, or None for keys that stay in the cell (letters,
/// ← →, Home...). `rows` is the number of rows; `cols(r)` how many editable cells row `r`
/// has (a heading row may have one).
pub fn step(key: Key, mods: Mods, row: usize, col: usize, rows: usize, cols: impl Fn(usize) -> usize) -> Option<Step> {
    let last = |r: usize| cols(r).saturating_sub(1);
    Some(match key {
        Key::Tab if !mods.shift => {
            if col < last(row) {
                Step::Cell { row, col: col + 1 }
            } else if row + 1 < rows {
                Step::Cell { row: row + 1, col: 0 }
            } else {
                Step::After
            }
        }
        Key::Tab => {
            if col > 0 {
                Step::Cell { row, col: col - 1 }
            } else if row > 0 {
                Step::Cell { row: row - 1, col: last(row - 1) }
            } else {
                Step::Before
            }
        }
        Key::Enter if !mods.ctrl && !mods.alt => {
            if col < last(row) {
                Step::Cell { row, col: col + 1 }
            } else {
                Step::RowDone
            }
        }
        Key::Up | Key::Down if !mods.alt && !mods.ctrl => {
            let to = if key == Key::Up { row.checked_sub(1) } else { Some(row + 1).filter(|&r| r < rows) };
            match to {
                Some(r) => Step::Cell { row: r, col: if col < cols(r) { col } else { 0 } },
                None if key == Key::Up => Step::Before,
                None => Step::After,
            }
        }
        _ => return None,
    })
}

/// Width of the widest of `runs`, for sizing a column to its content.
pub fn widest(runs: &[TextRun]) -> f32 {
    runs.iter().map(|r| r.width).fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Row 0 is a heading with one editable cell; rows 1 and 2 have four.
    fn cols(r: usize) -> usize {
        if r == 0 {
            1
        } else {
            4
        }
    }

    #[test]
    fn tab_walks_cells_and_wraps_rows() {
        let s = |k, m, r, c| step(k, m, r, c, 3, cols);
        assert_eq!(s(Key::Tab, Mods::NONE, 1, 0), Some(Step::Cell { row: 1, col: 1 }));
        assert_eq!(s(Key::Tab, Mods::NONE, 1, 3), Some(Step::Cell { row: 2, col: 0 }));
        assert_eq!(s(Key::Tab, Mods::NONE, 0, 0), Some(Step::Cell { row: 1, col: 0 }), "a heading's only cell");
        assert_eq!(s(Key::Tab, Mods::NONE, 2, 3), Some(Step::After));
        assert_eq!(s(Key::Tab, Mods::SHIFT, 1, 0), Some(Step::Cell { row: 0, col: 0 }), "back to the heading's last cell");
        assert_eq!(s(Key::Tab, Mods::SHIFT, 2, 0), Some(Step::Cell { row: 1, col: 3 }));
        assert_eq!(s(Key::Tab, Mods::SHIFT, 0, 0), Some(Step::Before));
    }

    #[test]
    fn enter_moves_on_then_finishes_the_row_and_arrows_keep_the_column() {
        let s = |k, m, r, c| step(k, m, r, c, 3, cols);
        assert_eq!(s(Key::Enter, Mods::NONE, 1, 2), Some(Step::Cell { row: 1, col: 3 }));
        assert_eq!(s(Key::Enter, Mods::NONE, 1, 3), Some(Step::RowDone));
        assert_eq!(s(Key::Enter, Mods::CTRL, 1, 0), None, "Ctrl Enter is the app's");
        assert_eq!(s(Key::Down, Mods::NONE, 1, 2), Some(Step::Cell { row: 2, col: 2 }));
        assert_eq!(s(Key::Up, Mods::NONE, 1, 2), Some(Step::Cell { row: 0, col: 0 }), "the heading has no column 2");
        assert_eq!(s(Key::Down, Mods::NONE, 2, 1), Some(Step::After));
        assert_eq!(s(Key::Up, Mods::NONE, 0, 0), Some(Step::Before));
        assert_eq!(s(Key::Up, Mods { alt: true, ..Mods::NONE }, 1, 0), None, "Alt ↑ is the app's (move the row)");
        assert_eq!(s(Key::Left, Mods::NONE, 1, 1), None, "the field's own key");
    }

    #[test]
    fn header_follows_the_columns() {
        let font = crate::text::tests::sans();
        let mut ui = Ui::new(crate::Theme::neutral(font));
        ui.size = (400.0, 100.0);
        let cols = [Column::new("Concepto", 0.0, Align::Start), Column::new("Importe", 80.0, Align::End)];
        let root = ui.root;
        let h = header(&mut ui, root, &cols, Style::new().w(Len::Fill(1.0)).h(Len::Px(24.0)).gap(10.0), font, 12.0, Color::hex(0));
        ui.layout();
        let kids = ui.nodes[h].children.clone();
        assert_eq!(ui.nodes[kids[0]].rect.w, 310.0);
        assert_eq!(ui.nodes[kids[1]].rect.x, 320.0);
        assert_eq!(ui.nodes[kids[1]].text(), "Importe");
    }
}
