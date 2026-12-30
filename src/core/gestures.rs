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
    utils::SERIAL_COUNTER,
};

use super::{
    state::Compositor,
    swipe::{Swipe, SwipeTracker},
};

/// Fewer fingers belong to the program under the pointer.
pub(super) const DESKTOP_FINGERS: usize = 3;
/// How far fingers move on a touchpad for a whole workspace or view.
const TOUCHPAD_STEP_PX: (f64, f64) = (400.0, 300.0);

impl Compositor {
    /// Lets the shell follow fingers that swipe over the desktop.
    pub(super) fn swipe_desktop(&mut self, swipe: Option<Swipe>) {
        if let Some(swipe) = swipe.filter(|_| !self.is_locked) {
            self.with_shell(|shell, compositor| shell.swiped(compositor, swipe));
            self.queue_redraw();
        }
    }

    /// Handles a gesture, or returns the event if it is none.
    pub(crate) fn follow_gesture<B: InputBackend>(&mut self, event: InputEvent<B>) {
        let pointer = self.pointer.clone();
        let serial = SERIAL_COUNTER.next_serial();
        match event {
            InputEvent::GestureSwipeBegin { event } if event.fingers() as usize >= DESKTOP_FINGERS => {
                self.input.swipe = Some(SwipeTracker::new(TOUCHPAD_STEP_PX.into()));
            }
            InputEvent::GestureSwipeBegin { event } => {
                let (time, fingers) = (event.time(), event.fingers());
                pointer.gesture_swipe_begin(self, &SwipeBegin { serial, time, fingers });
            }
            InputEvent::GestureSwipeUpdate { event } => {
                let (time, delta) = (event.time(), event.delta());
                match &mut self.input.swipe {
                    Some(swipe) => {
                        let swipe = swipe.moved(delta, time);
                        self.swipe_desktop(swipe);
                    }
                    None => pointer.gesture_swipe_update(self, &SwipeUpdate { time, delta }),
                }
            }
            InputEvent::GestureSwipeEnd { event } => {
                let (time, cancelled) = (event.time(), event.cancelled());
                match self.input.swipe.take() {
                    Some(swipe) => self.swipe_desktop(swipe.ended(time, cancelled)),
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
