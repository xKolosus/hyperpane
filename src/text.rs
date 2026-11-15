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
    fn tabular_figures_have_equal_advances() {
        let a = shape(tab(), 13.0, "111,11");
        let b = shape(tab(), 13.0, "888,88");
        assert!((a.width - b.width).abs() < 0.01);
    }
}
