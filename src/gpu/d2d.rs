//! A [`Canvas`] on Direct2D (phase 3 of `docs/gpu-layers.md`): what a GPU layer draws with
//! on Windows. Every widget and custom node draws through it unchanged.
//!
//! - Paths become Direct2D path geometries (winding fill); strokes use round caps and miter
//!   joins, as tiny-skia does; linear and radial gradients map to Direct2D brushes.
//! - Text: our own glyph runs (our shaping, our positions, fallback fonts included) drawn by
//!   DirectWrite from font faces made from the same font bytes, so letters land where the CPU
//!   puts them. Grayscale anti-aliasing (a layer may be transparent).
//! - Clips are axis-aligned clips pushed and popped with `save`/`restore`.
//! - A run of solid rectangles (a grid of cells) is one `DrawSpriteBatch` call, not one
//!   `FillRectangle` each ([`SPRITE_BATCH_MIN`]); other primitives are still one call each.
//! - Resources outlive the frame ([`Resources`]): one solid brush recoloured per draw, the
//!   stroke style, a gradient brush per stop list, an image's bitmap in `Image::backend`;
//!   a frame creates nothing it drew with the frame before.
//! - [`render_offscreen`] draws a whole `Ui` into a bitmap and reads it back, so tests
//!   compare it with the CPU's picture (on WARP, on any machine).

use super::d3d11::GpuDevice;
use crate::canvas::{Canvas, Color, Fill, Image, Path, PathEl, Rect, Transform};
use crate::skia::ImageBackend;
use crate::text::{Font, TextRun};
use crate::widgets::Ui;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use windows::core::Interface;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_UNKNOWN};
use windows_numerics::{Matrix3x2, Vector2};

thread_local! {
    /// DirectWrite font faces made from our fonts' bytes, per font.
    static FACES: RefCell<HashMap<Font, Option<IDWriteFontFace>>> = RefCell::new(HashMap::new());
    static DWRITE: RefCell<Option<(IDWriteFactory5, IDWriteInMemoryFontFileLoader)>> = const { RefCell::new(None) };
    /// The resources of the device drawn with last (a new device gets new ones).
    static RESOURCES: RefCell<Option<Rc<Resources>>> = const { RefCell::new(None) };
}

/// Gradient brushes at most this many stop lists are kept; past it the cache starts over.
const GRADIENT_CACHE_MAX: usize = 256;

/// A stop list as a hashable key: offset bits and colour per stop.
type StopsKey = Vec<(u32, u32)>;

/// Direct2D objects that live as long as the device, not the frame. Microsoft's guidance:
/// one solid brush with `SetColor`, stroke styles and gradient stop collections made once.
struct Resources {
    /// The device context these belong to (its interface pointer): a new device, new ones.
    ctx: usize,
    solid: ID2D1SolidColorBrush,
    stroke: ID2D1StrokeStyle,
    linear: RefCell<HashMap<StopsKey, ID2D1LinearGradientBrush>>,
    radial: RefCell<HashMap<StopsKey, ID2D1RadialGradientBrush>>,
    /// Sprite batching (Windows 10's `ID2D1DeviceContext3`); `None` on older Windows.
    sprites: Option<Sprites>,
}

/// A run of solid rectangles as one `DrawSpriteBatch` call: a 1x1 white bitmap, each sprite
/// its destination rectangle and colour.
struct Sprites {
    dc: ID2D1DeviceContext3,
    batch: ID2D1SpriteBatch,
    white: ID2D1Bitmap1,
}

/// Consecutive solid `fill_rect`s this many or more become one sprite batch; fewer are
/// drawn one by one with `FillRectangle` (anti-aliased at fractional edges, which sprites
/// are not: a run this long is a grid of cells, where a hard edge is the right edge).
pub const SPRITE_BATCH_MIN: usize = 16;

thread_local! {
    /// Rectangles drawn through sprite batches, and the batches, since the start.
    static SPRITE_STATS: std::cell::Cell<(u64, u64)> = const { std::cell::Cell::new((0, 0)) };
}

/// (rectangles drawn as sprites, sprite batch calls) so far on this thread.
pub fn sprite_stats() -> (u64, u64) {
    SPRITE_STATS.with(|s| s.get())
}

/// The device's identity, for caches keyed by device (a lost device gets a new context).
fn device_id(dev: &GpuDevice) -> usize {
    dev.d2d_context.as_raw() as usize
}

