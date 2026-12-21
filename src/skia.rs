//! The CPU backend of [`Canvas`]: tiny-skia (BSD-3) for paths and images, plus our own glyph
//! cache: outlines are filled by tiny-skia once per (font, glyph, pixel size, quarter-pixel
//! offset) and then blended as coverage masks.
//!
//! Text quality is set by [`TextRendering`], the same on every operating system: outlines
//! hinted by skrifa's automatic hinter
//! so stems and the x-height land on whole pixels, and optionally sub-pixel (LCD) coverage,
//! one value per colour channel, smoothed with FreeType's default LCD filter. The platform
//! layer only says what the screen wants (sub-pixel order, contrast); the defaults are fixed
//! so pictures are the same on every machine.
//!
//! The target can be BGRA (the window's DIB section, so presenting is a plain `BitBlt`) or
//! RGBA (PNG output): `swap_rb` swaps red and blue at this boundary only.

use crate::canvas::{Canvas, Color, Fill, Image, Path, PathEl, Rect, Transform};
use crate::text::{Font, TextRun};
use crate::widgets::Ui;
use std::time::Instant;
use rustybuzz::ttf_parser::{GlyphId, OutlineBuilder};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::{Arc, RwLock};
use tiny_skia as sk;

/// Horizontal sub-pixel positions per pixel in the glyph cache.
const SUBPX: f32 = 4.0;

/// Whether glyph outlines are fitted to the pixel grid before they are filled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hinting {
    /// The exact outline: soft at small sizes on a 100 % screen, right at 200 %.
    None,
    /// Vertical fitting (baseline, x-height, horizontal stems on whole pixels), horizontal
    /// positions and advances untouched, as FreeType's light mode and DirectWrite's natural
    /// mode do.
    #[default]
    Light,
}

/// Sub-pixel (LCD) text: coverage per colour channel, for the screen's stripe order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Subpixel {
    /// Grayscale coverage: any screen, any background, rotated or scaled text.
    #[default]
    None,
    /// Red, green, blue from left to right (most LCD monitors).
    Rgb,
    /// Blue, green, red.
    Bgr,
}

/// How text is rasterised: [`set_text_rendering`] changes it for this thread.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextRendering {
    pub hinting: Hinting,
    pub subpixel: Subpixel,
    /// How much light coverage is lifted so small text keeps its weight (0: none, 0.25:
    /// the default, 0.5: strong).
    pub contrast: f32,
    /// Sizes above this many device pixels are not hinted (they gain nothing from it).
    pub hint_max_px: f32,
}

impl Default for TextRendering {
    fn default() -> TextRendering {
        TextRendering { hinting: Hinting::Light, subpixel: Subpixel::None, contrast: 0.25, hint_max_px: 48.0 }
    }
}

thread_local! {
    static RENDERING: Cell<TextRendering> = Cell::new(TextRendering::default());
}

/// Sets how text is rasterised on this thread (the window's), clearing the glyph cache when
/// it changes. The platform calls it with what the screen wants; tests keep the default.
pub fn set_text_rendering(r: TextRendering) {
    if RENDERING.with(|c| c.replace(r)) != r {
        clear_glyph_cache();
    }
}

/// The same for a rasterising thread replaying the window's recording: its settings, and
/// the shared cache kept (its keys carry the settings).
pub(crate) fn set_text_rendering_local(r: TextRendering) {
    RENDERING.with(|c| c.set(r));
}

/// The settings as cache-key bits.
fn rendering_bits(r: &TextRendering) -> u64 {
    (r.hinting as u64) | (r.subpixel as u64) << 2 | ((r.contrast.clamp(0.0, 1.0) * 1000.0) as u64) << 4 | ((r.hint_max_px.clamp(0.0, 4096.0) * 4.0) as u64) << 24
}

/// How text is rasterised on this thread.
pub fn text_rendering() -> TextRendering {
    RENDERING.with(|c| c.get())
}

/// A cached glyph: where it sits and its coverage. Cheap to clone (the coverage is shared).
#[derive(Clone)]
pub struct GlyphBitmap {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    /// Coverage per pixel, or per pixel and channel (red, green, blue) when `lcd`.
    cov: Cov,
    lcd: bool,
}

/// A glyph bitmap's coverage bytes: a stretch of a shared slab, or a block of its own for
/// a large one.
#[derive(Clone)]
enum Cov {
    Empty,
    Own(Arc<[u8]>),
    Packed { slab: Arc<Slab>, at: u32, len: u32 },
}

impl std::ops::Deref for Cov {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        match self {
            Cov::Empty => &[],
            Cov::Own(v) => v,
            // Written once, before anything could read it (`pack`), and never again.
            Cov::Packed { slab, at, len } => unsafe { std::slice::from_raw_parts(slab.0.add(*at as usize), *len as usize) },
        }
    }
}

/// A block of [`SLAB`] bytes that cached glyphs' coverage is packed into, freed when the
/// last glyph in it goes ([`clear_glyph_cache`]).
///
/// Why not a block per glyph: a cold first frame makes a screen's glyphs on every raster
/// thread at once, in between each thread's short-lived blocks (outlines, the rasteriser's
/// edges, a scratch pixmap per glyph). The glyphs are what the frame leaves behind, and as
/// some six hundred small blocks they sit scattered over the heap those short-lived
/// blocks had grown, each keeping its page committed. So the cache keeps a glyph by value
/// in its table and the coverage in slabs: a screen's glyphs are a table and a handful of
/// 32 KB blocks, wherever and between whatever they were made. Measured on the order form
/// at idle, the first frame drawn on six threads: 0.07 MB less committed than with a block
/// per glyph, and two allocations fewer per glyph made.
struct Slab(*mut u8);
unsafe impl Send for Slab {}
unsafe impl Sync for Slab {}

const SLAB: usize = 32 * 1024;

impl Slab {
    fn layout() -> std::alloc::Layout {
        std::alloc::Layout::new::<[u8; SLAB]>()
    }
}

impl Drop for Slab {
    fn drop(&mut self) {
        unsafe { std::alloc::dealloc(self.0, Slab::layout()) }
    }
}

/// The slab being filled and how much of it is taken.
static FILLING: std::sync::Mutex<Option<(Arc<Slab>, usize)>> = std::sync::Mutex::new(None);

/// Copies coverage bytes into the slab being filled (a new one when they do not fit). A
/// bitmap of a quarter slab or more (text a hundred pixels tall) gets a block of its own.
fn pack(bytes: &[u8]) -> Cov {
    if bytes.is_empty() {
        return Cov::Empty;
    }
    if bytes.len() > SLAB / 4 {
        return Cov::Own(Arc::from(bytes));
    }
    let mut f = FILLING.lock().unwrap();
    if f.as_ref().is_none_or(|(_, used)| used + bytes.len() > SLAB) {
        let p = unsafe { std::alloc::alloc(Slab::layout()) };
        if p.is_null() {
            return Cov::Own(Arc::from(bytes));
        }
        *f = Some((Arc::new(Slab(p)), 0));
    }
    let (slab, used) = f.as_mut().unwrap();
    let at = *used;
    // Nobody has a reference to these bytes yet: they are handed out below, once written.
    unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), slab.0.add(at), bytes.len()) };
    *used += bytes.len();
    Cov::Packed { slab: slab.clone(), at: at as u32, len: bytes.len() as u32 }
}

/// A glyph as [`rasterize`] makes it, its coverage still in a block of its own.
struct RawGlyph {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    cov: Vec<u8>,
    lcd: bool,
}

/// A glyph in the cache: the bitmap by value, and the shared handle [`glyph_bitmap`] gives
/// other backends, made the first time one asks.
struct CachedGlyph {
    bm: GlyphBitmap,
    shared: std::sync::OnceLock<Arc<GlyphBitmap>>,
}

impl GlyphBitmap {
    /// Where the bitmap's left column sits, in pixels from the glyph's origin (the pen x
    /// rounded down; see [`glyph_bitmap`]).
    pub fn left(&self) -> i32 {
        self.left
    }
    /// Where the bitmap's top row sits, in pixels from the baseline (negative: above it).
    pub fn top(&self) -> i32 {
        self.top
    }
    pub fn width(&self) -> i32 {
        self.w
    }
    pub fn height(&self) -> i32 {
        self.h
    }
    /// Coverage per pixel (0..=255, rows top to bottom, `width() * height()` bytes), or per
    /// pixel and colour channel (red, green, blue: three bytes a pixel) when [`is_lcd`](Self::is_lcd).
    pub fn coverage(&self) -> &[u8] {
        &self.cov
    }
    pub fn is_lcd(&self) -> bool {
        self.lcd
    }
}

/// Horizontal sub-pixel positions per pixel in the glyph cache: [`glyph_bitmap`]'s `sub` is
/// `0..GLYPH_SUBPX`, the fraction of the pen x times this.
pub const GLYPH_SUBPX: u32 = SUBPX as u32;

/// Font, glyph, size × 64, sub-pixel offset | LCD bit, the text settings' bits.
type GlyphKey = (Font, u16, u32, u8, u64);

/// Glyph bitmaps, shared by every rasterising thread (a bitmap is read-only once made; the
/// key carries everything it depends on, so threads with different settings never collide).
static GLYPHS: RwLock<Option<HashMap<GlyphKey, CachedGlyph>>> = RwLock::new(None);

thread_local! {
    /// skrifa's outlines per font (a few table offsets: made in microseconds), per thread.
    static OUTLINES: RefCell<HashMap<Font, skrifa::OutlineGlyphCollection<'static>>> = RefCell::new(HashMap::new());
}

/// A hinting instance, made once by the first thread that needs it; `None` inside when the
/// font cannot be hinted.
type Hinter = Arc<std::sync::OnceLock<Option<skrifa::outline::HintingInstance>>>;

/// Hinting state shared by every rasterising thread: the automatic hinter's glyph styles
/// per font and its instances per (font, size, LCD). An instance is read-only once made
/// (the metrics it works out on first use sit behind its own lock), so six threads drawing
/// a cold first frame make each one once, not once each: less work, and a sixth of the
/// memory. Only the map is locked here, never while a glyph is hinted.
#[derive(Default)]
struct HintState {
    styles: HashMap<Font, skrifa::outline::GlyphStyles>,
    hinters: HashMap<(Font, u32, bool), Hinter>,
}

static HINTING: RwLock<Option<HintState>> = RwLock::new(None);

/// The shared instance for (font, size in 1/64 px, LCD), made now if nobody has yet.
fn hinter(font: Font, px: f32, lcd: bool, outlines: &skrifa::OutlineGlyphCollection<'static>) -> Hinter {
    use skrifa::outline::{GlyphStyles, HintingInstance, SmoothMode, Target};
    use skrifa::prelude::{LocationRef, Size};
    let key = (font, (px * 64.0).round() as u32, lcd);
    let found = HINTING.read().unwrap().as_ref().and_then(|h| h.hinters.get(&key).cloned());
    let cell = found.unwrap_or_else(|| HINTING.write().unwrap().get_or_insert_with(HintState::default).hinters.entry(key).or_default().clone());
    cell.get_or_init(|| {
        // The glyph styles are the font's, whatever the size: worked out once per font.
        let known = HINTING.read().unwrap().as_ref().and_then(|h| h.styles.get(&font).cloned());
        let styles = known.unwrap_or_else(|| {
            let s = GlyphStyles::new(outlines);
            HINTING.write().unwrap().get_or_insert_with(HintState::default).styles.entry(font).or_insert(s).clone()
        });
        let mode = if lcd { SmoothMode::Lcd } else { SmoothMode::Light };
        let target = Target::Smooth { mode, symmetric_rendering: true, preserve_linear_metrics: true };
        // skrifa's automatic hinter: a third of the cost of running the font's own
        // TrueType instructions (2 vs 7 ms on a cold first frame of the order form),
        // the same look, and it also hints fonts that carry no instructions.
        let options = skrifa::outline::HintingOptions { engine: skrifa::outline::Engine::Auto(Some(styles)), target };
        HintingInstance::new(outlines, Size::new(px), LocationRef::default(), options).ok()
    });
    cell
}

/// Drop every cached glyph bitmap (after a DPI or text-rendering change).
pub fn clear_glyph_cache() {
    if let Some(g) = GLYPHS.write().unwrap().as_mut() {
        g.clear();
    }
    // The slab being filled goes with its glyphs; the next glyph starts a new one.
    *FILLING.lock().unwrap() = None;
}

/// A skrifa pen building a tiny-skia path: pixels, y down, shifted by (ox, oy).
struct HintedPen<'p> {
    pb: &'p mut sk::PathBuilder,
    sx: f32,
    ox: f32,
    oy: f32,
}

