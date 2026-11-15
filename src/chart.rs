//! A bar chart drawn only through [`Canvas`], so the screen (tiny-skia) and a PDF page
//! (krilla) get it from the same code. Values and their labels come from the app; colours
//! and fonts from the [`Theme`].

use crate::canvas::{Canvas, Rect};
use crate::text::shape;
use crate::theme::Theme;

pub struct BarChart {
    /// Category labels under the bars.
    pub labels: Vec<String>,
    pub values: Vec<f64>,
    /// Shown above each bar.
    pub value_labels: Vec<String>,
    /// Formats a grid value for the y axis.
    pub axis_label: fn(f64) -> String,
}

/// 1, 2, 2.5 or 5 times a power of ten, at least `raw`.
pub fn nice_step(raw: f64) -> f64 {
    let p = 10f64.powf(raw.max(1e-9).log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0].iter().map(|m| m * p).find(|s| *s >= raw).unwrap_or(10.0 * p)
}

pub fn draw(c: &mut dyn Canvas, r: Rect, ch: &BarChart, th: &Theme) {
    let (left, bottom, top) = (46.0, 24.0, 20.0);
    let plot = Rect::new(r.x + left, r.y + top, r.w - left - 4.0, r.h - top - bottom);
    if plot.is_empty() || ch.values.is_empty() {
        return;
    }
    let max = ch.values.iter().copied().fold(f64::MIN, f64::max).max(1e-9);
    let step = nice_step(max / 4.0);
    let ticks = (max / step).ceil().max(1.0) as usize;
    let span = step * ticks as f64;
    let y_of = |v: f64| plot.bottom() - (v / span) as f32 * plot.h;

    // Grid and y labels.
    for t in 0..=ticks {
        let v = step * t as f64;
        let y = y_of(v).round() + 0.5;
        if t > 0 {
            c.line(plot.x, y, plot.right(), y, th.grid, 1.0);
        }
        let label = shape(th.font_numeric, 11.0, &(ch.axis_label)(v));
        c.draw_text(&label, plot.x - 8.0 - label.width, y + 4.0, th.muted);
    }
    // Bars, values and category labels.
    let slot = plot.w / ch.values.len() as f32;
    let bw = (slot * 0.52).min(56.0);
    for (i, &v) in ch.values.iter().enumerate() {
        let x = plot.x + slot * i as f32 + (slot - bw) / 2.0;
        let y = y_of(v.max(0.0));
        // Rounded top; the feet are squared off by the clip.
        c.save();
        c.clip_rect(Rect::new(x - 1.0, r.y, bw + 2.0, plot.bottom() - r.y));
        c.fill_round_rect(Rect::new(x, y, bw, plot.bottom() - y + 6.0), 4.0, th.accent);
        c.restore();
        if let Some(l) = ch.value_labels.get(i) {
            let value = shape(th.font_numeric_strong, 11.5, l);
            c.draw_text(&value, x + (bw - value.width) / 2.0, y - 6.0, th.ink);
        }
        if let Some(l) = ch.labels.get(i) {
            let label = shape(th.font, 12.0, l);
            c.draw_text(&label, x + (bw - label.width) / 2.0, plot.bottom() + 17.0, th.muted);
        }
    }
    c.line(plot.x, plot.bottom().round() + 0.5, plot.right(), plot.bottom().round() + 0.5, th.axis, 1.0);
}

/// One line of a [`LineChart`].
pub struct Series {
    pub values: Vec<f64>,
    pub color: crate::canvas::Color,
    /// Fill the area under the line with this alpha (0: no fill).
    pub area_alpha: u8,
}

/// Lines over a shared x axis (evenly spaced samples), with a y grid and labels. Drawn only
/// through [`Canvas`], like the bar chart.
pub struct LineChart {
    pub series: Vec<Series>,
    /// Formats a grid value for the y axis.
    pub axis_label: fn(f64) -> String,
    /// The y axis starts at zero (otherwise at the data's minimum, rounded down).
    pub from_zero: bool,
}

pub fn draw_lines(c: &mut dyn Canvas, r: Rect, ch: &LineChart, th: &Theme) {
    let (left, bottom, top) = (46.0, 8.0, 10.0);
    let plot = Rect::new(r.x + left, r.y + top, r.w - left - 4.0, r.h - top - bottom);
    let n = ch.series.iter().map(|s| s.values.len()).max().unwrap_or(0);
    if plot.is_empty() || n < 2 {
        return;
    }
    let all = ch.series.iter().flat_map(|s| s.values.iter().copied());
    let (lo, hi) = all.fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    let raw_lo = if ch.from_zero { 0.0f64.min(lo) } else { lo };
    let step = nice_step(((hi - raw_lo).max(1e-9)) / 4.0);
    let base = (raw_lo / step).floor() * step;
    let ticks = ((hi - base) / step).ceil().max(1.0) as usize;
    let span = step * ticks as f64;
    let y_of = |v: f64| plot.bottom() - ((v - base) / span) as f32 * plot.h;
    let x_of = |i: usize| plot.x + plot.w * i as f32 / (n - 1) as f32;
    for t in 0..=ticks {
        let v = base + step * t as f64;
        let y = y_of(v).round() + 0.5;
        c.line(plot.x, y, plot.right(), y, if t == 0 { th.axis } else { th.grid }, 1.0);
        let label = shape(th.font_numeric, 11.0, &(ch.axis_label)(v));
        c.draw_text(&label, plot.x - 8.0 - label.width, y + 4.0, th.muted);
    }
    for s in &ch.series {
        if s.values.len() < 2 {
            continue;
        }
        let mut line = crate::canvas::Path::new();
        for (i, &v) in s.values.iter().enumerate() {
            let (x, y) = (x_of(i), y_of(v));
            if i == 0 {
                line.move_to(x, y);
            } else {
                line.line_to(x, y);
            }
        }
        if s.area_alpha > 0 {
            let mut area = line.clone();
            area.line_to(x_of(s.values.len() - 1), plot.bottom()).line_to(plot.x, plot.bottom()).close();
            c.fill_path(&area, s.color.alpha(s.area_alpha));
        }
        c.stroke_path(&line, s.color, 1.75);
    }
}

/// A sparkline: one series, no axes, filling `r`.
pub fn draw_sparkline(c: &mut dyn Canvas, r: Rect, values: &[f64], color: crate::canvas::Color) {
    if values.len() < 2 || r.is_empty() {
        return;
    }
    let (lo, hi) = values.iter().fold((f64::MAX, f64::MIN), |(a, b), &v| (a.min(v), b.max(v)));
    let span = (hi - lo).max(1e-9);
    let mut p = crate::canvas::Path::new();
    for (i, &v) in values.iter().enumerate() {
        let x = r.x + r.w * i as f32 / (values.len() - 1) as f32;
        let y = r.bottom() - 1.0 - ((v - lo) / span) as f32 * (r.h - 2.0);
        if i == 0 {
            p.move_to(x, y);
        } else {
            p.line_to(x, y);
        }
    }
    c.stroke_path(&p, color, 1.5);
}

#[cfg(test)]
mod tests {
    #[test]
    fn steps_are_round() {
        assert_eq!(super::nice_step(6077.0), 10000.0);
        assert_eq!(super::nice_step(4100.0), 5000.0);
        assert_eq!(super::nice_step(2100.0), 2500.0);
    }
}