fn resources(dev: &GpuDevice) -> windows::core::Result<Rc<Resources>> {
    let id = device_id(dev);
    RESOURCES.with(|r| {
        if let Some(res) = r.borrow().as_ref() {
            if res.ctx == id {
                return Ok(res.clone());
            }
        }
        let props = D2D1_STROKE_STYLE_PROPERTIES1 { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, dashCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_MITER, miterLimit: 4.0, dashStyle: D2D1_DASH_STYLE_SOLID, dashOffset: 0.0, transformType: D2D1_STROKE_TRANSFORM_TYPE_NORMAL };
        let stroke = unsafe { dev.d2d_factory.CreateStrokeStyle(&props, None) }?;
        let solid = unsafe { dev.d2d_context.CreateSolidColorBrush(&color_f(Color::WHITE), None) }?;
        let sprites = dev.d2d_context.cast::<ID2D1DeviceContext3>().ok().and_then(|dc| {
            let batch = unsafe { dc.CreateSpriteBatch() }.ok()?;
            let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
            let px = [255u8; 4];
            let white = unsafe { dev.d2d_context.CreateBitmap(D2D_SIZE_U { width: 1, height: 1 }, Some(px.as_ptr() as *const _), 4, &props) }.ok()?;
            Some(Sprites { dc, batch, white })
        });
        let res = Rc::new(Resources { ctx: id, solid, stroke: stroke.into(), linear: RefCell::new(HashMap::new()), radial: RefCell::new(HashMap::new()), sprites });
        *r.borrow_mut() = Some(res.clone());
        Ok(res)
    })
}

/// Drops the cached device resources (tests of device loss; otherwise a new device replaces
/// them on first use).
pub fn clear_resources() {
    RESOURCES.with(|r| *r.borrow_mut() = None);
}

fn stops_key(v: &[(f32, Color)]) -> StopsKey {
    v.iter().map(|(o, c)| (o.to_bits(), u32::from_be_bytes([c.r, c.g, c.b, c.a]))).collect()
}

/// The DirectWrite face for one of our fonts: the same bytes and face index.
fn face(font: Font) -> Option<IDWriteFontFace> {
    FACES.with(|f| {
        if let Some(v) = f.borrow().get(&font) {
            return v.clone();
        }
        let made = DWRITE.with(|d| {
            let mut d = d.borrow_mut();
            if d.is_none() {
                let factory: IDWriteFactory5 = unsafe { super::dll::dwrite_create_factory(DWRITE_FACTORY_TYPE_SHARED.0) }.ok()?;
                let loader = unsafe { factory.CreateInMemoryFontFileLoader() }.ok()?;
                unsafe { factory.RegisterFontFileLoader(&loader) }.ok()?;
                *d = Some((factory, loader));
            }
            let (factory, loader) = d.as_ref()?;
            let bytes = font.bytes();
            // No owner: DirectWrite keeps its own copy of the bytes.
            let file = unsafe { loader.CreateInMemoryFontFileReference(factory, bytes.as_ptr() as *const _, bytes.len() as u32, None::<&windows::core::IUnknown>) }.ok()?;
            let (mut ok, mut ftype, mut kind, mut faces) = (windows::core::BOOL(0), DWRITE_FONT_FILE_TYPE_UNKNOWN, DWRITE_FONT_FACE_TYPE_UNKNOWN, 0u32);
            unsafe { file.Analyze(&mut ok, &mut ftype, Some(&mut kind), &mut faces) }.ok()?;
            if !ok.as_bool() {
                return None;
            }
            unsafe { factory.CreateFontFace(kind, &[Some(file)], font.index(), DWRITE_FONT_SIMULATIONS_NONE) }.ok()
        });
        f.borrow_mut().insert(font, made.clone());
        made
    })
}

fn color_f(c: Color) -> D2D1_COLOR_F {
    D2D1_COLOR_F { r: c.r as f32 / 255.0, g: c.g as f32 / 255.0, b: c.b as f32 / 255.0, a: c.a as f32 / 255.0 }
}

fn matrix(t: &Transform) -> Matrix3x2 {
    Matrix3x2 { M11: t.sx, M12: t.ky, M21: t.kx, M22: t.sy, M31: t.tx, M32: t.ty }
}

