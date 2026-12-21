//! Polylines stroked without tiny-skia: the stroke's outline is built the way tiny-skia's
//! stroker builds it (miter joins with a limit of 4, bevels past it, round caps, the inner
//! join through the pivot), then filled by a scanline rasteriser with the nonzero rule:
//! [`SUB`] sub-scanlines a pixel row, each crossed exactly where the outline's edges cross
//! it, with exact coverage along x. A pixel's coverage depends only on the geometry, never
//! on the target's bounds, so the pixels are the same in any band or partial repaint, and
//! the colour (a solid, or a linear or radial gradient) is evaluated per pixel. (An
//! accumulation rasteriser, exact in both directions, was tried first: it sums signed areas,
//! so where the outline overlaps itself inside one pixel, at a crossing of the curve, an
//! inner join or two caps on one point, it covered up to twice what the union covers.)
//!
//! Why: tiny-skia's stroker plus its supersampling filler cost 4.5 ms for the motion lab's
//! 1,200-point curve at 4K, and a path it rasterises must be drawn whole (its anti-aliasing
//! shifts when the target cuts a sloped edge), so that one stroke was the floor of the
//! banded frame. Here a band rasterises only the rows it owns.
//!
//! Where it differs from tiny-skia: coverage is exact along x and has 16 steps along y
//! where tiny-skia's supersampler has 4 and 4, and round caps are polygons with a sagitta
//! under 1/50 px instead of flattened conics. Same joins, same width, same place.

use crate::canvas::{Color, Fill, Path, PathEl, Transform};

/// Whether `stroke_polyline` draws this path under `ctm`: only moves and lines (one or more
/// subpaths, at least one with two or more lines, so separate segments stay on the thin-line
/// path), an axis-aligned uniform transform, and a device width up to [`MAX_WIDTH`].
pub(crate) fn polyline_ok(ctm: &Transform, path: &Path, width: f32) -> bool {
    let uniform = ctm.is_axis_aligned() && (ctm.sx.abs() - ctm.sy.abs()).abs() < 1e-4;
    let w = width * ctm.sx.abs();
    if !(uniform && w > 0.0 && w <= MAX_WIDTH && path.els.len() >= 3) {
        return false;
    }
    let mut run = 0;
    let mut long = false;
    for e in &path.els {
        match e {
            PathEl::Move(..) => run = 0,
            PathEl::Line(..) => {
                run += 1;
                long |= run >= 2;
            }
            _ => return false,
        }
    }
    long
}

/// The widest stroke (device pixels) this path takes: wide enough for the lab's 20-px gauge
/// arcs at 200 %; the few wider strokes an app draws can go through tiny-skia.
pub const MAX_WIDTH: f32 = 24.0;

/// A straight edge of the outline, device coordinates.
#[derive(Clone, Copy)]
struct Edge {
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
}