impl skrifa::outline::OutlinePen for HintedPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x * self.sx + self.ox, -y + self.oy);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x * self.sx + self.ox, -y + self.oy);
    }
    fn quad_to(&mut self, cx: f32, cy: f32, x: f32, y: f32) {
        self.pb.quad_to(cx * self.sx + self.ox, -cy + self.oy, x * self.sx + self.ox, -y + self.oy);
    }
    fn curve_to(&mut self, cx0: f32, cy0: f32, cx1: f32, cy1: f32, x: f32, y: f32) {
        let (sx, ox, oy) = (self.sx, self.ox, self.oy);
        self.pb.cubic_to(cx0 * sx + ox, -cy0 + oy, cx1 * sx + ox, -cy1 + oy, x * sx + ox, -y + oy);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// The glyph's hinted outline at `px` pixels, its x scaled by `sx` and shifted by (ox, oy);
/// `None` when the font cannot be hinted (the caller uses the exact outline).
fn hinted_outline(font: Font, id: u16, px: f32, lcd: bool, sx: f32, ox: f32, oy: f32) -> Option<sk::Path> {
    use skrifa::outline::DrawSettings;
    use skrifa::MetadataProvider;
    OUTLINES.with(|o| {
        let mut o = o.borrow_mut();
        if let std::collections::hash_map::Entry::Vacant(e) = o.entry(font) {
            let r = skrifa::FontRef::from_index(font.bytes(), font.index()).ok()?;
            e.insert(r.outline_glyphs());
        }
        let outlines = o.get(&font)?;
        let glyph = outlines.get(skrifa::GlyphId::new(id as u32))?;
        let cell = hinter(font, px, lcd, outlines);
        let hinter = cell.get()?.as_ref()?;
        let mut pb = sk::PathBuilder::new();
        glyph.draw(DrawSettings::hinted(hinter, false), &mut HintedPen { pb: &mut pb, sx, ox, oy }).ok()?;
        pb.finish()
    })
}

pub fn glyph_cache_len() -> usize {
    GLYPHS.read().unwrap().as_ref().map_or(0, |g| g.len())
}

struct Outline<'p> {
    pb: &'p mut sk::PathBuilder,
    s: f32,
    ox: f32,
    oy: f32,
}

impl OutlineBuilder for Outline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.pb.move_to(x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.pb.line_to(x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.pb.quad_to(x1 * self.s + self.ox, -y1 * self.s + self.oy, x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (s, ox, oy) = (self.s, self.ox, self.oy);
        self.pb.cubic_to(x1 * s + ox, -y1 * s + oy, x2 * s + ox, -y2 * s + oy, x * s + ox, -y * s + oy);
    }
    fn close(&mut self) {
        self.pb.close();
    }
}

/// Same outline, into a backend-neutral path (rotated or skewed text, other backends).
pub struct PathOutline<'p> {
    pub path: &'p mut Path,
    pub s: f32,
    pub ox: f32,
    pub oy: f32,
}

impl OutlineBuilder for PathOutline<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.path.move_to(x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.path.line_to(x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.path.quad_to(x1 * self.s + self.ox, -y1 * self.s + self.oy, x * self.s + self.ox, -y * self.s + self.oy);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (s, ox, oy) = (self.s, self.ox, self.oy);
        self.path.cubic_to(x1 * s + ox, -y1 * s + oy, x2 * s + ox, -y2 * s + oy, x * s + ox, -y * s + oy);
    }
    fn close(&mut self) {
        self.path.close();
    }
}

fn rasterize(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> RawGlyph {
    let empty = RawGlyph { left: 0, top: 0, w: 0, h: 0, cov: Vec::new(), lcd: false };
    let r = text_rendering();
    let lcd = lcd && r.subpixel != Subpixel::None;
    let off = sub as f32 / SUBPX;
    // The outline in pixels, y down, the baseline at 0, shifted by the sub-pixel offset.
    let hinted = if r.hinting == Hinting::Light && px <= r.hint_max_px { hinted_outline(font, id, px, lcd, 1.0, off, 0.0) } else { None };
    let path = match hinted {
        Some(p) => p,
        None => {
            let face = font.ttf();
            let s = px / face.units_per_em() as f32;
            let mut pb = sk::PathBuilder::new();
            face.outline_glyph(GlyphId(id), &mut Outline { pb: &mut pb, s, ox: off, oy: 0.0 });
            let Some(p) = pb.finish() else { return empty };
            p
        }
    };
    let b = path.bounds();
    let left = b.left().floor() as i32 - 1;
    let right = b.right().ceil() as i32 + 1;
    let top = b.top().floor() as i32 - 1;
    let bottom = b.bottom().ceil() as i32 + 1;
    let (w, h) = ((right - left).max(1), (bottom - top).max(1));
    // LCD: three samples per pixel across, filtered so no colour fringe is too strong.
    let sx = if lcd { 3 } else { 1 };
    let Some(mut pm) = sk::Pixmap::new((w * sx) as u32, h as u32) else { return empty };
    let ts = sk::Transform::from_row(sx as f32, 0.0, 0.0, 1.0, -(left * sx) as f32, -top as f32);
    let mut paint = sk::Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    paint.anti_alias = true;
    pm.fill_path(&path, &paint, sk::FillRule::Winding, ts, None);
    // A gamma lift so small dark-on-light text keeps its weight: c' = c + k·c·(1 − c).
    let k = (r.contrast.clamp(0.0, 1.0) * 256.0) as u32;
    let lift = |c: u32| (c + c * (255 - c) * k / (255 * 256)).min(255) as u8;
    if !lcd {
        let cov = pm.data().as_chunks::<4>().0.iter().map(|p| lift(p[3] as u32)).collect();
        return RawGlyph { left, top, w, h, cov, lcd: false };
    }
    // FreeType's default LCD filter (0x08 0x4D 0x56 0x4D 0x08), over each row's samples.
    const F: [u32; 5] = [8, 77, 86, 77, 8];
    let n = (w * sx) as usize;
    let mut cov = Vec::with_capacity((w * h * 3) as usize);
    let mut row = vec![0u32; n];
    for y in 0..h as usize {
        for (i, p) in pm.data()[y * n * 4..(y + 1) * n * 4].as_chunks::<4>().0.iter().enumerate() {
            row[i] = p[3] as u32;
        }
        let at = |i: isize| if i >= 0 && (i as usize) < n { row[i as usize] } else { 0 };
        for x in 0..w as usize {
            let mut ch = [0u8; 3];
            for (c, slot) in ch.iter_mut().enumerate() {
                let i = (x * 3 + c) as isize;
                let v: u32 = (0..5).map(|t| F[t] * at(i + t as isize - 2)).sum::<u32>() / 256;
                *slot = lift(v.min(255));
            }
            if r.subpixel == Subpixel::Bgr {
                ch.swap(0, 2);
            }
            cov.extend_from_slice(&ch);
        }
    }
    RawGlyph { left, top, w, h, cov, lcd: true }
}

thread_local! {
    /// Nanoseconds this thread has spent making glyph bitmaps (cache misses: hinting and
    /// filling an outline), so a frame's rasterising cost can leave them out: they happen
    /// once per glyph, not once per frame, and a cold first frame would otherwise teach the
    /// thread policy that its pixels are three times dearer than they are.
    static GLYPH_MAKE_NS: Cell<u64> = const { Cell::new(0) };
}

/// Nanoseconds this thread has spent making glyph bitmaps so far (see `GLYPH_MAKE_NS`).
pub(crate) fn glyph_make_ns() -> u64 {
    GLYPH_MAKE_NS.with(|c| c.get())
}

fn glyph_key(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> GlyphKey {
    (font, id, (px * 64.0).round() as u32, sub | (lcd as u8) << 7, rendering_bits(&text_rendering()))
}

fn glyph(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> GlyphBitmap {
    let key = glyph_key(font, id, px, sub, lcd);
    if let Some(g) = GLYPHS.read().unwrap().as_ref().and_then(|g| g.get(&key)) {
        return g.bm.clone();
    }
    // Rasterised outside the lock (two threads may both make it; the first in stays, and
    // only that one's coverage is packed into a slab).
    let t = Instant::now();
    let raw = rasterize(font, id, px, sub, lcd);
    let made = {
        let mut g = GLYPHS.write().unwrap();
        match g.get_or_insert_with(HashMap::new).entry(key) {
            std::collections::hash_map::Entry::Occupied(e) => e.get().bm.clone(),
            std::collections::hash_map::Entry::Vacant(v) => {
                let bm = GlyphBitmap { left: raw.left, top: raw.top, w: raw.w, h: raw.h, cov: pack(&raw.cov), lcd: raw.lcd };
                v.insert(CachedGlyph { bm, shared: std::sync::OnceLock::new() }).bm.clone()
            }
        }
    };
    GLYPH_MAKE_NS.with(|c| c.set(c.get() + t.elapsed().as_nanos() as u64));
    made
}

/// The cached bitmap of glyph `id` of `font` at `px` device pixels (the run's size times the
/// scale), at horizontal sub-pixel offset `sub` (`0..GLYPH_SUBPX`), with sub-pixel colour
/// coverage when `lcd` and this thread's [`TextRendering`] allows it. For other backends (a
/// GPU glyph atlas) to put the very same pixels on screen as the CPU: draw it with its
/// top-left at (pen x rounded down + `left()`, baseline rounded + `top()`), multiplying the
/// text colour's alpha by each coverage value. The same handle every time for a cached
/// glyph, its coverage the cache's own bytes.
pub fn glyph_bitmap(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> Arc<GlyphBitmap> {
    let sub = sub.min(GLYPH_SUBPX as u8 - 1);
    let bm = glyph(font, id, px, sub, lcd);
    let key = glyph_key(font, id, px, sub, lcd);
    let shared = GLYPHS.read().unwrap().as_ref().and_then(|g| g.get(&key)).map(|g| g.shared.get_or_init(|| Arc::new(g.bm.clone())).clone());
    // Not there only if the cache was cleared in between: the bitmap just made will do.
    shared.unwrap_or_else(|| Arc::new(bm))
}

/// Cached pictures ([`Canvas::draw_cached`]): per (scope, key), what it was drawn for and
/// the pixels. The scope is the paint node's id ([`Canvas::cache_scope`]), so two nodes
/// using the same key never draw each other's picture. The window's thread owns it; a
/// recording hands tiles the pictures they copy.
type LayerMeta = (u32, u32, i32, i32, u32, bool);
/// The kept pictures, by scope and key.
type Layers = HashMap<(u64, u64), (LayerMeta, Arc<sk::Pixmap>)>;
thread_local! {
    static LAYERS: RefCell<Layers> = RefCell::new(HashMap::new());
}

/// The picture `draw` makes for `draw_cached(key, r)` under `ctm`, drawn now if the cache
/// has no fresh one, with the device position to copy it to; `Ok(None)` when it lies outside
/// `clip`; `Err` when it cannot be cached (rotated or skewed: the caller draws it directly).
#[allow(clippy::type_complexity)]
pub(crate) fn cached_picture(scope: u64, key: u64, r: Rect, t: Transform, clip: Rect, swap: bool, draw: &dyn Fn(&mut dyn Canvas, Rect)) -> Result<Option<(Arc<sk::Pixmap>, i32, i32)>, ()> {
    let key = (scope, key);
    if !t.is_axis_aligned() || t.sx <= 0.0 || t.sy <= 0.0 {
        return Err(());
    }
    let dev = t.map_rect(&r);
    if dev.intersect(&clip).is_none() {
        return Ok(None);
    }
    let (x0, y0) = (dev.x.floor() as i32, dev.y.floor() as i32);
    let (w, h) = (((dev.right().ceil() as i32) - x0).max(1) as u32, ((dev.bottom().ceil() as i32) - y0).max(1) as u32);
    // What the pixels depend on: size, the fractional position, scale, channel order.
    let meta: LayerMeta = (w, h, ((dev.x - x0 as f32) * 64.0) as i32, ((dev.y - y0 as f32) * 64.0) as i32, t.sx.to_bits(), swap);
    if let Some(pm) = LAYERS.with(|l| l.borrow().get(&key).filter(|e| e.0 == meta).map(|e| e.1.clone())) {
        return Ok(Some((pm, x0, y0)));
    }
    let Some(mut pm) = sk::Pixmap::new(w, h) else { return Err(()) };
    {
        let base = Transform { tx: t.tx - x0 as f32, ty: t.ty - y0 as f32, ..t };
        let mut c = SkiaCanvas::new(pm.as_mut(), base, swap);
        c.lcd_ok = false;
        c.scope = scope;
        draw(&mut c, r);
    }
    let pm = Arc::new(pm);
    LAYERS.with(|l| l.borrow_mut().insert(key, (meta, pm.clone())));
    Ok(Some((pm, x0, y0)))
}

/// The image as a premultiplied pixmap in the target's channel order, made on first use and
/// kept with the image.
pub(crate) fn image_pixmap(image: &Image, swap: bool) -> Option<Arc<sk::Pixmap>> {
    if image.width == 0 || image.height == 0 {
        return None;
    }
    let mut slot = image.backend.borrow_mut();
    let cache = slot.get_or_insert_with(|| Box::new(ImageBackend::default())).downcast_mut::<ImageBackend>()?;
    if let Some((s, pm)) = cache.cpu.as_ref() {
        if *s == swap {
            return Some(pm.clone());
        }
        if image.rgba.is_empty() {
            // Kept once (`Image::premultiplied`), wanted in the other channel order: the
            // same pixels with red and blue exchanged, in its place.
            let mut other = (**pm).clone();
            for p in other.data_mut().as_chunks_mut::<4>().0 {
                p.swap(0, 2);
            }
            let other = Arc::new(other);
            cache.cpu = Some((swap, other.clone()));
            return Some(other);
        }
    }
    if image.rgba.len() < (image.width * image.height * 4) as usize {
        return None;
    }
    let mut pm = sk::Pixmap::new(image.width, image.height)?;
    for (d, s) in pm.data_mut().as_chunks_mut::<4>().0.iter_mut().zip(image.rgba.as_chunks::<4>().0) {
        let a = s[3] as u32;
        let (r, g, b) = ((s[0] as u32 * a / 255) as u8, (s[1] as u32 * a / 255) as u8, (s[2] as u32 * a / 255) as u8);
        d.copy_from_slice(&if swap { [b, g, r, s[3]] } else { [r, g, b, s[3]] });
    }
    let pm = Arc::new(pm);
    cache.cpu = Some((swap, pm.clone()));
    Some(pm)
}

/// [`Image::premultiplied`]'s backend: `rgba` premultiplied in place (the same arithmetic as
/// [`image_pixmap`]) into the window's channel order. The pixels back when they do not fit.
pub(crate) fn premultiplied_backend(width: u32, height: u32, mut rgba: Vec<u8>) -> Result<Box<dyn std::any::Any>, Vec<u8>> {
    let Some(size) = sk::IntSize::from_wh(width, height) else { return Err(rgba) };
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err(rgba);
    }
    for p in rgba.as_chunks_mut::<4>().0 {
        let a = p[3] as u32;
        let (r, g, b) = ((p[0] as u32 * a / 255) as u8, (p[1] as u32 * a / 255) as u8, (p[2] as u32 * a / 255) as u8);
        p[0] = b;
        p[1] = g;
        p[2] = r;
    }
    let pm = sk::Pixmap::from_vec(rgba, size).expect("sized above");
    Ok(Box::new(ImageBackend { cpu: Some((true, Arc::new(pm))), gpu: None }))
}

/// The straight RGBA pixels of an image kept premultiplied (`Image::straight_rgba`).
pub(crate) fn straight_from_backend(image: &Image) -> Option<Vec<u8>> {
    let slot = image.backend.borrow();
    let (swap, pm) = slot.as_ref()?.downcast_ref::<ImageBackend>()?.cpu.as_ref()?;
    Some(
        pm.data()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = p[3] as u32;
                let un = |c: u8| (c as u32 * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
                let (r, b) = if *swap { (p[2], p[0]) } else { (p[0], p[2]) };
                [un(r), un(p[1]), un(b), p[3]]
            })
            .collect(),
    )
}

/// [`Image::with_gpu_slot`]: the `gpu` half of the image's [`ImageBackend`], made when the
/// image has none yet (a value of another type in `Image::backend` is replaced).
pub(crate) fn with_gpu_slot<R>(image: &Image, f: impl FnOnce(&mut Option<Box<dyn std::any::Any>>) -> R) -> R {
    let mut slot = image.backend.borrow_mut();
    if !slot.as_ref().is_some_and(|b| b.is::<ImageBackend>()) {
        *slot = Some(Box::new(ImageBackend::default()));
    }
    let cache = slot.as_mut().and_then(|b| b.downcast_mut::<ImageBackend>()).expect("just made");
    f(&mut cache.gpu)
}

/// Drops every cached picture (memory, or after a theme change the keys do not cover).
pub fn clear_layer_cache() {
    LAYERS.with(|l| l.borrow_mut().clear());
}

/// Drops the cached pictures of one scope (a paint node that was removed).
pub fn forget_cache_scope(scope: u64) {
    LAYERS.with(|l| l.borrow_mut().retain(|k, _| k.0 != scope));
}

/// How many pictures are cached, and their bytes.
pub fn layer_cache_size() -> (usize, usize) {
    LAYERS.with(|l| {
        let l = l.borrow();
        (l.len(), l.values().map(|(_, p)| p.data().len()).sum())
    })
}

/// What backends keep per [`Image`] in `Image::backend`: the CPU's premultiplied pixmap
/// (and whether its channels are swapped), and the GPU canvas's bitmap for its device
/// (boxed: this module knows no GPU types). Both are built on first draw.
#[derive(Default)]
pub(crate) struct ImageBackend {
    pub cpu: Option<(bool, Arc<sk::Pixmap>)>,
    #[cfg_attr(not(all(windows, feature = "gpu")), allow(dead_code))]
    pub gpu: Option<Box<dyn std::any::Any>>,
}

fn sk_transform(t: &Transform) -> sk::Transform {
    sk::Transform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty)
}

fn sk_path(p: &Path) -> Option<sk::Path> {
    let mut pb = sk::PathBuilder::new();
    for e in &p.els {
        match *e {
            PathEl::Move(x, y) => pb.move_to(x, y),
            PathEl::Line(x, y) => pb.line_to(x, y),
            PathEl::Quad(a, b, x, y) => pb.quad_to(a, b, x, y),
            PathEl::Cubic(a, b, c, d, x, y) => pb.cubic_to(a, b, c, d, x, y),
            PathEl::Close => pb.close(),
        }
    }
    pb.finish()
}

/// Device-pixel clip: x0, y0, x1, y1.
pub(crate) type Clip = (i32, i32, i32, i32);

pub(crate) fn clip_rect_f(c: Clip) -> Rect {
    Rect::new(c.0 as f32, c.1 as f32, (c.2 - c.0) as f32, (c.3 - c.1) as f32)
}

/// `c` intersected with `r` under `ctm`, rounded to whole device pixels (the one rounding
/// every canvas and recording uses).
pub(crate) fn clip_with(c: Clip, ctm: &Transform, r: Rect) -> Clip {
    let d = ctm.map_rect(&r);
    let n = (c.0.max(d.x.round() as i32), c.1.max(d.y.round() as i32), c.2.min(d.right().round() as i32), c.3.min(d.bottom().round() as i32));
    (n.0, n.1, n.2.max(n.0), n.3.max(n.1))
}

pub struct SkiaCanvas<'a> {
    pix: sk::PixmapMut<'a>,
    ctm: Transform,
    clip: Clip,
    stack: Vec<(Transform, Clip)>,
    swap: bool,
    /// Whose [`Canvas::draw_cached`] keys these are ([`Canvas::cache_scope`]).
    scope: u64,
    /// Pixels for a primitive that crosses the clip: the part of its bounds inside the clip
    /// is drawn here (transparent, its own size) and copied in. Grows to the largest such
    /// region; never the whole target.
    scratch: Vec<u8>,
    /// Sub-pixel text is allowed (an opaque target); off inside cached pictures.
    lcd_ok: bool,
}