/// A canvas drawing into a Direct2D device context between `BeginDraw` and `EndDraw`.
pub struct D2dCanvas<'a> {
    dc: &'a ID2D1DeviceContext,
    factory: &'a ID2D1Factory1,
    ctm: Transform,
    /// Per `save`: the transform, and how many clips were pushed since.
    stack: Vec<(Transform, usize)>,
    clips: usize,
    res: Rc<Resources>,
    device: usize,
    /// Solid rectangles not drawn yet: a run becomes one sprite batch ([`SPRITE_BATCH_MIN`]).
    /// Anything else drawn, or a transform or clip change, flushes them first (order kept).
    pending: Vec<(Rect, Color)>,
}

impl<'a> D2dCanvas<'a> {
    /// `base` maps logical pixels to the target's pixels (the scale).
    pub fn new(dev: &'a GpuDevice, base: Transform) -> windows::core::Result<D2dCanvas<'a>> {
        let res = resources(dev)?;
        unsafe {
            dev.d2d_context.SetTransform(&matrix(&base));
            dev.d2d_context.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            dev.d2d_context.SetAntialiasMode(D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        }
        Ok(D2dCanvas { dc: &dev.d2d_context, factory: &dev.d2d_factory, ctm: base, stack: Vec::new(), clips: 0, res, device: device_id(dev), pending: Vec::new() })
    }

    /// Draws the pending rectangles: as one sprite batch when there are enough and the
    /// device context can, else one `FillRectangle` each.
    fn flush(&mut self) {
        if self.pending.is_empty() {
            return;
        }
        let pending = std::mem::take(&mut self.pending);
        let n = pending.len();
        if n >= SPRITE_BATCH_MIN {
            if let Some(s) = &self.res.sprites {
                let rects: Vec<D2D_RECT_F> = pending.iter().map(|(r, _)| D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }).collect();
                let colors: Vec<D2D1_COLOR_F> = pending.iter().map(|(_, c)| color_f(*c)).collect();
                let src = D2D_RECT_U { left: 0, top: 0, right: 1, bottom: 1 };
                let ok = unsafe {
                    s.batch.Clear();
                    // Stride 0: one source rectangle (the whole white texel) for every sprite.
                    s.batch.AddSprites(n as u32, rects.as_ptr(), Some(&src), Some(colors.as_ptr()), None, std::mem::size_of::<D2D_RECT_F>() as u32, 0, std::mem::size_of::<D2D1_COLOR_F>() as u32, 0).is_ok()
                };
                if ok {
                    unsafe { s.dc.DrawSpriteBatch(&s.batch, 0, n as u32, &s.white, D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR, D2D1_SPRITE_OPTIONS_NONE) };
                    SPRITE_STATS.with(|st| {
                        let (a, b) = st.get();
                        st.set((a + n as u64, b + 1));
                    });
                    self.pending = pending;
                    self.pending.clear();
                    return;
                }
            }
        }
        for (r, c) in &pending {
            let b = self.solid(*c);
            unsafe { self.dc.FillRectangle(&D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }, &b) };
        }
        self.pending = pending;
        self.pending.clear();
    }
}

impl Drop for D2dCanvas<'_> {
    fn drop(&mut self) {
        self.flush();
    }
}

