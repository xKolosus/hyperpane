//! Touch: taps, long presses, and lists that follow the finger and go on with its speed.
//!
//! The platform passes one finger's path with its times ([`Ui::touch_down`], [`Ui::touch_move`],
//! [`Ui::touch_up`]) and calls [`Ui::touch_frame`] once per frame while it returns true. All
//! times are seconds on one clock of the platform's choosing, and where a list is depends on
//! them alone: the same path scrolls the same way at 60 and at 120 frames a second.
//!
//! - A press waits a moment before it shows ([`PRESS_DELAY`]), so a list being scrolled does
//!   not flash. Moving further than [`SLOP`] up or down over a list that can move takes the
//!   press away and scrolls.
//! - A tap does what a click does, with two differences: it opens a virtual list's row
//!   (`Changed` when the selection moved, then `Submit`, a double click with the mouse), and
//!   scroll bars only show, a finger cannot grab them.
//!   What a finger taps is what was there when it came down, never what took its place since.
//! - A long press selects the word in a field; elsewhere it asks for the context menu, as the
//!   right button does. When nothing opens for it, letting go is still a tap; an app that did
//!   something else with it calls [`Ui::touch_cancel`].

use crate::widgets::{Id, Kind, Mods, Ui, UiEvent};
use std::collections::VecDeque;

/// How far a finger moves, in logical pixels, before it is no longer a press.
pub const SLOP: f32 = 8.0;
/// How long a press over something that scrolls waits before it shows, in seconds.
pub const PRESS_DELAY: f64 = 0.1;
/// How long a finger rests before it is a long press, in seconds.
pub const LONG_PRESS: f64 = 0.4;
/// Two taps this close in time and place are a double tap.
const DOUBLE_TAP: f64 = 0.3;
const DOUBLE_REACH: f32 = 40.0;
/// How long the pressed look stays after a tap too short to have shown it.
const FLASH: f64 = 0.064;
/// The finger's speed is measured over this much of its path; one that rested for
/// [`RESTED`] before it left had none.
const HORIZON: f64 = 0.1;
const RESTED: f64 = 0.04;
/// Slower than this (logical pixels a second) a list stays where it is let go of, and it
/// never goes faster than this.
const FLING_MIN: f32 = 50.0;
const FLING_MAX: f32 = 8000.0;

/// What the finger is doing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Doing {
    #[default]
    Nothing,
    /// Down, not yet known for what. `moved`: too far for a long press.
    Pressing { moved: bool },
    /// The long press happened; how many overlays were open before it.
    Held { open: usize },
    /// A list follows the finger, last seen at `y`.
    Scrolling { list: Id, y: f32 },
    /// A splitter follows it: what the mouse does.
    Splitting,
    /// It closed a popup, or was cancelled: nothing until it leaves.
    Ignored,
}

/// What a finger is on: a node, and the row's number in a virtual list, whose nodes show other
/// rows in time.
type Under = (Id, Option<usize>);

/// A list going on after the finger left.
#[derive(Clone, Copy, Debug)]
struct Fling {
    list: Id,
    /// Its scroll when it was let go of, its speed then, and when that was.
    from: f32,
    speed: f32,
    since: f64,
    /// Where it was put last: found elsewhere, the app moved it, and it stops.
    at: f32,
}

#[derive(Debug, Default)]
pub(crate) struct Touch {
    doing: Doing,
    from: (f32, f32),
    since: f64,
    /// What was under the finger when it came down: only that can be tapped with it.
    pressed: Option<Under>,
    /// The last touch was for the field that has the keyboard.
    on_field: bool,
    /// The node drawn as pressed.
    pub(crate) look: Option<Id>,
    /// When a look that only flashes goes.
    flash: Option<f64>,
    path: VecDeque<(f64, f32)>,
    fling: Option<Fling>,
    last_tap: Option<(f64, f32, f32)>,
}

impl Touch {
    /// A finger is down: scroll bars cannot be grabbed.
    pub(crate) fn is_down(&self) -> bool {
        self.doing != Doing::Nothing
    }

    /// Node `n` was removed.
    pub(crate) fn forget(&mut self, n: Id) {
        if self.look == Some(n) {
            self.look = None;
        }
        // Its number may be another node's next.
        if self.pressed.is_some_and(|p| p.0 == n) {
            self.pressed = None;
        }
        if self.fling.is_some_and(|f| f.list == n) {
            self.fling = None;
        }
        if matches!(self.doing, Doing::Scrolling { list, .. } if list == n) {
            self.doing = Doing::Ignored;
        }
    }