impl<'a> SkiaCanvas<'a> {
    /// `base` maps logical pixels to the target's pixels (scale, then the offset of the
    /// region being repainted).
    pub fn new(pix: sk::PixmapMut<'a>, base: Transform, swap_rb: bool) -> SkiaCanvas<'a> {
        let clip = (0, 0, pix.width() as i32, pix.height() as i32);
        SkiaCanvas { pix, ctm: base, clip, stack: Vec::new(), swap: swap_rb, scope: 0, scratch: Vec::new(), lcd_ok: true }
    }

    pub fn clear(&mut self, c: Color) {
        let c = self.sk_color(c);
        self.pix.fill(c);
    }

    fn sk_color(&self, c: Color) -> sk::Color {
        if self.swap {
            sk::Color::from_rgba8(c.b, c.g, c.r, c.a)
        } else {
            sk::Color::from_rgba8(c.r, c.g, c.b, c.a)
        }
    }

    fn paint(&self, c: Color) -> sk::Paint<'static> {
        let mut p = sk::Paint::default();
        p.set_color(self.sk_color(c));
        p.anti_alias = true;
        p
    }

    /// A tiny-skia paint for a fill (a shader for gradients).
    fn paint_fill(&self, fill: &Fill) -> Option<sk::Paint<'static>> {
        let stops = |v: &Vec<(f32, Color)>| v.iter().map(|(o, c)| sk::GradientStop::new(*o, self.sk_color(*c))).collect::<Vec<_>>();
        let shader = match fill {
            Fill::Solid(c) => return Some(self.paint(*c)),
            Fill::Linear { from, to, stops: st } => sk::LinearGradient::new(sk::Point::from_xy(from.0, from.1), sk::Point::from_xy(to.0, to.1), stops(st), sk::SpreadMode::Pad, sk::Transform::identity())?,
            Fill::Radial { center, radius, stops: st } => sk::RadialGradient::new(sk::Point::from_xy(center.0, center.1), sk::Point::from_xy(center.0, center.1), *radius, stops(st), sk::SpreadMode::Pad, sk::Transform::identity())?,
        };
        Some(sk::Paint { shader, anti_alias: true, ..sk::Paint::default() })
    }

    fn is_full(&self) -> bool {
        self.clip == (0, 0, self.pix.width() as i32, self.pix.height() as i32)
    }

    fn clip_rect_f(&self) -> Rect {
        clip_rect_f(self.clip)
    }

    /// Draws a primitive with device bounds `dev` through `draw(target, transform)`: on the
    /// target itself when it lies inside the clip (or the clip is the whole target), else
    /// into a transparent scratch the size of the clipped bounds, copied in afterwards.
    /// tiny-skia masks must be the target's size (a megabyte at 1366x768, eight at 4K, and
    /// rebuilt on every clip change); the scratch costs only the clipped area.
    fn draw_in_clip(&mut self, dev: &Rect, draw: impl FnOnce(&mut sk::PixmapMut, sk::Transform)) {
        let clip = self.clip_rect_f();
        let Some(region) = clip.intersect(&dev.inset(-1.0, -1.0, -1.0, -1.0)) else { return };
        if self.is_full() || (dev.x >= clip.x && dev.y >= clip.y && dev.right() <= clip.right() && dev.bottom() <= clip.bottom()) {
            return draw(&mut self.pix, sk_transform(&self.ctm));
        }
        let (rx, ry) = (region.x.floor() as i32, region.y.floor() as i32);
        let (rw, rh) = ((region.right().ceil() as i32 - rx).max(1) as u32, (region.bottom().ceil() as i32 - ry).max(1) as u32);
        let mut scratch = std::mem::take(&mut self.scratch);
        let n = (rw * rh * 4) as usize;
        scratch.clear();
        scratch.resize(n, 0);
        if let Some(mut pm) = sk::PixmapMut::from_bytes(&mut scratch, rw, rh) {
            let t = Transform { tx: self.ctm.tx - rx as f32, ty: self.ctm.ty - ry as f32, ..self.ctm };
            draw(&mut pm, sk_transform(&t));
            self.blit_premul(&scratch, rw as i32, rh as i32, rx, ry);
        }
        self.scratch = scratch;
    }

    /// Draws a premultiplied pixmap (the target's channel order) scaled into `dest`.
    pub(crate) fn draw_pixmap(&mut self, pm: &sk::Pixmap, dest: Rect) {
        let dev = self.ctm.map_rect(&dest);
        if dev.inset(-1.0, -1.0, -1.0, -1.0).intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        // tiny-skia applies the fill transform (the ctm) to the shader too, so the pattern
        // only maps image pixels into `dest`.
        let t = Transform::translate(dest.x, dest.y).then(&Transform::scale(dest.w / pm.width() as f32, dest.h / pm.height() as f32));
        let paint = sk::Paint {
            shader: sk::Pattern::new(pm.as_ref(), sk::SpreadMode::Pad, sk::FilterQuality::Bilinear, 1.0, sk_transform(&t)),
            anti_alias: true,
            ..sk::Paint::default()
        };
        let Some(r) = sk::Rect::from_xywh(dest.x, dest.y, dest.w, dest.h) else { return };
        self.draw_in_clip(&dev, |pm, t| pm.fill_rect(r, &paint, t, None));
    }

    /// A shaped run's glyphs at (x, baseline): what [`Canvas::draw_text`] draws, from the
    /// parts of the run drawing needs (a recording keeps those, not the run: `record::Cmd::Text`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw_glyphs(&mut self, font: Font, size: f32, width: f32, glyphs: &[crate::text::Glyph], x: f32, baseline: f32, color: Color) {
        if glyphs.is_empty() {
            return;
        }
        let t = self.ctm;
        let line = font.line_height_exact(size);
        let bounds = t.map_rect(&Rect::new(x - 2.0, baseline - line, width + 4.0, line * 1.5));
        if bounds.intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        if !t.is_axis_aligned() || (t.sx - t.sy).abs() > 1e-4 || t.sx <= 0.0 {
            // Rotated or stretched text: fill the outlines as paths.
            let mut path = Path::new();
            for g in glyphs {
                let face = g.font.ttf();
                let s = size / face.units_per_em() as f32;
                let mut o = PathOutline { path: &mut path, s, ox: x + g.pen + g.dx, oy: baseline + g.dy };
                face.outline_glyph(GlyphId(g.id), &mut o);
            }
            return self.fill_path(&path, color);
        }
        let px = size * t.sx;
        let by = (t.ty + baseline * t.sy).round() as i32;
        // The cache is read under one lock for the whole run and its glyphs are blitted
        // where they lie: no lock and no reference count per glyph, which six threads
        // drawing text at once would pass back and forth. A glyph not made yet lets go of
        // the lock, is made (`glyph`), and the run goes on.
        let (size64, bits, lcd) = ((px * 64.0).round() as u32, rendering_bits(&text_rendering()), (self.lcd_ok as u8) << 7);
        let mut cache = GLYPHS.read().unwrap();
        for g in glyphs {
            let fx = t.tx + (x + g.pen + g.dx) * t.sx;
            let ix = fx.floor();
            let sub = (((fx - ix) * SUBPX) as u8).min(SUBPX as u8 - 1);
            let gy = by + (g.dy * t.sy).round() as i32;
            if let Some(bm) = cache.as_ref().and_then(|m| m.get(&(g.font, g.id, size64, sub | lcd, bits))).map(|c| &c.bm) {
                self.blit(bm, ix as i32 + bm.left, gy + bm.top, color);
                continue;
            }
            drop(cache);
            let bm = glyph(g.font, g.id, px, sub, self.lcd_ok);
            self.blit(&bm, ix as i32 + bm.left, gy + bm.top, color);
            cache = GLYPHS.read().unwrap();
        }
    }

    fn blit(&mut self, bm: &GlyphBitmap, ox: i32, oy: i32, c: Color) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let x0 = ox.max(cx0);
        let x1 = (ox + bm.w).min(cx1);
        let y0 = oy.max(cy0);
        let y1 = (oy + bm.h).min(cy1);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.pix.width() as usize * 4;
        let s = if self.swap { [c.b as u32, c.g as u32, c.r as u32] } else { [c.r as u32, c.g as u32, c.b as u32] };
        let ca = c.a as u32;
        let data = self.pix.data_mut();
        if bm.lcd {
            // One coverage per channel (red, green, blue), blended channel by channel: the
            // target is opaque (the window's buffer), so its alpha stays as it is.
            let order: [usize; 3] = if self.swap { [2, 1, 0] } else { [0, 1, 2] };
            for y in y0..y1 {
                let row = &bm.cov[((y - oy) * bm.w * 3) as usize..][..(bm.w * 3) as usize];
                let line = &mut data[y as usize * stride..][..stride];
                for x in x0..x1 {
                    let cv = &row[((x - ox) * 3) as usize..][..3];
                    if cv == [0, 0, 0] {
                        continue;
                    }
                    let px = &mut line[x as usize * 4..][..4];
                    let mut amax = 0;
                    for i in 0..3 {
                        let a = cv[order[i]] as u32 * ca / 255;
                        amax = amax.max(a);
                        px[i] = ((s[i] * a + px[i] as u32 * (255 - a) + 127) / 255) as u8;
                    }
                    px[3] = (amax + (px[3] as u32 * (255 - amax) + 127) / 255) as u8;
                }
            }
            return;
        }
        for y in y0..y1 {
            let row = &bm.cov[((y - oy) * bm.w) as usize..][..bm.w as usize];
            let line = &mut data[y as usize * stride..][..stride];
            for x in x0..x1 {
                let cov = row[(x - ox) as usize] as u32;
                if cov == 0 {
                    continue;
                }
                let a = cov * ca / 255;
                let px = &mut line[x as usize * 4..][..4];
                let ia = 255 - a;
                px[0] = ((s[0] * a + px[0] as u32 * ia + 127) / 255) as u8;
                px[1] = ((s[1] * a + px[1] as u32 * ia + 127) / 255) as u8;
                px[2] = ((s[2] * a + px[2] as u32 * ia + 127) / 255) as u8;
                px[3] = (a + (px[3] as u32 * ia + 127) / 255) as u8;
            }
        }
    }
}

