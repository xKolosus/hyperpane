//! Motion: easing curves, tweens and springs, all plain functions of time. The frame clock
//! (`Ctx::animate`, `App::frame`) supplies the time; nothing here knows about frames.

/// An easing curve: maps progress 0..1 to eased progress (it may overshoot for `Back`,
/// `Elastic` and springs).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Ease {
    Linear,
    InOutCubic,
    OutCubic,
    OutBack,
    OutElastic,
    OutBounce,
    /// A critically damped spring settling in about the tween's duration.
    Spring,
}

impl Ease {
    pub const ALL: [Ease; 7] = [Ease::Linear, Ease::InOutCubic, Ease::OutCubic, Ease::OutBack, Ease::OutElastic, Ease::OutBounce, Ease::Spring];

    pub fn name(self) -> &'static str {
        match self {
            Ease::Linear => "linear",
            Ease::InOutCubic => "in-out cubic",
            Ease::OutCubic => "out cubic",
            Ease::OutBack => "out back",
            Ease::OutElastic => "out elastic",
            Ease::OutBounce => "out bounce",
            Ease::Spring => "spring",
        }
    }

    pub fn at(self, p: f32) -> f32 {
        let p = p.clamp(0.0, 1.0);
        match self {
            Ease::Linear => p,
            Ease::InOutCubic => {
                if p < 0.5 {
                    4.0 * p * p * p
                } else {
                    1.0 - (-2.0 * p + 2.0).powi(3) / 2.0
                }
            }
            Ease::OutCubic => 1.0 - (1.0 - p).powi(3),
            Ease::OutBack => {
                let (c1, c3) = (1.70158, 2.70158);
                1.0 + c3 * (p - 1.0).powi(3) + c1 * (p - 1.0).powi(2)
            }
            Ease::OutElastic => {
                if p == 0.0 || p == 1.0 {
                    p
                } else {
                    2f32.powf(-10.0 * p) * ((p * 10.0 - 0.75) * std::f32::consts::TAU / 3.0).sin() + 1.0
                }
            }
            Ease::OutBounce => {
                let (n, d) = (7.5625, 2.75);
                if p < 1.0 / d {
                    n * p * p
                } else if p < 2.0 / d {
                    let q = p - 1.5 / d;
                    n * q * q + 0.75
                } else if p < 2.5 / d {
                    let q = p - 2.25 / d;
                    n * q * q + 0.9375
                } else {
                    let q = p - 2.625 / d;
                    n * q * q + 0.984375
                }
            }
            Ease::Spring => {
                let w = 9.0;
                1.0 - (1.0 + w * p) * (-w * p).exp()
            }
        }
    }
}

/// A value moving from `from` to `to` over `dur` seconds from `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    pub from: f32,
    pub to: f32,
    pub start: f64,
    pub dur: f64,
    pub ease: Ease,
}

impl Tween {
    pub fn new(from: f32, to: f32, start: f64, dur: f64, ease: Ease) -> Tween {
        Tween { from, to, start, dur, ease }
    }
    pub fn at(&self, t: f64) -> f32 {
        let p = if self.dur <= 0.0 { 1.0 } else { ((t - self.start) / self.dur) as f32 };
        self.from + (self.to - self.from) * self.ease.at(p)
    }
    pub fn done(&self, t: f64) -> bool {
        t >= self.start + self.dur
    }
}

/// Linear interpolation of colours (premultiplication is the backend's).
pub fn mix(a: crate::Color, b: crate::Color, k: f32) -> crate::Color {
    let k = k.clamp(0.0, 1.0);
    let l = |x: u8, y: u8| (x as f32 + (y as f32 - x as f32) * k).round() as u8;
    crate::Color { r: l(a.r, b.r), g: l(a.g, b.g), b: l(a.b, b.b), a: l(a.a, b.a) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ease_starts_at_0_and_ends_at_1() {
        for e in Ease::ALL {
            assert!(e.at(0.0).abs() < 1e-4, "{}", e.name());
            assert!((e.at(1.0) - 1.0).abs() < 2e-3, "{}: {}", e.name(), e.at(1.0));
        }
        assert!(Ease::OutBack.at(0.7) > 1.0, "back overshoots");
        let t = Tween::new(10.0, 20.0, 1.0, 2.0, Ease::Linear);
        assert_eq!((t.at(0.0), t.at(2.0), t.at(9.0)), (10.0, 15.0, 20.0));
        assert!(t.done(3.0) && !t.done(2.9));
    }
}
