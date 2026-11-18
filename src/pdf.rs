//! The PDF backend of [`Canvas`] (feature `pdf`): krilla, as in `invoiceapp-document`. It
//! proves the seam: a chart drawn for the screen is drawn into a PDF page by the same code.
//! Text goes in as real PDF text (krilla shapes and subsets the same embedded font files).

use crate::canvas::{Canvas, Color, Image, Path, PathEl, Rect, Transform};
use crate::text::{Font, TextRun};
use krilla::color::rgb;
use krilla::geom::{PathBuilder, Point, Size};
use krilla::num::NormalizedF32;
use krilla::paint::{Fill, FillRule, LineCap, Stroke};
use krilla::surface::Surface;
use krilla::text::TextDirection;
use std::collections::HashMap;

pub struct PdfCanvas<'s, 'd> {
    surface: &'s mut Surface<'d>,
    /// How many krilla pushes each `save` level made, to pop them on `restore`.
    pushes: Vec<usize>,
    fonts: HashMap<Font, krilla::text::Font>,
    clip: Option<Rect>,
    ctm: Transform,
    stack: Vec<(Option<Rect>, Transform)>,
}

fn kpath(p: &Path) -> Option<krilla::geom::Path> {
    let mut pb = PathBuilder::new();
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

fn kcolor(c: Color) -> (krilla::paint::Paint, NormalizedF32) {
    (rgb::Color::new(c.r, c.g, c.b).into(), NormalizedF32::new(c.a as f32 / 255.0).unwrap_or(NormalizedF32::ONE))
}

impl<'s, 'd> PdfCanvas<'s, 'd> {
    pub fn new(surface: &'s mut Surface<'d>) -> Self {
        PdfCanvas { surface, pushes: vec![0], fonts: HashMap::new(), clip: None, ctm: Transform::IDENTITY, stack: Vec::new() }
    }

    fn pushed(&mut self) {
        *self.pushes.last_mut().unwrap() += 1;
    }

    /// Pops everything still pushed (call before finishing the surface).
    pub fn finish(mut self) {
        while self.pushes.len() > 1 {
            self.restore();
        }
        for _ in 0..self.pushes[0] {
            self.surface.pop();
        }
    }
}

impl Canvas for PdfCanvas<'_, '_> {
    fn as_dyn(&mut self) -> &mut dyn Canvas {
        self
    }

    fn save(&mut self) {
        self.pushes.push(0);
        self.stack.push((self.clip, self.ctm));
    }

    fn restore(&mut self) {
        if self.pushes.len() > 1 {
            for _ in 0..self.pushes.pop().unwrap() {
                self.surface.pop();
            }
            if let Some((c, t)) = self.stack.pop() {
                self.clip = c;
                self.ctm = t;
            }
        }
    }

    fn concat(&mut self, t: &Transform) {
        self.surface.push_transform(&krilla::geom::Transform::from_row(t.sx, t.ky, t.kx, t.sy, t.tx, t.ty));
        self.ctm = self.ctm.then(t);
        self.pushed();
    }

    fn clip_rect(&mut self, r: Rect) {
        if let Some(p) = kpath(&Path::rect(r)) {
            self.surface.push_clip_path(&p, &FillRule::NonZero);
            self.pushed();
        }
        let dev = self.ctm.map_rect(&r);
        self.clip = Some(self.clip.map_or(dev, |c| c.intersect(&dev).unwrap_or_default()));
    }

    fn visible(&self) -> Option<Rect> {
        Some(self.ctm.invert()?.map_rect(&self.clip?))
    }

    fn fill_path(&mut self, path: &Path, color: Color) {
        let Some(p) = kpath(path) else { return };
        let (paint, opacity) = kcolor(color);
        self.surface.set_stroke(None);
        self.surface.set_fill(Some(Fill { paint, opacity, rule: FillRule::NonZero }));
        self.surface.draw_path(&p);
    }

    fn stroke_path(&mut self, path: &Path, color: Color, width: f32) {
        let Some(p) = kpath(path) else { return };
        let (paint, opacity) = kcolor(color);
        self.surface.set_fill(None);
        self.surface.set_stroke(Some(Stroke { paint, width, opacity, line_cap: LineCap::Round, ..Stroke::default() }));
        self.surface.draw_path(&p);
        self.surface.set_stroke(None);
    }

    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color) {
        if run.text.is_empty() {
            return;
        }
        let (paint, opacity) = kcolor(color);
        self.surface.set_stroke(None);
        self.surface.set_fill(Some(Fill { paint, opacity, rule: FillRule::NonZero }));
        // One text object per font: fallback glyphs (CJK, symbols) come from other fonts.
        let mut i = 0;
        while i < run.glyphs.len() {
            let f = run.glyphs[i].font;
            let mut j = i;
            while j < run.glyphs.len() && run.glyphs[j].font == f {
                j += 1;
            }
            let (a, b) = (run.glyphs[i].cluster as usize, run.glyphs.get(j).map_or(run.text.len(), |g| g.cluster as usize));
            let font = self.fonts.entry(f).or_insert_with(|| krilla::text::Font::new(f.bytes().into(), f.index()).expect("font loads")).clone();
            self.surface.draw_text(Point::from_xy(x + run.glyphs[i].pen, baseline), font, run.size, &run.text[a.min(b)..b.max(a)], false, TextDirection::Auto);
            i = j;
        }
    }

    fn draw_image(&mut self, image: &Image, dest: Rect) {
        let img = match &image.png {
            Some(png) => krilla::image::Image::from_png(png.clone().into(), true).ok(),
            None => Some(krilla::image::Image::from_rgba8(image.straight_rgba().into_owned(), image.width, image.height)),
        };
        let (Some(img), Some(size)) = (img, Size::from_wh(dest.w, dest.h)) else { return };
        self.surface.push_transform(&krilla::geom::Transform::from_translate(dest.x, dest.y));
        self.surface.draw_image(img, size);
        self.surface.pop();
    }
}
