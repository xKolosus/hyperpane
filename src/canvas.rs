//! The drawing seam. Widgets, charts and diagrams draw through [`Canvas`] only, in logical
//! pixels; a backend turns that into pixels (tiny-skia, `skia.rs`), PDF operators (krilla,
//! `pdf.rs`, feature `pdf`) or, later, GPU commands (vello or wgpu), without widget changes.
//!
//! The vocabulary is deliberately small: paths (fill and stroke), rounded rectangles, shaped
//! text runs, images, rectangular clips and affine transforms, with save/restore.

use crate::text::TextRun;
use std::any::Any;
use std::cell::RefCell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Color {
    pub const WHITE: Color = Color::hex(0xFFFFFF);
    pub const TRANSPARENT: Color = Color { r: 0, g: 0, b: 0, a: 0 };
    /// `0xRRGGBB`, opaque.
    pub const fn hex(rgb: u32) -> Color {
        Color { r: (rgb >> 16) as u8, g: (rgb >> 8) as u8, b: rgb as u8, a: 255 }
    }
    pub const fn alpha(self, a: u8) -> Color {
        Color { a, ..self }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.right() && y >= self.y && y < self.bottom()
    }
    pub fn intersect(&self, o: &Rect) -> Option<Rect> {
        let (x, y) = (self.x.max(o.x), self.y.max(o.y));
        let (r, b) = (self.right().min(o.right()), self.bottom().min(o.bottom()));
        (r > x && b > y).then(|| Rect::new(x, y, r - x, b - y))
    }
    pub fn union(&self, o: &Rect) -> Rect {
        let (x, y) = (self.x.min(o.x), self.y.min(o.y));
        Rect::new(x, y, self.right().max(o.right()) - x, self.bottom().max(o.bottom()) - y)
    }
    pub fn inset(&self, l: f32, t: f32, r: f32, b: f32) -> Rect {
        Rect::new(self.x + l, self.y + t, (self.w - l - r).max(0.0), (self.h - t - b).max(0.0))
    }
    pub fn area(&self) -> f32 {
        self.w.max(0.0) * self.h.max(0.0)
    }
}

