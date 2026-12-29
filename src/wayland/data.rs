//! Clipboard, drag and drop, and requests to come to the front.

use std::os::fd::OwnedFd;

use smithay::{
    input::{
        Seat,
        dnd::{DnDGrab, DndGrabHandler, DndTarget, GrabType, Source},
        pointer::Focus,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Serial},
    wayland::{
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler},
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
        },
        xdg_activation::{XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData},
    },
};

use crate::core::state::Compositor;

/// How long a request to come to the front stays valid.
const ACTIVATION_TOKEN_SECONDS: u64 = 10;

impl SelectionHandler for Compositor {
    /// Only X11 programs set a selection that needs help from here, so there is nothing to tell apart.
    type SelectionUserData = ();

    fn new_selection(&mut self, target: SelectionTarget, source: Option<SelectionSource>, _seat: Seat<Self>) {
        self.x11
            .offer_selection(target, source.map(|source| source.mime_types()));
    }

    fn send_selection(&mut self, target: SelectionTarget, mime_type: String, fd: OwnedFd, _seat: Seat<Self>, (): &()) {
        self.x11.send_selection(target, mime_type, fd);
    }
}

impl DataDeviceHandler for Compositor {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.protocols.data_device
    }
}

impl PrimarySelectionHandler for Compositor {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.protocols.primary_selection
    }
}

impl WaylandDndGrabHandler for Compositor {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        let pointer = self.pointer.clone();
        match (kind, pointer.grab_start_data()) {
            (GrabType::Pointer, Some(start)) => {
                self.drag_icon = icon;
                let grab = DnDGrab::new_pointer(&self.display.clone(), start, source, seat);
                pointer.set_grab(self, grab, serial, Focus::Keep);
            }
            _ => source.cancel(),
        }
    }
}

impl DndGrabHandler for Compositor {
    fn dropped(
        &mut self,
        _target: Option<DndTarget<'_, Self>>,
        _is_accepted: bool,
        _seat: Seat<Self>,
        _position: Point<f64, Logical>,
    ) {
        self.drag_icon = None;
        self.queue_redraw();
    }
}

impl XdgActivationHandler for Compositor {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.xdg_activation
    }

    /// Brings a window to the front only when the request follows from something the user did.
    fn request_activation(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData, surface: WlSurface) {
        let last_input = [self.keyboard.last_enter(), self.pointer.last_enter()];
        let follows_input = data
            .serial
            .as_ref()
            .is_some_and(|(serial, _)| last_input.iter().flatten().any(|last| serial.is_no_older_than(last)));
        let is_recent = data.timestamp.elapsed().as_secs() < ACTIVATION_TOKEN_SECONDS;
        if follows_input
            && is_recent
            && let Some(id) = self.window_of(&surface)
        {
            self.activate_window(id);
        }
    }
}
