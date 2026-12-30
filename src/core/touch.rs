//! Touch screens, where the desktop itself is used as if the finger were a mouse.

use std::time::Duration;

use smithay::{
    backend::input::{AbsolutePositionEvent, ButtonState, Event, InputBackend, InputTime, TouchEvent, TouchSlot},
    input::touch::{DownEvent, MotionEvent, UpEvent},
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Point, SERIAL_COUNTER, Serial, Transform},
};
use tracing::warn;

use super::{
    gestures::DESKTOP_FINGERS,
    input::{BUTTON_LEFT, BUTTON_RIGHT},
    keybindings::ShellAction,
    screens::{area_of, is_built_in},
    state::Compositor,
    swipe::SwipeTracker,
    windows::Hit,
};
use crate::backends::Backend;

/// How long a finger rests until it does what the right mouse button does.
const LONG_PRESS_TIME: Duration = Duration::from_millis(500);
/// How far a finger may move and still rest.
const REST_DISTANCE_PX: f64 = 12.0;
/// How far fingers move on a screen for a whole workspace or view, as shares of its width and height.
const SCREEN_STEP_SHARES: (f64, f64) = (0.8, 0.4);
/// The strip at the bottom of the screen from which a finger pulls up the keyboard.
const EDGE_HEIGHT_PX: f64 = 16.0;
const EDGE_PULL_PX: f64 = 72.0;
/// How much a touchscreen may differ from the picture area of the screen it lies on.
const MAX_SIZE_DIFFERENCE: f64 = 0.05;

/// The size of the surface of a touchscreen or tablet in millimeters.
pub(crate) type SurfaceSize = (f64, f64);

/// Returns whether a touch surface lies on a screen of the same size.
fn fits(surface: SurfaceSize, screen_mm: (i32, i32)) -> bool {
    let is_close = |one: f64, other: i32| (one - f64::from(other)).abs() <= f64::from(other) * MAX_SIZE_DIFFERENCE;
    screen_mm.0 > 0 && is_close(surface.0, screen_mm.0) && is_close(surface.1, screen_mm.1)
}

impl Compositor {
    /// Returns the screen that lies under a touch surface, if one has the same size.
    pub(super) fn screen_under(&self, surface: Option<SurfaceSize>) -> Option<&Output> {
        let surface = surface?;
        self.outputs().find(|output| {
            let size = output.physical_properties().size;
            fits(surface, (size.w, size.h))
        })
    }

    /// Returns the screen that is touched, which is the one of a laptop when the sizes do not tell.
    fn touched_screen(&self) -> Option<&Output> {
        self.screen_under(self.input.touchscreen_size)
            .or_else(|| self.outputs().find(|output| is_built_in(&output.name())))
            .or(self.output.as_ref())
    }

    /// Returns where something on a touch surface is on the desktop.
    pub(super) fn place_on<B: InputBackend>(
        &self,
        output: Option<&Output>,
        event: &impl AbsolutePositionEvent<B>,
    ) -> Point<f64, Logical> {
        let screen = output.map(area_of).unwrap_or_default();
        let turn = match (&self.backend, output) {
            (Some(Backend::Native(_)), Some(output)) => output.current_transform(),
            // A window of another desktop is turned by that desktop.
            _ => Transform::Normal,
        };
        let size = turn.invert().transform_size(screen.size);
        turn.transform_point_in(event.position_transformed(size), &size.to_f64()) + screen.loc.to_f64()
    }

    fn touched_place<B: InputBackend>(&self, event: &impl AbsolutePositionEvent<B>) -> Point<f64, Logical> {
        self.place_on(self.touched_screen(), event)
    }

    /// Returns whether a finger moves the pointer now.
    fn is_pointing(&self, slot: TouchSlot) -> bool {
        self.input.pointing_finger == Some(slot)
    }