impl D2dCanvas<'_> {
    fn geometry(&self, p: &Path) -> Option<ID2D1PathGeometry> {
        let g = unsafe { self.factory.CreatePathGeometry() }.ok()?;
        let sink = unsafe { g.Open() }.ok()?;
        unsafe { sink.SetFillMode(D2D1_FILL_MODE_WINDING) };
        let mut open = false;
        let pt = |x: f32, y: f32| Vector2 { X: x, Y: y };
        for e in &p.els {
            unsafe {
                match *e {
                    PathEl::Move(x, y) => {
                        if open {
                            sink.EndFigure(D2D1_FIGURE_END_OPEN);
                        }
                        sink.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                        open = true;
                    }
                    PathEl::Line(x, y) if open => sink.AddLine(pt(x, y)),
                    PathEl::Quad(a, b, x, y) if open => sink.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(x, y) }),
                    PathEl::Cubic(a, b, c, d, x, y) if open => sink.AddBezier(&D2D1_BEZIER_SEGMENT { point1: pt(a, b), point2: pt(c, d), point3: pt(x, y) }),
                    PathEl::Close if open => {
                        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
                        open = false;
                    }
                    _ => {}
                }
            }
        }
        if open {
            unsafe { sink.EndFigure(D2D1_FIGURE_END_OPEN) };
        }
        unsafe { sink.Close() }.ok()?;
        Some(g.into())
    }

    /// The one solid brush, in this colour.
    fn solid(&self, c: Color) -> ID2D1Brush {
        unsafe { self.res.solid.SetColor(&color_f(c)) };
        self.res.solid.clone().into()
    }

    fn stops(&self, v: &[(f32, Color)]) -> Option<ID2D1GradientStopCollection> {
        let s: Vec<D2D1_GRADIENT_STOP> = v.iter().map(|(o, c)| D2D1_GRADIENT_STOP { position: *o, color: color_f(*c) }).collect();
        let rt: &ID2D1RenderTarget = self.dc;
        unsafe { rt.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP) }.ok()
    }

    /// A brush for `fill`: the solid brush recoloured, or the gradient brush kept for this
    /// stop list, moved to where the fill wants it.
    fn brush(&self, fill: &Fill) -> Option<ID2D1Brush> {
        unsafe {
            match fill {
                Fill::Solid(c) => Some(self.solid(*c)),
                Fill::Linear { from, to, stops: st } => {
                    let key = stops_key(st);
                    let mut cache = self.res.linear.borrow_mut();
                    if cache.len() >= GRADIENT_CACHE_MAX {
                        cache.clear();
                    }
                    let b = match cache.get(&key) {
                        Some(b) => b.clone(),
                        None => {
                            let p = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: Vector2 { X: from.0, Y: from.1 }, endPoint: Vector2 { X: to.0, Y: to.1 } };
                            let b = self.dc.CreateLinearGradientBrush(&p, None, &self.stops(st)?).ok()?;
                            cache.insert(key, b.clone());
                            b
                        }
                    };
                    b.SetStartPoint(Vector2 { X: from.0, Y: from.1 });
                    b.SetEndPoint(Vector2 { X: to.0, Y: to.1 });
                    Some(b.into())
                }
                Fill::Radial { center, radius, stops: st } => {
                    let key = stops_key(st);
                    let mut cache = self.res.radial.borrow_mut();
                    if cache.len() >= GRADIENT_CACHE_MAX {
                        cache.clear();
                    }
                    let b = match cache.get(&key) {
                        Some(b) => b.clone(),
                        None => {
                            let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: Vector2 { X: center.0, Y: center.1 }, gradientOriginOffset: Vector2 { X: 0.0, Y: 0.0 }, radiusX: *radius, radiusY: *radius };
                            let b = self.dc.CreateRadialGradientBrush(&p, None, &self.stops(st)?).ok()?;
                            cache.insert(key, b.clone());
                            b
                        }
                    };
                    b.SetCenter(Vector2 { X: center.0, Y: center.1 });
                    b.SetRadiusX(*radius);
                    b.SetRadiusY(*radius);
                    Some(b.into())
                }
            }
        }
    }
}

