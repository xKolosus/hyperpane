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
use std::rc::Rc;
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

/// How text is rasterised on this thread.
pub fn text_rendering() -> TextRendering {
    RENDERING.with(|c| c.get())
}

pub struct GlyphBitmap {
    left: i32,
    top: i32,
    w: i32,
    h: i32,
    /// Coverage per pixel, or per pixel and channel (red, green, blue) when `lcd`.
    cov: Vec<u8>,
    lcd: bool,
}

type GlyphKey = (Font, u16, u32, u8);

thread_local! {
    static GLYPHS: RefCell<HashMap<GlyphKey, Rc<GlyphBitmap>>> = RefCell::new(HashMap::new());
    /// skrifa's outlines per font, and hinting instances per (font, size, LCD).
    static OUTLINES: RefCell<HashMap<Font, skrifa::OutlineGlyphCollection<'static>>> = RefCell::new(HashMap::new());
    static HINTERS: RefCell<HashMap<(Font, u32, bool), Option<skrifa::outline::HintingInstance>>> = RefCell::new(HashMap::new());
}

/// Drop every cached glyph bitmap (after a DPI or text-rendering change).
pub fn clear_glyph_cache() {
    GLYPHS.with(|g| g.borrow_mut().clear());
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
    use skrifa::outline::{DrawSettings, HintingInstance, SmoothMode, Target};
    use skrifa::prelude::{LocationRef, Size};
    use skrifa::MetadataProvider;
    OUTLINES.with(|o| {
        let mut o = o.borrow_mut();
        if !o.contains_key(&font) {
            let r = skrifa::FontRef::from_index(font.bytes(), font.index()).ok()?;
            o.insert(font, r.outline_glyphs());
        }
        let outlines = o.get(&font)?;
        let glyph = outlines.get(skrifa::GlyphId::new(id as u32))?;
        HINTERS.with(|h| {
            let mut h = h.borrow_mut();
            let key = (font, (px * 64.0).round() as u32, lcd);
            let hinter = h.entry(key).or_insert_with(|| {
                let mode = if lcd { SmoothMode::Lcd } else { SmoothMode::Light };
                let target = Target::Smooth { mode, symmetric_rendering: true, preserve_linear_metrics: true };
                // skrifa's automatic hinter: a third of the cost of running the font's own
                // TrueType instructions (2 vs 7 ms on a cold first frame of the order form),
                // the same look, and it also hints fonts that carry no instructions.
                let options = skrifa::outline::HintingOptions { engine: skrifa::outline::Engine::Auto(None), target };
                HintingInstance::new(outlines, Size::new(px), LocationRef::default(), options).ok()
            });
            let hinter = hinter.as_ref()?;
            let mut pb = sk::PathBuilder::new();
            glyph.draw(DrawSettings::hinted(hinter, false), &mut HintedPen { pb: &mut pb, sx, ox, oy }).ok()?;
            pb.finish()
        })
    })
}

