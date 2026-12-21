//! A display list: one damaged rectangle's drawing recorded as plain data on the window's
//! thread (the app's paint closures run once, as before), then rasterised tile by tile on the
//! pool ([`crate::pool`]) by replaying it into each tile's own pixels
//! ([`crate::skia::render_rects`]).
//!
//! The pixels are the ones direct drawing gives: a replay makes the same `SkiaCanvas` calls
//! with the same arguments, only on another thread and into a smaller target, which is what
//! a partial repaint already does. Cached pictures and images are resolved while recording
//! (they need the window's thread), so a tile only copies them. Each command carries its
//! device bounds, and a tile skips the commands that cannot touch it.

use crate::canvas::{Canvas, Color, Fill, Image, Path, Rect, Transform};
use crate::skia::{self, Clip, SkiaCanvas, TextRendering};
use crate::text::{Font, Glyph, TextRun};
use std::sync::Arc;
use std::time::Instant;
use tiny_skia as sk;

pub(crate) enum Cmd {
    Save,
    Restore,
    Concat(Transform),
    Clip(Rect),
    /// A paint node's drawing starts (its id, non-zero) or ends (zero): `Ui::paint_node`
    /// brackets each node with `cache_scope`, so the replay can time each node's pixels.
    Scope(u64),
    FillRect(Rect, Color),
    FillRoundRect(Rect, f32, Color),
    StrokeRoundRect(Rect, f32, Color, f32),
    Line(f32, f32, f32, f32, Color, f32),
    FillPath(Path, Fill),
    StrokePath(Path, Fill, f32),
    /// A run of text: its glyphs are `Recording::glyphs[glyphs]`, the rest is what drawing
    /// needs of the run (font, size, width), then x, baseline and colour.
    Text { font: Font, size: f32, width: f32, glyphs: std::ops::Range<u32>, x: f32, baseline: f32, color: Color },
    /// A premultiplied image, scaled into the rectangle.
    Image(Arc<sk::Pixmap>, Rect),
    /// A cached picture at a device position.
    Picture(Arc<sk::Pixmap>, i32, i32),
}

pub(crate) struct Op {
    /// Device pixels the command can touch (everything, for state changes).
    pub bounds: Rect,
    pub cmd: Cmd,
    /// The transform and clip in force when it was recorded, and the paint node drawing.
    pub ctm: Transform,
    pub clip: Clip,
    pub node: u64,
    /// Drawn by tiny-skia's path rasteriser, whose anti-aliasing changes when the target
    /// cuts the path (its supersampler quantises edges to a quarter pixel after clipping
    /// them); such a command crossing a band boundary is rasterised whole, once, into the
    /// scratch `draw_in_clip` would use, and the bands copy it ([`rasterise`]). Rectangles,
    /// thin lines, glyphs and pictures are pixel-exact under any cut.
    pub path: bool,
}

pub(crate) struct Recording {
    pub ops: Vec<Op>,
    /// Every text command's glyphs, one after the other: one buffer for the recording, where
    /// a copy of each run (its own `Vec`) was an allocation per text command per frame. Not
    /// shared with the tree's runs: `TextRun::glyphs` is a public `Vec`, and a run handed
    /// to `draw_text` may be a temporary (a shortened label, a chart's axis value).
    pub glyphs: Vec<Glyph>,
    /// The window thread's text settings, for the replaying threads.
    pub text: TextRendering,
}

const ALWAYS: Rect = Rect { x: -1.0e9, y: -1.0e9, w: 2.0e9, h: 2.0e9 };

/// A [`Canvas`] that records. Its transform and clip follow `SkiaCanvas` exactly, so what it
/// culls and how it resolves cached pictures is what direct drawing would do.
pub(crate) struct Recorder {
    ops: Vec<Op>,
    glyphs: Vec<Glyph>,
    ctm: Transform,
    clip: Clip,
    stack: Vec<(Transform, Clip)>,
    swap: bool,
    scope: u64,
}

