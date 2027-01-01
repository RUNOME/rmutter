//! What the pointer can be over, which matters for things that are dragged to X11 programs.

use std::{borrow::Cow, sync::Arc};

use smithay::{
    backend::input::InputTime,
    desktop::PopupKind,
    input::{
        Seat,
        dnd::{DndFocus, OfferData, Source},
        pointer::{
            AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
            GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent, GestureSwipeEndEvent,
            GestureSwipeUpdateEvent, MotionEvent, PointerTarget, RelativeMotionEvent,
        },
    },
    reexports::wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    utils::{IsAlive, Logical, Point, Serial},
    wayland::{seat::WaylandFocus, selection::data_device::WlOfferData},
    xwayland::{X11Surface, xwm::XwmOfferData},
};

use super::focus::KeyboardFocus;
use crate::core::state::Compositor;

#[derive(Clone, Debug, PartialEq)]
pub struct PointerFocus {
    pub surface: WlSurface,
    /// The X11 window behind the surface, which hears of dragged things in the X11 way.
    window: Option<Box<X11Surface>>,
}

impl Compositor {
    /// Finds out whether a surface under the pointer belongs to an X11 program.
    pub(crate) fn pointer_focus(&self, surface: WlSurface) -> PointerFocus {
        let windows = self.windows().filter_map(|managed| managed.window.x11_surface());
        let window = windows
            .chain(&self.x11.popups)
            .find(|window| window.wl_surface().as_ref() == Some(&surface));
        PointerFocus {
            window: window.cloned().map(Box::new),
            surface,
        }
    }
}

impl IsAlive for PointerFocus {
    fn alive(&self) -> bool {
        self.surface.alive()
    }
}

impl WaylandFocus for PointerFocus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        Some(Cow::Borrowed(&self.surface))
    }
}

impl From<PopupKind> for PointerFocus {
    fn from(popup: PopupKind) -> Self {
        Self {
            surface: popup.wl_surface().clone(),
            window: None,
        }
    }
}

impl From<KeyboardFocus> for PointerFocus {
    fn from(focus: KeyboardFocus) -> Self {
        let window = match &focus {
            KeyboardFocus::X11(window) => Some(window.clone()),
            KeyboardFocus::Surface(_) => None,
        };
        Self {
            surface: focus.into(),
            window,
        }
    }
}

impl PointerTarget<Compositor> for PointerFocus {
    fn enter(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &MotionEvent) {
        PointerTarget::enter(&self.surface, seat, state, event);
    }

    /// Keeps the position from a program that locked the pointer, because a game would take it for a movement.
    fn motion(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &MotionEvent) {
        if !state.is_pointer_locked(&self.surface) {
            PointerTarget::motion(&self.surface, seat, state, event);
        }
    }

    fn relative_motion(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &RelativeMotionEvent) {
        PointerTarget::relative_motion(&self.surface, seat, state, event);
    }

    fn button(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &ButtonEvent) {
        PointerTarget::button(&self.surface, seat, state, event);
    }

    fn axis(&self, seat: &Seat<Compositor>, state: &mut Compositor, frame: AxisFrame) {
        PointerTarget::axis(&self.surface, seat, state, frame);
    }

    fn frame(&self, seat: &Seat<Compositor>, state: &mut Compositor) {
        PointerTarget::frame(&self.surface, seat, state);
    }

    fn gesture_swipe_begin(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GestureSwipeBeginEvent) {
        PointerTarget::gesture_swipe_begin(&self.surface, seat, state, event);
    }

    fn gesture_swipe_update(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GestureSwipeUpdateEvent) {
        PointerTarget::gesture_swipe_update(&self.surface, seat, state, event);
    }

    fn gesture_swipe_end(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GestureSwipeEndEvent) {
        PointerTarget::gesture_swipe_end(&self.surface, seat, state, event);
    }

    fn gesture_pinch_begin(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GesturePinchBeginEvent) {
        PointerTarget::gesture_pinch_begin(&self.surface, seat, state, event);
    }

    fn gesture_pinch_update(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GesturePinchUpdateEvent) {
        PointerTarget::gesture_pinch_update(&self.surface, seat, state, event);
    }

