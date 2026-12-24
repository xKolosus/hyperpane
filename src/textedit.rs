//! The single-line text field's model: text, caret, selection, IME pre-edit and undo.
//! No drawing and no Win32 here, so it is tested on its own.

#[derive(Clone, Debug, PartialEq)]
struct Snap {
    text: String,
    caret: usize,
    anchor: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Last {
    Other,
    Typing,
    Deleting,
}

#[derive(Clone, Debug)]
pub struct TextEdit {
    pub text: String,
    /// Byte offsets on char boundaries; the selection is between them.
    pub caret: usize,
    pub anchor: usize,
    /// IME composition shown at the caret, not yet part of `text`.
    pub preedit: String,
    /// The whole text counts as one word (a password: word jumps and double-click must not
    /// reveal where its spaces are). Set by `Field::password`.
    pub one_word: bool,
    undo: Vec<Snap>,
    redo: Vec<Snap>,
    last: Last,
}

fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(j, _)| j)
}

fn next_boundary(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(i, |c| i + c.len_utf8())
}

fn word_left(s: &str, i: usize) -> usize {
    let mut j = i;
    while j > 0 && s[..j].ends_with(char::is_whitespace) {
        j = prev_boundary(s, j);
    }
    while j > 0 && !s[..j].ends_with(char::is_whitespace) {
        j = prev_boundary(s, j);
    }
    j
}

fn word_right(s: &str, i: usize) -> usize {
    let mut j = i;
    while j < s.len() && !s[j..].starts_with(char::is_whitespace) {
        j = next_boundary(s, j);
    }
    while j < s.len() && s[j..].starts_with(char::is_whitespace) {
        j = next_boundary(s, j);
    }
    j
}

impl TextEdit {
    pub fn new(text: &str) -> TextEdit {
        TextEdit { text: text.into(), caret: text.len(), anchor: text.len(), preedit: String::new(), one_word: false, undo: Vec::new(), redo: Vec::new(), last: Last::Other }
    }

