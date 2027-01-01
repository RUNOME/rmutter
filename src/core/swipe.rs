//! Turns fingers that swipe over the desktop into steps between workspaces and views.

use std::collections::VecDeque;

use smithay::{
    backend::input::InputTime,
    utils::{Logical, Point, Size},
};

/// How far fingers move before it is clear which way they go.
const DECISION_DISTANCE_PX: f64 = 16.0;
/// Only the last movements count for the speed at the end.
const SPEED_WINDOW_MICROS: u64 = 150_000;
/// The shortest time a speed is measured over.
const MIN_SPEED_MICROS: u64 = 10_000;
const MICROS_PER_SECOND: f64 = 1_000_000.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SwipeAxis {
    /// Between workspaces, where moving to the left goes on to the next one.
    Horizontal,
    /// Between the desktop, the windows and the applications, where moving up goes on.
    Vertical,
}

/// What several fingers do, where one step is a whole workspace or view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Swipe {
    Moved {
        axis: SwipeAxis,
        steps: f32,
    },
    /// The fingers left with a speed in steps per second.
    Ended {
        axis: SwipeAxis,
        speed: f32,
    },
    Cancelled {
        axis: SwipeAxis,
    },
}

/// Follows one swipe from the first movement to its end.
#[derive(Debug)]
pub(crate) struct SwipeTracker {
    /// How far the fingers move for one step.
    step: Size<f64, Logical>,
    moved: Point<f64, Logical>,
    axis: Option<SwipeAxis>,
    recent: VecDeque<(u64, f64)>,
}

impl SwipeTracker {
    pub fn new(step: Size<f64, Logical>) -> Self {
        Self {
            step,
            moved: Point::default(),
            axis: None,
            recent: VecDeque::new(),
        }
    }

    /// Follows the fingers and returns what the desktop does once the direction is clear.
    pub fn moved(&mut self, delta: Point<f64, Logical>, time: InputTime) -> Option<Swipe> {
        let Some(axis) = self.axis else {
            self.moved += delta;
            if self.moved.x.hypot(self.moved.y) < DECISION_DISTANCE_PX {
                return None;
            }
            let is_horizontal = self.moved.x.abs() > self.moved.y.abs();
            let axis = if is_horizontal {
                SwipeAxis::Horizontal
            } else {
                SwipeAxis::Vertical
            };
            self.axis = Some(axis);
            return Some(Swipe::Moved { axis, steps: 0.0 });
        };
        let steps = match axis {
            SwipeAxis::Horizontal => -delta.x / self.step.w,
            SwipeAxis::Vertical => -delta.y / self.step.h,
        };
        self.recent.push_back((time.micros(), steps));
        self.forget_old(time);
        let steps = steps as f32;
        Some(Swipe::Moved { axis, steps })
    }

    /// Returns which way the fingers go, once that is clear.
    pub fn axis(&self) -> Option<SwipeAxis> {
        self.axis
    }

    fn forget_old(&mut self, now: InputTime) {
        let oldest = now.micros().saturating_sub(SPEED_WINDOW_MICROS);
        while self.recent.front().is_some_and(|(time, _)| *time < oldest) {
            self.recent.pop_front();
        }
    }

    /// Returns how the swipe ends, or nothing when the fingers hardly moved.
    pub fn ended(mut self, time: InputTime, is_cancelled: bool) -> Option<Swipe> {
        let axis = self.axis?;
        if is_cancelled {
            return Some(Swipe::Cancelled { axis });
        }
        self.forget_old(time);
        let began = self.recent.front().map_or(time.micros(), |(time, _)| *time);
        let micros = time.micros().saturating_sub(began).max(MIN_SPEED_MICROS);
        let way: f64 = self.recent.iter().map(|(_, steps)| steps).sum();
        let speed = (way * MICROS_PER_SECOND / micros as f64) as f32;
        Some(Swipe::Ended { axis, speed })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME_MICROS: u64 = 10_000;

    fn time(frame: u64) -> InputTime {
        InputTime::from_micros(frame * FRAME_MICROS)
    }

    /// Moves the fingers in ten equal parts and returns the tracker with the steps so far.
    fn swiped(way: (f64, f64)) -> (SwipeTracker, f32) {
        let mut tracker = SwipeTracker::new((400.0, 300.0).into());
        let mut total = 0.0;
        for frame in 1..=10 {
            let part = Point::from((way.0 / 10.0, way.1 / 10.0));
            if let Some(Swipe::Moved { steps, .. }) = tracker.moved(part, time(frame)) {
                total += steps;
            }
        }
        (tracker, total)
    }

    #[test]
    fn small_movements_are_no_swipe() {
        let (tracker, steps) = swiped((6.0, 9.0));
        assert_eq!(steps, 0.0);
        assert_eq!(tracker.ended(time(10), false), None);
    }

    #[test]
    fn the_first_clear_direction_counts_until_the_end() {
        let (mut tracker, steps) = swiped((-400.0, 30.0));
        assert!((steps - 0.9).abs() < 0.01, "{steps}");
        let upwards = tracker.moved((0.0, -300.0).into(), time(11));
        let axis = SwipeAxis::Horizontal;
        assert_eq!(upwards, Some(Swipe::Moved { axis, steps: 0.0 }));
    }

    #[test]
    fn fingers_that_go_up_open_more() {
        let (tracker, steps) = swiped((0.0, -300.0));
        assert!(steps > 0.8, "{steps}");
        let Some(Swipe::Ended { axis, speed }) = tracker.ended(time(10), false) else {
            panic!("the swipe must end");
        };
        assert_eq!(axis, SwipeAxis::Vertical);
        assert!(speed > 5.0, "{speed}");
    }

    #[test]
    fn fingers_that_rest_before_they_leave_have_no_speed() {
        let (tracker, _) = swiped((0.0, 300.0));
        let axis = SwipeAxis::Vertical;
        assert_eq!(tracker.ended(time(60), false), Some(Swipe::Ended { axis, speed: 0.0 }));
    }
}