/// Builds the stroke's outline edges for one open subpath of device points, as tiny-skia's
/// stroker would (outer side forward, end cap, inner side back through each pivot, start
/// cap). `h` is half the width. Consecutive equal points are skipped first; a subpath left
/// with no segment becomes a dot of radius `h` (round caps draw even a zero-length line).
fn outline(points: &[(f32, f32)], h: f32, out: &mut Vec<Edge>) {
    let mut pts: Vec<(f32, f32)> = Vec::with_capacity(points.len());
    for &p in points {
        if pts.last().is_none_or(|q: &(f32, f32)| (q.0 - p.0).abs() > 1e-4 || (q.1 - p.1).abs() > 1e-4) {
            pts.push(p);
        }
    }
    if pts.len() < 2 {
        if let Some(&(x, y)) = pts.first() {
            circle(x, y, h, out);
        }
        return;
    }
    // Unit direction and left normal of each segment.
    let n = pts.len() - 1;
    let mut dir = Vec::with_capacity(n);
    for i in 0..n {
        let (dx, dy) = (pts[i + 1].0 - pts[i].0, pts[i + 1].1 - pts[i].1);
        let len = (dx * dx + dy * dy).sqrt();
        dir.push((dx / len, dy / len));
    }
    let normal = |d: (f32, f32)| (-d.1, d.0);
    let mut outer: Vec<(f32, f32)> = Vec::with_capacity(2 * n + 4);
    let mut inner: Vec<(f32, f32)> = Vec::with_capacity(3 * n + 4);
    // "Outer" and "inner" are relative to the first segment's left side; at each join the
    // side that is outside the turn gets the join, the other the pivot notch.
    let nl = normal(dir[0]);
    outer.push((pts[0].0 + nl.0 * h, pts[0].1 + nl.1 * h));
    inner.push((pts[0].0 - nl.0 * h, pts[0].1 - nl.1 * h));
    for i in 0..n {
        let nn = normal(dir[i]);
        if i > 0 {
            join(pts[i], normal(dir[i - 1]), nn, h, &mut outer, &mut inner);
        }
        outer.push((pts[i + 1].0 + nn.0 * h, pts[i + 1].1 + nn.1 * h));
        inner.push((pts[i + 1].0 - nn.0 * h, pts[i + 1].1 - nn.1 * h));
    }
    // One closed contour: outer forward, round cap at the end, inner backward, cap at the start.
    let mut contour: Vec<(f32, f32)> = Vec::with_capacity(outer.len() + inner.len() + 64);
    contour.extend_from_slice(&outer);
    let last_n = normal(dir[n - 1]);
    arc(pts[n], (last_n.0 * h, last_n.1 * h), (dir[n - 1].0 * h, dir[n - 1].1 * h), &mut contour);
    contour.extend(inner.iter().rev());
    let first_n = normal(dir[0]);
    arc(pts[0], (-first_n.0 * h, -first_n.1 * h), (-dir[0].0 * h, -dir[0].1 * h), &mut contour);
    for w in contour.windows(2) {
        out.push(Edge { x0: w[0].0, y0: w[0].1, x1: w[1].0, y1: w[1].1 });
    }
    let (a, b) = (contour[contour.len() - 1], contour[0]);
    out.push(Edge { x0: a.0, y0: a.1, x1: b.0, y1: b.1 });
}

/// tiny-skia's miter limit, and 1/4096: its "nearly zero".
const INV_MITER_LIMIT: f32 = 0.25;
const NEARLY_ZERO: f32 = 1.0 / 4096.0;

/// The join at `pivot` between a segment with unit left normal `before` and one with
/// `after`, tiny-skia's `miter_joiner`: nothing for a nearly straight join; a bevel for a
/// nearly reversed one or past the miter limit; else the miter point. The side outside the
/// turn gets it; the inner side goes through the pivot (`handle_inner_join`).
fn join(pivot: (f32, f32), before: (f32, f32), after: (f32, f32), h: f32, outer: &mut Vec<(f32, f32)>, inner: &mut Vec<(f32, f32)>) {
    let dot = before.0 * after.0 + before.1 * after.1;
    if (1.0 - dot).abs() <= NEARLY_ZERO {
        return;
    }
    // The normals here are (-dy, dx), the right-hand side of travel on screen (y down); a
    // right turn (the cross product of the directions, equal to that of the normals, is
    // positive) has its outside on the other side.
    let right_turn = before.0 * after.1 > before.1 * after.0;
    let (out, inn, sign) = if right_turn { (inner, outer, -1.0) } else { (outer, inner, 1.0) };
    let after_s = (after.0 * h * sign, after.1 * h * sign);
    let nearly_180 = (1.0 + dot).abs() <= NEARLY_ZERO;
    let sin_half = ((1.0 + dot) / 2.0).max(0.0).sqrt();
    if nearly_180 || sin_half < INV_MITER_LIMIT {
        // A bevel: straight to the next segment's offset point.
        out.push((pivot.0 + after_s.0, pivot.1 + after_s.1));
    } else {
        let mid = (before.0 + after.0, before.1 + after.1);
        let len = (mid.0 * mid.0 + mid.1 * mid.1).sqrt();
        let k = h / sin_half / len * sign;
        // The miter point replaces the previous segment's end point on this side.
        out.pop();
        out.push((pivot.0 + mid.0 * k, pivot.1 + mid.1 * k));
    }
    inn.push(pivot);
    inn.push((pivot.0 - after_s.0, pivot.1 - after_s.1));
}