    /// The finger's speed down the screen when it left at `t`: the slope of the straight line
    /// that fits the end of its path best.
    fn speed(&self, t: f64) -> f32 {
        let Some(&(last, _)) = self.path.back() else { return 0.0 };
        if t - last > RESTED {
            return 0.0;
        }
        let path = || self.path.iter().filter(|p| last - p.0 <= HORIZON).map(|p| (p.0 - last, p.1 as f64));
        let n = path().count() as f64;
        let (st, sy) = path().fold((0.0, 0.0), |a, p| (a.0 + p.0, a.1 + p.1));
        let (up, down) = path().fold((0.0, 0.0), |a, (t, y)| (a.0 + (t - st / n) * (y - sy / n), a.1 + (t - st / n).powi(2)));
        if down > 0.0 { (up / down) as f32 } else { 0.0 }
    }
}

/// How far something let go of at `speed` has gone after `t` seconds, and whether it has
/// stopped: Android's curve (friction 0.015), in one formula, so it needs no steps.
fn coasted(speed: f32, t: f64) -> (f32, bool) {
    // ln 0.78 / ln 0.9: how quickly Android's lists slow down.
    const RATE: f64 = 2.358_201_8;
    // The speed that takes one of its units of time to stop: 0.015 (friction) times gravity
    // in logical pixels, over 0.35 (where its curve bends).
    const UNIT: f64 = 0.015 * 9.806_65 * 39.37 * 160.0 * 0.84 / 0.35;
    let lasts = RATE * 0.35 * (speed.abs() as f64 / UNIT).powf(1.0 / (RATE - 1.0));
    let whole = speed as f64 * lasts / RATE;
    if t >= lasts {
        return (whole as f32, true);
    }
    ((whole * (1.0 - (1.0 - t.max(0.0) / lasts).powf(RATE))) as f32, false)
}

impl Ui {
    /// The first finger came down at `(x, y)` (logical pixels) at time `t` (seconds).
    pub fn touch_down(&mut self, x: f32, y: f32, t: f64) {
        self.set_look(None);
        self.touch.path.clear();
        self.touch.path.push_back((t, y));
        (self.touch.from, self.touch.since) = ((x, y), t);
        self.touch.on_field = false;
        // A finger on a moving list stops it and holds it: that is never a tap.
        if let Some(f) = self.touch.fling.take() {
            if self.lists_at(x, y).contains(&f.list) {
                self.touch.doing = Doing::Scrolling { list: f.list, y };
                return;
            }
        }
        let (closed, events) = self.handle_outside_press(x, y);
        for e in events {
            self.push_event(e);
        }
        if closed {
            self.touch.doing = Doing::Ignored;
            return;
        }
        if self.splitter_at(x, y).is_some() {
            self.touch.doing = Doing::Splitting;
            self.mouse_down(x, y, false, false);
            return;
        }
        self.touch.doing = Doing::Pressing { moved: false };
        self.touch.pressed = self.under(x, y);
        if !self.lists_at(x, y).iter().any(|&l| self.can_scroll(l, 0.0)) {
            self.set_look(self.tappable_at(x, y));
        }
    }

    /// The finger moved.
    pub fn touch_move(&mut self, x: f32, y: f32, t: f64) {
        self.touch.path.push_back((t, y));
        while self.touch.path.front().is_some_and(|p| t - p.0 > HORIZON) {
            self.touch.path.pop_front();
        }
        match self.touch.doing {
            Doing::Pressing { moved } => {
                let (dx, dy) = (x - self.touch.from.0, y - self.touch.from.1);
                if dy.abs() > SLOP && dy.abs() >= dx.abs() {
                    if let Some(list) = self.lists_at(self.touch.from.0, self.touch.from.1).into_iter().find(|&l| self.can_scroll(l, -dy)) {
                        self.set_look(None);
                        // From where the slop ends, so the list does not jump by it.
                        let start = self.touch.from.1 + SLOP.copysign(dy);
                        self.touch.doing = Doing::Scrolling { list, y };
                        self.scroll_by(list, start - y);
                        return;
                    }
                }
                self.touch.doing = Doing::Pressing { moved: moved || dx.hypot(dy) > SLOP };
                // Off what it pressed, letting go does nothing: it stops looking pressed.
                if self.touch.look.is_some() && self.tappable_at(x, y) != self.touch.look {
                    self.set_look(None);
                }
            }
            Doing::Scrolling { list, y: last } => {
                self.scroll_by(list, last - y);
                self.touch.doing = Doing::Scrolling { list, y };
            }
            Doing::Splitting => {
                self.mouse_move(x, y);
            }
            Doing::Held { .. } | Doing::Ignored | Doing::Nothing => {}
        }
    }