    pub(crate) fn touch_down<B: InputBackend>(&mut self, event: &B::TouchDownEvent) {
        let (place, slot, time) = (self.touched_place::<B>(event), event.slot(), event.time());
        self.input.fingers.insert(slot, place);
        if self.input.is_swiping_screen {
            return;
        }
        self.stop_long_press();
        // The keyboard on the screen is used with many fingers.
        if self.input.fingers.len() >= DESKTOP_FINGERS && self.input.used_fingers.is_empty() && !self.is_locked {
            self.start_screen_swipe();
            return;
        }
        let point = self.shell_point(place);
        let is_used = self.with_shell(|shell, compositor| shell.finger_down(compositor, slot, point));
        if is_used == Some(true) {
            self.input.used_fingers.insert(slot);
            self.queue_redraw();
            return;
        }
        self.input.pulling_finger =
            (self.input.fingers.len() == 1 && self.is_at_lower_edge(place)).then_some((slot, place));
        let hit = self.hit_at(place);
        if let (Some(Hit::Surface(id, surface, origin)), Some(touch)) = (hit, self.seat.get_touch())
            && !self.is_shell_at(place)
            // Menus of programs and of the desktop close only for a press of the pointer.
            && !self.pointer.is_grabbed()
        {
            self.activate_window(id);
            let down = DownEvent {
                slot,
                location: place,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            };
            self.input.has_open_touch_frame = true;
            touch.down(self, Some((surface, origin)), &down);
        } else if self.input.pointing_finger.is_none() {
            self.input.pointing_finger = Some(slot);
            self.pointer_moved(place, time);
            self.button_changed(BUTTON_LEFT, ButtonState::Pressed, time);
            self.start_long_press(place);
        }
    }

    /// Returns whether a program may move or resize a window with a press, after which a finger is the mouse.
    pub(crate) fn is_held_with(&mut self, serial: Serial) -> bool {
        if self.pointer.has_grab(serial) {
            return true;
        }
        let Some(touch) = self.seat.get_touch().filter(|touch| touch.has_grab(serial)) else {
            return false;
        };
        let Some(slot) = touch.grab_start_data().map(|grab| grab.slot) else {
            return false;
        };
        let place = self.input.fingers.get(&slot).copied();
        touch.cancel(self);
        self.input.pulling_finger = None;
        self.input.pointing_finger = Some(slot);
        if let Some(place) = place {
            self.pointer_moved(place, InputTime::now());
        }
        true
    }

    fn is_at_lower_edge(&self, place: Point<f64, Logical>) -> bool {
        let screen = self.touched_screen().map(area_of).unwrap_or_default().to_f64();
        place.y >= screen.loc.y + screen.size.h - EDGE_HEIGHT_PX
    }

    fn start_long_press(&mut self, place: Point<f64, Logical>) {
        let timer = Timer::from_duration(LONG_PRESS_TIME);
        let started = self.handle.insert_source(timer, |_, (), state| {
            state.input.long_press = None;
            state.finish_long_press();
            TimeoutAction::Drop
        });
        match started {
            Ok(token) => self.input.long_press = Some((place, token)),
            Err(error) => warn!(%error, "A resting finger opens no menu"),
        }
    }

    fn stop_long_press(&mut self) {
        if let Some((_, token)) = self.input.long_press.take() {
            self.handle.remove(token);
        }
    }

    /// Does what the right mouse button does where the finger rests.
    fn finish_long_press(&mut self) {
        if self.input.pointing_finger.is_none() {
            return;
        }
        let time = InputTime::now();
        self.take_press_back(time);
        self.button_changed(BUTTON_RIGHT, ButtonState::Pressed, time);
        self.button_changed(BUTTON_RIGHT, ButtonState::Released, time);
    }

    /// Lets go of what a finger pressed without using it.
    fn take_press_back(&mut self, time: InputTime) {
        self.stop_long_press();
        if self.input.pointing_finger.take().is_none() {
            return;
        }
        self.input.forget_press();
        self.with_shell(|shell, _| shell.press_taken_back());
        self.button_changed(BUTTON_LEFT, ButtonState::Released, time);
    }

    /// Takes all fingers from programs and uses them for the desktop until they leave.
    fn start_screen_swipe(&mut self) {
        let screen = self.touched_screen().map(area_of).unwrap_or_default().size.to_f64();
        let step = (screen.w * SCREEN_STEP_SHARES.0, screen.h * SCREEN_STEP_SHARES.1);
        self.take_fingers();
        self.input.swipe = Some(SwipeTracker::new(step.into()));
    }

    fn take_fingers(&mut self) {
        self.input.pulling_finger = None;
        self.input.is_swiping_screen = true;
        self.take_press_back(InputTime::now());
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
    }

