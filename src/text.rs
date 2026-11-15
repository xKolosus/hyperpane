//! Fonts and shaping. Fonts are registered by the app at start-up (the library embeds none).
//! Shaping is rustybuzz (MIT); the result, a [`TextRun`], is backend-neutral: positions are
//! logical pixels, rasterising is the backend's job (`skia.rs` caches glyph bitmaps).

use rustybuzz::ttf_parser;
use std::sync::RwLock;

/// A registered font face. Apps register their own font files (`register_font`); the
/// library has none of its own.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Default, PartialOrd, Ord)]
pub struct Font(pub u16);

struct Entry {
    bytes: &'static [u8],
    face: &'static rustybuzz::Face<'static>,
}

static FONTS: RwLock<Vec<Entry>> = RwLock::new(Vec::new());

/// Registers a font file (TrueType/OpenType, face 0) and returns its handle. The bytes
/// must live for the whole program (`include_bytes!`, or a leaked buffer).
pub fn register_font(bytes: &'static [u8]) -> Option<Font> {
    let face = Box::leak(Box::new(rustybuzz::Face::from_slice(bytes, 0)?));
    let mut fonts = FONTS.write().unwrap();
    fonts.push(Entry { bytes, face });
    Some(Font(fonts.len() as u16 - 1))
}

impl Font {
    pub fn bytes(self) -> &'static [u8] {
        FONTS.read().unwrap()[self.0 as usize].bytes
    }

    pub fn face(self) -> &'static rustybuzz::Face<'static> {
        FONTS.read().unwrap()[self.0 as usize].face
    }

    pub fn ttf(self) -> &'static ttf_parser::Face<'static> {
        self.face()
    }

    fn units(self, size: f32) -> f32 {
        size / self.face().units_per_em() as f32
    }

    /// Top of the line box to the baseline (the ascender sits at the top, as in Slint).
    pub fn ascent(self, size: f32) -> f32 {
        self.face().ascender() as f32 * self.units(size)
    }

    pub fn line_height(self, size: f32) -> f32 {
        let f = self.face();
        (f.ascender() - f.descender() + f.line_gap()) as f32 * self.units(size)
    }
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    pub id: u16,
    /// Pen position before this glyph, from the run's start.
    pub pen: f32,
    pub dx: f32,
    pub dy: f32,
    /// Byte offset of the cluster this glyph belongs to.
    pub cluster: u32,
}

/// A shaped single line of text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TextRun {
    pub font: Font,
    pub size: f32,
    pub text: String,
    pub glyphs: Vec<Glyph>,
    pub width: f32,
}

pub fn shape(font: Font, size: f32, text: &str) -> TextRun {
    let mut run = TextRun { font, size, text: text.to_string(), glyphs: Vec::new(), width: 0.0 };
    if text.is_empty() {
        return run;
    }
    let mut buf = rustybuzz::UnicodeBuffer::new();
    buf.push_str(text);
    buf.set_direction(rustybuzz::Direction::LeftToRight);
    let out = rustybuzz::shape(font.face(), &[], buf);
    let s = font.units(size);
    let mut pen = 0.0;
    run.glyphs.reserve(out.len());
    for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
        run.glyphs.push(Glyph { id: info.glyph_id as u16, pen, dx: pos.x_offset as f32 * s, dy: -pos.y_offset as f32 * s, cluster: info.cluster });
        pen += pos.x_advance as f32 * s;
    }
    run.width = pen;
    run
}

impl TextRun {
    /// Caret position (from the run's start) for a byte offset on a char boundary.
    pub fn x_of(&self, byte: usize) -> f32 {
        if byte >= self.text.len() {
            return self.width;
        }
        self.glyphs.iter().find(|g| g.cluster as usize >= byte).map_or(self.width, |g| g.pen)
    }

    /// The char boundary nearest to `x`.
    pub fn byte_at(&self, x: f32) -> usize {
        let mut best = (0usize, f32::MAX);
        for b in self.text.char_indices().map(|(i, _)| i).chain(std::iter::once(self.text.len())) {
            let d = (self.x_of(b) - x).abs();
            if d < best.1 {
                best = (b, d);
            }
        }
        best.0
    }
}

/// One visual line of wrapped text: bytes `start..end` of the text (without the newline that
/// may follow), shaped.
#[derive(Clone, Debug, PartialEq)]
pub struct WrappedLine {
    pub start: usize,
    pub end: usize,
    pub run: TextRun,
}

/// The caret x of every char boundary of a run, in one pass (`x_of` for each would be
/// quadratic).
fn boundary_xs(run: &TextRun) -> Vec<(usize, f32)> {
    let mut out = Vec::with_capacity(run.text.len() + 1);
    let mut g = 0;
    for b in run.text.char_indices().map(|(i, _)| i) {
        while g < run.glyphs.len() && (run.glyphs[g].cluster as usize) < b {
            g += 1;
        }
        out.push((b, run.glyphs.get(g).map_or(run.width, |gl| gl.pen)));
    }
    out.push((run.text.len(), run.width));
    out
}