    /// The finger left. Returns what the tap did, if it was one; more may come from
    /// [`Ui::take_events`].
    pub fn touch_up(&mut self, x: f32, y: f32, t: f64) -> Option<UiEvent> {
        let doing = self.touch.doing;
        let looked = self.touch.look.is_some();
        let tapped = match doing {
            Doing::Pressing { .. } => true,
            // A long press nobody took.
            Doing::Held { open } => self.open.len() == open,
            _ => false,
        };
        let mut done = None;
        if tapped {
            let from = self.touch.from;
            let (there, target) = (self.under(from.0, from.1), self.tappable_at(from.0, from.1));
            // Something that moved in under the finger meanwhile was not what it meant.
            if there == self.touch.pressed && target == self.tappable_at(x, y) {
                self.set_look(None);
                // The mouse's own path, with scroll bars out of reach while the finger is "down".
                done = self.tap(from.0, from.1, t);
                if !looked && target.is_some_and(|n| self.is_shown(n)) {
                    self.set_look(target);
                    self.touch.flash = Some(t + FLASH);
                }
            } else {
                self.set_look(None);
            }
        } else {
            self.set_look(None);
        }
        match doing {
            Doing::Splitting => done = self.mouse_up(x, y),
            Doing::Scrolling { list, .. } => {
                let speed = -self.touch.speed(t).clamp(-FLING_MAX, FLING_MAX);
                if speed.abs() >= FLING_MIN && self.can_scroll(list, speed) {
                    let from = self.scroll_of(list);
                    self.touch.fling = Some(Fling { list, from, speed, since: t, at: from });
                }
            }
            _ => {}
        }
        self.touch.doing = Doing::Nothing;
        done
    }

    /// The system took the finger away (a gesture of its own, the app left the screen), or
    /// the app has done something with a long press: the finger does nothing more.
    pub fn touch_cancel(&mut self) {
        if self.touch.doing == Doing::Splitting {
            if let Some(e) = self.mouse_up(self.touch.from.0, self.touch.from.1) {
                self.push_event(e);
            }
        }
        self.set_look(None);
        if self.touch.is_down() {
            self.touch.doing = Doing::Ignored;
        }
    }

    /// Once per frame at time `t`: shows a press that has waited, notices a long one, and
    /// moves a list that goes on by itself. Returns whether it needs the next frame.
    pub fn touch_frame(&mut self, t: f64) -> bool {
        if self.touch.flash.is_some_and(|until| t >= until) {
            self.set_look(None);
        }
        if let Doing::Pressing { moved: false } = self.touch.doing {
            let (x, y) = self.touch.from;
            let rested = t - self.touch.since;
            let same = self.under(x, y) == self.touch.pressed;
            if rested >= LONG_PRESS {
                self.touch.doing = Doing::Held { open: self.open.len() };
                if same {
                    self.long_press(x, y);
                }
            } else if same && rested >= PRESS_DELAY && self.touch.look.is_none() {
                self.set_look(self.tappable_at(x, y));
            }
        }
        if let Some(mut f) = self.touch.fling.take() {
            let (gone, stopped) = coasted(f.speed, t - f.since);
            if (self.scroll_of(f.list) - f.at).abs() < 0.5 {
                self.set_scroll(f.list, f.from + gone);
                f.at = self.scroll_of(f.list);
                if !stopped && self.can_scroll(f.list, f.speed) {
                    self.touch.fling = Some(f);
                }
            }
        }
        self.touch_wants_frames()
    }

    /// Whether [`Ui::touch_frame`] has something to do in the next frame.
    pub fn touch_wants_frames(&self) -> bool {
        self.touch.fling.is_some() || self.touch.flash.is_some() || self.touch.doing == Doing::Pressing { moved: false }
    }

    /// Whether the last touch was a tap or a long press on the field that has the keyboard: a
    /// phone's keyboard that was sent away comes back for that, and for no other touch.
    pub fn touched_field(&self) -> bool {
        self.touch.on_field
    }

    fn tap(&mut self, x: f32, y: f32, t: f64) -> Option<UiEvent> {
        let double = self.touch.last_tap.is_some_and(|(at, lx, ly)| t - at <= DOUBLE_TAP && (x - lx).hypot(y - ly) <= DOUBLE_REACH);
        self.touch.last_tap = if double { None } else { Some((t, x, y)) };
        let at = self.interactive_at(x, y);
        let row = if at.is_none() { self.virtual_row_at(x, y) } else { None };
        let word = double && at.is_some_and(|n| matches!(self.nodes[n].kind, Kind::Field(_)));
        let finished = self.finish_preedit();
        let (typing, open) = (self.focused_field(), self.open.len());
        // Three clicks take the line only with a mouse: a tap after a long press is a tap.
        self.select.doubled = None;
        self.mouse_down(x, y, false, word);
        let done = self.mouse_up(x, y);
        self.touch.on_field = at.is_some() && at == self.focused_field();
        // A button pressed by a finger leaves the keyboard with the field: "Send" does not close it.
        if let (Some(field), Some(n)) = (typing, at) {
            if self.focused == at && self.open.len() == open && matches!(self.nodes[n].kind, Kind::Button(_) | Kind::Toggle(_)) {
                self.focused = Some(field);
                self.mark_dirty(n);
                self.mark_dirty(field);
            }
        }
        if let Some((list, _)) = row {
            self.push_event(UiEvent::Submit(list));
        }
        if finished {
            // In order: the app hears of the text before it hears of "Send".
            done.into_iter().for_each(|e| self.push_event(e));
            return None;
        }
        done
    }