/// Affine transform: `x' = sx·x + kx·y + tx`, `y' = ky·x + sy·y + ty` (tiny-skia's and
/// krilla's row order, so backends convert field by field).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub sx: f32,
    pub ky: f32,
    pub kx: f32,
    pub sy: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Transform {
    pub const IDENTITY: Transform = Transform { sx: 1.0, ky: 0.0, kx: 0.0, sy: 1.0, tx: 0.0, ty: 0.0 };
    pub fn translate(tx: f32, ty: f32) -> Transform {
        Transform { tx, ty, ..Transform::IDENTITY }
    }
    pub fn scale(sx: f32, sy: f32) -> Transform {
        Transform { sx, sy, ..Transform::IDENTITY }
    }
    pub fn rotate(radians: f32) -> Transform {
        let (s, c) = radians.sin_cos();
        Transform { sx: c, ky: s, kx: -s, sy: c, tx: 0.0, ty: 0.0 }
    }
    /// `self · inner`: `inner` applies first.
    pub fn then(&self, inner: &Transform) -> Transform {
        let (a, b) = (self, inner);
        Transform {
            sx: a.sx * b.sx + a.kx * b.ky,
            kx: a.sx * b.kx + a.kx * b.sy,
            tx: a.sx * b.tx + a.kx * b.ty + a.tx,
            ky: a.ky * b.sx + a.sy * b.ky,
            sy: a.ky * b.kx + a.sy * b.sy,
            ty: a.ky * b.tx + a.sy * b.ty + a.ty,
        }
    }
    pub fn apply(&self, x: f32, y: f32) -> (f32, f32) {
        (self.sx * x + self.kx * y + self.tx, self.ky * x + self.sy * y + self.ty)
    }
    pub fn is_axis_aligned(&self) -> bool {
        self.kx == 0.0 && self.ky == 0.0
    }
    /// Bounding box of a transformed rectangle.
    pub fn map_rect(&self, r: &Rect) -> Rect {
        let pts = [self.apply(r.x, r.y), self.apply(r.right(), r.y), self.apply(r.x, r.bottom()), self.apply(r.right(), r.bottom())];
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        for (x, y) in pts {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
    pub fn invert(&self) -> Option<Transform> {
        let det = self.sx * self.sy - self.kx * self.ky;
        if det.abs() < 1e-12 {
            return None;
        }
        let (sx, kx, ky, sy) = (self.sy / det, -self.kx / det, -self.ky / det, self.sx / det);
        Some(Transform { sx, kx, ky, sy, tx: -(sx * self.tx + kx * self.ty), ty: -(ky * self.tx + sy * self.ty) })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PathEl {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// A backend-neutral vector path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    pub els: Vec<PathEl>,
}

impl Path {
    pub fn new() -> Path {
        Path::default()
    }
    pub fn move_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.els.push(PathEl::Move(x, y));
        self
    }
    pub fn line_to(&mut self, x: f32, y: f32) -> &mut Self {
        self.els.push(PathEl::Line(x, y));
        self
    }
    pub fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) -> &mut Self {
        self.els.push(PathEl::Quad(x1, y1, x, y));
        self
    }
    pub fn cubic_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) -> &mut Self {
        self.els.push(PathEl::Cubic(x1, y1, x2, y2, x, y));
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.els.push(PathEl::Close);
        self
    }
    pub fn rect(r: Rect) -> Path {
        let mut p = Path::new();
        p.move_to(r.x, r.y).line_to(r.right(), r.y).line_to(r.right(), r.bottom()).line_to(r.x, r.bottom()).close();
        p
    }
    /// Rounded rectangle with cubic corners (k = 0.5523), like the PDF writer's.
    pub fn round_rect(r: Rect, radius: f32) -> Path {
        let rad = radius.min(r.w / 2.0).min(r.h / 2.0);
        if rad <= 0.0 {
            return Path::rect(r);
        }
        let k = rad * 0.5523;
        let (l, t, rt, b) = (r.x, r.y, r.right(), r.bottom());
        let mut p = Path::new();
        p.move_to(l + rad, t)
            .line_to(rt - rad, t)
            .cubic_to(rt - rad + k, t, rt, t + rad - k, rt, t + rad)
            .line_to(rt, b - rad)
            .cubic_to(rt, b - rad + k, rt - rad + k, b, rt - rad, b)
            .line_to(l + rad, b)
            .cubic_to(l + rad - k, b, l, b - rad + k, l, b - rad)
            .line_to(l, t + rad)
            .cubic_to(l, t + rad - k, l + rad - k, t, l + rad, t)
            .close();
        p
    }
    /// What a border `width` wide inside `r` covers: the rounded rectangle, and the inner one the other way round, so
    /// that a winding fill leaves it out.
    pub fn round_ring(r: Rect, radius: f32, width: f32) -> Path {
        let mut p = Path::round_rect(r, radius);
        let i = r.inset(width, width, width, width);
        if i.w <= 0.0 || i.h <= 0.0 {
            return p;
        }
        let rad = (radius.min(r.w / 2.0).min(r.h / 2.0) - width).max(0.0);
        let k = rad * 0.5523;
        let (l, t, rt, b) = (i.x, i.y, i.right(), i.bottom());
        p.move_to(l + rad, t);
        if rad > 0.0 {
            p.cubic_to(l + rad - k, t, l, t + rad - k, l, t + rad)
                .line_to(l, b - rad)
                .cubic_to(l, b - rad + k, l + rad - k, b, l + rad, b)
                .line_to(rt - rad, b)
                .cubic_to(rt - rad + k, b, rt, b - rad + k, rt, b - rad)
                .line_to(rt, t + rad)
                .cubic_to(rt, t + rad - k, rt - rad + k, t, rt - rad, t);
        } else {
            p.line_to(l, b).line_to(rt, b).line_to(rt, t);
        }
        p.close();
        p
    }
    /// Control-point bounds (enough for culling and clip decisions).
    pub fn bounds(&self) -> Rect {
        let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
        let mut add = |x: f32, y: f32| {
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        };
        for e in &self.els {
            match *e {
                PathEl::Move(x, y) | PathEl::Line(x, y) => add(x, y),
                PathEl::Quad(a, b, x, y) => {
                    add(a, b);
                    add(x, y)
                }
                PathEl::Cubic(a, b, c, d, x, y) => {
                    add(a, b);
                    add(c, d);
                    add(x, y)
                }
                PathEl::Close => {}
            }
        }
        if x0 > x1 {
            return Rect::default();
        }
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }
}

/// A decoded bitmap: straight-alpha RGBA rows. Backends keep their own converted copy in
/// `backend` (built on first draw), so decoding happens once.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    /// The encoded source, when there is one: the PDF backend embeds it as it is.
    pub png: Option<Vec<u8>>,
    pub backend: RefCell<Option<Box<dyn Any>>>,
}