impl Recorder {
    /// `base` maps logical pixels to the target's device pixels; `clip` is the rectangle
    /// being repainted, in device pixels.
    pub fn new(base: Transform, clip: Clip, swap_rb: bool) -> Recorder {
        Recorder { ops: Vec::with_capacity(1024), glyphs: Vec::new(), ctm: base, clip, stack: Vec::new(), swap: swap_rb, scope: 0 }
    }

    pub fn finish(self) -> Recording {
        Recording { ops: self.ops, glyphs: self.glyphs, text: skia::text_rendering() }
    }

    fn clip_f(&self) -> Rect {
        skia::clip_rect_f(self.clip)
    }

    fn push(&mut self, bounds: Rect, cmd: Cmd) {
        self.ops.push(Op { bounds, cmd, ctm: self.ctm, clip: self.clip, node: self.scope, path: false });
    }

    fn push_path(&mut self, bounds: Rect, cmd: Cmd) {
        self.ops.push(Op { bounds, cmd, ctm: self.ctm, clip: self.clip, node: self.scope, path: true });
    }

    /// Whether `SkiaCanvas` strokes this with tiny-skia (not its own segment or polyline
    /// fast paths, which are exact under any cut).
    fn slow_stroke(&self, path: &Path, width: f32) -> bool {
        !skia::thin_segments_ok(&self.ctm, path, width) && !crate::stroke::polyline_ok(&self.ctm, path, width)
    }

    /// Device bounds of a drawn shape, `grow` device pixels larger on each side.
    fn dev(&self, r: &Rect, grow: f32) -> Rect {
        self.ctm.map_rect(r).inset(-grow, -grow, -grow, -grow)
    }

    /// A stroke's reach beyond its path in device pixels: miter joins (limit 4) can stick out
    /// twice the width, plus a pixel of anti-aliasing.
    fn stroke_grow(&self, width: f32) -> f32 {
        width * self.ctm.sx.abs().max(self.ctm.sy.abs()) * 2.0 + 1.0
    }
}

impl Canvas for Recorder {
    fn pixel_grid(&self) -> Option<Transform> {
        crate::canvas::upright(&self.ctm)
    }

    fn as_dyn(&mut self) -> &mut dyn Canvas {
        self
    }

    fn cache_scope(&mut self, scope: u64) {
        self.scope = scope;
        self.push(ALWAYS, Cmd::Scope(scope));
    }

    fn draw_cached(&mut self, key: u64, r: Rect, draw: &dyn Fn(&mut dyn Canvas, Rect)) {
        match skia::cached_picture(self.scope, key, r, self.ctm, self.clip_f(), self.swap, draw) {
            Ok(Some((pm, x0, y0))) => {
                let b = Rect::new(x0 as f32, y0 as f32, pm.width() as f32, pm.height() as f32);
                self.push(b, Cmd::Picture(pm, x0, y0));
            }
            Ok(None) => {}
            Err(()) => draw(self, r),
        }
    }

    fn save(&mut self) {
        self.stack.push((self.ctm, self.clip));
        self.push(ALWAYS, Cmd::Save);
    }

    fn restore(&mut self) {
        if let Some((t, c)) = self.stack.pop() {
            self.ctm = t;
            self.clip = c;
        }
        self.push(ALWAYS, Cmd::Restore);
    }

    fn concat(&mut self, t: &Transform) {
        self.ctm = self.ctm.then(t);
        self.push(ALWAYS, Cmd::Concat(*t));
    }

    fn clip_rect(&mut self, r: Rect) {
        self.clip = skia::clip_with(self.clip, &self.ctm, r);
        self.push(ALWAYS, Cmd::Clip(r));
    }

    fn visible(&self) -> Option<Rect> {
        let inv = self.ctm.invert()?;
        Some(inv.map_rect(&self.clip_f()))
    }

    fn fill_rect(&mut self, r: Rect, color: Color) {
        let b = self.dev(&r, 1.0);
        if self.ctm.is_axis_aligned() {
            self.push(b, Cmd::FillRect(r, color));
        } else {
            self.push_path(b, Cmd::FillRect(r, color));
        }
    }

    fn fill_round_rect(&mut self, r: Rect, radius: f32, color: Color) {
        let b = self.dev(&r, 1.0);
        if radius <= 0.0 {
            return self.fill_rect(r, color);
        }
        self.push_path(b, Cmd::FillRoundRect(r, radius, color));
    }