    pub fn selection(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    pub fn has_selection(&self) -> bool {
        self.caret != self.anchor
    }

    pub fn selected_text(&self) -> &str {
        let (a, b) = self.selection();
        &self.text[a..b]
    }

    /// The text as displayed: with the IME pre-edit at the caret.
    pub fn display(&self) -> (String, usize) {
        if self.preedit.is_empty() {
            return (self.text.clone(), self.caret);
        }
        let mut s = self.text.clone();
        s.insert_str(self.caret, &self.preedit);
        (s, self.caret + self.preedit.len())
    }

    fn word_left(&self, i: usize) -> usize {
        if self.one_word {
            0
        } else {
            word_left(&self.text, i)
        }
    }

    fn word_right(&self, i: usize) -> usize {
        if self.one_word {
            self.text.len()
        } else {
            word_right(&self.text, i)
        }
    }

    fn snapshot(&mut self, kind: Last) {
        // Typing (or deleting) runs coalesce into one undo step.
        if kind == Last::Other || kind != self.last {
            self.undo.push(Snap { text: self.text.clone(), caret: self.caret, anchor: self.anchor });
            if self.undo.len() > 200 {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = kind;
    }

    fn replace_selection(&mut self, s: &str) {
        let (a, b) = self.selection();
        self.text.replace_range(a..b, s);
        self.caret = a + s.len();
        self.anchor = self.caret;
    }

    /// Typed text (WM_CHAR or an IME result).
    pub fn insert(&mut self, s: &str) -> bool {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        // Nothing printable (a stray control character): leave the text and selection alone.
        if s.is_empty() {
            return false;
        }
        let kind = if s.contains(char::is_whitespace) || self.has_selection() { Last::Other } else { Last::Typing };
        self.snapshot(kind);
        self.replace_selection(&s);
        true
    }

    /// Pasted text: one undo step, newlines become spaces.
    pub fn paste(&mut self, s: &str) -> bool {
        let line: String = s.replace("\r\n", " ").replace(['\n', '\r', '\t'], " ");
        self.snapshot(Last::Other);
        self.replace_selection(&line);
        true
    }

    /// Pasted text keeping its line breaks (a multi-line field): `\r\n` and `\r` become `\n`,
    /// tabs become spaces. One undo step.
    pub fn paste_lines(&mut self, s: &str) -> bool {
        let text: String = s.replace("\r\n", "\n").replace('\r', "\n").replace('\t', " ");
        self.snapshot(Last::Other);
        self.replace_selection(&text);
        true
    }

    /// A line break typed into a multi-line field, as its own undo step.
    pub fn insert_newline(&mut self) -> bool {
        self.snapshot(Last::Other);
        self.replace_selection("\n");
        true
    }

    pub fn backspace(&mut self, word: bool) -> bool {
        if !self.has_selection() {
            if self.caret == 0 {
                return false;
            }
            self.anchor = if word { self.word_left(self.caret) } else { prev_boundary(&self.text, self.caret) };
        }
        self.snapshot(Last::Deleting);
        self.replace_selection("");
        true
    }

    pub fn delete(&mut self, word: bool) -> bool {
        if !self.has_selection() {
            if self.caret >= self.text.len() {
                return false;
            }
            self.anchor = if word { self.word_right(self.caret) } else { next_boundary(&self.text, self.caret) };
        }
        self.snapshot(Last::Deleting);
        self.replace_selection("");
        true
    }

    /// Cut: returns the removed text.
    pub fn cut(&mut self) -> Option<String> {
        if !self.has_selection() {
            return None;
        }
        let s = self.selected_text().to_string();
        self.snapshot(Last::Other);
        self.replace_selection("");
        Some(s)
    }

    fn move_to(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.anchor = to;
        }
        self.last = Last::Other;
    }

    pub fn left(&mut self, extend: bool, word: bool) {
        let to = if self.has_selection() && !extend {
            self.selection().0
        } else if word {
            self.word_left(self.caret)
        } else {
            prev_boundary(&self.text, self.caret)
        };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool, word: bool) {
        let to = if self.has_selection() && !extend {
            self.selection().1
        } else if word {
            self.word_right(self.caret)
        } else {
            next_boundary(&self.text, self.caret)
        };
        self.move_to(to, extend);
    }

    pub fn home(&mut self, extend: bool) {
        self.move_to(0, extend);
    }

    pub fn end(&mut self, extend: bool) {
        self.move_to(self.text.len(), extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.last = Last::Other;
    }

    /// Selects the word around a byte offset (double-click).
    pub fn select_word(&mut self, at: usize) {
        if self.one_word {
            self.select_all();
            return;
        }
        let at = at.min(self.text.len());
        let mut a = at;
        while a > 0 && !self.text[..a].ends_with(char::is_whitespace) {
            a = prev_boundary(&self.text, a);
        }
        let mut b = at;
        while b < self.text.len() && !self.text[b..].starts_with(char::is_whitespace) {
            b = next_boundary(&self.text, b);
        }
        self.anchor = a;
        self.caret = b;
    }

    /// Selects the line around a byte offset, up to its line breaks (triple-click): everything
    /// in a field of one line.
    pub fn select_line(&mut self, at: usize) {
        let at = at.min(self.text.len());
        self.anchor = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        self.caret = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        self.last = Last::Other;
    }

    /// A click or drag at a byte offset.
    pub fn click(&mut self, at: usize, extend: bool) {
        self.move_to(at.min(self.text.len()), extend);
    }

    /// Replaces everything (from the app, not the user): clears the undo history.
    pub fn set_text(&mut self, s: &str) {
        self.text = s.into();
        self.caret = s.len();
        self.anchor = s.len();
        self.undo.clear();
        self.redo.clear();
        self.last = Last::Other;
    }

    pub fn undo(&mut self) -> bool {
        let Some(s) = self.undo.pop() else { return false };
        self.redo.push(Snap { text: std::mem::replace(&mut self.text, s.text), caret: self.caret, anchor: self.anchor });
        self.caret = s.caret;
        self.anchor = s.anchor;
        self.last = Last::Other;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(s) = self.redo.pop() else { return false };
        self.undo.push(Snap { text: std::mem::replace(&mut self.text, s.text), caret: self.caret, anchor: self.anchor });
        self.caret = s.caret;
        self.anchor = s.anchor;
        self.last = Last::Other;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_coalesces_into_one_undo_step() {
        let mut e = TextEdit::new("114");
        e.insert("7");
        e.insert("5");
        assert_eq!(e.text, "11475");
        assert!(e.undo());
        assert_eq!(e.text, "114");
        assert!(e.redo());
        assert_eq!(e.text, "11475");
    }

    #[test]
    fn accents_and_selection_respect_char_boundaries() {
        let mut e = TextEdit::new("año");
        e.left(false, false); // before o
        e.left(true, false); // select ñ
        assert_eq!(e.selected_text(), "ñ");
        e.insert("ñ");
        e.home(false);
        e.right(true, false);
        e.right(true, false);
        assert_eq!(e.selected_text(), "añ");
        e.backspace(false);
        assert_eq!(e.text, "o");
        assert!(e.undo());
        assert_eq!(e.text, "año");
    }

    #[test]
    fn preedit_shows_at_the_caret_until_committed() {
        let mut e = TextEdit::new("ab");
        e.left(false, false);
        e.preedit = "´".into();
        assert_eq!(e.display(), ("a´b".to_string(), 3));
        e.preedit.clear();
        e.insert("é");
        assert_eq!(e.text, "aéb");
    }

    #[test]
    fn words_cut_and_paste() {
        let mut e = TextEdit::new("Picado de revoco");
        e.backspace(true);
        assert_eq!(e.text, "Picado de ");
        e.select_word(2);
        assert_eq!(e.cut().as_deref(), Some("Picado"));
        e.paste("Saneado\r\nfinal");
        assert_eq!(e.text, "Saneado final de ");
        e.undo();
        assert_eq!(e.text, " de ");
    }
}