impl Image {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Image {
        Image { width, height, rgba, png: None, backend: RefCell::new(None) }
    }

    /// An image kept once: `rgba` (straight RGBA, `width * height * 4` bytes) is
    /// premultiplied in place into the copy the CPU renderer draws from, in the window's
    /// channel order, and the image's own `rgba` is left empty. [`Image::new`] keeps both,
    /// the straight pixels and (from the first draw) the premultiplied ones. For an image
    /// that is only drawn; [`Image::straight_rgba`] gives the straight pixels back (the PDF
    /// writer and the GPU canvas use it).
    pub fn premultiplied(width: u32, height: u32, rgba: Vec<u8>) -> Image {
        match crate::skia::premultiplied_backend(width, height, rgba) {
            Ok(b) => Image { width, height, rgba: Vec::new(), png: None, backend: RefCell::new(Some(b)) },
            Err(rgba) => Image::new(width, height, rgba),
        }
    }

    /// A slot where a GPU backend outside this crate keeps what it made of the image (an
    /// atlas position, a texture). It sits beside the CPU renderer's copy in
    /// [`Image::backend`], so storing here never drops that copy, which for an image made by
    /// [`Image::premultiplied`] is the only one. Check the stored value's type and rebuild
    /// when it is not yours: Hyperpane's own Direct2D layers use the same slot. Do not call
    /// [`Image::straight_rgba`] inside `f` (both borrow the image's backend).
    pub fn with_gpu_slot<R>(&self, f: impl FnOnce(&mut Option<Box<dyn Any>>) -> R) -> R {
        crate::skia::with_gpu_slot(self, f)
    }

    /// The straight RGBA pixels: `rgba`, or for an image made by [`Image::premultiplied`]
    /// the premultiplied copy turned back (exact where opaque).
    pub fn straight_rgba(&self) -> std::borrow::Cow<'_, [u8]> {
        if !self.rgba.is_empty() || self.width == 0 || self.height == 0 {
            return std::borrow::Cow::Borrowed(&self.rgba);
        }
        std::borrow::Cow::Owned(crate::skia::straight_from_backend(self).unwrap_or_default())
    }
}

/// Everything a widget may do to draw. Coordinates are logical pixels in the current
/// transform; `save`/`restore` bracket transform and clip changes.
/// How a shape is filled or stroked beyond a plain colour: gradients, in the current
/// coordinates. Stops are (offset 0..1, colour).
#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Solid(Color),
    Linear { from: (f32, f32), to: (f32, f32), stops: Vec<(f32, Color)> },
    Radial { center: (f32, f32), radius: f32, stops: Vec<(f32, Color)> },
}

impl Fill {
    /// The colour a backend without gradients uses.
    pub fn first_color(&self) -> Color {
        match self {
            Fill::Solid(c) => *c,
            Fill::Linear { stops, .. } | Fill::Radial { stops, .. } => stops.first().map_or(Color::TRANSPARENT, |s| s.1),
        }
    }
}

