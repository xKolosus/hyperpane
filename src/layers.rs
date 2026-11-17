//! Where each paint node is drawn: the CPU, or (soon) a GPU layer. The policy of
//! `docs/gpu-layers.md` as a pure function of measured frame times, so it is tested on
//! recorded traces and behaves the same on every machine and operating system.
//!
//! Each paint node keeps its last [`WINDOW`] frames: drawn or not, and the CPU milliseconds
//! it took. [`decide`] moves it between [`LayerState`]s:
//!
//! - **Cpu → Wanting:** drawn on at least [`DRAWN_MIN`] of the last [`WINDOW`] frames, its
//!   median CPU time over a quarter of the frame budget, and both held for
//!   [`SUSTAIN_S`] seconds (or the app said `Render::Gpu`).
//! - **Wanting → Gpu:** a device is ready. **Wanting → Cpu:** none can be had.
//! - **Gpu → Cpu:** [`STILL_S`] seconds without a redraw, or its CPU time would now be
//!   under a tenth of the budget. On the GPU its CPU cost is not measured by the frame, so
//!   every [`ESTIMATE_EVERY`] drawn frames the window draws the node once on the CPU into a
//!   scratch bitmap and records that (`Ui::estimate_gpu_costs`); until then the frames
//!   carry the last estimate. A node that got cheaper comes back within about two windows.
//! - **Any → Frozen:** an overlay covers it (a dialog over a GPU layer would be hidden);
//!   back when it closes.
//!
//! The gap between a quarter and a tenth, and the waits, stop a node from flapping.

use std::collections::VecDeque;

/// Frames of history per paint node.
pub const WINDOW: usize = 60;
/// Frames out of [`WINDOW`] a node must have been drawn on to count as animating.
pub const DRAWN_MIN: usize = 40;
/// Promote above this share of the frame budget (a quarter: ≈4 ms at 60 Hz).
pub const PROMOTE_SHARE: f32 = 0.25;
/// Demote below this share (a tenth: ≈1.7 ms at 60 Hz).
pub const DEMOTE_SHARE: f32 = 0.10;
/// Seconds the need must hold before a device is worth creating (it costs ≈200 ms and
/// +55 MB here).
pub const SUSTAIN_S: f32 = 1.0;
/// Seconds without a redraw before a GPU layer goes back to the CPU.
pub const STILL_S: f32 = 2.0;
/// Seconds with no GPU layer before the device is released.
pub const RELEASE_S: f32 = 10.0;
/// Drawn frames on the GPU between two measurements of what the node would cost the CPU.
pub const ESTIMATE_EVERY: u32 = 60;

/// What a paint node asks for (`Ui::set_render`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Render {
    /// The policy decides from measured frame times.
    #[default]
    Auto,
    /// Always the CPU: stills, and anything that must match its PDF exactly.
    Cpu,
    /// Needs a GPU (video above 720p, 3D, shaders): wanted from the start, drawn on the CPU
    /// as a still until a device is ready, and if none can be had.
    Gpu,
}

/// Where a paint node is drawn now.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LayerState {
    #[default]
    Cpu,
    /// It would be faster on the GPU: a device is being made (the CPU keeps drawing it).
    Wanting,
    Gpu,
    /// On the GPU, but an overlay covers it: shown as a CPU snapshot until it closes.
    Frozen,
}

/// The GPU device, as far as the policy is concerned.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Device {
    /// Not made (none needed yet, or released).
    #[default]
    None,
    Creating,
    Ready,
    /// Failed, refused (remote session, software adapter) or turned off: the CPU only.
    Unavailable,
}

/// A paint node's recent frames and its standing.
#[derive(Clone, Debug, Default)]
pub struct Track {
    /// The last [`WINDOW`] frames: `Some(ms)` when drawn, `None` when not.
    pub frames: VecDeque<Option<f32>>,
    pub state: LayerState,
    /// Consecutive frames on which the promotion test held.
    pub qualifying: u32,
    /// Frames since it was last drawn.
    pub still: u32,
    /// What the CPU would pay for it: its median when it was promoted, then each estimate
    /// ([`Track::estimated`]). Recorded for its GPU frames, so the policy keeps judging it by
    /// the CPU's cost, not by the GPU's tiny submit time (which would demote it at once and
    /// make it flap).
    pub cpu_ms: f32,
    /// Drawn GPU frames since `cpu_ms` was last measured.
    pub since_estimate: u32,
}