impl Canvas for D2dCanvas<'_> {
    fn pixel_grid(&self) -> Option<Transform> {
        crate::canvas::upright(&self.ctm)
    }

    fn as_dyn(&mut self) -> &mut dyn Canvas {
        self
    }

    fn save(&mut self) {
        self.flush();
        self.stack.push((self.ctm, self.clips));
        self.clips = 0;
    }

    fn restore(&mut self) {
        self.flush();
        for _ in 0..self.clips {
            unsafe { self.dc.PopAxisAlignedClip() };
        }
        if let Some((t, c)) = self.stack.pop() {
            self.ctm = t;
            self.clips = c;
            unsafe { self.dc.SetTransform(&matrix(&t)) };
        }
    }

    fn concat(&mut self, t: &Transform) {
        self.flush();
        self.ctm = self.ctm.then(t);
        unsafe { self.dc.SetTransform(&matrix(&self.ctm)) };
    }

    fn clip_rect(&mut self, r: Rect) {
        self.flush();
        let rect = D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() };
        unsafe { self.dc.PushAxisAlignedClip(&rect, D2D1_ANTIALIAS_MODE_ALIASED) };
        self.clips += 1;
    }

    // Direct calls for the shapes drawn most (no path geometry to build each time).
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        self.flush();
        let b = self.solid(color);
        unsafe { self.dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &b, width, &self.res.stroke) };
    }

    fn fill_rect(&mut self, r: Rect, color: Color) {
        // Kept until something else is drawn: a run becomes one sprite batch.
        self.pending.push((r, color));
        if self.pending.len() >= 4096 {
            self.flush();
        }
    }

    fn fill_round_rect(&mut self, r: Rect, radius: f32, color: Color) {
        self.flush();
        let b = self.solid(color);
        let rr = D2D1_ROUNDED_RECT { rect: D2D_RECT_F { left: r.x, top: r.y, right: r.right(), bottom: r.bottom() }, radiusX: radius, radiusY: radius };
        unsafe { self.dc.FillRoundedRectangle(&rr, &b) };
    }

    fn fill_path(&mut self, path: &Path, color: Color) {
        self.fill_path_with(path, &Fill::Solid(color));
    }

    fn stroke_path(&mut self, path: &Path, color: Color, width: f32) {
        self.stroke_path_with(path, &Fill::Solid(color), width);
    }

    fn fill_path_with(&mut self, path: &Path, fill: &Fill) {
        self.flush();
        if let (Some(g), Some(b)) = (self.geometry(path), self.brush(fill)) {
            unsafe { self.dc.FillGeometry(&g, &b, None) };
        }
    }

    fn stroke_path_with(&mut self, path: &Path, fill: &Fill, width: f32) {
        self.flush();
        // A single segment: a line, no geometry.
        if let [PathEl::Move(x0, y0), PathEl::Line(x1, y1)] = path.els[..] {
            if let Some(b) = self.brush(fill) {
                unsafe { self.dc.DrawLine(Vector2 { X: x0, Y: y0 }, Vector2 { X: x1, Y: y1 }, &b, width, &self.res.stroke) };
            }
            return;
        }
        if let (Some(g), Some(b)) = (self.geometry(path), self.brush(fill)) {
            unsafe { self.dc.DrawGeometry(&g, &b, width, &self.res.stroke) };
        }
    }

    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color) {
        self.flush();
        let brush = self.solid(color);
        // One DirectWrite run per font (fallback fonts are their own faces); every glyph
        // placed by its offset from the run's origin, as our shaping put it.
        let mut i = 0;
        while i < run.glyphs.len() {
            let font = run.glyphs[i].font;
            let mut j = i;
            while j < run.glyphs.len() && run.glyphs[j].font == font {
                j += 1;
            }
            if let Some(face) = face(font) {
                let ids: Vec<u16> = run.glyphs[i..j].iter().map(|g| g.id).collect();
                let advances = vec![0.0f32; ids.len()];
                let offsets: Vec<DWRITE_GLYPH_OFFSET> = run.glyphs[i..j].iter().map(|g| DWRITE_GLYPH_OFFSET { advanceOffset: g.pen + g.dx, ascenderOffset: -g.dy }).collect();
                let glyph_run = DWRITE_GLYPH_RUN {
                    fontFace: std::mem::ManuallyDrop::new(Some(face)),
                    fontEmSize: run.size,
                    glyphCount: ids.len() as u32,
                    glyphIndices: ids.as_ptr(),
                    glyphAdvances: advances.as_ptr(),
                    glyphOffsets: offsets.as_ptr(),
                    isSideways: false.into(),
                    bidiLevel: 0,
                };
                unsafe { self.dc.DrawGlyphRun(Vector2 { X: x, Y: baseline }, &glyph_run, None, &brush, DWRITE_MEASURING_MODE_NATURAL) };
                // The run held a reference to the face: give it back.
                drop(std::mem::ManuallyDrop::into_inner(glyph_run.fontFace));
            }
            i = j;
        }
    }

    fn draw_image(&mut self, image: &Image, dest: Rect) {
        self.flush();
        if image.width == 0 || image.height == 0 {
            return;
        }
        // An image kept once (`Image::premultiplied`) has only its premultiplied BGRA copy,
        // which is what Direct2D wants.
        let kept = if image.rgba.is_empty() { crate::skia::image_pixmap(image, true) } else { None };
        // The bitmap is kept with the image, per device: uploaded once, not per draw.
        let mut slot = image.backend.borrow_mut();
        let cache = slot.get_or_insert_with(|| Box::new(ImageBackend::default())).downcast_mut::<ImageBackend>();
        let Some(cache) = cache else { return };
        let fresh = cache.gpu.as_ref().and_then(|g| g.downcast_ref::<(usize, ID2D1Bitmap1)>()).is_some_and(|(d, _)| *d == self.device);
        if !fresh {
            // Premultiplied BGRA, as Direct2D wants.
            let px: Vec<u8> = match &kept {
                Some(pm) => pm.data().to_vec(),
                None => image.rgba.as_chunks::<4>().0.iter().flat_map(|s| {
                    let a = s[3] as u32;
                    [(s[2] as u32 * a / 255) as u8, (s[1] as u32 * a / 255) as u8, (s[0] as u32 * a / 255) as u8, s[3]]
                }).collect(),
            };
            if px.len() < (image.width * image.height * 4) as usize {
                return;
            }
            let props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_NONE, colorContext: std::mem::ManuallyDrop::new(None) };
            let Ok(bm) = (unsafe { self.dc.CreateBitmap(D2D_SIZE_U { width: image.width, height: image.height }, Some(px.as_ptr() as *const _), image.width * 4, &props) }) else { return };
            cache.gpu = Some(Box::new((self.device, bm)));
        }
        let Some((_, bm)) = cache.gpu.as_ref().and_then(|g| g.downcast_ref::<(usize, ID2D1Bitmap1)>()) else { return };
        let r = D2D_RECT_F { left: dest.x, top: dest.y, right: dest.right(), bottom: dest.bottom() };
        unsafe { self.dc.DrawBitmap(bm, Some(&r), 1.0, D2D1_INTERPOLATION_MODE_LINEAR, None, None) };
    }
}

