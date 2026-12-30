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
    /// The face's index in a collection (.ttc); 0 for a single font.
    index: u32,
    face: &'static rustybuzz::Face<'static>,
}

static FONTS: RwLock<Vec<Entry>> = RwLock::new(Vec::new());

/// Registers a font file (TrueType/OpenType, face 0) and returns its handle. The bytes
/// must live for the whole program (`include_bytes!`, or a leaked buffer).
pub fn register_font(bytes: &'static [u8]) -> Option<Font> {
    register_font_face(bytes, 0)
}

/// Registers face `index` of a font file or collection (.ttc).
pub fn register_font_face(bytes: &'static [u8], index: u32) -> Option<Font> {
    let face = Box::leak(Box::new(rustybuzz::Face::from_slice(bytes, index)?));
    let mut fonts = FONTS.write().unwrap();
    fonts.push(Entry { bytes, index, face });
    Some(Font(fonts.len() as u16 - 1))
}

/// Fonts tried, in order, for characters a run's own font lacks: the app's (`add_fallback`)
/// first, then the system's, each loaded the first time it is needed.
struct Fallbacks {
    app: Vec<Font>,
    /// System font files and faces, and the font once loaded (None inside: missing).
    system: Vec<(String, u32, Option<Option<Font>>)>,
    /// What the system's fonts gave for a character, None where none has it: asked once.
    known: std::collections::HashMap<char, Option<Font>>,
}

static FALLBACKS: RwLock<Option<Fallbacks>> = RwLock::new(None);

/// Adds an app font to try before the system's for characters a run's font lacks.
pub fn add_fallback(font: Font) {
    let mut f = FALLBACKS.write().unwrap();
    f.get_or_insert_with(system_fallbacks).app.push(font);
}

/// Windows' emoji font.
const EMOJI_FILE: &str = "seguiemj.ttf";

/// Pictures: Windows' symbol font has only the older ones, so all come from the emoji font and look alike.
fn is_picture(c: char) -> bool {
    ('\u{1F000}'..='\u{1FAFF}').contains(&c)
}

/// Characters that change or join the one before them, and stay in its font: accents, variation
/// selectors, the joiner in "👩‍💻", a keycap's frame, skin tones, a flag's tags.
fn joins_previous(c: char) -> bool {
    matches!(c, '\u{300}'..='\u{36F}' | '\u{FE00}'..='\u{FE0F}' | '\u{200D}' | '\u{20E3}' | '\u{1F3FB}'..='\u{1F3FF}' | '\u{E0020}'..='\u{E007F}')
}

/// Whether what follows a character asks for it as a picture: a variation selector ("⚠️"), or a keycap's frame.
fn asks_for_picture(rest: &str) -> bool {
    rest.starts_with(['\u{FE0F}', '\u{20E3}'])
}

/// The font for a character that is asked for as a picture, also when `primary` has it ("1️⃣"): the one with the
/// pictures if it has this one too.
fn picture_font_for(primary: Font, c: char) -> Font {
    let pictures = font_for(primary, '\u{1F600}');
    if has_glyph(pictures, c) { pictures } else { font_for(primary, c) }
}

/// Windows' own fonts, by script: Latin, Greek and Cyrillic; symbols (⚠ ✓ ★, arrows);
/// Chinese; Japanese; Korean; Indic; African scripts; emoji (drawn in the text's own colour). Read from the user's Fonts folder at run
/// time and never shipped.
fn system_fallbacks() -> Fallbacks {
    let dir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".into()) + "\\Fonts\\";
    let files = [("segoeui.ttf", 0), ("seguisym.ttf", 0), ("msyh.ttc", 0), ("YuGothR.ttc", 0), ("malgun.ttf", 0), ("Nirmala.ttf", 0), ("Nirmala.ttc", 0), ("ebrima.ttf", 0), (EMOJI_FILE, 0)];
    Fallbacks { app: Vec::new(), system: if cfg!(windows) { files.iter().map(|(f, i)| (dir.clone() + f, *i, None)).collect() } else { Vec::new() }, known: Default::default() }
}

/// The system's own font for `c`, where it is asked instead of read from a list: file and face.
#[cfg(not(target_os = "android"))]
fn system_font_for(_c: char) -> Option<(String, u32)> {
    None
}