    /// Shows the keyboard when a finger pulls it up from the edge.
    fn follow_pull(&mut self, slot: TouchSlot, place: Point<f64, Logical>) {
        let is_pulled = |(finger, start): (TouchSlot, Point<f64, Logical>)| {
            finger == slot && start.y - place.y >= EDGE_PULL_PX && start.y - place.y > (start.x - place.x).abs()
        };
        if self.input.pulling_finger.is_some_and(is_pulled) {
            self.take_fingers();
            self.with_shell(|shell, compositor| shell.action(compositor, ShellAction::ShowKeyboard));
            self.queue_redraw();
        }
    }

    pub(crate) fn touch_moved<B: InputBackend>(&mut self, event: &B::TouchMotionEvent) {
        let (place, slot, time) = (self.touched_place::<B>(event), event.slot(), event.time());
        let before = self.input.fingers.insert(slot, place).unwrap_or(place);
        if self.input.is_swiping_screen {
            let share = 1.0 / self.input.fingers.len() as f64;
            let delta = (place - before).upscale(share);
            let swipe = self.input.swipe.as_mut().and_then(|swipe| swipe.moved(delta, time));
            self.swipe_desktop(swipe);
            return;
        }
        if self.input.used_fingers.contains(&slot) {
            return;
        }
        self.follow_pull(slot, place);
        let has_left = |start: Point<f64, Logical>| (place - start).x.hypot((place - start).y) > REST_DISTANCE_PX;
        if self
            .input
            .long_press
            .as_ref()
            .is_some_and(|(start, _)| has_left(*start))
        {
            self.stop_long_press();
            let point = self.shell_point(place);
            let swipes = self.with_shell(|shell, _| shell.swipes_with_one_finger(point));
            if swipes == Some(true) && self.is_pointing(slot) {
                self.start_screen_swipe();
                return;
            }
        }
        if self.is_pointing(slot) {
            self.pointer_moved(place, time);
        } else if let Some(touch) = self.seat.get_touch() {
            let motion = MotionEvent {
                slot,
                location: place,
                time,
            };
            self.input.has_open_touch_frame = true;
            touch.motion(self, None, &motion);
        }
    }

    pub(crate) fn touch_up(&mut self, slot: TouchSlot, time: InputTime) {
        self.stop_long_press();
        self.input.fingers.remove(&slot);
        if self.input.is_swiping_screen {
            let swipe = self.input.swipe.take().and_then(|swipe| swipe.ended(time, false));
            self.swipe_desktop(swipe);
            // The other fingers mean nothing until all of them left.
            self.input.is_swiping_screen = !self.input.fingers.is_empty();
            return;
        }
        if self.input.used_fingers.remove(&slot) {
            self.with_shell(|shell, compositor| shell.finger_up(compositor, slot));
            self.queue_redraw();
        } else if self.is_pointing(slot) {
            self.input.pointing_finger = None;
            self.button_changed(BUTTON_LEFT, ButtonState::Released, time);
        } else if let Some(touch) = self.seat.get_touch() {
            let serial = SERIAL_COUNTER.next_serial();
            self.input.has_open_touch_frame = true;
            touch.up(self, &UpEvent { slot, serial, time });
        }
    }

    pub(crate) fn touch_frame(&mut self) {
        let is_open = std::mem::take(&mut self.input.has_open_touch_frame);
        if let Some(touch) = self.seat.get_touch().filter(|_| is_open) {
            touch.frame(self);
        }
    }

    pub(crate) fn touch_cancelled(&mut self) {
        for slot in std::mem::take(&mut self.input.used_fingers) {
            self.with_shell(|shell, compositor| shell.finger_up(compositor, slot));
            self.queue_redraw();
        }
        let time = InputTime::now();
        self.input.fingers.clear();
        if std::mem::take(&mut self.input.is_swiping_screen) {
            let swipe = self.input.swipe.take().and_then(|swipe| swipe.ended(time, true));
            self.swipe_desktop(swipe);
        }
        self.take_press_back(time);
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_touchscreen_belongs_to_the_screen_of_its_size() {
        assert!(fits((344.5, 193.8), (344, 194)));
        assert!(!fits((344.5, 193.8), (527, 296)));
        // Some screens do not tell their size.
        assert!(!fits((0.0, 0.0), (0, 0)));
    }
}