/// Lays out and draws the whole `ui` at `w`×`h` device pixels with Direct2D, and reads the
/// pixels back as straight-alpha RGBA (for tests and benchmarks). Returns the milliseconds
/// the drawing took (from `BeginDraw` to a finished `EndDraw`) and the pixels.
pub fn render_offscreen(dev: &GpuDevice, ui: &mut Ui, w: u32, h: u32, scale: f32) -> windows::core::Result<(f64, Vec<u8>)> {
    let size = ui.size;
    ui.size = (w as f32 / scale, h as f32 / scale);
    ui.layout();
    let dc = &dev.d2d_context;
    let fmt = D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED };
    let target_props = D2D1_BITMAP_PROPERTIES1 { pixelFormat: fmt, dpiX: 96.0, dpiY: 96.0, bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET, colorContext: std::mem::ManuallyDrop::new(None) };
    let read_props = D2D1_BITMAP_PROPERTIES1 { bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW, ..target_props.clone() };
    let sz = D2D_SIZE_U { width: w, height: h };
    let target = unsafe { dc.CreateBitmap(sz, None, 0, &target_props) }?;
    let read = unsafe { dc.CreateBitmap(sz, None, 0, &read_props) }?;
    let t = std::time::Instant::now();
    unsafe {
        dc.SetTarget(&target);
        dc.BeginDraw();
        dc.Clear(Some(&color_f(Color::TRANSPARENT)));
    }
    {
        let mut c = D2dCanvas::new(dev, Transform::scale(scale, scale))?;
        let full = Rect::new(0.0, 0.0, ui.size.0, ui.size.1);
        ui.paint(&mut c, full);
    }
    unsafe { dc.EndDraw(None, None) }?;
    unsafe { dev.context.Flush() };
    let ms = t.elapsed().as_secs_f64() * 1000.0;
    unsafe { read.CopyFromBitmap(None, &target, None) }?;
    let map = unsafe { read.Map(D2D1_MAP_OPTIONS_READ) }?;
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h as usize {
        let row = unsafe { std::slice::from_raw_parts(map.bits.add(y * map.pitch as usize), w as usize * 4) };
        for (x, p) in row.as_chunks::<4>().0.iter().enumerate() {
            let a = p[3] as u32;
            let un = |c: u8| (c as u32 * 255 + a / 2).checked_div(a).unwrap_or(0).min(255) as u8;
            out[(y * w as usize + x) * 4..][..4].copy_from_slice(&[un(p[2]), un(p[1]), un(p[0]), p[3]]);
        }
    }
    unsafe { read.Unmap() }?;
    unsafe { dc.SetTarget(None::<&ID2D1Image>) };
    ui.size = size;
    let _ = DXGI_FORMAT_UNKNOWN;
    Ok((ms, out))
}