pub trait Canvas {
    fn save(&mut self);
    fn restore(&mut self);
    /// Pre-concatenates `t` to the current transform (`t` applies first).
    fn concat(&mut self, t: &Transform);
    /// Intersects the clip with `r` (in current coordinates).
    fn clip_rect(&mut self, r: Rect);
    fn fill_path(&mut self, path: &Path, color: Color);
    /// Strokes `path` with round caps and miter joins, the same on every backend (the CPU,
    /// Direct2D and PDF), so a picture does not change when a node moves to a GPU layer.
    fn stroke_path(&mut self, path: &Path, color: Color, width: f32);
    /// Draws a shaped run with its baseline starting at (`x`, `baseline`).
    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color);
    /// Draws `image` scaled into `dest`.
    fn draw_image(&mut self, image: &Image, dest: Rect);
    /// Draws a picture that changes rarely (a gauge's face, a chart's grid, a map's land)
    /// through a cache: a backend that can keep bitmaps draws it once per `key`, size and
    /// position, then copies it, clipped to what is being repainted. Change `key` when the
    /// picture changes. Keys are the paint node's own (see [`Canvas::cache_scope`]): two
    /// nodes may both use key 1. Others (PDF) just draw it.
    fn draw_cached(&mut self, key: u64, r: Rect, draw: &dyn Fn(&mut dyn Canvas, Rect)) {
        let _ = key;
        draw(self.as_dyn(), r);
    }
    /// Sets the scope [`Canvas::draw_cached`] keys belong to from here on. The toolkit
    /// calls it with the paint node's id before the node draws, so keys never collide
    /// between nodes; apps need not call it. Backends without a cache ignore it.
    fn cache_scope(&mut self, scope: u64) {
        let _ = scope;
    }
    /// This canvas as a trait object (for default methods that hand it on).
    fn as_dyn(&mut self) -> &mut dyn Canvas;

    /// What is worth drawing, in current coordinates (`None`: everything). Lets big
    /// widgets skip work outside the region being repainted.
    fn visible(&self) -> Option<Rect> {
        None
    }

    fn translate(&mut self, dx: f32, dy: f32) {
        self.concat(&Transform::translate(dx, dy));
    }
    fn fill_rect(&mut self, r: Rect, color: Color) {
        self.fill_path(&Path::rect(r), color);
    }
    fn fill_round_rect(&mut self, r: Rect, radius: f32, color: Color) {
        if radius <= 0.0 {
            self.fill_rect(r, color)
        } else {
            self.fill_path(&Path::round_rect(r, radius), color)
        }
    }
    /// A border drawn inside `r`. Filled, not stroked: tiny-skia strokes a 1 px outline segment by segment, so the pixel
    /// where it starts and ends came out twice as strong, and the corners stood a pixel off the sides.
    fn stroke_round_rect(&mut self, r: Rect, radius: f32, color: Color, width: f32) {
        self.fill_path(&Path::round_ring(r, radius, width), color);
    }
    /// The transform to device pixels, on a canvas that draws pixels and whose axes run along them; `None` for the
    /// others (PDF, a rotated canvas). See [`crisp_rect`].
    fn pixel_grid(&self) -> Option<Transform> {
        None
    }
    /// Fills with a gradient (backends without gradients use the first stop's colour).
    fn fill_path_with(&mut self, path: &Path, fill: &Fill) {
        self.fill_path(path, fill.first_color());
    }
    /// Strokes with a gradient.
    fn stroke_path_with(&mut self, path: &Path, fill: &Fill, width: f32) {
        self.stroke_path(path, fill.first_color(), width);
    }
    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        let mut p = Path::new();
        p.move_to(x0, y0).line_to(x1, y1);
        self.stroke_path(&p, color, width);
    }
}

/// `t` when a rectangle under it is still upright, for [`Canvas::pixel_grid`].
pub(crate) fn upright(t: &Transform) -> Option<Transform> {
    (t.is_axis_aligned() && t.sx > 0.0 && t.sy > 0.0).then_some(*t)
}

/// `r` with its edges moved to whole device pixels, by the rounding that clips use, so a partial repaint cuts where the
/// shape ends. A rectangle thinner than 4 device pixels stays as it is: rounding could double it or lose it.
pub fn crisp_rect(c: &dyn Canvas, r: Rect) -> Rect {
    let Some(t) = c.pixel_grid() else { return r };
    let d = t.map_rect(&r);
    if d.w < 4.0 || d.h < 4.0 {
        return r;
    }
    let (x0, y0, x1, y1) = (d.x.round(), d.y.round(), d.right().round(), d.bottom().round());
    Rect::new((x0 - t.tx) / t.sx, (y0 - t.ty) / t.sy, (x1 - x0) / t.sx, (y1 - y0) / t.sy)
}

/// A border's width in whole device pixels, one at least.
pub fn crisp_width(c: &dyn Canvas, w: f32) -> f32 {
    match c.pixel_grid() {
        Some(t) if w > 0.0 => (w * t.sx).round().max(1.0) / t.sx,
        _ => w,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transforms_compose_inner_first() {
        let t = Transform::scale(2.0, 2.0).then(&Transform::translate(10.0, 5.0));
        assert_eq!(t.apply(1.0, 1.0), (22.0, 12.0));
        let i = t.invert().unwrap();
        let (x, y) = i.apply(22.0, 12.0);
        assert!((x - 1.0).abs() < 1e-5 && (y - 1.0).abs() < 1e-5);
    }

    #[test]
    fn rects_intersect_and_union() {
        let a = Rect::new(0.0, 0.0, 10.0, 10.0);
        let b = Rect::new(5.0, 5.0, 10.0, 10.0);
        assert_eq!(a.intersect(&b), Some(Rect::new(5.0, 5.0, 5.0, 5.0)));
        assert_eq!(a.union(&b), Rect::new(0.0, 0.0, 15.0, 15.0));
        assert_eq!(a.intersect(&Rect::new(20.0, 0.0, 1.0, 1.0)), None);
    }
}