pub fn glyph_cache_len() -> usize {
    GLYPHS.with(|g| g.borrow().len())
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

fn rasterize(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> GlyphBitmap {
    let empty = GlyphBitmap { left: 0, top: 0, w: 0, h: 0, cov: Vec::new(), lcd: false };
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
        let cov = pm.data().chunks_exact(4).map(|p| lift(p[3] as u32)).collect();
        return GlyphBitmap { left, top, w, h, cov, lcd: false };
    }
    // FreeType's default LCD filter (0x08 0x4D 0x56 0x4D 0x08), over each row's samples.
    const F: [u32; 5] = [8, 77, 86, 77, 8];
    let n = (w * sx) as usize;
    let mut cov = Vec::with_capacity((w * h * 3) as usize);
    let mut row = vec![0u32; n];
    for y in 0..h as usize {
        for (i, p) in pm.data()[y * n * 4..(y + 1) * n * 4].chunks_exact(4).enumerate() {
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
    GlyphBitmap { left, top, w, h, cov, lcd: true }
}

fn glyph(font: Font, id: u16, px: f32, sub: u8, lcd: bool) -> Rc<GlyphBitmap> {
    let key = (font, id, (px * 64.0).round() as u32, sub | (lcd as u8) << 7);
    GLYPHS.with(|g| g.borrow_mut().entry(key).or_insert_with(|| Rc::new(rasterize(font, id, px, sub, lcd))).clone())
}

/// Cached pictures ([`Canvas::draw_cached`]): per (scope, key), what it was drawn for and
/// the pixels. The scope is the paint node's id ([`Canvas::cache_scope`]), so two nodes
/// using the same key never draw each other's picture.
type LayerMeta = (u32, u32, i32, i32, u32, bool);
thread_local! {
    static LAYERS: RefCell<HashMap<(u64, u64), (LayerMeta, sk::Pixmap)>> = RefCell::new(HashMap::new());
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
    pub cpu: Option<(bool, sk::Pixmap)>,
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
type Clip = (i32, i32, i32, i32);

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
        let c = self.clip;
        Rect::new(c.0 as f32, c.1 as f32, (c.2 - c.0) as f32, (c.3 - c.1) as f32)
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

/// Strokes this wide or narrower (device pixels) are drawn by [`SkiaCanvas::thin_line`].
const THIN_LINE_MAX: f32 = 2.0;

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
        let cols: Vec<(i32, u32)> = if one_col {
            vec![(left, (r - l) as u32)]
        } else {
            let mut v = Vec::with_capacity(2);
            if l & 0xFF != 0 {
                v.push((left, (256 - (l & 0xFF)) as u32));
            }
            if r & 0xFF != 0 {
                v.push((right, (r & 0xFF) as u32));
            }
            v
        };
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
                    for px in span.chunks_exact_mut(4) {
                        blend(px, &s, va);
                    }
                }
            }
            for &(x, h) in &cols {
                if x >= cx0 && x < cx1 {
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
        let Some(w) = self.uniform_width(width) else { return false };
        if w > THIN_LINE_MAX || path.els.len() % 2 != 0 {
            return false;
        }
        let ok = path.els.chunks_exact(2).all(|p| matches!(p, [PathEl::Move(..), PathEl::Line(..)]));
        if !ok {
            return false;
        }
        for p in path.els.chunks_exact(2) {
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
    fn blit_pixmap(&mut self, src: &sk::Pixmap, ox: i32, oy: i32) {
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
    fn as_dyn(&mut self) -> &mut dyn Canvas {
        self
    }

    fn cache_scope(&mut self, scope: u64) {
        self.scope = scope;
    }

    fn draw_cached(&mut self, key: u64, r: Rect, draw: &dyn Fn(&mut dyn Canvas, Rect)) {
        let key = (self.scope, key);
        let t = self.ctm;
        // Rotated or skewed: no cache, draw it.
        if !t.is_axis_aligned() || t.sx <= 0.0 || t.sy <= 0.0 {
            return draw(self, r);
        }
        let dev = t.map_rect(&r);
        if dev.intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        let (x0, y0) = (dev.x.floor() as i32, dev.y.floor() as i32);
        let (w, h) = (((dev.right().ceil() as i32) - x0).max(1) as u32, ((dev.bottom().ceil() as i32) - y0).max(1) as u32);
        // What the pixels depend on: size, the fractional position, scale, channel order.
        let meta: LayerMeta = (w, h, ((dev.x - x0 as f32) * 64.0) as i32, ((dev.y - y0 as f32) * 64.0) as i32, t.sx.to_bits(), self.swap);
        let fresh = LAYERS.with(|l| l.borrow().get(&key).is_some_and(|e| e.0 == meta));
        if !fresh {
            let Some(mut pm) = sk::Pixmap::new(w, h) else { return draw(self, r) };
            {
                let base = Transform { tx: t.tx - x0 as f32, ty: t.ty - y0 as f32, ..t };
                let mut c = SkiaCanvas::new(pm.as_mut(), base, self.swap);
                c.lcd_ok = false;
                c.scope = self.scope;
                draw(&mut c, r);
            }
            LAYERS.with(|l| l.borrow_mut().insert(key, (meta, pm)));
        }
        LAYERS.with(|l| {
            let l = l.borrow();
            let pm = &l.get(&key).unwrap().1;
            self.blit_pixmap(pm, x0, y0);
        });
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
        let d = self.ctm.map_rect(&r);
        let c = self.clip;
        let n = (c.0.max(d.x.round() as i32), c.1.max(d.y.round() as i32), c.2.min(d.right().round() as i32), c.3.min(d.bottom().round() as i32));
        self.clip = (n.0, n.1, n.2.max(n.0), n.3.max(n.1));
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
        self.stroke_slow(path, color, width, true);
    }

    fn fill_path_with(&mut self, path: &Path, fill: &Fill) {
        let dev = self.ctm.map_rect(&path.bounds());
        let Some(p) = sk_path(path) else { return };
        let Some(paint) = self.paint_fill(fill) else { return };
        self.draw_in_clip(&dev, |pm, t| pm.fill_path(&p, &paint, sk::FillRule::Winding, t, None));
    }

    fn stroke_path_with(&mut self, path: &Path, fill: &Fill, width: f32) {
        let w = width * self.ctm.sx.abs().max(self.ctm.sy.abs());
        let dev = self.ctm.map_rect(&path.bounds()).inset(-w, -w, -w, -w);
        let Some(p) = sk_path(path) else { return };
        let Some(paint) = self.paint_fill(fill) else { return };
        let stroke = sk::Stroke { width, line_cap: sk::LineCap::Round, ..sk::Stroke::default() };
        self.draw_in_clip(&dev, |pm, t| pm.stroke_path(&p, &paint, &stroke, t, None));
    }

    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color) {
        if run.glyphs.is_empty() {
            return;
        }
        let t = self.ctm;
        let line = run.font.line_height_exact(run.size);
        let bounds = t.map_rect(&Rect::new(x - 2.0, baseline - line, run.width + 4.0, line * 1.5));
        if bounds.intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        if !t.is_axis_aligned() || (t.sx - t.sy).abs() > 1e-4 || t.sx <= 0.0 {
            // Rotated or stretched text: fill the outlines as paths.
            let mut path = Path::new();
            for g in &run.glyphs {
                let face = g.font.ttf();
                let s = run.size / face.units_per_em() as f32;
                let mut o = PathOutline { path: &mut path, s, ox: x + g.pen + g.dx, oy: baseline + g.dy };
                face.outline_glyph(GlyphId(g.id), &mut o);
            }
            return self.fill_path(&path, color);
        }
        let px = run.size * t.sx;
        let by = (t.ty + baseline * t.sy).round() as i32;
        for g in &run.glyphs {
            let fx = t.tx + (x + g.pen + g.dx) * t.sx;
            let ix = fx.floor();
            let sub = (((fx - ix) * SUBPX) as u8).min(SUBPX as u8 - 1);
            let bm = glyph(g.font, g.id, px, sub, self.lcd_ok);
            let gy = by + (g.dy * t.sy).round() as i32;
            self.blit(&bm, ix as i32 + bm.left, gy + bm.top, color);
        }
    }

    fn draw_image(&mut self, image: &Image, dest: Rect) {
        if image.width == 0 || image.height == 0 {
            return;
        }
        let dev = self.ctm.map_rect(&dest);
        if dev.inset(-1.0, -1.0, -1.0, -1.0).intersect(&self.clip_rect_f()).is_none() {
            return;
        }
        let mut slot = image.backend.borrow_mut();
        let Some(cache) = slot.get_or_insert_with(|| Box::new(ImageBackend::default())).downcast_mut::<ImageBackend>() else { return };
        let fresh = cache.cpu.as_ref().is_some_and(|(s, _)| *s == self.swap);
        if !fresh {
            let Some(mut pm) = sk::Pixmap::new(image.width, image.height) else { return };
            for (d, s) in pm.data_mut().chunks_exact_mut(4).zip(image.rgba.chunks_exact(4)) {
                let a = s[3] as u32;
                let (r, g, b) = ((s[0] as u32 * a / 255) as u8, (s[1] as u32 * a / 255) as u8, (s[2] as u32 * a / 255) as u8);
                d.copy_from_slice(&if self.swap { [b, g, r, s[3]] } else { [r, g, b, s[3]] });
            }
            cache.cpu = Some((self.swap, pm));
        }
        let pm = &cache.cpu.as_ref().unwrap().1;
        // tiny-skia applies the fill transform (the ctm) to the shader too, so the pattern
        // only maps image pixels into `dest`.
        let t = Transform::translate(dest.x, dest.y).then(&Transform::scale(dest.w / image.width as f32, dest.h / image.height as f32));
        let paint = sk::Paint {
            shader: sk::Pattern::new(pm.as_ref(), sk::SpreadMode::Pad, sk::FilterQuality::Bilinear, 1.0, sk_transform(&t)),
            anti_alias: true,
            ..sk::Paint::default()
        };
        let Some(r) = sk::Rect::from_xywh(dest.x, dest.y, dest.w, dest.h) else { return };
        self.draw_in_clip(&dev, |pm, t| pm.fill_rect(r, &paint, t, None));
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

/// Lays the tree out, takes its damage, merges it and repaints only that into `pm`, exactly as
/// the window does (for headless benchmarks and tests). Returns (rectangles, pixels).
pub fn repaint_damage(ui: &mut Ui, pm: &mut sk::Pixmap, scale: f32) -> (usize, u64) {
    let r = repaint_damage_inner(ui, pm, scale);
    ui.end_frame();
    r
}

fn repaint_damage_inner(ui: &mut Ui, pm: &mut sk::Pixmap, scale: f32) -> (usize, u64) {
    ui.layout();
    let damage = crate::damage::merge(ui.take_damage(), crate::damage::MAX_RECTS);
    let (w, h) = (pm.width(), pm.height());
    let mut scratch = Vec::new();
    let mut px = 0u64;
    for r in &damage {
        let dev = device_rect(r, scale, w as i32, h as i32);
        px += ((dev.2 - dev.0).max(0) * (dev.3 - dev.1).max(0)) as u64;
        render_rect(ui, pm.data_mut(), w, h, dev, scale, false, &mut scratch);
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
        let ink = |pm: &sk::Pixmap| pm.data().chunks_exact(4).map(|p| p[3] as u64).sum::<u64>() as f64;
        let (a, b) = (ink(&fast), ink(&slow));
        assert!((a - b).abs() / b < 0.05, "ink fast {a} vs tiny-skia {b}");
        for (i, (f, s)) in fast.data().chunks_exact(4).zip(slow.data().chunks_exact(4)).enumerate() {
            assert!(!(s[3] == 0 && f[3] > 40), "pixel {i}: fast path drew {} where tiny-skia drew nothing", f[3]);
        }
    }
}