/// Android's: which files there are differs between versions and makers.
#[cfg(target_os = "android")]
fn system_font_for(c: char) -> Option<(String, u32)> {
    use std::ffi::{c_char, c_void, CStr};
    #[link(name = "android")]
    extern "C" {
        fn AFontMatcher_create() -> *mut c_void;
        fn AFontMatcher_match(matcher: *const c_void, family: *const c_char, text: *const u16, length: u32, run: *mut u32) -> *mut c_void;
        fn AFontMatcher_destroy(matcher: *mut c_void);
        fn AFont_getFontFilePath(font: *const c_void) -> *const c_char;
        fn AFont_getCollectionIndex(font: *const c_void) -> usize;
        fn AFont_close(font: *mut c_void);
    }
    let text = c.encode_utf16(&mut [0; 2]).to_vec();
    // Safety: Android 10 has these; the matcher and the font are ours until given back, and
    // the path is copied before that.
    unsafe {
        let matcher = AFontMatcher_create();
        let font = AFontMatcher_match(matcher, c"sans-serif".as_ptr(), text.as_ptr(), text.len() as u32, std::ptr::null_mut());
        AFontMatcher_destroy(matcher);
        if font.is_null() {
            return None;
        }
        let path = AFont_getFontFilePath(font);
        let found = (!path.is_null()).then(|| (CStr::from_ptr(path).to_string_lossy().into_owned(), AFont_getCollectionIndex(font) as u32));
        AFont_close(font);
        found
    }
}

/// Whether a font has outlines: one of pictures (colour emoji) would draw nothing.
fn draws(font: Font) -> bool {
    let t = font.ttf().tables();
    t.glyf.is_some() || t.cff.is_some() || t.cff2.is_some()
}

/// A font file mapped into memory, read-only, for the whole program: its pages come from the
/// file and are shared, so a 19 MB CJK font does not add 19 MB of private memory.
#[cfg(windows)]
fn map_file(path: &str) -> Option<&'static [u8]> {
    use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_READ, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, GetFileSize, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_READ, OPEN_EXISTING};
    use windows_sys::Win32::System::Memory::{CreateFileMappingW, MapViewOfFile, FILE_MAP_READ, PAGE_READONLY};
    let wide: Vec<u16> = path.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let file = CreateFileW(wide.as_ptr(), GENERIC_READ, FILE_SHARE_READ, std::ptr::null(), OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, std::ptr::null_mut());
        if file == INVALID_HANDLE_VALUE {
            return None;
        }
        let size = GetFileSize(file, std::ptr::null_mut());
        let mapping = CreateFileMappingW(file, std::ptr::null(), PAGE_READONLY, 0, 0, std::ptr::null());
        CloseHandle(file);
        if mapping.is_null() || size == 0 || size == u32::MAX {
            return None;
        }
        let view = MapViewOfFile(mapping, FILE_MAP_READ, 0, 0, 0);
        CloseHandle(mapping);
        if view.Value.is_null() {
            return None;
        }
        Some(std::slice::from_raw_parts(view.Value as *const u8, size as usize))
    }
}

#[cfg(all(unix, target_pointer_width = "64"))]
fn map_file(path: &str) -> Option<&'static [u8]> {
    use std::ffi::c_void;
    use std::os::fd::AsRawFd;
    extern "C" {
        fn mmap(at: *mut c_void, len: usize, protection: i32, flags: i32, file: i32, from: i64) -> *mut c_void;
    }
    const PROT_READ: i32 = 1;
    const MAP_PRIVATE: i32 = 2;
    let file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len() as usize;
    if len == 0 {
        return None;
    }
    // Safety: a new mapping of an open file, read only and never unmapped; it outlives `file`.
    let at = unsafe { mmap(std::ptr::null_mut(), len, PROT_READ, MAP_PRIVATE, file.as_raw_fd(), 0) };
    if at as isize == -1 {
        return None;
    }
    Some(unsafe { std::slice::from_raw_parts(at as *const u8, len) })
}

#[cfg(not(any(windows, all(unix, target_pointer_width = "64"))))]
fn map_file(path: &str) -> Option<&'static [u8]> {
    std::fs::read(path).ok().map(|b| &*Box::leak(b.into_boxed_slice()))
}