/// A half circle around `c` from `c + n` through `c + d` to `c - n` (`n` and `d` are the
/// radius along the normal and along the direction of travel), as points after the first.
fn arc(c: (f32, f32), n: (f32, f32), d: (f32, f32), out: &mut Vec<(f32, f32)>) {
    let r = (n.0 * n.0 + n.1 * n.1).sqrt();
    // Segments for a sagitta under 1/50 px: r(1 - cos(a/2)) < 0.02.
    let steps = if r <= 0.02 { 2 } else { ((std::f32::consts::PI / (2.0 * (1.0 - 0.02 / r).clamp(-1.0, 1.0).acos())).ceil() as usize).clamp(2, 64) };
    for i in 1..=steps {
        let a = std::f32::consts::PI * i as f32 / steps as f32;
        let (ca, sa) = (a.cos(), a.sin());
        out.push((c.0 + n.0 * ca + d.0 * sa, c.1 + n.1 * ca + d.1 * sa));
    }
}

/// A full circle (a dot for a zero-length line with round caps).
fn circle(x: f32, y: f32, r: f32, out: &mut Vec<Edge>) {
    let mut pts = vec![(x + r, y)];
    arc((x, y), (r, 0.0), (0.0, r), &mut pts);
    pts.pop();
    arc((x, y), (-r, 0.0), (0.0, -r), &mut pts);
    for w in pts.windows(2) {
        out.push(Edge { x0: w[0].0, y0: w[0].1, x1: w[1].0, y1: w[1].1 });
    }
}

/// How the stroke is coloured, in device space.
enum Paint {
    Solid([u32; 4]),
    /// Linear: t = a·x + b·y + c at device pixel centres; stops unpremultiplied 0..1.
    Linear { a: f32, b: f32, c: f32, stops: Vec<(f32, [f32; 4])> },
    /// Radial: t = |p - center| / radius in device space.
    Radial { cx: f32, cy: f32, inv_r: f32, stops: Vec<(f32, [f32; 4])> },
}

impl Paint {
    fn new(fill: &Fill, ctm: &Transform, swap: bool) -> Option<Paint> {
        let to_f = |c: Color| {
            let (r, b) = if swap { (c.b, c.r) } else { (c.r, c.b) };
            [r as f32 / 255.0, c.g as f32 / 255.0, b as f32 / 255.0, c.a as f32 / 255.0]
        };
        let stops_of = |v: &[(f32, Color)]| -> Vec<(f32, [f32; 4])> {
            let mut s: Vec<(f32, [f32; 4])> = v.iter().map(|(o, c)| (o.clamp(0.0, 1.0), to_f(*c))).collect();
            s.sort_by(|a, b| a.0.total_cmp(&b.0));
            s
        };
        Some(match fill {
            Fill::Solid(c) => Paint::Solid(premul(*c, swap)),
            Fill::Linear { from, to, stops } => {
                if stops.is_empty() {
                    return None;
                }
                // t(p) for a user-space point: (p - from)·(to - from) / |to - from|²; the
                // device pixel centre maps back through the inverse transform.
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let d2 = dx * dx + dy * dy;
                if d2 <= 0.0 {
                    let c = stops.last().unwrap().1;
                    return Some(Paint::Solid(premul(c, swap)));
                }
                let inv = ctm.invert()?;
                // user = (inv.sx·x + inv.tx, inv.sy·y + inv.ty) for axis-aligned transforms.
                let a = inv.sx * dx / d2;
                let b = inv.sy * dy / d2;
                let c = ((inv.tx - from.0) * dx + (inv.ty - from.1) * dy) / d2;
                Paint::Linear { a, b, c, stops: stops_of(stops) }
            }
            Fill::Radial { center, radius, stops } => {
                if stops.is_empty() || *radius <= 0.0 {
                    return None;
                }
                let (cx, cy) = ctm.apply(center.0, center.1);
                Paint::Radial { cx, cy, inv_r: 1.0 / (radius * ctm.sx.abs()), stops: stops_of(stops) }
            }
        })
    }