impl Track {
    /// Records one frame.
    pub fn push(&mut self, drawn_ms: Option<f32>) {
        if self.frames.len() == WINDOW {
            self.frames.pop_front();
        }
        self.frames.push_back(drawn_ms);
        self.still = if drawn_ms.is_some() { 0 } else { self.still.saturating_add(1) };
        if drawn_ms.is_some() && self.state == LayerState::Gpu {
            self.since_estimate = self.since_estimate.saturating_add(1);
        }
    }

    /// Whether a GPU node's CPU cost is due to be measured again.
    pub fn needs_estimate(&self) -> bool {
        self.state == LayerState::Gpu && self.since_estimate >= ESTIMATE_EVERY
    }

    /// Records what the node cost the CPU just now (a scratch draw, or a frozen frame).
    pub fn estimated(&mut self, ms: f32) {
        self.cpu_ms = ms;
        self.since_estimate = 0;
    }

    /// Frames it was drawn on, of the last [`WINDOW`].
    pub fn drawn(&self) -> usize {
        self.frames.iter().filter(|f| f.is_some()).count()
    }

    /// The median CPU milliseconds of the frames it was drawn on.
    pub fn median_ms(&self) -> f32 {
        let mut v: Vec<f32> = self.frames.iter().flatten().copied().collect();
        if v.is_empty() {
            return 0.0;
        }
        v.sort_by(f32::total_cmp);
        v[v.len() / 2]
    }
}

/// What the policy needs besides the node's own history.
#[derive(Clone, Copy, Debug)]
pub struct Context {
    /// The display's frame budget in milliseconds (16.7 at 60 Hz).
    pub budget_ms: f32,
    pub device: Device,
    /// An overlay (dialog, popup, menu) covers the node.
    pub covered: bool,
}

impl Default for Context {
    fn default() -> Context {
        Context { budget_ms: 1000.0 / 60.0, device: Device::None, covered: false }
    }
}

/// Updates `t.qualifying` for this frame and returns the node's next state.
pub fn decide(t: &mut Track, hint: Render, cx: Context) -> LayerState {
    let fps = 1000.0 / cx.budget_ms.max(1.0);
    let sustain = (SUSTAIN_S * fps).round() as u32;
    let still = (STILL_S * fps).round() as u32;
    let busy = t.drawn() >= DRAWN_MIN && t.median_ms() > cx.budget_ms * PROMOTE_SHARE;
    t.qualifying = if busy { t.qualifying.saturating_add(1) } else { 0 };
    if hint == Render::Cpu || cx.device == Device::Unavailable {
        return LayerState::Cpu;
    }
    let on_gpu = matches!(t.state, LayerState::Gpu | LayerState::Frozen);
    if on_gpu && cx.device != Device::Ready {
        // The device went (lost, released): the CPU draws it from this frame, and it waits
        // for a new device as a node that still wants one.
        return LayerState::Wanting;
    }
    if on_gpu {
        if t.still >= still || (t.drawn() >= DRAWN_MIN && t.median_ms() < cx.budget_ms * DEMOTE_SHARE && hint != Render::Gpu) {
            return LayerState::Cpu;
        }
        return if cx.covered { LayerState::Frozen } else { LayerState::Gpu };
    }
    let wants = hint == Render::Gpu || t.qualifying >= sustain || (t.state == LayerState::Wanting && busy);
    if !wants {
        return LayerState::Cpu;
    }
    match cx.device {
        Device::Ready if !cx.covered => {
            t.cpu_ms = t.median_ms();
            t.since_estimate = 0;
            LayerState::Gpu
        }
        _ => LayerState::Wanting,
    }
}

/// The frame budget in milliseconds for a display refreshing `hz` times a second (6.9 ms at
/// 144 Hz, 16.7 at 60); a rate outside 20..=1000 (unknown, zero, a driver's "default") is
/// taken as 60. The window reads the rate from the display it is on and again on every mode
/// change or move to another monitor; the policy and the frame clock follow it.
pub fn frame_budget_ms(hz: f32) -> f32 {
    let hz = if (20.0..=1000.0).contains(&hz) { hz } else { 60.0 };
    1000.0 / hz
}