/// Straight strokes this wide or narrower (device pixels) are drawn by
/// [`SkiaCanvas::thin_line`] rather than tiny-skia's stroker. Up to 8: a 1.4-px flow line is
/// 2.8 px at 200 %, a 3-px needle 6; wider strokes are few and rarely straight.
const THIN_LINE_MAX: f32 = 8.0;

/// Whether `stroke_path` draws this path under `ctm` with its own segment fast path
/// (separate `Move`, `Line` pairs, uniform width up to [`THIN_LINE_MAX`]) rather than
/// tiny-skia's stroker.
pub(crate) fn thin_segments_ok(ctm: &Transform, path: &Path, width: f32) -> bool {
    let uniform = ctm.is_axis_aligned() && (ctm.sx.abs() - ctm.sy.abs()).abs() < 1e-4;
    let w = width * ctm.sx.abs();
    uniform && w > 0.0 && w <= THIN_LINE_MAX && path.els.len().is_multiple_of(2) && path.els.as_chunks::<2>().0.iter().all(|p| matches!(p, [PathEl::Move(..), PathEl::Line(..)]))
}

/// A colour as premultiplied bytes in the target's channel order, each 0..255.
fn premul(c: Color, swap: bool) -> [u32; 4] {
    let a = c.a as u32;
    let m = |v: u8| (v as u32 * a + 127) / 255;
    if swap {
        [m(c.b), m(c.g), m(c.r), a]
    } else {
        [m(c.r), m(c.g), m(c.b), a]
    }
}

/// Source-over of a premultiplied colour at coverage `cov` (0..=256) into one pixel.
#[inline]
fn blend(px: &mut [u8], s: &[u32; 4], cov: u32) {
    if cov == 0 {
        return;
    }
    if cov >= 256 && s[3] == 255 {
        px.copy_from_slice(&[s[0] as u8, s[1] as u8, s[2] as u8, 255]);
        return;
    }
    let sa = (s[3] * cov) >> 8;
    let ia = 255 - sa;
    for i in 0..4 {
        px[i] = (((s[i] * cov) >> 8) + (px[i] as u32 * ia + 127) / 255).min(255) as u8;
    }
}

/// tiny-skia's 8.8 fixed point for anti-aliased rectangle edges (`fdot8::from_fdot16`), so
/// the fast path puts the same coverage on a fractional edge as its rasteriser.
fn fdot8(v: f32) -> i32 {
    let f16 = (v * 65536.0).clamp(i32::MIN as f32, i32::MAX as f32) as i32;
    (f16 + 0x80) >> 8
}

impl SkiaCanvas<'_> {
    /// Fills a device rectangle (already inside the clip) with a solid colour, straight into
    /// the pixels: whole rows of opaque colour are plain stores, fractional edges get the
    /// coverage tiny-skia's own `fill_rect` would give them. No per-call pipeline.
    fn fill_dev_rect(&mut self, d: Rect, color: Color) {
        let (l, t, r, b) = (fdot8(d.x), fdot8(d.y), fdot8(d.right()), fdot8(d.bottom()));
        if l >= r || t >= b {
            return;
        }
        let s = premul(color, self.swap);
        let (cx0, cy0, cx1, cy1) = self.clip;
        let stride = self.pix.width() as usize * 4;
        let data = self.pix.data_mut();
        // Columns: the left and right edge pixels and their coverage (0..=256), the inner run.
        let (left, right) = (l >> 8, r >> 8);
        let one_col = left == (r - 1) >> 8;
        // (A fixed pair, not a Vec: 5,000 rects a frame must not allocate.)
        let mut cols = [(i32::MIN, 0u32); 2];
        if one_col {
            cols[0] = (left, (r - l) as u32);
        } else {
            if l & 0xFF != 0 {
                cols[0] = (left, (256 - (l & 0xFF)) as u32);
            }
            if r & 0xFF != 0 {
                cols[1] = (right, (r & 0xFF) as u32);
            }
        }
        let inner_x0 = if one_col || l & 0xFF == 0 { left } else { left + 1 };
        let inner_x1 = if one_col { left } else { right };
        let (ix0, ix1) = (inner_x0.max(cx0), inner_x1.min(cx1));
        let row = |y: i32, va: u32, data: &mut [u8]| {
            if y < cy0 || y >= cy1 {
                return;
            }
            let line = &mut data[y as usize * stride..][..stride];
            if ix1 > ix0 {
                let span = &mut line[ix0 as usize * 4..ix1 as usize * 4];
                if va >= 256 && s[3] == 255 {
                    let px = [s[0] as u8, s[1] as u8, s[2] as u8, 255];
                    span.as_chunks_mut::<4>().0.fill(px);
                } else {
                    for px in span.as_chunks_mut::<4>().0 {
                        blend(px, &s, va);
                    }
                }
            }
            for &(x, h) in &cols {
                if h != 0 && x >= cx0 && x < cx1 {
                    blend(&mut line[x as usize * 4..][..4], &s, (va * h) >> 8);
                }
            }
        };
        let top = t >> 8;
        if top == (b - 1) >> 8 {
            row(top, (b - t - 1) as u32, data);
            return;
        }
        let mut y = top;
        if t & 0xFF != 0 {
            row(y, (256 - (t & 0xFF)) as u32, data);
            y += 1;
        }
        let bottom = b >> 8;
        while y < bottom {
            row(y, 256, data);
            y += 1;
        }
        if b & 0xFF != 0 {
            row(bottom, (b & 0xFF) as u32, data);
        }
    }

    /// A straight stroke up to [`THIN_LINE_MAX`] device pixels wide, from device point `p0`
    /// to `p1`, with analytic coverage (the pixel as a unit slab across the line: exact for
    /// axis-aligned lines, within a few percent on diagonals), written straight into the
    /// pixels inside the clip. `round`: round caps, else butt caps. Returns false when the
    /// slow path must draw it (too wide, or a dot).
    fn thin_line(&mut self, p0: (f32, f32), p1: (f32, f32), w: f32, color: Color, round: bool) -> bool {
        let (dx, dy) = (p1.0 - p0.0, p1.1 - p0.1);
        let len = (dx * dx + dy * dy).sqrt();
        if !(w > 0.0 && w <= THIN_LINE_MAX) || len < 0.01 || !len.is_finite() {
            return false;
        }
        if color.a == 0 {
            return true;
        }
        let h = w / 2.0;
        let reach = h + 0.5;
        let (ux, uy) = (dx / len, dy / len);
        let (cx0, cy0, cx1, cy1) = self.clip;
        let bx0 = ((p0.0.min(p1.0) - reach).floor() as i32).max(cx0);
        let bx1 = ((p0.0.max(p1.0) + reach).ceil() as i32).min(cx1);
        let by0 = ((p0.1.min(p1.1) - reach).floor() as i32).max(cy0);
        let by1 = ((p0.1.max(p1.1) + reach).ceil() as i32).min(cy1);
        if bx0 >= bx1 || by0 >= by1 {
            return true;
        }
        let s = premul(color, self.swap);
        let stride = self.pix.width() as usize * 4;
        let data = self.pix.data_mut();
        // Coverage of the pixel centred at (px, py): a unit slab across the line, times the
        // slab along it for butt caps; the distance to the nearer end for round caps.
        let coverage = |px: f32, py: f32| -> u32 {
            let (rx, ry) = (px - p0.0, py - p0.1);
            let along = rx * ux + ry * uy;
            let mut d = (rx * uy - ry * ux).abs();
            let mut c = 1.0f32;
            if round {
                if along < 0.0 {
                    d = (rx * rx + ry * ry).sqrt();
                } else if along > len {
                    let (ex, ey) = (px - p1.0, py - p1.1);
                    d = (ex * ex + ey * ey).sqrt();
                }
            } else {
                c = (along + 0.5).min(len - along + 0.5).clamp(0.0, 1.0);
            }
            let slab = ((d + 0.5).min(h) - (d - 0.5).max(-h)).clamp(0.0, 1.0);
            (slab * c * 256.0 + 0.5) as u32
        };
        if dx.abs() >= dy.abs() {
            // Column by column: the rows the line can touch at this x.
            let e = reach * len / dx.abs();
            let (xa, xb) = (p0.0.min(p1.0), p0.0.max(p1.0));
            for x in bx0..bx1 {
                let xc = (x as f32 + 0.5).clamp(xa, xb);
                let yc = p0.1 + (xc - p0.0) * dy / dx;
                let y0 = ((yc - e).floor() as i32).max(by0);
                let y1 = ((yc + e).ceil() as i32).min(by1);
                for y in y0..y1 {
                    let cov = coverage(x as f32 + 0.5, y as f32 + 0.5);
                    blend(&mut data[y as usize * stride + x as usize * 4..][..4], &s, cov);
                }
            }
        } else {
            let e = reach * len / dy.abs();
            let (ya, yb) = (p0.1.min(p1.1), p0.1.max(p1.1));
            for y in by0..by1 {
                let yc = (y as f32 + 0.5).clamp(ya, yb);
                let xc = p0.0 + (yc - p0.1) * dx / dy;
                let x0 = ((xc - e).floor() as i32).max(bx0);
                let x1 = ((xc + e).ceil() as i32).min(bx1);
                let line = &mut data[y as usize * stride..][..stride];
                for x in x0..x1 {
                    let cov = coverage(x as f32 + 0.5, y as f32 + 0.5);
                    blend(&mut line[x as usize * 4..][..4], &s, cov);
                }
            }
        }
        true
    }

    /// The device width of a stroke, when the transform keeps every direction the same
    /// width (axis-aligned, uniform scale); `None` otherwise.
    fn uniform_width(&self, width: f32) -> Option<f32> {
        let t = self.ctm;
        (t.is_axis_aligned() && (t.sx.abs() - t.sy.abs()).abs() < 1e-4).then(|| width * t.sx.abs())
    }

    /// Strokes a path made only of separate segments (`Move`, `Line` pairs: a flow field, a
    /// grid, tick marks) through [`SkiaCanvas::thin_line`]. False when it is not such a
    /// path, or too wide: the caller strokes it with tiny-skia.
    fn thin_segments(&mut self, path: &Path, color: Color, width: f32, round: bool) -> bool {
        if !thin_segments_ok(&self.ctm, path, width) {
            return false;
        }
        let w = self.uniform_width(width).unwrap_or(0.0);
        for p in path.els.as_chunks::<2>().0 {
            if let [PathEl::Move(x0, y0), PathEl::Line(x1, y1)] = *p {
                let (a, b) = (self.ctm.apply(x0, y0), self.ctm.apply(x1, y1));
                if !self.thin_line(a, b, w, color, round) {
                    // A dot (zero length): tiny-skia draws it (round caps) or nothing.
                    let mut one = Path::new();
                    one.move_to(x0, y0).line_to(x1, y1);
                    self.stroke_slow(&one, color, width, round);
                }
            }
        }
        true
    }

    /// A polyline (moves and lines, two or more lines in a row) stroked by
    /// [`crate::stroke`]: tiny-skia's joins and caps, exact-area coverage, the colour per
    /// pixel, inside the clip. Exact under any cut, so bands replay it instead of copying
    /// a whole raster.
    fn stroke_polyline(&mut self, path: &Path, fill: &Fill, width: f32) {
        let stride = self.pix.width() as usize * 4;
        let (ctm, clip, swap) = (self.ctm, self.clip, self.swap);
        crate::stroke::stroke_polyline(path, &ctm, width, fill, swap, self.pix.data_mut(), stride, clip);
    }

    fn stroke_slow(&mut self, path: &Path, color: Color, width: f32, round: bool) {
        let w = width * self.ctm.sx.abs().max(self.ctm.sy.abs());
        let dev = self.ctm.map_rect(&path.bounds()).inset(-w, -w, -w, -w);
        let Some(p) = sk_path(path) else { return };
        let paint = self.paint(color);
        let line_cap = if round { sk::LineCap::Round } else { sk::LineCap::Butt };
        let stroke = sk::Stroke { width, line_cap, ..sk::Stroke::default() };
        self.draw_in_clip(&dev, |pm, t| pm.stroke_path(&p, &paint, &stroke, t, None));
    }

    /// Source-over copy of a premultiplied pixmap (same channel order) at device (ox, oy),
    /// inside the clip.
    pub(crate) fn blit_pixmap(&mut self, src: &sk::Pixmap, ox: i32, oy: i32) {
        self.blit_premul(src.data(), src.width() as i32, src.height() as i32, ox, oy);
    }

    /// The same over raw premultiplied `w`x`h` pixels.
    fn blit_premul(&mut self, s: &[u8], w: i32, h: i32, ox: i32, oy: i32) {
        let (cx0, cy0, cx1, cy1) = self.clip;
        let (x0, x1, y0, y1) = (ox.max(cx0), (ox + w).min(cx1), oy.max(cy0), (oy + h).min(cy1));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let stride = self.pix.width() as usize * 4;
        let d = self.pix.data_mut();
        for y in y0..y1 {
            let srow = &s[((y - oy) * w) as usize * 4..][..w as usize * 4];
            let drow = &mut d[y as usize * stride..][..stride];
            for x in x0..x1 {
                let sp = &srow[(x - ox) as usize * 4..][..4];
                let a = sp[3] as u32;
                if a == 0 {
                    continue;
                }
                let dp = &mut drow[x as usize * 4..][..4];
                if a == 255 {
                    dp.copy_from_slice(sp);
                } else {
                    let ia = 255 - a;
                    for i in 0..4 {
                        dp[i] = (sp[i] as u32 + (dp[i] as u32 * ia + 127) / 255).min(255) as u8;
                    }
                }
            }
        }
    }
}