    /// The premultiplied colour at device pixel (x, y) (its centre).
    #[inline]
    fn at(&self, x: i32, y: i32) -> [u32; 4] {
        match self {
            Paint::Solid(s) => *s,
            Paint::Linear { a, b, c, stops } => {
                let t = a * (x as f32 + 0.5) + b * (y as f32 + 0.5) + c;
                gradient(stops, t)
            }
            Paint::Radial { cx, cy, inv_r, stops } => {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                gradient(stops, (dx * dx + dy * dy).sqrt() * inv_r)
            }
        }
    }
}

/// A colour as premultiplied bytes in the target's channel order.
fn premul(c: Color, swap: bool) -> [u32; 4] {
    let a = c.a as u32;
    let m = |v: u8| (v as u32 * a + 127) / 255;
    if swap {
        [m(c.b), m(c.g), m(c.r), a]
    } else {
        [m(c.r), m(c.g), m(c.b), a]
    }
}

/// The gradient's colour at `t` (pad spread), interpolated unpremultiplied as tiny-skia
/// does, then premultiplied and rounded to bytes.
#[inline]
fn gradient(stops: &[(f32, [f32; 4])], t: f32) -> [u32; 4] {
    let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
    let c = if t <= stops[0].0 {
        stops[0].1
    } else if t >= stops[stops.len() - 1].0 {
        stops[stops.len() - 1].1
    } else {
        let i = stops.partition_point(|s| s.0 <= t);
        let (s0, s1) = (&stops[i - 1], &stops[i]);
        let f = if s1.0 > s0.0 { (t - s0.0) / (s1.0 - s0.0) } else { 0.0 };
        [s0.1[0] + (s1.1[0] - s0.1[0]) * f, s0.1[1] + (s1.1[1] - s0.1[1]) * f, s0.1[2] + (s1.1[2] - s0.1[2]) * f, s0.1[3] + (s1.1[3] - s0.1[3]) * f]
    };
    let a = c[3];
    let q = |v: f32| (v * a * 255.0 + 0.5) as u32;
    [q(c[0]), q(c[1]), q(c[2]), (a * 255.0 + 0.5) as u32]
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

/// One row's coverage, the crossings of a sub-scanline, the active edges and the touched blocks.
type Row = (Vec<f32>, Vec<(f32, f32, usize)>, Vec<usize>, Vec<bool>);
thread_local! {
    /// The buffers of one row, kept between strokes.
    static ROW: std::cell::RefCell<Row> = const { std::cell::RefCell::new((Vec::new(), Vec::new(), Vec::new(), Vec::new())) };
}

/// Frees this thread's row buffers ([`crate::pool::on_idle`]).
pub(crate) fn trim_thread() {
    ROW.with(|r| *r.borrow_mut() = Default::default());
}

/// Sub-scanlines a pixel row (coverage steps along y); along x the coverage is exact.
pub const SUB: usize = 16;

/// Pixels per block flagged as touched (a shift: 16 pixels), for the blend pass to skip.
const BLOCK: usize = 4;

/// An outline edge prepared for scanning: `y0 < y1`, `dir` the winding it adds (+1 down).
#[derive(Clone, Copy)]
struct Scan {
    x0: f32,
    y0: f32,
    y1: f32,
    dxdy: f32,
    dir: f32,
}

/// Strokes `path` (logical coordinates) under `ctm` into `data` (`stride` bytes a row, the
/// target's channel order), inside the device clip `(x0, y0, x1, y1)`, `width` logical
/// pixels wide, round caps, coloured by `fill`. The caller checked [`polyline_ok`].
#[allow(clippy::too_many_arguments)]
pub(crate) fn stroke_polyline(path: &Path, ctm: &Transform, width: f32, fill: &Fill, swap: bool, data: &mut [u8], stride: usize, clip: (i32, i32, i32, i32)) {
    let Some(paint) = Paint::new(fill, ctm, swap) else { return };
    if let Paint::Solid(s) = &paint {
        if s[3] == 0 {
            return;
        }
    }
    let h = width * ctm.sx.abs() / 2.0;
    // The outline, in device space.
    let mut edges: Vec<Edge> = Vec::with_capacity(path.els.len() * 3 + 64);
    let mut pts: Vec<(f32, f32)> = Vec::new();
    let (mut bx0, mut by0, mut bx1, mut by1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    // A subpath with a line draws (a zero-length one as a dot, like tiny-skia with round
    // caps); a move on its own draws nothing.
    for e in &path.els {
        match *e {
            PathEl::Move(x, y) => {
                if pts.len() >= 2 {
                    outline(&pts, h, &mut edges);
                }
                pts.clear();
                pts.push(ctm.apply(x, y));
            }
            PathEl::Line(x, y) => pts.push(ctm.apply(x, y)),
            _ => {}
        }
        if let Some(&(x, y)) = pts.last() {
            bx0 = bx0.min(x);
            by0 = by0.min(y);
            bx1 = bx1.max(x);
            by1 = by1.max(y);
        }
    }
    if pts.len() >= 2 {
        outline(&pts, h, &mut edges);
    }
    if edges.is_empty() {
        return;
    }
    // The region: the clip cut to the stroke's reach (half the width, miters up to four
    // halves, a pixel of anti-aliasing).
    let reach = h * 4.0 + 1.0;
    let (cx0, cy0, cx1, cy1) = clip;
    let rx0 = ((bx0 - reach).floor() as i32).max(cx0);
    let ry0 = ((by0 - reach).floor() as i32).max(cy0);
    let rx1 = ((bx1 + reach).ceil() as i32).min(cx1);
    let ry1 = ((by1 + reach).ceil() as i32).min(cy1);
    if rx0 >= rx1 || ry0 >= ry1 {
        return;
    }
    let scans = prepare(&edges);
    let w = (rx1 - rx0) as usize;
    ROW.with(|cell| {
        let mut cell = cell.borrow_mut();
        let (cov, crossings, active, blocks) = &mut *cell;
        cov.clear();
        cov.resize(w + 1, 0.0);
        blocks.clear();
        blocks.resize((w >> BLOCK) + 2, false);
        active.clear();
        let mut next = 0;
        for y in ry0..ry1 {
            let (lo, hi) = scan_row(&scans, y, rx0, w, &mut next, active, crossings, cov, blocks);
            if lo > hi {
                continue;
            }
            let line = &mut data[y as usize * stride..];
            // Only the blocks of pixels a span touched: a thin stroke covers a few pixels of
            // a row that may be a thousand wide.
            let (first, last) = (lo >> BLOCK, hi >> BLOCK);
            for (b, touched) in (first..).zip(&mut blocks[first..=last]) {
                if !std::mem::take(touched) {
                    continue;
                }
                // `scan_row` keeps `hi` under `w`, so a block starts inside the row.
                let from = b << BLOCK;
                for (i, cell) in (from..).zip(&mut cov[from..(from + (1 << BLOCK)).min(w)]) {
                    let c = std::mem::take(cell);
                    if c == 0.0 {
                        continue;
                    }
                    let q = (c.min(1.0) * 256.0 + 0.5) as u32;
                    if q > 0 {
                        let x = rx0 + i as i32;
                        let px = &mut line[x as usize * 4..][..4];
                        blend(px, &paint.at(x, y), q);
                    }
                }
            }
        }
    });
}

/// The edges sorted by their top, horizontal ones dropped.
fn prepare(edges: &[Edge]) -> Vec<Scan> {
    let mut v: Vec<Scan> = edges
        .iter()
        .filter(|e| (e.y1 - e.y0).abs() > 1e-9)
        .map(|e| {
            let (x0, y0, x1, y1, dir) = if e.y0 < e.y1 { (e.x0, e.y0, e.x1, e.y1, 1.0) } else { (e.x1, e.y1, e.x0, e.y0, -1.0) };
            Scan { x0, y0, y1, dxdy: (x1 - x0) / (y1 - y0), dir }
        })
        .collect();
    v.sort_by(|a, b| a.y0.total_cmp(&b.y0));
    v
}

/// Covers one pixel row `y` of a region starting at device column `rx0`, `w` wide:
/// [`SUB`] sub-scanlines, each crossed where the active edges cross it (its y is absolute,
/// the crossing's x comes from the edge's own end points, so a row gets the same numbers
/// in any target), the crossings sorted, the spans where the winding is nonzero added to
/// `cov` with exact coverage along x. `next` and `active` carry the scan from row to row
/// (`scans` is sorted by top; `active` is kept in the order of the last crossings, so the
/// next sort is of a nearly sorted list and cheap). Returns the touched range of `cov`.
#[allow(clippy::too_many_arguments)]
fn scan_row(scans: &[Scan], y: i32, rx0: i32, w: usize, next: &mut usize, active: &mut Vec<usize>, crossings: &mut Vec<(f32, f32, usize)>, cov: &mut [f32], blocks: &mut [bool]) -> (usize, usize) {
    let (mut lo, mut hi) = (usize::MAX, 0usize);
    let part = 1.0 / SUB as f32;
    let wf = w as f32;
    for k in 0..SUB {
        let sy = y as f32 + (k as f32 + 0.5) * part;
        while *next < scans.len() && scans[*next].y0 <= sy {
            active.push(*next);
            *next += 1;
        }
        active.retain(|&i| scans[i].y1 > sy);
        crossings.clear();
        for &i in active.iter() {
            let e = &scans[i];
            crossings.push((e.x0 + (sy - e.y0) * e.dxdy - rx0 as f32, e.dir, i));
        }
        if crossings.len() < 2 {
            continue;
        }
        crossings.sort_by(|a, b| a.0.total_cmp(&b.0));
        active.clear();
        active.extend(crossings.iter().map(|c| c.2));
        let mut wind = 0.0f32;
        for c in 0..crossings.len() - 1 {
            wind += crossings[c].1;
            if wind == 0.0 {
                continue;
            }
            let xa = crossings[c].0.max(0.0);
            let xb = crossings[c + 1].0.min(wf);
            if xb <= xa {
                continue;
            }
            let ia = xa as usize;
            let ib = (xb.ceil() as usize).max(ia + 1) - 1;
            if ia == ib {
                cov[ia] += (xb - xa) * part;
            } else {
                cov[ia] += (ia as f32 + 1.0 - xa) * part;
                for v in &mut cov[ia + 1..ib] {
                    *v += part;
                }
                cov[ib] += (xb - ib as f32) * part;
            }
            for b in &mut blocks[ia >> BLOCK..=ib >> BLOCK] {
                *b = true;
            }
            lo = lo.min(ia);
            hi = hi.max(ib);
        }
    }
    (lo, hi.min(w.saturating_sub(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Coverage of a `w`x`h` picture of `edges` as 0..1 per pixel, through the same scan
    /// `stroke_polyline` uses, rows `rows` of it (the whole picture by default).
    fn coverage(edges: &[Edge], w: usize, rows: std::ops::Range<i32>) -> Vec<f32> {
        let scans = prepare(edges);
        let (mut cov, mut crossings, mut active, mut next) = (vec![0.0f32; w + 1], Vec::new(), Vec::new(), 0);
        let mut blocks = vec![false; (w >> BLOCK) + 2];
        let mut out = Vec::new();
        for y in rows {
            scan_row(&scans, y, 0, w, &mut next, &mut active, &mut crossings, &mut cov, &mut blocks);
            blocks.iter_mut().for_each(|b| *b = false);
            out.extend(cov[..w].iter().map(|c| c.min(1.0)));
            cov.iter_mut().for_each(|c| *c = 0.0);
        }
        out
    }

    fn polygon(pts: &[(f32, f32)]) -> Vec<Edge> {
        (0..pts.len()).map(|i| { let (a, b) = (pts[i], pts[(i + 1) % pts.len()]); Edge { x0: a.0, y0: a.1, x1: b.0, y1: b.1 } }).collect()
    }

    #[test]
    fn the_filler_gives_exact_areas_and_the_union_of_overlaps() {
        // A rectangle with fractional edges: 0.25 at the left column, 0.5 at the right,
        // 0.75 on the top row, 1 inside (its edges fall on sub-scanlines).
        let cov = coverage(&polygon(&[(1.75, 1.25), (5.5, 1.25), (5.5, 4.0), (1.75, 4.0)]), 8, 0..6);
        let at = |x: usize, y: usize| cov[y * 8 + x];
        assert!((at(1, 2) - 0.25).abs() < 1e-5 && (at(5, 2) - 0.5).abs() < 1e-5 && (at(3, 2) - 1.0).abs() < 1e-5);
        assert!((at(3, 1) - 0.75).abs() < 1e-5 && (at(1, 1) - 0.1875).abs() < 1e-5);
        assert!(at(0, 2) == 0.0 && at(6, 2) == 0.0 && at(3, 4) == 0.0);
        // A triangle: half of each cell its diagonal crosses, the total its area.
        let cov = coverage(&polygon(&[(0.0, 0.0), (4.0, 0.0), (0.0, 4.0)]), 6, 0..6);
        let total: f32 = cov.iter().sum();
        assert!((total - 8.0).abs() < 1e-4, "area {total}");
        assert!((cov[0] - 1.0).abs() < 1e-5 && (cov[3] - 0.5).abs() < 1e-5 && (cov[6 + 2] - 0.5).abs() < 1e-5);
        // Two squares overlapping in the same pixels, one contour each: the union, not the
        // sum (nonzero winding).
        let mut e = polygon(&[(1.0, 1.0), (3.5, 1.0), (3.5, 3.0), (1.0, 3.0)]);
        e.extend(polygon(&[(2.5, 1.0), (5.0, 1.0), (5.0, 3.0), (2.5, 3.0)]));
        let cov = coverage(&e, 7, 0..4);
        assert!((cov[7 + 3] - 1.0).abs() < 1e-5 && (cov[7 + 2] - 1.0).abs() < 1e-5, "{:?}", &cov[7..14]);
        // Edges left of the picture still count: cover reaches the pixels to their right.
        let cov = coverage(&polygon(&[(-6.0, 0.0), (10.0, 0.0), (10.0, 2.0), (-6.0, 2.0)]), 4, 0..4);
        assert!(cov[..8].iter().all(|c| (c - 1.0).abs() < 1e-6) && cov[8..].iter().all(|&c| c == 0.0));
    }

    #[test]
    fn a_row_is_the_same_whichever_target_holds_it() {
        // Rows 3..5 of a shape scanned alone (a band) equal the same rows of the whole.
        let edges = polygon(&[(0.3, 0.7), (7.9, 2.2), (6.1, 7.6), (1.2, 5.9)]);
        let whole = coverage(&edges, 9, 0..8);
        let band = coverage(&edges, 9, 3..5);
        assert_eq!(&whole[3 * 9..5 * 9], &band[..]);
    }

    #[test]
    fn joins_follow_tiny_skia_s_rules() {
        let mut edges = Vec::new();
        // A right angle: the outer corner is a miter point at (11, -1) in math terms (here
        // screen coordinates, y down): the outline has a vertex at the corner's outer point.
        outline(&[(0.0, 10.0), (10.0, 10.0), (10.0, 0.0)], 1.0, &mut edges);
        let has = |edges: &[Edge], p: (f32, f32)| edges.iter().any(|e| (e.x0 - p.0).abs() < 1e-4 && (e.y0 - p.1).abs() < 1e-4);
        assert!(has(&edges, (11.0, 11.0)), "miter point");
        assert!(has(&edges, (10.0, 10.0)), "the inner side passes through the pivot");
        // A hairpin (nearly 180 degrees): a bevel, no miter point far away.
        edges.clear();
        outline(&[(0.0, 0.0), (10.0, 0.0), (0.0, 0.5)], 1.0, &mut edges);
        assert!(edges.iter().all(|e| e.x0 <= 11.5 && e.x0 >= -1.5), "a bevel stays within the stroke's reach");
        // A shallow turn: no join at all (tiny-skia's NearlyLine), the sides just continue.
        edges.clear();
        outline(&[(0.0, 0.0), (10.0, 0.0), (20.0, 0.001)], 1.0, &mut edges);
        assert_eq!(edges.iter().filter(|e| (e.x0 - 10.0).abs() < 1e-3).count(), 2, "only the two sides' end points at x = 10, no pivot or miter");
        assert!(!has(&edges, (10.0, 0.0)));
    }
}
