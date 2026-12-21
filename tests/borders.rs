//! A card's border is one crisp line: the same colour all along each side, in whole pixels, wherever layout puts the
//! card and at any display scale.

#[path = "../examples/common/screen.rs"]
mod screen;

use hyperpane::canvas::Color;
use hyperpane::skia::render_offscreen;
use hyperpane::widgets::{Style, Ui};
use hyperpane::Theme;

const BG: Color = Color { r: 16, g: 16, b: 20, a: 255 };
const FILL: Color = Color { r: 30, g: 30, b: 36, a: 255 };
const LINE: Color = Color { r: 90, g: 90, b: 100, a: 255 };

/// A card with its corner at (`x`, `y`), and the picture's pixels as (r, g, b).
fn card(x: f32, y: f32, scale: f32) -> (u32, u32, Vec<[u8; 3]>) {
    let mut ui = Ui::new(Theme { bg: BG, ..screen::theme() });
    let root = ui.root;
    ui.nodes[root].style.pad = [x, y, 0.0, 0.0];
    ui.column(root, Style::new().size(120.0, 60.0).radius(12.0).fill(FILL).border(1.0, LINE));
    let (w, h) = ((160.0 * scale) as u32, (100.0 * scale) as u32);
    let (_, pm) = render_offscreen(&mut ui, w, h, scale);
    (w, h, pm.data().chunks(4).map(|p| [p[0], p[1], p[2]]).collect())
}

#[test]
fn a_border_is_one_even_line_at_any_place_and_scale() {
    for scale in [1.0, 1.25, 1.5, 2.0] {
        for (x, y) in [(20.0, 20.0), (20.5, 20.0), (20.0, 20.5), (20.3, 20.7)] {
            let (w, h, px) = card(x, y, scale);
            let at = |x: u32, y: u32| px[(y * w + x) as usize];
            let line = [LINE.r, LINE.g, LINE.b];
            let known = [[BG.r, BG.g, BG.b], [FILL.r, FILL.g, FILL.b], line];
            let on = format!("card at {x}, {y}, scale {scale}");
            // Across the middle of each side: background, the line, the fill, and nothing between.
            let (mx, my) = (((x + 60.0) * scale) as u32, ((y + 30.0) * scale) as u32);
            let across: Vec<_> = (0..w).map(|i| at(i, my)).collect();
            let down: Vec<_> = (0..h).map(|i| at(mx, i)).collect();
            for (cut, name) in [(across, "across"), (down, "down")] {
                assert!(cut.iter().all(|p| known.contains(p)), "{on}: a blurred edge {name}: {cut:?}");
                let count = cut.iter().filter(|p| **p == line).count();
                assert_eq!(count, 2 * (scale.round() as usize).max(1), "{on}: {name}");
            }
            // Along the top: one colour from corner to corner, and no pixel anywhere brighter than the line.
            let top = (0..h).find(|&i| at(mx, i) == line).unwrap();
            let r = 13.0;
            let (x0, x1) = (((x + r) * scale).ceil() as u32, ((x + 120.0 - r) * scale) as u32);
            assert!((x0..x1).all(|i| at(i, top) == line), "{on}: the top edge is uneven");
            assert!(px.iter().all(|p| p[0] <= LINE.r + 1), "{on}: a pixel brighter than the border");
        }
    }
}