    fn stroke_round_rect(&mut self, r: Rect, radius: f32, color: Color, width: f32) {
        let b = self.dev(&r, self.stroke_grow(width));
        self.push_path(b, Cmd::StrokeRoundRect(r, radius, color, width));
    }

    fn line(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: Color, width: f32) {
        let r = Rect::new(x0.min(x1), y0.min(y1), (x1 - x0).abs(), (y1 - y0).abs());
        let b = self.dev(&r, self.stroke_grow(width));
        let mut p = Path::new();
        p.move_to(x0, y0).line_to(x1, y1);
        if self.slow_stroke(&p, width) {
            self.push_path(b, Cmd::Line(x0, y0, x1, y1, color, width));
        } else {
            self.push(b, Cmd::Line(x0, y0, x1, y1, color, width));
        }
    }

    fn fill_path(&mut self, path: &Path, color: Color) {
        let b = self.dev(&path.bounds(), 1.0);
        self.push_path(b, Cmd::FillPath(path.clone(), Fill::Solid(color)));
    }

    fn stroke_path(&mut self, path: &Path, color: Color, width: f32) {
        let b = self.dev(&path.bounds(), self.stroke_grow(width));
        if self.slow_stroke(path, width) {
            self.push_path(b, Cmd::StrokePath(path.clone(), Fill::Solid(color), width));
        } else {
            self.push(b, Cmd::StrokePath(path.clone(), Fill::Solid(color), width));
        }
    }

    fn fill_path_with(&mut self, path: &Path, fill: &Fill) {
        let b = self.dev(&path.bounds(), 1.0);
        self.push_path(b, Cmd::FillPath(path.clone(), fill.clone()));
    }

    fn stroke_path_with(&mut self, path: &Path, fill: &Fill, width: f32) {
        let b = self.dev(&path.bounds(), self.stroke_grow(width));
        if crate::stroke::polyline_ok(&self.ctm, path, width) {
            self.push(b, Cmd::StrokePath(path.clone(), fill.clone(), width));
        } else {
            self.push_path(b, Cmd::StrokePath(path.clone(), fill.clone(), width));
        }
    }

    fn draw_text(&mut self, run: &TextRun, x: f32, baseline: f32, color: Color) {
        if run.glyphs.is_empty() {
            return;
        }
        // Generous: rotated text is filled as paths that may leave the run's box.
        let line = run.font.line_height_exact(run.size);
        let b = self.dev(&Rect::new(x - line, baseline - 2.0 * line, run.width + 2.0 * line, 3.0 * line), 2.0);
        if b.intersect(&self.clip_f()).is_none() {
            return;
        }
        // The glyphs and metrics are all drawing needs: the glyphs go to the end of the
        // recording's one buffer, the string is not copied.
        let at = self.glyphs.len() as u32;
        self.glyphs.extend_from_slice(&run.glyphs);
        let cmd = Cmd::Text { font: run.font, size: run.size, width: run.width, glyphs: at..self.glyphs.len() as u32, x, baseline, color };
        let t = self.ctm;
        if !t.is_axis_aligned() || (t.sx - t.sy).abs() > 1e-4 || t.sx <= 0.0 {
            self.push_path(b, cmd);
        } else {
            self.push(b, cmd);
        }
    }

    fn draw_image(&mut self, image: &Image, dest: Rect) {
        let b = self.dev(&dest, 1.0);
        if b.intersect(&self.clip_f()).is_none() {
            return;
        }
        if let Some(pm) = skia::image_pixmap(image, self.swap) {
            self.push(b, Cmd::Image(pm, dest));
        }
    }
}