impl Canvas for SkiaCanvas<'_> {
    fn pixel_grid(&self) -> Option<Transform> {
        crate::canvas::upright(&self.ctm)
    }

    fn as_dyn(&mut self) -> &mut dyn Canvas {
        self
    }

    fn cache_scope(&mut self, scope: u64) {
        self.scope = scope;
    }

    fn draw_cached(&mut self, key: u64, r: Rect, draw: &dyn Fn(&mut dyn Canvas, Rect)) {
        match cached_picture(self.scope, key, r, self.ctm, self.clip_rect_f(), self.swap, draw) {
            Ok(Some((pm, x0, y0))) => self.blit_pixmap(&pm, x0, y0),
            Ok(None) => {}
            // Rotated or skewed: no cache, draw it.
            Err(()) => draw(self, r),
        }
    }

    fn save(&mut self) {
        self.stack.push((self.ctm, self.clip));
    }

    fn restore(&mut self) {
        if let Some((t, c)) = self.stack.pop() {
            self.ctm = t;
            self.clip = c;
        }
    }

    fn concat(&mut self, t: &Transform) {
        self.ctm = self.ctm.then(t);
    }

    fn clip_rect(&mut self, r: Rect) {
        self.clip = clip_with(self.clip, &self.ctm, r);
    }

    fn visible(&self) -> Option<Rect> {
        let inv = self.ctm.invert()?;
        Some(inv.map_rect(&self.clip_rect_f()))
    }

    fn fill_rect(&mut self, r: Rect, color: Color) {
        if !self.ctm.is_axis_aligned() {
            return self.fill_path(&Path::rect(r), color);
        }
        let Some(d) = self.ctm.map_rect(&r).intersect(&self.clip_rect_f()) else { return };
        if color.a == 0 {
            return;
        }
        self.fill_dev_rect(d, color);
    }

    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        if let Some(w) = self.uniform_width(width) {
            if self.thin_line(self.ctm.apply(x0, y0), self.ctm.apply(x1, y1), w, color, true) {
                return;
            }
        }
        let mut p = Path::new();
        p.move_to(x0, y0).line_to(x1, y1);
        self.stroke_path(&p, color, width);
    }

    fn fill_path(&mut self, path: &Path, color: Color) {
        let dev = self.ctm.map_rect(&path.bounds());
        let Some(p) = sk_path(path) else { return };
        let paint = self.paint(color);
        self.draw_in_clip(&dev, |pm, t| pm.fill_path(&p, &paint, sk::FillRule::Winding, t, None));
    }

    fn stroke_path(&mut self, path: &Path, color: Color, width: f32) {
        // Round caps, as every backend (`Canvas::stroke_path`).
        if self.thin_segments(path, color, width, true) {
            return;
        }
        if crate::stroke::polyline_ok(&self.ctm, path, width) {
            return self.stroke_polyline(path, &Fill::Solid(color), width);
        }
        self.stroke_slow(path, color, width, true);
    }

    fn fill_path_with(&mut self, path: &Path, fill: &Fill) {
        let dev = self.ctm.map_rect(&path.bounds());
        let Some(p) = sk_path(path) else { return };
        let Some(paint) = self.paint_fill(fill) else { return };
        self.draw_in_clip(&dev, |pm, t| pm.fill_path(&p, &paint, sk::FillRule::Winding, t, None));
    }

    fn stroke_path_with(&mut self, path: &Path, fill: &Fill, width: f32) {
        if crate::stroke::polyline_ok(&self.ctm, path, width) {
            return self.stroke_polyline(path, fill, width);
        }
        let w = width * self.ctm.sx.abs().max(self.ctm.sy.abs());
        let dev = self.ctm.map_rect(&path.bounds()).inset(-w, -w, -w, -w);
        let Some(p) = sk_path(path) else { return };
        let Some(paint) = self.paint_fill(fill) else { return };
        let stroke = sk::Stroke { width, line_cap: sk::LineCap::Round, ..sk::Stroke::default() };
        self.draw_in_clip(&dev, |pm, t| pm.stroke_path(&p, &paint, &stroke, t, None));
    }

    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color) {
        self.draw_glyphs(run.font, run.size, run.width, &run.glyphs, x, baseline, color);
    }

    fn draw_image(&mut self, image: &Image, dest: Rect) {
        let dev = self.ctm.map_rect(&dest);
        if dev.inset(-1.0, -1.0, -1.0, -1.0).intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        if let Some(pm) = image_pixmap(image, self.swap) {
            self.draw_pixmap(&pm, dest);
        }
    }
}

/// Lays out and renders the whole tree at `w`×`h` device pixels into a new RGBA pixmap
/// (for timing and screenshots). The tree's own size and damage are restored after.
pub fn render_offscreen(ui: &mut Ui, w: u32, h: u32, scale: f32) -> (f64, tiny_skia::Pixmap) {
    let pending = ui.take_damage();
    let size = ui.size;
    let t = Instant::now();
    ui.size = (w as f32 / scale, h as f32 / scale);
    ui.layout();
    let mut pm = tiny_skia::Pixmap::new(w, h).expect("size");
    {
        let mut c = SkiaCanvas::new(pm.as_mut(), Transform::scale(scale, scale), false);
        ui.paint(&mut c, Rect::new(0.0, 0.0, ui.size.0, ui.size.1));
    }
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    ui.size = size;
    ui.layout();
    ui.take_damage();
    for r in pending {
        ui.damage_rect(r);
    }
    (ms, pm)
}

/// Paints one device rectangle (`l, t, r, b`) of a `w`×`h` target, as the window does: a
/// rectangle smaller than the target is painted into `scratch` (its own size, so no clip mask
/// is needed) and copied in. `swap_rb`: the target is BGRA (a Win32 DIB).
#[allow(clippy::too_many_arguments)]
pub fn render_rect(ui: &Ui, target: &mut [u8], w: u32, h: u32, rect: (i32, i32, i32, i32), scale: f32, swap_rb: bool, scratch: &mut Vec<u8>) {
    let (l, t, r, b) = rect;
    let (rw, rh) = ((r - l).max(0) as u32, (b - t).max(0) as u32);
    if rw == 0 || rh == 0 {
        return;
    }
    let region = Rect::new(l as f32 / scale, t as f32 / scale, rw as f32 / scale, rh as f32 / scale);
    if rw == w && rh == h {
        let pm = sk::PixmapMut::from_bytes(target, w, h).expect("target");
        let mut c = SkiaCanvas::new(pm, Transform::scale(scale, scale), swap_rb);
        ui.paint(&mut c, region);
        return;
    }
    scratch.resize((rw * rh * 4) as usize, 0);
    {
        let pm = sk::PixmapMut::from_bytes(scratch, rw, rh).expect("scratch");
        let base = Transform::translate(-l as f32, -t as f32).then(&Transform::scale(scale, scale));
        let mut c = SkiaCanvas::new(pm, base, swap_rb);
        ui.paint(&mut c, region);
    }
    let (stride, row) = (w as usize * 4, rw as usize * 4);
    for y in 0..rh as usize {
        let d = (t as usize + y) * stride + l as usize * 4;
        target[d..d + row].copy_from_slice(&scratch[y * row..][..row]);
    }
}

/// Damage this large (device pixels, all rectangles together) is recorded and rasterised in
/// tiles on the pool; smaller damage (a keystroke, a caret, a hover) is drawn directly, as
/// the recording would cost more than it saves.
pub const PARALLEL_MIN_PX: u64 = 160_000;

/// A target's pixels handed to the tiles: each writes only its own rows and columns.
struct Target(*mut u8, usize);
unsafe impl Send for Target {}
unsafe impl Sync for Target {}

/// Splits a device rectangle into `n` bands of whole rows, the full width of the rectangle.
///
/// Bands, not square tiles: tiny-skia clips a path's edges to the target before rounding
/// them to 1/64 px, and an edge cut by a *vertical* boundary near its end gets a slope error
/// (its remaining rise may be a fraction of a pixel) that moves it by whole pixels along a
/// near-horizontal stretch: a 2-px trace differed by 3/16 of its colour from a direct
/// render. A horizontal cut keeps the rise exact and errs by 1/64 px at most, which is the
/// variance a partial repaint already has.
/// The rows where `n` bands of a device rectangle meet (`n + 1` values from its top to its
/// bottom), evenly spaced, then each moved up or down by less than half a band when it would
/// cut a large rounded rectangle through a corner (`record::exact_cut`): cut through its
/// straight sides the rectangle is drawn band by band, through a corner it must be rasterised
/// whole and copied into every band it crosses, which for a card the size of a panel costs
/// more than the card itself.
fn band_cuts(rect: (i32, i32, i32, i32), n: usize, ops: &[crate::record::Op]) -> Vec<i32> {
    let (_, t, _, b) = rect;
    let n = n.clamp(1, (b - t).max(1) as usize) as i32;
    let mut cuts: Vec<i32> = (0..=n).map(|i| t + (b - t) * i / n).collect();
    if n < 2 {
        return cuts;
    }
    let big: Vec<&crate::record::Op> = ops.iter().filter(|op| op.path && op.bounds.area() >= 65536.0 && matches!(op.cmd, crate::record::Cmd::FillRoundRect(..) | crate::record::Cmd::StrokeRoundRect(..))).collect();
    if big.is_empty() {
        return cuts;
    }
    let ok = |y: i32| big.iter().all(|op| crate::record::exact_cut(op, y as f32));
    let reach = (b - t) / n / 2 - 1;
    for cut in &mut cuts[1..n as usize] {
        let y = *cut;
        if ok(y) {
            continue;
        }
        if let Some(d) = (1..reach.max(1)).find(|d| ok(y - d) || ok(y + d)) {
            *cut = if ok(y - d) { y - d } else { y + d };
        }
    }
    cuts
}

/// Rows a band is drawn with above and below itself, then cut off. A damage rectangle is
/// padded a pixel the same way (`device_rect`): tiny-skia anti-aliases a stroke that
/// touches the target's edge differently.
const APRON: i32 = 2;