fn has_glyph(font: Font, c: char) -> bool {
    font.face().glyph_index(c).is_some()
}

/// The font to draw `c` with: `primary` if it has the character, else the first fallback that
/// does, else `primary` (a missing-glyph box).
pub fn font_for(primary: Font, c: char) -> Font {
    if has_glyph(primary, c) || c.is_control() {
        return primary;
    }
    {
        let f = FALLBACKS.read().unwrap();
        if let Some(fb) = f.as_ref() {
            if let Some(&a) = fb.app.iter().find(|&&a| has_glyph(a, c)) {
                return a;
            }
            if let Some(known) = fb.known.get(&c) {
                return known.unwrap_or(primary);
            }
        }
    }
    // Load system fonts in order until one has it.
    let mut f = FALLBACKS.write().unwrap();
    let fb = f.get_or_insert_with(system_fallbacks);
    let mut order: Vec<usize> = (0..fb.system.len()).collect();
    if is_picture(c) {
        order.sort_by_key(|&i| !fb.system[i].0.ends_with(EMOJI_FILE));
    }
    for i in order {
        let slot = &mut fb.system[i];
        if slot.2.is_none() {
            let loaded = map_file(&slot.0).and_then(|bytes| register_font_face(bytes, slot.1));
            slot.2 = Some(loaded);
        }
        if let Some(Some(font)) = slot.2 {
            if has_glyph(font, c) {
                fb.known.insert(c, Some(font));
                return font;
            }
        }
    }
    if let Some((path, index)) = system_font_for(c) {
        if !fb.system.iter().any(|s| s.0 == path && s.1 == index) {
            let font = map_file(&path).and_then(|bytes| register_font_face(bytes, index)).filter(|&f| draws(f));
            fb.system.push((path, index, Some(font)));
            if let Some(font) = font.filter(|&f| has_glyph(f, c)) {
                fb.known.insert(c, Some(font));
                return font;
            }
        }
    }
    fb.known.insert(c, None);
    primary
}