/// Whether a path command's pixels stay exact when the target is cut at device row `y`:
/// tiny-skia's anti-aliasing only shifts for a *sloped* edge cut by the target, so a cut
/// through the straight sides of an axis-aligned rounded rectangle (below its top corners,
/// above its bottom ones, the stroke's reach included) changes nothing, and such a command
/// can be drawn band by band instead of whole. Anything else sloped or curved: false.
pub(crate) fn exact_cut(op: &Op, y: f32) -> bool {
    if !op.ctm.is_axis_aligned() {
        return false;
    }
    let (r, radius, reach) = match &op.cmd {
        Cmd::FillRoundRect(r, rad, _) => (r, *rad, 1.0),
        Cmd::StrokeRoundRect(r, rad, _, w) => (r, *rad, w * op.ctm.sx.abs().max(op.ctm.sy.abs()) / 2.0 + 1.0),
        _ => return false,
    };
    let d = op.ctm.map_rect(r);
    let rad = radius.min(r.w / 2.0).min(r.h / 2.0) * op.ctm.sx.abs().max(op.ctm.sy.abs());
    let (top, bottom) = (d.y + rad + reach, d.bottom() - rad - reach);
    y < d.y - reach || y > d.bottom() + reach || (y >= top && y <= bottom)
}

/// A command's kind and size for traces (`HYPERPANE_TRACE=jobs`).
pub(crate) fn cmd_name(cmd: &Cmd) -> String {
    match cmd {
        Cmd::FillRect(..) => "fill_rect".into(),
        Cmd::FillRoundRect(r, ..) => format!("fill_round_rect {}x{}", r.w as i32, r.h as i32),
        Cmd::StrokeRoundRect(r, ..) => format!("stroke_round_rect {}x{}", r.w as i32, r.h as i32),
        Cmd::Line(..) => "line".into(),
        Cmd::FillPath(p, f) => format!("fill_path {} els{}", p.els.len(), if matches!(f, Fill::Solid(_)) { "" } else { " gradient" }),
        Cmd::StrokePath(p, f, w) => format!("stroke_path {} els, {w} wide{}", p.els.len(), if matches!(f, Fill::Solid(_)) { "" } else { " gradient" }),
        Cmd::Text { .. } => "text".into(),
        Cmd::Image(..) => "image".into(),
        Cmd::Picture(..) => "picture".into(),
        Cmd::Save | Cmd::Restore | Cmd::Concat(_) | Cmd::Clip(_) | Cmd::Scope(_) => "state".into(),
    }
}

/// A path command rasterised whole: its pixels and their device position.
pub(crate) type Raster = (Arc<sk::Pixmap>, i32, i32);

/// Draws one command; `glyphs` is its recording's glyph buffer ([`Recording::glyphs`]).
fn draw_cmd(c: &mut SkiaCanvas, cmd: &Cmd, glyphs: &[Glyph]) {
    match cmd {
        Cmd::FillRect(r, col) => c.fill_rect(*r, *col),
        Cmd::FillRoundRect(r, rad, col) => c.fill_round_rect(*r, *rad, *col),
        Cmd::StrokeRoundRect(r, rad, col, w) => c.stroke_round_rect(*r, *rad, *col, *w),
        Cmd::Line(x0, y0, x1, y1, col, w) => c.line(*x0, *y0, *x1, *y1, *col, *w),
        Cmd::FillPath(p, fill) => match fill {
            Fill::Solid(col) => c.fill_path(p, *col),
            _ => c.fill_path_with(p, fill),
        },
        Cmd::StrokePath(p, fill, w) => match fill {
            Fill::Solid(col) => c.stroke_path(p, *col, *w),
            _ => c.stroke_path_with(p, fill, *w),
        },
        Cmd::Text { font, size, width, glyphs: g, x, baseline, color } => c.draw_glyphs(*font, *size, *width, &glyphs[g.start as usize..g.end as usize], *x, *baseline, *color),
        Cmd::Image(pm, dest) => c.draw_pixmap(pm, *dest),
        Cmd::Picture(..) | Cmd::Save | Cmd::Restore | Cmd::Concat(_) | Cmd::Clip(_) | Cmd::Scope(_) => {}
    }
}