/// Whether the device should go: no node on the GPU or wanting it for [`RELEASE_S`].
pub fn release_device(idle_frames: u32, budget_ms: f32) -> bool {
    idle_frames as f32 * budget_ms >= RELEASE_S * 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(t: &mut Track, hint: Render, cx: Context, frames: usize, ms: Option<f32>) -> LayerState {
        for _ in 0..frames {
            t.push(ms);
            t.state = decide(t, hint, cx);
        }
        t.state
    }

    #[test]
    fn an_expensive_animation_is_promoted_after_a_sustained_second_and_not_before() {
        let mut t = Track::default();
        let cx = Context::default();
        // 5 ms every frame (the motion lab's flow field): over a quarter of 16.7 ms.
        // Busy from its 40th frame (drawn on 40 of 60); wanted a sustained second later.
        assert_eq!(run(&mut t, Render::Auto, cx, 98, Some(5.0)), LayerState::Cpu, "not before a sustained second");
        assert_eq!(run(&mut t, Render::Auto, cx, 1, Some(5.0)), LayerState::Wanting);
        assert_eq!(run(&mut t, Render::Auto, cx, 25, Some(5.0)), LayerState::Wanting, "and it stays wanted");
        // The device arrives: on the GPU.
        let ready = Context { device: Device::Ready, ..cx };
        assert_eq!(run(&mut t, Render::Auto, ready, 1, Some(5.0)), LayerState::Gpu);
    }

    #[test]
    fn cheap_or_static_nodes_stay_on_the_cpu_however_large() {
        let cx = Context { device: Device::Ready, ..Context::default() };
        // The car's cached gauges: 2.5 ms a frame.
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Auto, cx, 300, Some(2.5)), LayerState::Cpu);
        // A big still chart: 14 ms, but drawn once.
        let mut t = Track::default();
        t.push(Some(14.0));
        assert_eq!(run(&mut t, Render::Auto, cx, 300, None), LayerState::Cpu);
        // Expensive but only on some frames (a chart updating 20 times a second).
        let mut t = Track::default();
        for i in 0..600 {
            t.push(if i % 3 == 0 { Some(9.0) } else { None });
            t.state = decide(&mut t, Render::Auto, cx);
        }
        assert_eq!(t.state, LayerState::Cpu, "drawn on 20 of 60 frames");
    }

    #[test]
    fn a_gpu_layer_goes_back_when_still_or_cheap_and_does_not_flap() {
        let ready = Context { device: Device::Ready, ..Context::default() };
        let mut t = Track::default();
        run(&mut t, Render::Auto, ready, 200, Some(6.0));
        assert_eq!(t.state, LayerState::Gpu);
        // Hovering around the promotion line stays on the GPU (it demotes only under a tenth).
        assert_eq!(run(&mut t, Render::Auto, ready, 300, Some(3.0)), LayerState::Gpu);
        // Still for two seconds: back to the CPU.
        assert_eq!(run(&mut t, Render::Auto, ready, 119, None), LayerState::Gpu);
        assert_eq!(run(&mut t, Render::Auto, ready, 1, None), LayerState::Cpu);
        // Animating again but cheap now: stays on the CPU.
        assert_eq!(run(&mut t, Render::Auto, ready, 300, Some(1.0)), LayerState::Cpu);
    }

    #[test]
    fn hints_overlays_and_a_missing_device() {
        let ready = Context { device: Device::Ready, ..Context::default() };
        // Render::Cpu never moves; Render::Gpu wants a device from the first frame.
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Cpu, ready, 300, Some(12.0)), LayerState::Cpu);
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Gpu, Context::default(), 1, Some(1.0)), LayerState::Wanting);
        assert_eq!(run(&mut t, Render::Gpu, ready, 1, Some(1.0)), LayerState::Gpu);
        // A dialog over it: frozen, and back when it closes.
        let covered = Context { covered: true, ..ready };
        assert_eq!(run(&mut t, Render::Gpu, covered, 1, Some(1.0)), LayerState::Frozen);
        assert_eq!(run(&mut t, Render::Gpu, ready, 1, Some(1.0)), LayerState::Gpu);
        // No device to be had (remote desktop, a failed driver): the CPU, whatever it costs.
        let none = Context { device: Device::Unavailable, ..Context::default() };
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Auto, none, 300, Some(12.0)), LayerState::Cpu);
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Gpu, none, 5, Some(12.0)), LayerState::Cpu);
    }

    #[test]
    fn a_layer_whose_device_goes_falls_back_and_waits_for_a_new_one() {
        let ready = Context { device: Device::Ready, ..Context::default() };
        let mut t = Track::default();
        run(&mut t, Render::Auto, ready, 200, Some(6.0));
        assert_eq!(t.state, LayerState::Gpu);
        assert!((t.cpu_ms - 6.0).abs() < 0.01, "its CPU cost is remembered");
        let lost = Context { device: Device::None, ..Context::default() };
        assert_eq!(run(&mut t, Render::Auto, lost, 1, Some(6.0)), LayerState::Wanting);
        assert_eq!(run(&mut t, Render::Auto, ready, 1, Some(6.0)), LayerState::Gpu);
    }

    /// The window's loop for a GPU node: the remembered CPU cost goes into each drawn
    /// frame, and when an estimate is due the node is drawn on the CPU and that is recorded.
    fn gpu_frames(t: &mut Track, cx: Context, frames: usize, measured_ms: f32) -> Option<usize> {
        for i in 0..frames {
            if t.needs_estimate() {
                t.estimated(measured_ms);
            }
            let ms = if t.state == LayerState::Gpu { t.cpu_ms } else { measured_ms };
            t.push(Some(ms));
            t.state = decide(t, Render::Auto, cx);
            if t.state == LayerState::Cpu {
                return Some(i);
            }
        }
        None
    }

    #[test]
    fn a_gpu_layer_that_got_cheaper_comes_back_once_measured_again_and_stays() {
        let ready = Context { device: Device::Ready, ..Context::default() };
        let mut t = Track::default();
        run(&mut t, Render::Auto, ready, 200, Some(6.0));
        assert_eq!(t.state, LayerState::Gpu);
        assert!(t.needs_estimate(), "a hundred GPU frames in, a measurement is due");
        // As right after its promotion (the median was the estimate then). The CPU would now
        // pay 1 ms: the first estimate says so after ESTIMATE_EVERY frames, and the median
        // follows within one window; not at once (no flapping on one frame).
        t.since_estimate = 0;
        let back = gpu_frames(&mut t, ready, 600, 1.0).expect("demoted");
        assert!((ESTIMATE_EVERY as usize..=(ESTIMATE_EVERY as usize + WINDOW)).contains(&back), "back after {back} frames");
        assert!((t.cpu_ms - 1.0).abs() < 0.01);
        // Cheap on the CPU, it stays there.
        assert_eq!(run(&mut t, Render::Auto, ready, 300, Some(1.0)), LayerState::Cpu);
    }

    #[test]
    fn estimates_between_the_two_thresholds_keep_the_layer_and_a_dear_one_too() {
        let ready = Context { device: Device::Ready, ..Context::default() };
        for ms in [3.0, 6.0, 12.0] {
            let mut t = Track::default();
            run(&mut t, Render::Auto, ready, 200, Some(6.0));
            assert_eq!(gpu_frames(&mut t, ready, 600, ms), None, "stays on the GPU at {ms} ms");
            assert_eq!(t.state, LayerState::Gpu);
            assert!((t.cpu_ms - ms).abs() < 0.01, "the estimate is remembered");
        }
    }

    #[test]
    fn the_budget_is_one_refresh_and_unknown_rates_mean_60() {
        assert!((frame_budget_ms(144.0) - 6.944).abs() < 0.01);
        assert!((frame_budget_ms(143.0) - 6.993).abs() < 0.01);
        assert!((frame_budget_ms(60.0) - 16.667).abs() < 0.01);
        assert!((frame_budget_ms(59.94) - 16.683).abs() < 0.01);
        for odd in [0.0, 1.0, -5.0, f32::NAN, 2000.0] {
            assert!((frame_budget_ms(odd) - 16.667).abs() < 0.01, "{odd}");
        }
    }

    #[test]
    fn the_thresholds_follow_the_display_rate() {
        // At 144 Hz (6.9 ms a frame) 2 ms is already over a quarter.
        let cx = Context { budget_ms: frame_budget_ms(144.0), ..Context::default() };
        let mut t = Track::default();
        assert_eq!(run(&mut t, Render::Auto, cx, 300, Some(2.0)), LayerState::Wanting);
        assert!(!release_device(599, 1000.0 / 60.0));
        assert!(release_device(600, 1000.0 / 60.0));
    }
}