thread_local! {
    /// A band's pixels on the thread drawing it (an apron's rows above and below included).
    /// From the process heap, like any `Vec`: tried from the system's pages directly
    /// (`VirtualAlloc`) and from a heap of their own, the same frames were 0.05 to 0.1 ms
    /// slower (the form's full repaint 0.72 -> 0.82 ms, the motion lab at 1366x768 3.65 ->
    /// 3.75), for no memory gained once the heap is trimmed when idle ([`compact_heap`]).
    static BAND_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

/// Frees what a rasterising thread keeps between frames: its band buffer, the stroke rows
/// and font outlines, then compacts the process heap. The pool calls it on a worker idle for
/// [`crate::pool::IDLE_TRIM`]; the window calls it on its own thread when the app has sat
/// still as long ([`trim_caller_thread`]). The shared glyph cache stays.
fn trim_raster_thread() {
    BAND_SCRATCH.with(|s| *s.borrow_mut() = Vec::new());
    OUTLINES.with(|o| o.borrow_mut().clear());
    crate::stroke::trim_thread();
    compact_heap();
}

/// Gives the heap's unused memory back to the system: idle, the cost (well under a
/// millisecond) is nobody's frame. Freed blocks stay committed until the heap is compacted,
/// and the small-block buckets each thread filled during a busy frame stay cached, thread
/// by thread, until the heap is told the process has gone quiet (`HeapOptimizeResources`,
/// what Windows does itself to a suspended app; without it each raster thread that had
/// drawn left about 0.1 MB committed after it exited).
fn compact_heap() {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Memory::{GetProcessHeap, HeapCompact, HeapOptimizeResources, HeapSetInformation};
        // HEAP_OPTIMIZE_RESOURCES_INFORMATION { Version: 1 (the current one), Flags: 0 }.
        let info = [1u32, 0u32];
        HeapSetInformation(std::ptr::null_mut(), HeapOptimizeResources, info.as_ptr() as *const _, std::mem::size_of_val(&info));
        HeapCompact(GetProcessHeap(), 0);
    }
}

/// Frees the calling thread's rasterising buffers (what [`trim_raster_thread`] frees on a
/// worker) and the shared hinting state (made again, in tens of microseconds, by the next
/// glyph not yet in the cache), and compacts the heap: for the window's thread once the app
/// has been still for [`crate::pool::IDLE_TRIM`]. Costs well under a millisecond; the next
/// frame grows the buffers again.
pub fn trim_caller_thread() {
    *HINTING.write().unwrap() = None;
    DAMAGE_SCRATCH.with(|s| *s.borrow_mut() = Vec::new());
    trim_raster_thread();
}

/// Rasterising work a thread must have to be worth waking: a large frame estimated at up
/// to this many milliseconds of it is drawn on the calling thread alone, one up to twice
/// it on two threads, and so on up to the pool's size. A tenth of a millisecond: what it
/// takes a sleeping thread to wake and start drawing (measured: the first of five woken
/// threads draws after 0.07 ms, the last after 0.11). With less than that to do, a thread
/// arrives when the others have nearly finished; with more, it makes the frame quicker,
/// and quicker is the rule: threads cost nothing once the app is still, they exit
/// ([`crate::pool::IDLE_EXIT`]). A motion-lab panel alone at 1080p (0.7 to 2 ms of work)
/// takes every core; only a repaint that is nearly all flat fill stays on one thread.
/// `HYPERPANE_SLICE_MS` overrides it (a huge value: never a thread; 2: the first round-4
/// policy, a thread per 2 ms).
pub const THREAD_SLICE_MS: f32 = 0.1;

static SLICE_OVERRIDE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

/// Sets the per-thread slice ([`THREAD_SLICE_MS`]) for this process, over the constant and
/// `HYPERPANE_SLICE_MS`: a tiny value puts every large frame on every core, a huge one
/// keeps every frame on the calling thread; `None` goes back to the default.
pub fn set_thread_slice_ms(ms: Option<f32>) {
    SLICE_OVERRIDE.store(ms.filter(|v| *v > 0.0).map_or(0, f32::to_bits), std::sync::atomic::Ordering::Relaxed);
}

fn thread_slice_ms() -> f32 {
    let over = SLICE_OVERRIDE.load(std::sync::atomic::Ordering::Relaxed);
    if over != 0 {
        return f32::from_bits(over);
    }
    static S: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *S.get_or_init(|| std::env::var("HYPERPANE_SLICE_MS").ok().and_then(|s| s.parse().ok()).filter(|v: &f32| *v > 0.0).unwrap_or(THREAD_SLICE_MS))
}

/// Threads for a frame repainting `area` device pixels, from the cost per pixel learned so
/// far. None known (the first large frame): every thread, since that frame is the dearest
/// an app draws (it makes its glyphs) and the one the user waits for.
fn threads_for(ui: &Ui, area: u64, max: usize) -> usize {
    let cost = ui.raster_cost.get();
    if cost <= 0.0 {
        return max;
    }
    let est_ms = area as f32 * cost / 1.0e6;
    ((est_ms / thread_slice_ms()).ceil() as usize).clamp(1, max)
}

/// Folds a frame's rasterising thread time over the `area` it repainted into the learned
/// cost per pixel. A dearer frame is believed at once and a cheaper one by half, so the
/// estimate errs towards threads: a thread woken for little costs the frame microseconds,
/// a dear frame left on one thread costs it milliseconds.
fn learn_cost(ui: &Ui, area: u64, raster_ns: f64) {
    if area == 0 {
        return;
    }
    let now = (raster_ns / area as f64) as f32;
    let old = ui.raster_cost.get();
    ui.raster_cost.set(if now >= old { now } else { 0.5 * old + 0.5 * now });
}

/// `HYPERPANE_TRACE` set to anything but `present` (the window's frame-clock trace, which
/// must not pay for a line per frame): a line per banded frame on stderr.
fn frame_trace() -> bool {
    std::env::var("HYPERPANE_TRACE").map_or_else(|e| matches!(e, std::env::VarError::NotUnicode(_)), |v| v != "present")
}

/// What the last banded frame ([`render_rects`] over [`PARALLEL_MIN_PX`]) cost, for the
/// benches: always kept (a few stores a frame), read with [`last_banded_frame`].
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BandedFrame {
    /// Device pixels repainted.
    pub pixels: u64,
    /// Threads the frame was given, the caller included.
    pub threads: usize,
    /// Threads that drew at least one of its jobs (fewer when a worker arrived after the
    /// others had taken every job).
    pub threads_drew: usize,
    /// Recording the paint commands, on the calling thread.
    pub record_ms: f32,
    /// From the recording's end to the last job done.
    pub raster_ms: f32,
    /// When the last thread that drew started its first job, from the recording's end: how
    /// long the frame waited for its threads (workers started afresh arrive late).
    pub last_thread_in_ms: f32,
}

static LAST_BANDED: std::sync::Mutex<BandedFrame> = std::sync::Mutex::new(BandedFrame { pixels: 0, threads: 0, threads_drew: 0, record_ms: 0.0, raster_ms: 0.0, last_thread_in_ms: 0.0 });
static BANDED_FRAMES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
thread_local! {
    /// The banded frame this thread last drew a job of, to count each thread's first job once.
    static DREW_FRAME: Cell<u64> = const { Cell::new(0) };
}

/// The last banded frame's figures (all zero before the first one).
pub fn last_banded_frame() -> BandedFrame {
    *LAST_BANDED.lock().unwrap_or_else(|e| e.into_inner())
}

