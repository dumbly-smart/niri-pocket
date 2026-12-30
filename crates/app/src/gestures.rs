//! Turns raw touches on the touchpad area into input for the desktop.
//!
//! Three-finger swipes match what niri does with a real touchpad.

use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

use niri_pocket_proto::message::{ClientMsg, MouseButton, NiriAction};

const TAP_TIME: Duration = Duration::from_millis(220);
/// A touch this soon after a tap holds the button down, for dragging.
const DRAG_WINDOW: Duration = Duration::from_millis(250);
/// Movement below this, in points, still counts as a tap.
const SLOP: f32 = 9.0;
const SWIPE: f32 = 56.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Phase {
    Down,
    Move,
    Up,
    /// The system took the touch away.
    Cancel,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Mode {
    Undecided,
    Point,
    Scroll,
    Swipe,
    /// Whatever this was is done; wait for all fingers to lift.
    Spent,
}

#[derive(Debug)]
pub struct Touchpad {
    fingers: BTreeMap<u64, (f32, f32)>,
    most: usize,
    mode: Mode,
    began: Option<Instant>,
    travel: (f32, f32),
    last_tap: Option<Instant>,
    dragging: bool,
    pub speed: f32,
}

impl Default for Touchpad {
    fn default() -> Self {
        Self {
            fingers: BTreeMap::new(),
            most: 0,
            mode: Mode::Undecided,
            began: None,
            travel: (0.0, 0.0),
            last_tap: None,
            dragging: false,
            speed: 1.6,
        }
    }
}

impl Touchpad {
    pub fn touch(
        &mut self,
        id: u64,
        phase: Phase,
        (x, y): (f32, f32),
        now: Instant,
    ) -> Vec<ClientMsg> {
        let mut out = Vec::new();
        match phase {
            Phase::Down => self.down(id, (x, y), now, &mut out),
            Phase::Move => self.moved(id, (x, y), &mut out),
            Phase::Up => self.up(id, now, &mut out),
            Phase::Cancel => {
                self.fingers.remove(&id);
                self.mode = Mode::Spent;
                self.finish(&mut out);
            }
        }
        out
    }

    fn down(&mut self, id: u64, at: (f32, f32), now: Instant, out: &mut Vec<ClientMsg>) {
        if self.fingers.is_empty() {
            self.most = 0;
            self.mode = Mode::Undecided;
            self.travel = (0.0, 0.0);
            self.began = Some(now);
            if self.last_tap.take().is_some_and(|t| now - t < DRAG_WINDOW) {
                self.dragging = true;
                out.push(button(MouseButton::Left, true));
            }
        }
        self.fingers.insert(id, at);
        self.most = self.most.max(self.fingers.len());
    }

    fn moved(&mut self, id: u64, (x, y): (f32, f32), out: &mut Vec<ClientMsg>) {
        let Some(old) = self.fingers.insert(id, (x, y)) else {
            // Never saw it land, so it started outside the touchpad.
            self.fingers.remove(&id);
            return;
        };
        // Averaged, so that two fingers moving together count once.
        let share = self.fingers.len() as f32;
        let (dx, dy) = ((x - old.0) / share, (y - old.1) / share);
        self.travel.0 += dx;
        self.travel.1 += dy;

        if self.mode == Mode::Undecided && self.travel.0.hypot(self.travel.1) > SLOP {
            self.mode = match self.most {
                1 => Mode::Point,
                2 => Mode::Scroll,
                _ => Mode::Swipe,
            };
        }
        match self.mode {
            // A finger added while pointing must not make the pointer jump.
            Mode::Point if self.fingers.len() == 1 => {
                let gain = self.speed * acceleration(dx.hypot(dy));
                out.push(ClientMsg::PointerMotion { dx: dx * gain, dy: dy * gain });
            }
            Mode::Scroll => out.push(ClientMsg::Scroll { dx: -dx * 2.0, dy: -dy * 2.0 }),
            Mode::Swipe => {
                let (tx, ty) = self.travel;
                if tx.abs().max(ty.abs()) > SWIPE {
                    // Content follows the fingers, as with niri's own gesture.
                    out.push(ClientMsg::Niri(if tx.abs() > ty.abs() {
                        if tx < 0.0 {
                            NiriAction::FocusColumnRight
                        } else {
                            NiriAction::FocusColumnLeft
                        }
                    } else if ty < 0.0 {
                        NiriAction::FocusWorkspaceDown
                    } else {
                        NiriAction::FocusWorkspaceUp
                    }));
                    self.mode = Mode::Spent;
                }
            }
            _ => {}
        }
    }

    fn up(&mut self, id: u64, now: Instant, out: &mut Vec<ClientMsg>) {
        if self.fingers.remove(&id).is_some() {
            if self.fingers.is_empty()
                && self.mode == Mode::Undecided
                && self.began.is_some_and(|b| now - b < TAP_TIME)
            {
                let which = match self.most {
                    1 => MouseButton::Left,
                    2 => MouseButton::Right,
                    _ => MouseButton::Middle,
                };
                if self.dragging {
                    // The button is already down: its release completes a double click.
                    self.last_tap = None;
                } else {
                    out.extend([button(which, true), button(which, false)]);
                    self.last_tap = (self.most == 1).then_some(now);
                }
            }
            self.finish(out);
        }
    }

    fn finish(&mut self, out: &mut Vec<ClientMsg>) {
        if self.mode == Mode::Scroll {
            out.push(ClientMsg::Scroll { dx: 0.0, dy: 0.0 });
            self.mode = Mode::Spent;
        }
        if self.fingers.is_empty() && std::mem::take(&mut self.dragging) {
            out.push(button(MouseButton::Left, false));
        }
    }
}

fn button(button: MouseButton, pressed: bool) -> ClientMsg {
    ClientMsg::PointerButton { button, pressed }
}

/// Slow movements stay precise and fast ones cross the screen.
fn acceleration(distance: f32) -> f32 {
    (0.6 + distance * 0.12).min(2.6)
}

#[cfg(test)]
mod tests {
    use super::*;
    use MouseButton::{Left, Right};
    use Phase::{Down, Move, Up};

    struct Hand(Touchpad, Instant);

    impl Hand {
        fn new() -> Self {
            Self(Touchpad::default(), Instant::now())
        }
        fn at(&mut self, ms: u64, id: u64, phase: Phase, x: f32, y: f32) -> Vec<ClientMsg> {
            self.0.touch(id, phase, (x, y), self.1 + Duration::from_millis(ms))
        }
    }

    #[test]
    fn taps_click() {
        let mut h = Hand::new();
        assert!(h.at(0, 1, Down, 50.0, 50.0).is_empty());
        assert!(h.at(20, 1, Move, 52.0, 51.0).is_empty(), "jitter is not movement");
        assert_eq!(h.at(80, 1, Up, 52.0, 51.0), [button(Left, true), button(Left, false)]);
    }

    #[test]
    fn two_finger_tap_right_clicks() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 50.0, 50.0);
        h.at(10, 2, Down, 90.0, 50.0);
        assert!(h.at(60, 1, Up, 50.0, 50.0).is_empty());
        assert_eq!(h.at(70, 2, Up, 90.0, 50.0), [button(Right, true), button(Right, false)]);
    }

    #[test]
    fn long_press_does_nothing() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 50.0, 50.0);
        assert!(h.at(900, 1, Up, 50.0, 50.0).is_empty());
    }

    #[test]
    fn one_finger_points() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 0.0, 0.0);
        let out = h.at(10, 1, Move, 20.0, 0.0);
        assert!(matches!(out[..], [ClientMsg::PointerMotion { dx, dy: 0.0 }] if dx > 20.0));
        assert!(h.at(30, 1, Up, 20.0, 0.0).is_empty());
    }

    #[test]
    fn tap_then_drag_holds_the_button() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 0.0, 0.0);
        h.at(50, 1, Up, 0.0, 0.0);
        assert_eq!(h.at(150, 2, Down, 0.0, 0.0), [button(Left, true)]);
        assert!(matches!(h.at(200, 2, Move, 30.0, 0.0)[..], [ClientMsg::PointerMotion { .. }]));
        assert_eq!(h.at(900, 2, Up, 30.0, 0.0), [button(Left, false)]);
    }

    #[test]
    fn double_tap_is_exactly_two_clicks() {
        let mut h = Hand::new();
        let mut all = h.at(0, 1, Down, 0.0, 0.0);
        all.extend(h.at(50, 1, Up, 0.0, 0.0));
        all.extend(h.at(150, 2, Down, 0.0, 0.0));
        all.extend(h.at(200, 2, Up, 0.0, 0.0));
        let click = [button(Left, true), button(Left, false)];
        assert_eq!(all, [click.clone(), click].concat());
    }

    #[test]
    fn two_fingers_scroll_and_stop() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 0.0, 0.0);
        h.at(0, 2, Down, 40.0, 0.0);
        let out = h.at(10, 1, Move, 0.0, -30.0);
        assert!(matches!(out[..], [ClientMsg::Scroll { dy, .. }] if dy > 0.0));
        assert_eq!(h.at(50, 1, Up, 0.0, -30.0), [ClientMsg::Scroll { dx: 0.0, dy: 0.0 }]);
        assert!(h.at(60, 2, Up, 40.0, 0.0).is_empty(), "the stop is sent once");
    }

    #[test]
    fn three_finger_swipe_acts_once() {
        let mut h = Hand::new();
        for id in 1..=3 {
            h.at(0, id, Down, id as f32 * 40.0, 100.0);
        }
        let mut all = Vec::new();
        for step in 1..=10 {
            for id in 1..=3 {
                let x = id as f32 * 40.0 - step as f32 * 15.0;
                all.extend(h.at(step * 10, id, Move, x, 100.0));
            }
        }
        assert_eq!(all, [ClientMsg::Niri(NiriAction::FocusColumnRight)]);
    }

    #[test]
    fn a_cancelled_drag_lets_go() {
        let mut h = Hand::new();
        h.at(0, 1, Down, 0.0, 0.0);
        h.at(50, 1, Up, 0.0, 0.0);
        h.at(100, 2, Down, 0.0, 0.0);
        assert_eq!(h.at(120, 2, Phase::Cancel, 0.0, 0.0), [button(Left, false)]);
    }

    #[test]
    fn touches_from_elsewhere_are_ignored() {
        let mut h = Hand::new();
        assert!(h.at(0, 9, Move, 50.0, 50.0).is_empty());
        assert!(h.at(10, 9, Up, 50.0, 50.0).is_empty());
    }
}
