//! Pens of drawing tablets, which programs without support for them see as a mouse.

use smithay::{
    backend::input::{
        ButtonState, Event, InputBackend, InputTime, ProximityState, TabletToolButtonEvent, TabletToolDescriptor,
        TabletToolEvent, TabletToolProximityEvent, TabletToolTipEvent, TabletToolTipState,
    },
    input::tablet::{
        TabletDescriptor, TabletSeatTrait,
        tool::{
            AxisFrame, ButtonEvent, DownEvent, MotionEvent, ProximityInEvent, ProximityOutEvent, TabletToolHandle,
            UpEvent,
        },
    },
    reexports::wayland_server::{Resource, protocol::wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER},
};

use super::{
    input::{BUTTON_LEFT, BUTTON_RIGHT},
    state::Compositor,
    windows::Hit,
};

/// The lower button at the side of a pen in Linux input events.
const PEN_BUTTON: u32 = 0x14b;

type Focus = (WlSurface, Point<f64, Logical>);

/// Returns what changed about how a pen is held.
fn changed_axes<B: InputBackend>(event: &impl TabletToolEvent<B>) -> AxisFrame {
    AxisFrame {
        pressure: event.pressure_has_changed().then(|| event.pressure()),
        distance: event.distance_has_changed().then(|| event.distance()),
        tilt: event.tilt_has_changed().then(|| event.tilt()),
        rotation: event.rotation_has_changed().then(|| event.rotation()),
        slider: event.slider_has_changed().then(|| event.slider_position()),
        wheel: event
            .wheel_has_changed()
            .then(|| (event.wheel_delta(), event.wheel_delta_discrete())),
    }
}

impl Compositor {
    fn pen_place<B: InputBackend>(&self, event: &impl TabletToolEvent<B>) -> Point<f64, Logical> {
        let screen = self.screen_under(self.input.pen_tablet_size);
        self.place_on(screen.or(self.output.as_ref()), event)
    }

    fn pen(&mut self, tool: &TabletToolDescriptor) -> TabletToolHandle<Self> {
        let seat = self.seat.tablet_seat();
        let known = seat.get_tool(tool);
        known.unwrap_or_else(|| {
            let display = self.display.clone();
            seat.add_wp_tool(self, &display, tool)
        })
    }

    /// Returns what gets the events of a pen at a position, or nothing where the pen is a mouse.
    fn pen_focus(&mut self, tool: &TabletToolHandle<Self>, place: Point<f64, Logical>) -> Option<Focus> {
        if self.pointer.is_grabbed() || self.is_shell_at(place) {
            return None;
        }
        let (Hit::Surface(_, surface, origin) | Hit::Popup(surface, origin)) = self.hit_at(place)? else {
            return None;
        };
        let client = surface.client()?;
        let knows_pens = tool.client_tools(&client).next().is_some();
        knows_pens.then_some((surface, origin))
    }

    pub(super) fn pen_came_or_left<B: InputBackend>(&mut self, event: &B::TabletToolProximityEvent) {
        let (place, time) = (self.pen_place::<B>(event), event.time());
        let pen = self.pen(&event.tool());
        let serial = SERIAL_COUNTER.next_serial();
        self.pointer_moved(place, time);
        if event.state() == ProximityState::Out {
            self.release_pen_button(time);
            pen.proximity_out(self, &ProximityOutEvent { serial, time });
        } else if let Some(tablet) = self
            .seat
            .tablet_seat()
            .get_tablet(&TabletDescriptor::from(&event.device()))
        {
            let focus = self.pen_focus(&pen, place);
            let came = ProximityInEvent {
                location: place,
                axis: Some(changed_axes::<B>(event)),
                serial,
                time,
            };
            pen.proximity_in(self, focus, tablet, &came);
        }
        pen.frame(self, time);
    }

    pub(super) fn pen_moved<B: InputBackend>(&mut self, event: &B::TabletToolAxisEvent) {
        let (place, time) = (self.pen_place::<B>(event), event.time());
        let pen = self.pen(&event.tool());
        self.pointer_moved(place, time);
        let focus = self.pen_focus(&pen, place);
        let moved = MotionEvent {
            location: place,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        pen.motion(self, focus, &moved);
        pen.axis(self, changed_axes::<B>(event));
        pen.frame(self, time);
    }

    pub(super) fn pen_tip_changed<B: InputBackend>(&mut self, event: &B::TabletToolTipEvent) {
        let (place, time) = (self.pen_place::<B>(event), event.time());
        let pen = self.pen(&event.tool());
        let serial = SERIAL_COUNTER.next_serial();
        if event.tip_state() == TabletToolTipState::Up {
            self.release_pen_button(time);
            pen.up(self, &UpEvent { serial, time });
        } else if self.pen_focus(&pen, place).is_some() {
            if let Some(Hit::Surface(id, ..)) = self.hit_at(place) {
                self.activate_window(id);
            }
            pen.down(self, &DownEvent { serial, time });
        } else {
            self.press_pen_button(BUTTON_LEFT, time);
        }
        pen.frame(self, time);
    }

    pub(super) fn pen_button_changed<B: InputBackend>(&mut self, event: &B::TabletToolButtonEvent) {
        let (place, time, state) = (self.pen_place::<B>(event), event.time(), event.button_state());
        let pen = self.pen(&event.tool());
        if state == ButtonState::Released {
            self.release_pen_button(time);
        } else if event.button() == PEN_BUTTON && self.pen_focus(&pen, place).is_none() {
            self.press_pen_button(BUTTON_RIGHT, time);
            return;
        }
        let changed = ButtonEvent {
            serial: SERIAL_COUNTER.next_serial(),
            button: event.button(),
            state,
            time,
        };
        pen.button(self, &changed);
        pen.frame(self, time);
    }

    /// Presses a mouse button for a program that does not know pens.
    fn press_pen_button(&mut self, button: u32, time: InputTime) {
        self.release_pen_button(time);
        self.input.pen_button = Some(button);
        self.button_changed(button, ButtonState::Pressed, time);
    }

    fn release_pen_button(&mut self, time: InputTime) {
        if let Some(button) = self.input.pen_button.take() {
            self.button_changed(button, ButtonState::Released, time);
        }
    }
}