    /// The word a phone's keyboard still composes is text once the finger does something else:
    /// "Send" sends it too. Whether there was one.
    fn finish_preedit(&mut self) -> bool {
        let word = self.focused_field().and_then(|id| self.field_ref(id)).map_or(String::new(), |f| f.edit.preedit.clone());
        if word.is_empty() {
            return false;
        }
        for e in self.insert_text(&word) {
            self.push_event(e);
        }
        true
    }

    fn long_press(&mut self, x: f32, y: f32) {
        self.set_look(None);
        self.finish_preedit();
        if self.interactive_at(x, y).is_some_and(|n| matches!(self.nodes[n].kind, Kind::Field(_))) {
            self.mouse_down(x, y, false, true);
            self.mouse_up(x, y);
            self.touch.on_field = true;
            self.touch.doing = Doing::Ignored;
            return;
        }
        let mut events = self.right_down(x, y, Mods::NONE);
        events.extend(self.right_up(x, y, Mods::NONE));
        for e in events {
            self.push_event(e);
        }
    }

    /// Draws `node` as pressed, and the one before no longer.
    fn set_look(&mut self, node: Option<Id>) {
        self.touch.flash = None;
        if self.touch.look != node {
            for n in [self.touch.look, node].into_iter().flatten() {
                self.mark_dirty(n);
            }
            self.touch.look = node;
        }
    }

    /// What a tap at `(x, y)` would be for: a control, a clickable node, or a row.
    fn tappable_at(&self, x: f32, y: f32) -> Option<Id> {
        self.interactive_at(x, y).or_else(|| {
            let (list, item) = self.virtual_row_at(x, y)?;
            match &self.nodes[list].kind {
                Kind::List { virt: Some(v), .. } => v.slots.iter().find(|s| s.1 == Some(item)).map(|s| s.0),
                _ => None,
            }
        })
    }

    fn under(&self, x: f32, y: f32) -> Option<Under> {
        Some((self.tappable_at(x, y)?, self.virtual_row_at(x, y).map(|r| r.1)))
    }

    /// The lists around a point, the innermost first.
    fn lists_at(&self, x: f32, y: f32) -> Vec<Id> {
        std::iter::successors(self.hit(x, y), |&n| self.nodes[n].parent).filter(|&n| matches!(self.nodes[n].kind, Kind::List { .. })).collect()
    }

    fn scroll_of(&self, list: Id) -> f32 {
        match self.nodes[list].kind {
            Kind::List { scroll, .. } => scroll,
            _ => 0.0,
        }
    }

    /// Whether a list has further to go: down for `by` > 0, up for `by` < 0, either way for 0.
    fn can_scroll(&self, list: Id, by: f32) -> bool {
        let (view, total) = self.list_extent(list);
        let (at, end) = (self.scroll_of(list), (total - view).max(0.0));
        (by >= 0.0 && at < end - 0.5) || (by <= 0.0 && at > 0.5)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_list_let_go_of_starts_at_the_fingers_speed_and_slows_down_to_a_stop() {
        for speed in [60.0f32, 900.0, 8000.0, -900.0] {
            let first = coasted(speed, 0.001).0;
            assert!((first / 0.001 - speed).abs() < speed.abs() * 0.02 + 1.0, "{speed}: starts at {}", first / 0.001);
            let mut last = (0.0, f32::MAX);
            let mut t = 0.0;
            loop {
                t += 1.0 / 60.0;
                let (at, stopped) = coasted(speed, t);
                let step = (at - last.0).abs();
                assert!(step <= last.1 + 0.01, "{speed}: never faster than before");
                last = (at, step);
                if stopped {
                    break;
                }
                assert!(t < 5.0, "{speed}: stops");
            }
        }
    }

    #[test]
    fn a_finger_that_rested_before_it_left_had_no_speed() {
        let mut touch = Touch::default();
        touch.path.extend((0..10).map(|i| (i as f64 * 0.01, i as f32 * 10.0)));
        assert!((touch.speed(0.09) - 1000.0).abs() < 1.0, "{}", touch.speed(0.09));
        assert_eq!(touch.speed(0.09 + 0.05), 0.0);
        assert_eq!(Touch::default().speed(1.0), 0.0);
    }
}