/// Paints several device rectangles of a `w`×`h` target, each as [`render_rect`] would, but
/// large damage is recorded once per rectangle ([`crate::record`]) and rasterised in bands on
/// as many threads as make it quicker ([`crate::pool`], [`THREAD_SLICE_MS`]): the pixels
/// repainted times the rasterising cost per pixel learned from the large frames before
/// give its work, and every tenth of a millisecond of it is a thread, so all but the
/// flattest frames take every core (the first one too, which has no cost to go by). A frame
/// that cheap is replayed on the calling thread alone, which wakes nobody: a full repaint
/// straight into the target, anything smaller through bands in this thread's band buffer.
/// The pixels are those of a direct repaint: a band makes
/// the same drawing calls into a smaller target (what a partial repaint already is), and a
/// path crossing a band boundary is rasterised whole, once, and copied into the bands,
/// because tiny-skia's anti-aliasing shifts where a cut path's edge lands. Each paint node's
/// rasterising time, summed over bands and threads and divided by the threads (its share of
/// the wall time), is added to its cost for the layer policy.
#[allow(clippy::too_many_arguments)]
pub fn render_rects(ui: &Ui, target: &mut [u8], w: u32, h: u32, rects: &[(i32, i32, i32, i32)], scale: f32, swap_rb: bool, scratch: &mut Vec<u8>) {
    use crate::record::{replay, Recorder, Slot};
    let area: u64 = rects.iter().map(|r| ((r.2 - r.0).max(0) as u64) * ((r.3 - r.1).max(0) as u64)).sum();
    let max_threads = crate::pool::threads();
    if max_threads == 1 || area < PARALLEL_MIN_PX {
        for &r in rects {
            render_rect(ui, target, w, h, r, scale, swap_rb, scratch);
        }
        return;
    }
    // `HYPERPANE_TRACE=1`: one line per frame on stderr with where the time went.
    let trace = frame_trace();
    let t_start = Instant::now();
    // Record each rectangle (the app's paint closures run here, once, as before).
    let mut recordings = Vec::with_capacity(rects.len());
    for &(l, t, r, b) in rects {
        let (rw, rh) = ((r - l).max(0) as u32, (b - t).max(0) as u32);
        if rw == 0 || rh == 0 {
            continue;
        }
        let region = Rect::new(l as f32 / scale, t as f32 / scale, rw as f32 / scale, rh as f32 / scale);
        let mut rec = Recorder::new(Transform::scale(scale, scale), (l, t, r, b), swap_rb);
        ui.paint(&mut rec, region);
        recordings.push((rec.finish(), (l, t, r, b)));
    }
    // How many threads the frame is worth: its pixels times the cost per pixel learned so far.
    let threads = threads_for(ui, area, max_threads);
    let t_recorded = Instant::now();
    // Split each rectangle into bands and find the path commands that cross a band boundary.
    // On one thread the bands are drawn in turn on the caller (the pool runs them inline),
    // the same pixels either way; a rectangle the size of the target is then one band drawn
    // straight into it, with no band buffer and no copy.
    let mut rasters: Vec<Vec<Slot>> = Vec::with_capacity(recordings.len());
    let mut band_jobs: Vec<(usize, (i32, i32, i32, i32))> = Vec::new();
    let mut path_jobs: Vec<(usize, usize, f32)> = Vec::new();
    let recordings: Vec<crate::record::Recording> = recordings
        .into_iter()
        .enumerate()
        .map(|(k, (rec, (l, t, r, b)))| {
        let (rw, rh) = ((r - l) as u32, (b - t) as u32);
        // About six bands per thread, none under 48 rows: enough to balance a dear panel,
        // not so many that replaying the list per band costs more than it saves.
        let n = if threads == 1 && rw == w && rh == h { 1 } else { (rh as usize / 48).clamp(1, threads * 6) };
        let cuts = band_cuts((l, t, r, b), n, &rec.ops);
        let bands: Vec<(i32, i32, i32, i32)> = cuts.windows(2).map(|c| (l, c[0], r, c[1])).collect();
        // The band holding device row y: the last cut at or above it.
        let band_of = |y: f32| cuts[1..n].partition_point(|&c| (c as f32) <= y);
        // A rounded rectangle crossing bands only through its straight sides is exact band
        // by band (`record::exact_cut`); the band edges are the rows where the bands meet.
        let cuts_ok = |op: &crate::record::Op| (band_of(op.bounds.y) + 1..=band_of(op.bounds.bottom())).all(|k| crate::record::exact_cut(op, cuts[k] as f32));
        let mut slots = Vec::with_capacity(rec.ops.len());
        for (i, op) in rec.ops.iter().enumerate() {
            let crossing = op.path && band_of(op.bounds.y) != band_of(op.bounds.bottom()) && !cuts_ok(op);
            slots.push(Slot::new(crossing));
            if crossing {
                // Its cost, to start the dearest first: its pixels, and a stroke of many
                // segments (a curve) costs tiny-skia far more than a shape of a few.
                let els = match &op.cmd {
                    crate::record::Cmd::StrokePath(p, ..) => p.els.len() as f32,
                    crate::record::Cmd::FillPath(p, ..) => p.els.len() as f32 / 4.0,
                    _ => 0.0,
                };
                path_jobs.push((k, i, op.bounds.area() + els * 4000.0));
            }
        }
        rasters.push(slots);
        band_jobs.extend(bands.into_iter().map(|band| (k, band)));
        rec
        })
        .collect();
    // One run: the crossing paths first, the biggest first (a big path is the frame's longest
    // job, so it starts at once), then the bands; a band that reaches a path still being
    // rasterised waits for it, one not started yet it makes itself. Bands are ordered by the
    // biggest whole path they contain, smallest first, so the bands over the frame's longest
    // path come up last, when it is most likely done, and nobody waits for it.
    path_jobs.sort_by(|a, b| b.2.total_cmp(&a.2));
    let n_paths = path_jobs.len();
    let band_jobs = {
        let biggest = |k: usize, band: &(i32, i32, i32, i32)| -> f32 {
            let r = Rect::new(band.0 as f32, band.1 as f32, (band.2 - band.0) as f32, (band.3 - band.1) as f32);
            recordings[k].ops.iter().enumerate().filter(|(i, op)| rasters[k][*i].crossing && op.bounds.intersect(&r).is_some()).map(|(_, op)| op.bounds.area()).fold(0.0, f32::max)
        };
        let mut keyed: Vec<(f32, _)> = band_jobs.into_iter().map(|j| (biggest(j.0, &j.1), j)).collect();
        keyed.sort_by(|a, b| a.0.total_cmp(&b.0));
        keyed.into_iter().map(|(_, j)| j).collect::<Vec<_>>()
    };
    let (n_ops, n_bands) = (recordings.iter().map(|r| r.ops.len()).sum::<usize>(), band_jobs.len());
    let recordings = Arc::new(recordings);
    let rasters = Arc::new(rasters);
    let times: Arc<std::sync::Mutex<Vec<(u64, f32)>>> = Arc::default();
    // Thread time of every job, summed: the frame's rasterising cost on one thread.
    let raster_ns = Arc::new(std::sync::atomic::AtomicU64::new(0));
    // With the trace: each job's (kind, index, start ms, end ms, thread, ms waited).
    type JobTrace = (char, usize, f64, f64, String, f32);
    let jobs_trace: Arc<std::sync::Mutex<Vec<JobTrace>>> = Arc::default();
    let out = Arc::new(Target(target.as_mut_ptr(), target.len()));
    let (jobs, paths) = (Arc::new(band_jobs), Arc::new(path_jobs));
    let (recs, ras, tms, jobs_, paths_, jtr, rns) = (recordings.clone(), rasters.clone(), times.clone(), jobs.clone(), paths.clone(), jobs_trace.clone(), raster_ns.clone());
    // Each thread's first job of this frame: how many drew, and when the last one came in.
    let frame_no = BANDED_FRAMES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
    let arrivals = Arc::new((std::sync::atomic::AtomicUsize::new(0), std::sync::atomic::AtomicU64::new(0)));
    let arr = arrivals.clone();
    crate::pool::on_idle(trim_raster_thread);
    crate::pool::run_on(threads, n_paths + jobs.len(), move |i| {
        let t0 = Instant::now();
        if DREW_FRAME.with(|d| d.replace(frame_no)) != frame_no {
            arr.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            arr.1.fetch_max(t0.saturating_duration_since(t_recorded).as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
        }
        let glyphs0 = glyph_make_ns();
        let mut waited = 0.0f32;
        let (jobs, paths) = (&jobs_, &paths_);
        if i < n_paths {
            let (k, j, _) = paths[i];
            let rec = &recs[k];
            set_text_rendering_local(rec.text);
            let op = &rec.ops[j];
            ras[k][j].get_or_make(op, &rec.glyphs, swap_rb);
            if op.node != 0 {
                tms.lock().unwrap().push((op.node, t0.elapsed().as_secs_f32() * 1000.0));
            }
        } else {
            let (k, (l, t, r, b)) = jobs[i - n_paths];
            let rec = &recs[k];
            set_text_rendering_local(rec.text);
            let (at, ab) = ((t - APRON).max(0), (b + APRON).min(h as i32));
            let (aw, ah) = ((r - l) as u32, (ab - at) as u32);
            let (tw, th) = ((r - l) as u32, (b - t) as u32);
            let mut node_ms = Vec::new();
            if l == 0 && at == 0 && aw == w && ah == h {
                // The whole target in one band (one thread, a full repaint): drawn in place.
                // No other job touches the target then: the rectangles are disjoint and this
                // one covers it.
                let pixels = unsafe { std::slice::from_raw_parts_mut(out.0, out.1) };
                let pm = sk::PixmapMut::from_bytes(pixels, w, h).expect("target");
                let mut c = SkiaCanvas::new(pm, Transform::scale(scale, scale), swap_rb);
                replay(rec, &ras[k], swap_rb, &mut c, Rect::new(0.0, 0.0, w as f32, h as f32), &mut node_ms, &mut waited);
            } else {
            BAND_SCRATCH.with(|s| {
                let mut s = s.borrow_mut();
                s.clear();
                s.resize((aw * ah * 4) as usize, 0);
                {
                    let pm = sk::PixmapMut::from_bytes(&mut s, aw, ah).expect("band");
                    let base = Transform::translate(-l as f32, -at as f32).then(&Transform::scale(scale, scale));
                    let mut c = SkiaCanvas::new(pm, base, swap_rb);
                    replay(rec, &ras[k], swap_rb, &mut c, Rect::new(l as f32, at as f32, aw as f32, ah as f32), &mut node_ms, &mut waited);
                }
                let (stride, row) = (w as usize * 4, tw as usize * 4);
                let oy = (t - at) as usize;
                for y in 0..th as usize {
                    let d = (t as usize + y) * stride + l as usize * 4;
                    debug_assert!(d + row <= out.1);
                    // Bands are disjoint: no other thread writes these bytes.
                    unsafe { std::ptr::copy_nonoverlapping(s.as_ptr().add((oy + y) * row), out.0.add(d), row) };
                }
            });
            }
            if !node_ms.is_empty() {
                tms.lock().unwrap().extend(node_ms);
            }
        }
        rns.fetch_add((t0.elapsed().as_nanos() as u64).saturating_sub(glyph_make_ns() - glyphs0), std::sync::atomic::Ordering::Relaxed);
        if trace {
            let ms = |t: Instant| (t - t_recorded).as_secs_f64() * 1000.0;
            let name = std::thread::current().name().map(|n| n.trim_start_matches("hyperpane-raster-").to_string()).unwrap_or_else(|| "?".into());
            jtr.lock().unwrap().push((if i < n_paths { 'P' } else { 'B' }, i, ms(t0), ms(Instant::now()), name, waited));
        }
    });
    // A node's rasterising time ran on `threads` cores at once, so its share of the frame's
    // wall time (what the budget is about, and what a GPU layer would save) is the sum over
    // the cores divided by the cores; its recording time, on this thread, counts whole.
    for (id, ms) in times.lock().unwrap().drain(..) {
        ui.add_paint_ms(id as usize, ms / threads as f32);
    }
    // The time waited for whole paths is thread time too, but not work: a wider frame
    // would wait as much. Close enough for sizing; the trace shows the waiting apart.
    learn_cost(ui, area, raster_ns.load(std::sync::atomic::Ordering::Relaxed) as f64);
    {
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f32() * 1000.0;
        *LAST_BANDED.lock().unwrap_or_else(|e| e.into_inner()) = BandedFrame {
            pixels: area,
            threads,
            threads_drew: arrivals.0.load(std::sync::atomic::Ordering::Relaxed),
            record_ms: ms(t_start, t_recorded),
            raster_ms: ms(t_recorded, Instant::now()),
            last_thread_in_ms: arrivals.1.load(std::sync::atomic::Ordering::Relaxed) as f32 / 1.0e6,
        };
    }
    if trace {
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
        eprintln!("render_rects: {area} px, {n_ops} ops, {n_paths} whole paths, {n_bands} bands on {threads} of {max_threads} threads (cost {:.1} ns/px): record {:.2} ms, raster {:.2} ms", ui.raster_cost.get(), ms(t_start, t_recorded), ms(t_recorded, Instant::now()));
        // `HYPERPANE_TRACE=jobs`: every job, longest first, and what each thread did.
        if std::env::var("HYPERPANE_TRACE").is_ok_and(|v| v == "jobs") {
            let mut j = jobs_trace.lock().unwrap();
            j.sort_by(|a, b| (b.3 - b.2).total_cmp(&(a.3 - a.2)));
            let paths_ms: f64 = j.iter().filter(|x| x.0 == 'P').map(|x| x.3 - x.2).sum();
            let bands_ms: f64 = j.iter().filter(|x| x.0 == 'B').map(|x| x.3 - x.2).sum();
            let waited: f32 = j.iter().map(|x| x.5).sum();
            eprintln!("  paths {paths_ms:.2} ms, bands {bands_ms:.2} ms of thread time, {waited:.2} ms of it waiting for whole paths");
            for x in j.iter().take(12) {
                let what = if x.0 == 'P' { let (k, i, _) = paths[x.1]; crate::record::cmd_name(&recordings[k].ops[i].cmd) } else { format!("band {:?}", jobs[x.1 - n_paths].1) };
                eprintln!("  {} {:>5.2} ms  {:>5.2}..{:>5.2}  thread {}  waited {:.2}  {what}", x.0, x.3 - x.2, x.2, x.3, x.4, x.5);
            }
        }
    }
}


/// Lays the tree out, takes its damage, merges it and repaints only that into `pm`, exactly as
/// the window does (for headless benchmarks and tests). Returns (rectangles, pixels).
pub fn repaint_damage(ui: &mut Ui, pm: &mut sk::Pixmap, scale: f32) -> (usize, u64) {
    let r = repaint_damage_inner(ui, pm, scale);
    ui.end_frame();
    r
}

thread_local! {
    /// [`repaint_damage`]'s partial-repaint scratch (the window keeps its own), freed by
    /// [`trim_caller_thread`].
    static DAMAGE_SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

fn repaint_damage_inner(ui: &mut Ui, pm: &mut sk::Pixmap, scale: f32) -> (usize, u64) {
    let t0 = Instant::now();
    ui.layout();
    let damage = crate::damage::merge(ui.take_damage(), crate::damage::MAX_RECTS);
    let (w, h) = (pm.width(), pm.height());
    let rects: Vec<(i32, i32, i32, i32)> = damage.iter().map(|r| device_rect(r, scale, w as i32, h as i32)).collect();
    let px = rects.iter().map(|dev| ((dev.2 - dev.0).max(0) * (dev.3 - dev.1).max(0)) as u64).sum();
    let t1 = Instant::now();
    DAMAGE_SCRATCH.with(|s| render_rects(ui, pm.data_mut(), w, h, &rects, scale, false, &mut s.borrow_mut()));
    if frame_trace() {
        let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1000.0;
        eprintln!("repaint_damage: layout+merge {:.2} ms, render {:.2} ms, {} rects", ms(t0, t1), ms(t1, Instant::now()), rects.len());
    }
    (damage.len(), px)
}

/// A logical rectangle as whole device pixels, one pixel larger on each side (anti-aliased
/// edges), clamped to the target.
pub fn device_rect(r: &Rect, scale: f32, w: i32, h: i32) -> (i32, i32, i32, i32) {
    (((r.x * scale).floor() as i32 - 1).max(0), ((r.y * scale).floor() as i32 - 1).max(0), ((r.right() * scale).ceil() as i32 + 1).min(w), ((r.bottom() * scale).ceil() as i32 + 1).min(h))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn canvas_pixmap(w: u32, h: u32) -> sk::Pixmap {
        let mut pm = sk::Pixmap::new(w, h).unwrap();
        pm.fill(sk::Color::from_rgba8(20, 30, 40, 255));
        pm
    }

    /// What an outside GPU backend stores with an image stays beside the CPU's copy: the
    /// image kept once still draws after it, and the stored value is still there.
    #[test]
    fn a_gpu_slot_keeps_the_cpu_copy_of_an_image_kept_once() {
        let (w, h) = (8u32, 8u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| [(i * 9 % 256) as u8, 40, 200, 255]).collect();
        let once = Image::premultiplied(w, h, rgba.clone());
        let draw = |img: &Image| {
            let mut pm = canvas_pixmap(16, 16);
            let mut c = SkiaCanvas::new(pm.as_mut(), Transform::scale(1.0, 1.0), false);
            c.draw_image(img, Rect::new(2.0, 2.0, w as f32, h as f32));
            pm
        };
        let before = draw(&once);
        once.with_gpu_slot(|g| *g = Some(Box::new(42u32)));
        assert_eq!(draw(&once).data(), before.data());
        assert_eq!(&once.straight_rgba()[..], &rgba[..]);
        assert_eq!(once.with_gpu_slot(|g| g.as_ref().and_then(|b| b.downcast_ref::<u32>()).copied()), Some(42));
        // An image with nothing cached yet gets its slot too.
        let plain = Image::new(w, h, rgba);
        assert!(plain.with_gpu_slot(|g| g.is_none()));
    }

    /// An image kept once draws the same pixels as one kept twice, in either channel order,
    /// gives its straight pixels back exactly where opaque, and holds no straight copy.
    #[test]
    fn an_image_kept_premultiplied_draws_the_same_pixels() {
        let (w, h) = (37u32, 23u32);
        let rgba: Vec<u8> = (0..w * h).flat_map(|i| {
            let a = if i % 5 == 0 { 255 } else { (i * 7 % 256) as u8 };
            [(i * 3 % 256) as u8, (i * 11 % 256) as u8, (i * 17 % 256) as u8, a]
        }).collect();
        let twice = Image::new(w, h, rgba.clone());
        let once = Image::premultiplied(w, h, rgba.clone());
        assert!(once.rgba.is_empty());
        for swap in [true, false, true] {
            let draw = |img: &Image| {
                let mut pm = canvas_pixmap(80, 60);
                let mut c = SkiaCanvas::new(pm.as_mut(), Transform::scale(1.5, 1.5), swap);
                c.draw_image(img, Rect::new(3.0, 2.0, w as f32, h as f32));
                pm
            };
            assert_eq!(draw(&twice).data(), draw(&once).data(), "swap {swap}");
        }
        let back = once.straight_rgba();
        for (p, q) in rgba.as_chunks::<4>().0.iter().zip(back.as_chunks::<4>().0) {
            if p[3] == 255 {
                assert_eq!(p, q);
            } else {
                assert_eq!(p[3], q[3]);
            }
        }
    }

    fn max_diff(a: &sk::Pixmap, b: &sk::Pixmap) -> (u8, usize) {
        let mut worst = 0u8;
        let mut over2 = 0;
        for (x, y) in a.data().iter().zip(b.data()) {
            let d = x.abs_diff(*y);
            worst = worst.max(d);
            if d > 2 {
                over2 += 1;
            }
        }
        (worst, over2)
    }

    #[test]
    fn glyph_bitmaps_are_shared_with_other_backends() {
        // The accessor hands out the same cached bitmap `draw_text` blits, with its
        // placement and coverage: a GPU atlas built from it draws the CPU's pixels.
        let f = crate::text::tests::sans();
        let run = crate::text::shape(f, 14.0, "Hg");
        let g = run.glyphs[0];
        let before = glyph_cache_len();
        let bm = glyph_bitmap(g.font, g.id, 14.0, 0, false);
        assert!(bm.width() > 0 && bm.height() > 0 && !bm.is_lcd());
        assert_eq!(bm.coverage().len(), (bm.width() * bm.height()) as usize);
        assert!(bm.coverage().contains(&255), "a 14 px H has solid pixels");
        assert!(bm.top() < 0 && bm.top() + bm.height() >= 0, "the H stands on the baseline: top {} height {}", bm.top(), bm.height());
        assert!(glyph_cache_len() > before);
        assert!(Arc::ptr_eq(&bm, &glyph_bitmap(g.font, g.id, 14.0, 0, false)), "the same handle every time");
        assert!(std::ptr::eq(bm.coverage().as_ptr(), glyph(g.font, g.id, 14.0, 0, false).coverage().as_ptr()), "the cache's bytes, not a copy");
        // Out-of-range sub-pixel offsets clamp rather than make a new key.
        assert!(std::ptr::eq(glyph_bitmap(g.font, g.id, 14.0, 9, false).coverage().as_ptr(), glyph(g.font, g.id, 14.0, 3, false).coverage().as_ptr()));
    }

    #[test]
    fn solid_rects_match_tiny_skia_on_fractional_edges_and_alpha() {
        for (r, c) in [(Rect::new(3.3, 2.7, 10.4, 7.9), Color::hex(0x35D0F5)), (Rect::new(5.0, 5.0, 12.0, 9.0), Color::hex(0xFF7A90)), (Rect::new(2.5, 2.5, 0.5, 20.0), Color::WHITE), (Rect::new(1.2, 1.2, 30.0, 0.6), Color::hex(0x101010).alpha(90)), (Rect::new(-4.0, -3.0, 9.0, 8.5), Color::hex(0x3DDC84).alpha(170))] {
            let mut fast = canvas_pixmap(40, 30);
            {
                let mut c2 = SkiaCanvas::new(fast.as_mut(), Transform::IDENTITY, true);
                c2.fill_rect(r, c);
            }
            let mut slow = canvas_pixmap(40, 30);
            {
                let mut paint = sk::Paint::default();
                paint.set_color_rgba8(c.b, c.g, c.r, c.a);
                paint.anti_alias = true;
                let d = r.intersect(&Rect::new(0.0, 0.0, 40.0, 30.0)).unwrap();
                slow.fill_rect(sk::Rect::from_xywh(d.x, d.y, d.w, d.h).unwrap(), &paint, sk::Transform::identity(), None);
            }
            let (worst, over2) = max_diff(&fast, &slow);
            assert!(worst <= 3 && over2 == 0, "{r:?} {c:?}: worst {worst}, {over2} channels over 2");
        }
    }

    #[test]
    fn a_thin_axis_aligned_line_is_its_rectangle_between_the_caps() {
        // Butt caps: exactly the rectangle. Round caps: the same away from the ends, and
        // the ends reach half a width further.
        let mut line = canvas_pixmap(40, 30);
        {
            let mut c = SkiaCanvas::new(line.as_mut(), Transform::IDENTITY, false);
            c.thin_line((4.3, 10.6), (30.1, 10.6), 1.4, Color::hex(0xF5D547).alpha(200), false);
            c.thin_line((20.5, 3.2), (20.5, 25.9), 2.0, Color::hex(0x7AA2FF), false);
        }
        let mut rect = canvas_pixmap(40, 30);
        {
            let mut c = SkiaCanvas::new(rect.as_mut(), Transform::IDENTITY, false);
            c.fill_rect(Rect::new(4.3, 10.6 - 0.7, 30.1 - 4.3, 1.4), Color::hex(0xF5D547).alpha(200));
            c.fill_rect(Rect::new(19.5, 3.2, 2.0, 25.9 - 3.2), Color::hex(0x7AA2FF));
        }
        let (worst, over2) = max_diff(&line, &rect);
        assert!(worst <= 3 && over2 == 0, "worst {worst}, {over2} over 2");
        let mut round = canvas_pixmap(40, 30);
        {
            let mut c = SkiaCanvas::new(round.as_mut(), Transform::IDENTITY, false);
            c.line(10.0, 15.5, 30.0, 15.5, Color::WHITE, 2.0);
        }
        let px = |pm: &sk::Pixmap, x: usize, y: usize| pm.data()[(y * 40 + x) * 4];
        assert_eq!(px(&round, 20, 15), 255, "full inside");
        assert!(px(&round, 9, 15) > 100 && px(&round, 30, 15) > 100, "round caps reach a pixel past each end");
        assert_eq!(px(&round, 7, 15), 20, "and no further");
    }

    /// `rows` of the `w`-wide picture `draw` makes, drawn on their own (a band's target).
    fn rows_of(w: u32, rows: std::ops::Range<u32>, draw: &dyn Fn(&mut SkiaCanvas)) -> Vec<u8> {
        let mut pm = sk::Pixmap::new(w, rows.end - rows.start).unwrap();
        pm.fill(sk::Color::from_rgba8(20, 30, 40, 255));
        {
            let mut cv = SkiaCanvas::new(pm.as_mut(), Transform::translate(0.0, -(rows.start as f32)), false);
            draw(&mut cv);
        }
        pm.data().to_vec()
    }

    #[test]
    fn a_round_rect_cut_through_its_straight_sides_is_the_same_in_a_band() {
        // Fractional edges, a 1.5 px border: the straight sides are exact under a horizontal
        // cut (tiny-skia only shifts a cut *sloped* edge), so bands may draw it clipped.
        let r = Rect::new(10.3, 7.6, 120.2, 90.7);
        let draw = |cv: &mut SkiaCanvas| {
            cv.fill_round_rect(r, 8.0, Color::hex(0x3366AA));
            cv.stroke_round_rect(r, 8.0, Color::hex(0xFFFFFF).alpha(200), 1.5);
        };
        let (w, h) = (140u32, 110u32);
        let whole = rows_of(w, 0..h, &draw);
        let band = rows_of(w, 30..70, &draw);
        assert_eq!(&whole[(30 * w * 4) as usize..(70 * w * 4) as usize], &band[..], "rows 30..70 drawn on their own differ from the whole picture");
        let op = |cmd| crate::record::Op { bounds: r, cmd, ctm: Transform::IDENTITY, clip: (0, 0, w as i32, h as i32), node: 0, path: true };
        let fill = op(crate::record::Cmd::FillRoundRect(r, 8.0, Color::hex(0x3366AA)));
        let stroke = op(crate::record::Cmd::StrokeRoundRect(r, 8.0, Color::WHITE, 1.5));
        assert!(crate::record::exact_cut(&fill, 30.0) && crate::record::exact_cut(&stroke, 30.0));
        assert!(!crate::record::exact_cut(&fill, 10.0), "a cut through the top corners is not exact");
        assert!(!crate::record::exact_cut(&stroke, 97.0), "nor through the bottom ones, the border's reach included");
        // Band cuts move off the corners: with 10 bands of 30 rows over a 300-px card with
        // 20-px corners, the cuts at 30 and 270 are fine, but a card from row 15 puts them
        // in the corner zones (15..36 and 294..315), and they move to the straight sides.
        let card = Rect::new(0.0, 15.0, 300.0, 300.0);
        let big = crate::record::Op { bounds: card, ..op(crate::record::Cmd::FillRoundRect(card, 20.0, Color::WHITE)) };
        let cuts = band_cuts((0, 0, 300, 330), 11, &[big]);
        assert_eq!(cuts.len(), 12);
        assert!(cuts.windows(2).all(|c| c[1] > c[0]));
        assert!(cuts[1..11].iter().all(|&y| y <= 14 || (36..=294).contains(&y) || y >= 316), "cuts {cuts:?} still cross the corners");
    }

    /// The polyline path against tiny-skia's stroker on a few shapes (a vertical line
    /// ending on a pixel edge, one ending mid-pixel, a bend, a zigzag with sharp joins, a
    /// 40-segment circle whose caps meet, a gradient): the same ink within 1 %, no pixel more
    /// than 40 levels apart (tiny-skia's 4x4 supersampling against exact x and 16 steps in
    /// y), and nothing drawn where tiny-skia draws nothing.
    #[test]
    fn polylines_cover_what_tiny_skia_strokes() {
        let line = |pts: &[(f32, f32)]| { let mut p = Path::new(); for (i, &(x, y)) in pts.iter().enumerate() { if i == 0 { p.move_to(x, y); } else { p.line_to(x, y); } } p };
        let circle: Vec<(f32, f32)> = (0..=40).map(|i| { let a = i as f32 / 40.0 * std::f32::consts::TAU; (20.0 + 12.0 * a.cos(), 18.0 + 12.0 * a.sin()) }).collect();
        let solid = Fill::Solid(Color::hex(0xFFFFFF));
        let grad = Fill::Linear { from: (0.0, 0.0), to: (40.0, 36.0), stops: vec![(0.0, Color::hex(0xFF4040)), (1.0, Color::hex(0x4040FF).alpha(128))] };
        let shapes: Vec<(&str, Path, f32, &Fill)> = vec![
            ("vertical", line(&[(10.0, 30.0), (10.0, 20.0), (10.0, 10.0)]), 2.0, &solid),
            ("vertical half", line(&[(10.5, 30.0), (10.5, 20.0), (10.5, 10.0)]), 2.0, &solid),
            ("bend", line(&[(3.0, 4.0), (20.0, 20.0), (30.0, 8.0)]), 2.0, &solid),
            ("zigzag", line(&[(2.0, 20.0), (8.0, 5.0), (14.0, 25.0), (20.0, 5.0), (26.0, 25.0)]), 1.75, &solid),
            ("circle", line(&circle), 3.0, &solid),
            ("gradient", line(&[(3.0, 30.0), (12.0, 6.0), (24.0, 28.0), (36.0, 4.0)]), 2.5, &grad),
        ];
        for (name, p, w, fill) in shapes {
            assert!(crate::stroke::polyline_ok(&Transform::IDENTITY, &p, w), "{name} takes the polyline path");
            let mut fast = sk::Pixmap::new(40, 36).unwrap();
            {
                let mut cv = SkiaCanvas::new(fast.as_mut(), Transform::IDENTITY, false);
                cv.stroke_polyline(&p, fill, w);
            }
            let mut slow = sk::Pixmap::new(40, 36).unwrap();
            {
                let mut cv = SkiaCanvas::new(slow.as_mut(), Transform::IDENTITY, false);
                match fill {
                    Fill::Solid(c) => cv.stroke_slow(&p, *c, w, true),
                    _ => {
                        let Some(sp) = sk_path(&p) else { panic!() };
                        let paint = cv.paint_fill(fill).unwrap();
                        let stroke = sk::Stroke { width: w, line_cap: sk::LineCap::Round, ..sk::Stroke::default() };
                        cv.pix.stroke_path(&sp, &paint, &stroke, sk::Transform::identity(), None);
                    }
                }
            }
            let ink = |pm: &sk::Pixmap| pm.data().as_chunks::<4>().0.iter().map(|p| p[3] as f64).sum::<f64>();
            let (a, b) = (ink(&fast), ink(&slow));
            assert!((a - b).abs() / b < 0.01, "{name}: ink {a} vs tiny-skia {b}");
            for (i, (f, s)) in fast.data().as_chunks::<4>().0.iter().zip(slow.data().as_chunks::<4>().0).enumerate() {
                let d = (0..4).map(|k| f[k].abs_diff(s[k])).max().unwrap();
                assert!(d <= 40, "{name}: pixel ({}, {}) differs by {d}: {f:?} vs tiny-skia {s:?}", i % 40, i / 40);
                assert!(!(s[3] == 0 && f[3] > 40), "{name}: pixel ({}, {}) drawn where tiny-skia drew nothing", i % 40, i / 40);
            }
        }
    }

    #[test]
    fn thin_diagonal_segments_cover_what_tiny_skia_strokes() {
        // The same segments stroked by tiny-skia and by the fast path: the same ink overall
        // (within 5 %), and no pixel far from the line touched.
        let mut p = Path::new();
        p.move_to(3.0, 4.0).line_to(30.0, 20.0).move_to(35.0, 2.0).line_to(10.0, 27.0).move_to(5.0, 25.0).line_to(5.0, 10.0);
        let c = Color::hex(0xFFFFFF).alpha(170);
        let mut fast = sk::Pixmap::new(40, 30).unwrap();
        {
            let mut cv = SkiaCanvas::new(fast.as_mut(), Transform::IDENTITY, false);
            cv.stroke_path(&p, c, 1.4);
        }
        let mut slow = sk::Pixmap::new(40, 30).unwrap();
        {
            let mut cv = SkiaCanvas::new(slow.as_mut(), Transform::IDENTITY, false);
            cv.stroke_slow(&p, c, 1.4, true);
        }
        let ink = |pm: &sk::Pixmap| pm.data().as_chunks::<4>().0.iter().map(|p| p[3] as u64).sum::<u64>() as f64;
        let (a, b) = (ink(&fast), ink(&slow));
        assert!((a - b).abs() / b < 0.05, "ink fast {a} vs tiny-skia {b}");
        for (i, (f, s)) in fast.data().as_chunks::<4>().0.iter().zip(slow.data().as_chunks::<4>().0).enumerate() {
            assert!(!(s[3] == 0 && f[3] > 40), "pixel {i}: fast path drew {} where tiny-skia drew nothing", f[3]);
        }
    }
}
