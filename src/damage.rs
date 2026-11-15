//! Merging damaged rectangles before painting, shared by the window and by headless
//! benchmarks and tests, so they repaint the same pixels.
//!
//! Neighbours and overlaps merge when their union wastes little compared with the area that
//! really changed (measured against that area, so waste does not compound as merged
//! rectangles merge again); past `max` rectangles the pair that adds the least area merges.

use crate::canvas::Rect;

/// Damage rectangles painted separately at most, by default.
pub const MAX_RECTS: usize = 16;

pub fn merge(v: Vec<Rect>, max: usize) -> Vec<Rect> {
    let area = |r: &Rect| r.w.max(0.0) * r.h.max(0.0);
    let mut v: Vec<(Rect, f32)> = v.into_iter().filter(|r| area(r) > 0.0).map(|r| (r, area(&r))).collect();
    // Exact duplicates and rectangles inside another first: cheap, and common.
    let mut i = 0;
    while i < v.len() {
        let inside = (0..v.len()).any(|j| j != i && contains(&v[j].0, &v[i].0) && (v[j].0 != v[i].0 || j < i));
        if inside {
            v.swap_remove(i);
        } else {
            i += 1;
        }
    }
    loop {
        let mut merged = false;
        'outer: for i in 0..v.len() {
            for j in i + 1..v.len() {
                let u = v[i].0.union(&v[j].0);
                let real = v[i].1 + v[j].1;
                if area(&u) <= real * 1.25 + 4096.0 {
                    v[i] = (u, real.min(area(&u)));
                    v.swap_remove(j);
                    merged = true;
                    break 'outer;
                }
            }
        }
        if !merged {
            break;
        }
    }
    while v.len() > max.max(1) {
        let mut best = (f32::MAX, 0, 1);
        for i in 0..v.len() {
            for j in i + 1..v.len() {
                let waste = area(&v[i].0.union(&v[j].0)) - area(&v[i].0) - area(&v[j].0);
                if waste < best.0 {
                    best = (waste, i, j);
                }
            }
        }
        let (_, i, j) = best;
        let u = v[i].0.union(&v[j].0);
        v[i] = (u, (v[i].1 + v[j].1).min(area(&u)));
        v.swap_remove(j);
    }
    v.into_iter().map(|(r, _)| r).collect()
}

fn contains(a: &Rect, b: &Rect) -> bool {
    a.x <= b.x && a.y <= b.y && a.right() >= b.right() && a.bottom() >= b.bottom()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(v: &[Rect]) -> f32 {
        v.iter().map(|r| r.area()).sum()
    }

    #[test]
    fn many_small_rects_stay_small() {
        let v: Vec<Rect> = (0..20).map(|i| Rect::new((i % 5) as f32 * 270.0, (i / 5) as f32 * 190.0, 60.0, 30.0)).collect();
        let m = merge(v.clone(), MAX_RECTS);
        assert!(m.len() <= MAX_RECTS);
        assert!(area(&m) < 1366.0 * 768.0 / 5.0, "merged to {} px²", area(&m));
        for a in &v {
            assert!(m.iter().any(|b| contains(b, a)), "every damaged pixel is still covered");
        }
    }

    #[test]
    fn neighbours_overlaps_and_duplicates_become_one() {
        let r = Rect::new(0.0, 0.0, 100.0, 20.0);
        assert_eq!(merge(vec![r, Rect::new(0.0, 20.0, 100.0, 20.0), Rect::new(50.0, 10.0, 100.0, 20.0)], 16).len(), 1);
        assert_eq!(merge(vec![r, r, r, Rect::new(10.0, 5.0, 10.0, 5.0)], 16), vec![r]);
    }
}
