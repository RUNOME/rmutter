//! Touch screens, where the desktop itself is used as if the finger were a mouse.

use smithay::{
    backend::input::{AbsolutePositionEvent, ButtonState, Event, InputBackend, InputTime, TouchEvent, TouchSlot},
    input::touch::{DownEvent, MotionEvent, UpEvent},
    utils::{Logical, Point, SERIAL_COUNTER, Transform},
};

use super::{input::BUTTON_LEFT, state::Compositor, windows::Hit};
use crate::backends::Backend;

impl Compositor {
    /// Returns how a touchscreen is turned, which a window of another desktop takes care of itself.
    fn touch_turn(&self) -> Transform {
        match (&self.backend, &self.output) {
            (Some(Backend::Native(_)), Some(output)) => output.current_transform(),
            _ => Transform::Normal,
        }
    }

    /// Returns where a finger is, which is always on the main screen.
    fn touched_place<B: InputBackend>(&self, event: &impl AbsolutePositionEvent<B>) -> Point<f64, Logical> {
        let screen = self.screen();
        let turn = self.touch_turn();
        let size = turn.invert().transform_size(screen.size);
        turn.transform_point_in(event.position_transformed(size), &size.to_f64()) + screen.loc.to_f64()
    }

    /// Returns whether a finger moves the pointer now.
    fn is_pointing(&self, slot: TouchSlot) -> bool {
        self.input.pointing_finger == Some(slot)
    }

    pub(crate) fn touch_down<B: InputBackend>(&mut self, event: &B::TouchDownEvent) {
        let (place, slot, time) = (self.touched_place::<B>(event), event.slot(), event.time());
        let point = self.shell_point(place);
        let is_used = self.with_shell(|shell, compositor| shell.finger_down(compositor, slot, point));
        if is_used == Some(true) {
            self.input.used_fingers.insert(slot);
            self.queue_redraw();
            return;
        }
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
        }
    }

    pub(crate) fn touch_moved<B: InputBackend>(&mut self, event: &B::TouchMotionEvent) {
        let (place, slot, time) = (self.touched_place::<B>(event), event.slot(), event.time());
        if self.input.used_fingers.contains(&slot) {
            return;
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
        if self.input.pointing_finger.take().is_some() {
            self.button_changed(BUTTON_LEFT, ButtonState::Released, InputTime::now());
        }
        if let Some(touch) = self.seat.get_touch() {
            touch.cancel(self);
        }
    }
}