/// Wraps text to `width`: at newlines, after spaces, and inside a word only when the word
/// alone is wider than the line. The lines' byte ranges cover the whole text (spaces stay at
/// the end of their line), so every caret position belongs to a line.
pub fn wrap(font: Font, size: f32, text: &str, width: f32) -> Vec<WrappedLine> {
    let mut lines = Vec::new();
    let mut para_start = 0;
    for para in text.split('\n') {
        let run = shape(font, size, para);
        let xs = boundary_xs(&run);
        let mut line_start = 0usize; // index into xs
        let mut last_break: Option<usize> = None; // index into xs, after a space
        let mut i = 0;
        while i + 1 < xs.len() {
            let ch_start = xs[i].0;
            let ch = para[ch_start..].chars().next().unwrap_or(' ');
            let right = xs[i + 1].1 - xs[line_start].1;
            if !ch.is_whitespace() && right > width && i > line_start {
                let at = match last_break {
                    Some(b) if b > line_start => b,
                    _ => i,
                };
                lines.push((para_start + xs[line_start].0, para_start + xs[at].0));
                line_start = at;
                last_break = None;
                continue;
            }
            if ch.is_whitespace() {
                last_break = Some(i + 1);
            }
            i += 1;
        }
        lines.push((para_start + xs[line_start].0, para_start + para.len()));
        para_start += para.len() + 1;
    }
    lines.into_iter().map(|(a, b)| WrappedLine { start: a, end: b, run: shape(font, size, &text[a..b]) }).collect()
}

/// The line holding a caret at byte `b` (at a soft break, the start of the next line).
pub fn line_of(lines: &[WrappedLine], b: usize) -> usize {
    for (i, l) in lines.iter().enumerate() {
        if b < l.end || (b == l.end && lines.get(i + 1).is_none_or(|n| n.start > b)) {
            if b >= l.start {
                return i;
            }
        }
    }
    lines.len().saturating_sub(1)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub fn sans() -> Font {
        static F: std::sync::OnceLock<Font> = std::sync::OnceLock::new();
        *F.get_or_init(|| register_font(include_bytes!("../assets/fonts/figtree/Figtree-Regular.ttf")).unwrap())
    }
    pub fn tab() -> Font {
        static F: std::sync::OnceLock<Font> = std::sync::OnceLock::new();
        *F.get_or_init(|| register_font(include_bytes!("../assets/fonts/figtree-tab/FigtreeTab-Regular.ttf")).unwrap())
    }

    #[test]
    fn shaping_measures_and_maps_carets() {
        let run = shape(sans(), 14.0, "Añadir línea");
        assert!(run.width > 60.0 && run.width < 110.0, "width {}", run.width);
        assert_eq!(run.x_of(0), 0.0);
        assert_eq!(run.x_of(run.text.len()), run.width);
        let mid = run.x_of(3); // after "Añ" (ñ is 2 bytes)
        assert!(mid > 0.0 && mid < run.width);
        assert_eq!(run.byte_at(mid + 0.1), 3);
        assert_eq!(run.byte_at(-5.0), 0);
        assert_eq!(run.byte_at(1e6), run.text.len());
    }

    #[test]
    fn wrapping_breaks_at_spaces_newlines_and_inside_long_words() {
        let f = sans();
        let text = "one two three four\n\nsupercalifragilistic end";
        let w = shape(f, 14.0, "one two three").width + 1.0;
        let lines = wrap(f, 14.0, text, w);
        let texts: Vec<&str> = lines.iter().map(|l| &text[l.start..l.end]).collect();
        assert_eq!(texts[0], "one two three ");
        assert_eq!(texts[1], "four");
        assert_eq!(texts[2], "", "an empty paragraph is a line");
        assert!(texts.len() >= 5, "the long word is broken: {texts:?}");
        assert!(lines.iter().all(|l| l.run.width <= w + 8.0 || text[l.start..l.end].ends_with(' ')));
        // The lines cover the text in order: each starts where the last ended, or one byte
        // later after a newline.
        for pair in lines.windows(2) {
            assert!(pair[1].start == pair[0].end || (pair[1].start == pair[0].end + 1 && &text[pair[0].end..pair[1].start] == "\n"));
        }
        assert_eq!((lines[0].start, lines.last().unwrap().end), (0, text.len()));
        // Carets: the end of a soft-wrapped line belongs to the next one.
        assert_eq!(line_of(&lines, 0), 0);
        assert_eq!(line_of(&lines, lines[1].start), 1);
        assert_eq!(line_of(&lines, text.len()), lines.len() - 1);
        assert_eq!(line_of(&lines, lines[1].end), 1, "before a newline, the caret stays on its line");
    }

    #[test]
    fn tabular_figures_have_equal_advances() {
        let a = shape(tab(), 13.0, "111,11");
        let b = shape(tab(), 13.0, "888,88");
        assert!((a.width - b.width).abs() < 0.01);
    }
}