/// Rasterises a path command on its own, into a transparent scratch of the region direct
/// drawing uses for it (its clip, cut to its bounds, a pixel larger: `SkiaCanvas::draw_in_clip`),
/// so copying the result into any band gives the pixels direct drawing gives. `None` when
/// nothing of it is inside its clip.
pub(crate) fn rasterise(op: &Op, glyphs: &[Glyph], swap: bool) -> Option<Raster> {
    let clip = skia::clip_rect_f(op.clip);
    let region = clip.intersect(&op.bounds)?;
    let (rx, ry) = (region.x.floor() as i32, region.y.floor() as i32);
    let (rw, rh) = ((region.right().ceil() as i32 - rx).max(1) as u32, (region.bottom().ceil() as i32 - ry).max(1) as u32);
    let mut pm = sk::Pixmap::new(rw, rh)?;
    {
        let t = Transform { tx: op.ctm.tx - rx as f32, ty: op.ctm.ty - ry as f32, ..op.ctm };
        let mut c = SkiaCanvas::new(pm.as_mut(), t, swap);
        draw_cmd(&mut c, &op.cmd, glyphs);
    }
    Some((Arc::new(pm), rx, ry))
}

/// A command's whole raster, for one that crosses a band boundary: made by whichever thread
/// first asks for it (a job of its own, started before the bands, or the first band that
/// reaches it), waited for by the others.
pub(crate) struct Slot {
    /// Whether this command needs a whole raster at all.
    pub crossing: bool,
    done: std::sync::OnceLock<Option<Raster>>,
}

impl Slot {
    pub fn new(crossing: bool) -> Slot {
        Slot { crossing, done: std::sync::OnceLock::new() }
    }

    /// The raster: made here if nobody has started it, else waited for (`OnceLock` parks the
    /// waiting thread until the one in the middle of it is done: no spinning, no CPU).
    pub fn get_or_make(&self, op: &Op, glyphs: &[Glyph], swap: bool) -> &Option<Raster> {
        self.done.get_or_init(|| rasterise(op, glyphs, swap))
    }

    /// Whether the raster is already made (a band can tell before it decides to wait).
    pub fn is_done(&self) -> bool {
        self.done.get().is_some()
    }
}

/// Replays `rec` into `c`, whose pixels are `tile` (device coordinates of the recording's
/// target; `c`'s pixel (0, 0) is the tile's corner), skipping commands that cannot touch it.
/// A crossing command (`slots[i].crossing`) is copied from its whole raster ([`Slot`]); with
/// no slots (one band: nothing crosses) every command is drawn.
/// Each paint node's milliseconds are appended to `times`; the time spent waiting for (or
/// making) a whole raster another band had not finished is added to `waited_ms`.
pub(crate) fn replay(rec: &Recording, slots: &[Slot], swap: bool, c: &mut SkiaCanvas, tile: Rect, times: &mut Vec<(u64, f32)>, waited_ms: &mut f32) {
    let mut node: Option<(u64, Instant)> = None;
    let (ox, oy) = (tile.x as i32, tile.y as i32);
    for (i, op) in rec.ops.iter().enumerate() {
        if op.bounds.intersect(&tile).is_none() {
            continue;
        }
        match &op.cmd {
            Cmd::Save => c.save(),
            Cmd::Restore => c.restore(),
            Cmd::Concat(t) => c.concat(t),
            Cmd::Clip(r) => c.clip_rect(*r),
            Cmd::Scope(s) => {
                if let Some((id, t)) = node.take() {
                    times.push((id, t.elapsed().as_secs_f32() * 1000.0));
                }
                if *s != 0 {
                    node = Some((*s, Instant::now()));
                }
                c.cache_scope(*s);
            }
            Cmd::Picture(pm, x0, y0) => c.blit_pixmap(pm, *x0 - ox, *y0 - oy),
            _ if slots.get(i).is_some_and(|s| s.crossing) => {
                let waiting = if slots[i].is_done() { None } else { Some(Instant::now()) };
                let r = slots[i].get_or_make(op, &rec.glyphs, swap);
                if let Some(t) = waiting {
                    *waited_ms += t.elapsed().as_secs_f32() * 1000.0;
                }
                if let Some((pm, x0, y0)) = r {
                    c.blit_pixmap(pm, *x0 - ox, *y0 - oy);
                }
            }
            cmd => draw_cmd(c, cmd, &rec.glyphs),
        }
    }
    if let Some((id, t)) = node.take() {
        times.push((id, t.elapsed().as_secs_f32() * 1000.0));
    }
}