impl Font {
    pub fn bytes(self) -> &'static [u8] {
        FONTS.read().unwrap()[self.0 as usize].bytes
    }

    /// The face's index in its file (collections: .ttc).
    pub fn index(self) -> u32 {
        FONTS.read().unwrap()[self.0 as usize].index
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
    /// The ascent at `size` times the [text scale](set_text_scale).
    pub fn ascent(self, size: f32) -> f32 {
        self.face().ascender() as f32 * self.units(size * text_scale())
    }

    /// The line height at `size` times the [text scale](set_text_scale).
    pub fn line_height(self, size: f32) -> f32 {
        self.line_height_exact(size * text_scale())
    }

    /// The line height at exactly `size` (a shaped run's own size, already scaled).
    pub fn line_height_exact(self, size: f32) -> f32 {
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
    /// The font the glyph comes from: the run's own, or a fallback for characters it lacks.
    pub font: Font,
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

thread_local! {
    static TEXT_SCALE: std::cell::Cell<f32> = const { std::cell::Cell::new(1.0) };
}

/// Makes all text bigger by `factor` on this thread (Windows' "Make text bigger": 1.0 to
/// 2.25): [`shape`], [`Font::line_height`] and [`Font::ascent`] apply it, so text and the
/// `Auto` layouts holding it grow together. Already shaped text keeps its size until
/// reshaped: the window calls [`crate::widgets::Ui::text_scale_changed`]. Tests set it to
/// draw at any text size off-screen.
pub fn set_text_scale(factor: f32) {
    TEXT_SCALE.with(|c| c.set(factor.clamp(0.5, 4.0)));
}

/// The text scale on this thread (1.0 unless set).
pub fn text_scale() -> f32 {
    TEXT_SCALE.with(|c| c.get())
}

/// Shapes `text` at `size` times the [text scale](set_text_scale); the run's `size` is the
/// scaled one.
pub fn shape(font: Font, size: f32, text: &str) -> TextRun {
    let size = size * text_scale();
    let mut run = TextRun { font, size, text: text.to_string(), glyphs: Vec::new(), width: 0.0 };
    if text.is_empty() {
        return run;
    }
    // Split into runs of one font each: characters the font lacks come from a fallback.
    // What joins the character before it stays with it, and so does what a joiner joins on.
    let mut segments: Vec<(usize, usize, Font)> = Vec::new();
    for (i, c) in text.char_indices() {
        let after_joiner = text[..i].ends_with('\u{200D}');
        let f = match segments.last() {
            Some(&(_, _, prev)) if joins_previous(c) || (after_joiner && has_glyph(prev, c)) => prev,
            _ if asks_for_picture(&text[i + c.len_utf8()..]) => picture_font_for(font, c),
            _ => font_for(font, c),
        };
        match segments.last_mut() {
            Some(seg) if seg.2 == f => seg.1 = i + c.len_utf8(),
            _ => segments.push((i, i + c.len_utf8(), f)),
        }
    }
    let mut pen = 0.0;
    for (a, b, f) in segments {
        let mut buf = rustybuzz::UnicodeBuffer::new();
        buf.push_str(&text[a..b]);
        buf.set_direction(rustybuzz::Direction::LeftToRight);
        let out = rustybuzz::shape(f.face(), &[], buf);
        let s = f.units(size);
        run.glyphs.reserve(out.len());
        for (info, pos) in out.glyph_infos().iter().zip(out.glyph_positions()) {
            run.glyphs.push(Glyph { id: info.glyph_id as u16, pen, dx: pos.x_offset as f32 * s, dy: -pos.y_offset as f32 * s, cluster: info.cluster + a as u32, font: f });
            pen += pos.x_advance as f32 * s;
        }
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
        if b >= l.start && (b < l.end || (b == l.end && lines.get(i + 1).is_none_or(|n| n.start > b))) {
            return i;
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
    fn characters_the_font_lacks_come_from_a_fallback() {
        let run = shape(sans(), 14.0, "Obra \u{6771}\u{4EAC} \u{26A0}");
        let latin = run.glyphs.iter().find(|g| g.cluster == 0).unwrap();
        assert_eq!(latin.font, sans());
        if cfg!(windows) {
            let cjk = run.glyphs.iter().find(|g| g.cluster == 5).unwrap();
            assert_ne!(cjk.font, sans(), "a system font draws the CJK characters");
            assert!(run.glyphs.iter().all(|g| g.id != 0), "no missing-glyph boxes");
        }
        // Positions stay continuous across fonts, and the caret maps over the whole run.
        assert!(run.glyphs.windows(2).all(|w| w[1].pen >= w[0].pen));
        assert_eq!(run.byte_at(run.width + 5.0), run.text.len());
    }

    #[test]
    fn emoji_are_drawn_whole_and_from_one_font() {
        if !cfg!(windows) {
            return;
        }
        // Newer than the symbol font; older; with a skin tone; joined; a keycap; what the text around them is.
        let ids = |text: &str| shape(sans(), 14.0, text).glyphs.iter().map(|g| (g.font, g.id)).collect::<Vec<_>>();
        let robot = ids("\u{1F916}");
        assert!(robot.len() == 1 && robot[0].1 != 0 && robot[0].0 != sans(), "{robot:?}");
        assert_eq!(ids("\u{1F600}")[0].0, robot[0].0, "old and new ones look alike");
        for whole in ["\u{1F44D}\u{1F3FD}", "\u{1F469}\u{200D}\u{1F4BB}"] {
            let drawn = ids(whole);
            assert!(drawn.iter().all(|g| g.1 != 0 && g.0 == robot[0].0), "{whole}: {drawn:?}");
        }
        assert!(ids("a\u{1F680}b 1\u{FE0F}\u{20E3} \u{26A0}\u{FE0F}").iter().all(|g| g.1 != 0), "no missing-glyph boxes");
        // A symbol keeps its font, whether or not an emoji was drawn before it.
        assert_ne!(ids("\u{2713}")[0].0, robot[0].0);
    }

    #[test]
    fn tabular_figures_have_equal_advances() {
        let a = shape(tab(), 13.0, "111,11");
        let b = shape(tab(), 13.0, "888,88");
        assert!((a.width - b.width).abs() < 0.01);
    }
}