    fn gesture_pinch_end(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GesturePinchEndEvent) {
        PointerTarget::gesture_pinch_end(&self.surface, seat, state, event);
    }

    fn gesture_hold_begin(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GestureHoldBeginEvent) {
        PointerTarget::gesture_hold_begin(&self.surface, seat, state, event);
    }

    fn gesture_hold_end(&self, seat: &Seat<Compositor>, state: &mut Compositor, event: &GestureHoldEndEvent) {
        PointerTarget::gesture_hold_end(&self.surface, seat, state, event);
    }

    fn leave(&self, seat: &Seat<Compositor>, state: &mut Compositor, serial: Serial, time: InputTime) {
        PointerTarget::leave(&self.surface, seat, state, serial, time);
    }
}

/// What a program was told about the thing that is dragged over it.
pub enum DragOffer<S: Source> {
    Wayland(WlOfferData<S>),
    X11(XwmOfferData<S>),
}

impl<S: Source> DragOffer<S> {
    fn wayland(&mut self) -> Option<&mut WlOfferData<S>> {
        match self {
            DragOffer::Wayland(offer) => Some(offer),
            DragOffer::X11(_) => None,
        }
    }

    fn x11(&mut self) -> Option<&mut XwmOfferData<S>> {
        match self {
            DragOffer::X11(offer) => Some(offer),
            DragOffer::Wayland(_) => None,
        }
    }
}

impl<S: Source> OfferData for DragOffer<S> {
    fn disable(&self) {
        match self {
            DragOffer::Wayland(offer) => offer.disable(),
            DragOffer::X11(offer) => offer.disable(),
        }
    }

    fn drop(&self) {
        match self {
            DragOffer::Wayland(offer) => offer.drop(),
            DragOffer::X11(offer) => offer.drop(),
        }
    }

    fn validated(&self) -> bool {
        match self {
            DragOffer::Wayland(offer) => offer.validated(),
            DragOffer::X11(offer) => offer.validated(),
        }
    }
}

impl DndFocus<Compositor> for PointerFocus {
    type OfferData<S>
        = DragOffer<S>
    where
        S: Source;

    fn enter<S: Source>(
        &self,
        state: &mut Compositor,
        display: &DisplayHandle,
        source: Arc<S>,
        seat: &Seat<Compositor>,
        location: Point<f64, Logical>,
        serial: &Serial,
    ) -> Option<DragOffer<S>> {
        match &self.window {
            Some(window) => {
                DndFocus::enter(window.as_ref(), state, display, source, seat, location, serial).map(DragOffer::X11)
            }
            None => {
                DndFocus::enter(&self.surface, state, display, source, seat, location, serial).map(DragOffer::Wayland)
            }
        }
    }

    fn motion<S: Source>(
        &self,
        state: &mut Compositor,
        offer: Option<&mut DragOffer<S>>,
        seat: &Seat<Compositor>,
        location: Point<f64, Logical>,
        time: InputTime,
    ) {
        match &self.window {
            Some(window) => {
                let offer = offer.and_then(DragOffer::x11);
                DndFocus::motion(window.as_ref(), state, offer, seat, location, time);
            }
            None => {
                let offer = offer.and_then(DragOffer::wayland);
                DndFocus::motion(&self.surface, state, offer, seat, location, time);
            }
        }
    }

    fn leave<S: Source>(&self, state: &mut Compositor, offer: Option<&mut DragOffer<S>>, seat: &Seat<Compositor>) {
        match &self.window {
            Some(window) => DndFocus::leave(window.as_ref(), state, offer.and_then(DragOffer::x11), seat),
            None => DndFocus::leave(&self.surface, state, offer.and_then(DragOffer::wayland), seat),
        }
    }

    fn drop<S: Source>(&self, state: &mut Compositor, offer: Option<&mut DragOffer<S>>, seat: &Seat<Compositor>) {
        match &self.window {
            Some(window) => DndFocus::drop(window.as_ref(), state, offer.and_then(DragOffer::x11), seat),
            None => DndFocus::drop(&self.surface, state, offer.and_then(DragOffer::wayland), seat),
        }
    }
}
