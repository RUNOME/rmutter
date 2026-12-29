//! Swipes with several fingers on a touchpad.

use smithay::{
    backend::input::{
        Event, GestureBeginEvent, GestureEndEvent, GesturePinchUpdateEvent, GestureSwipeUpdateEvent, InputBackend,
        InputEvent,
    },
    input::pointer::{
        GestureHoldBeginEvent as HoldBegin, GestureHoldEndEvent as HoldEnd, GesturePinchBeginEvent as PinchBegin,
        GesturePinchEndEvent as PinchEnd, GesturePinchUpdateEvent as PinchUpdate, GestureSwipeBeginEvent as SwipeBegin,
        GestureSwipeEndEvent as SwipeEnd, GestureSwipeUpdateEvent as SwipeUpdate,
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::{
    keybindings::{ShellAction, Shortcut},
    state::Compositor,
    workspaces::Step,
};

/// Fewer fingers belong to the program under the pointer.
const DESKTOP_FINGERS: u32 = 3;
const MIN_SWIPE_PX: f64 = 80.0;

/// Returns what a finished swipe over the desktop does.
fn swipe_shortcut(moved: Point<f64, Logical>) -> Option<Shortcut> {
    if moved.x.hypot(moved.y) < MIN_SWIPE_PX {
        return None;
    }
    if moved.x.abs() < moved.y.abs() {
        return Some(Shortcut::Shell(ShellAction::ToggleOverview));
    }
    // The workspaces follow the fingers, so a swipe to the left brings the next one.
    let step = if moved.x < 0.0 { Step::Next } else { Step::Previous };
    Some(Shortcut::SwitchWorkspace(step))
}

impl Compositor {
    /// Handles a gesture, or returns the event if it is none.
    pub(crate) fn follow_gesture<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let pointer = self.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        match event {
            InputEvent::GestureSwipeBegin { event } if event.fingers() >= DESKTOP_FINGERS => {
                self.input.swipe = Some(Point::default());
            }
            InputEvent::GestureSwipeBegin { event } => {
                let (time, fingers) = (event.time(), event.fingers());
                pointer.gesture_swipe_begin(self, &SwipeBegin { serial, time, fingers });
            }
            InputEvent::GestureSwipeUpdate { event } => {
                let (time, delta) = (event.time(), event.delta());
                match &mut self.input.swipe {
                    Some(moved) => *moved += delta,
                    None => pointer.gesture_swipe_update(self, &SwipeUpdate { time, delta }),
                }
            }
            InputEvent::GestureSwipeEnd { event } => {
                let (time, cancelled) = (event.time(), event.cancelled());
                match self.input.swipe.take() {
                    Some(moved) if !cancelled => {
                        if let Some(shortcut) = swipe_shortcut(moved) {
                            self.run_shortcut(shortcut);
                        }
                    }
                    Some(_) => {}
                    None => pointer.gesture_swipe_end(
                        self,
                        &SwipeEnd {
                            serial,
                            time,
                            cancelled,
                        },
                    ),
                }
            }
            InputEvent::GesturePinchBegin { event } => {
                let (time, fingers) = (event.time(), event.fingers());
                pointer.gesture_pinch_begin(self, &PinchBegin { serial, time, fingers });
            }
            InputEvent::GesturePinchUpdate { event } => {
                let update = PinchUpdate {
                    time: event.time(),
                    delta: event.delta(),
                    scale: event.scale(),
                    rotation: event.rotation(),
                };
                pointer.gesture_pinch_update(self, &update);
            }
            InputEvent::GesturePinchEnd { event } => {
                let (time, cancelled) = (event.time(), event.cancelled());
                pointer.gesture_pinch_end(
                    self,
                    &PinchEnd {
                        serial,
                        time,
                        cancelled,
                    },
                );
            }
            InputEvent::GestureHoldBegin { event } => {
                let (time, fingers) = (event.time(), event.fingers());
                pointer.gesture_hold_begin(self, &HoldBegin { serial, time, fingers });
            }
            InputEvent::GestureHoldEnd { event } => {
                let (time, cancelled) = (event.time(), event.cancelled());
                pointer.gesture_hold_end(
                    self,
                    &HoldEnd {
                        serial,
                        time,
                        cancelled,
                    },
                );
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_swipes_switch_workspaces_or_open_the_overview() {
        assert_eq!(swipe_shortcut((20.0, 30.0).into()), None);
        let next = Some(Shortcut::SwitchWorkspace(Step::Next));
        assert_eq!(swipe_shortcut((-200.0, 30.0).into()), next);
        let overview = Some(Shortcut::Shell(ShellAction::ToggleOverview));
        assert_eq!(swipe_shortcut((20.0, -200.0).into()), overview);
    }
}
