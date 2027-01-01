//! Windows and popups of programs.

use smithay::{
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupPointerGrab, PopupUngrabStrategy, Window, find_popup_root_surface,
        get_popup_toplevel_coords,
    },
    input::pointer::Focus,
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::ResizeEdge,
        wayland_server::protocol::{wl_output::WlOutput, wl_seat::WlSeat},
    },
    utils::{Logical, Point, Serial},
    wayland::shell::xdg::{
        PopupSurface, PositionerState, ShellClient, ToplevelSurface, XdgShellHandler, XdgShellState,
    },
};
use tracing::{debug, warn};

use crate::{
    core::{
        drag::{DragKind, Edges},
        screens::area_of,
        shell::MenuPlace,
        state::Compositor,
        window::{Placement, WindowId},
    },
    x11::KeyboardFocus,
};

fn edges(edge: ResizeEdge) -> Edges {
    Edges {
        left: matches!(edge, ResizeEdge::Left | ResizeEdge::TopLeft | ResizeEdge::BottomLeft),
        right: matches!(edge, ResizeEdge::Right | ResizeEdge::TopRight | ResizeEdge::BottomRight),
        top: matches!(edge, ResizeEdge::Top | ResizeEdge::TopLeft | ResizeEdge::TopRight),
        bottom: matches!(
            edge,
            ResizeEdge::Bottom | ResizeEdge::BottomLeft | ResizeEdge::BottomRight
        ),
    }
}

impl Compositor {
    fn toplevel_id(&self, toplevel: &ToplevelSurface) -> Option<WindowId> {
        self.window_of(toplevel.wl_surface())
    }

    fn request_placement(&mut self, toplevel: &ToplevelSurface, placement: Placement) {
        if let Some(id) = self.toplevel_id(toplevel) {
            self.place_window(id, placement);
        }
        answer(toplevel);
    }

    /// Moves a popup so that it stays on the screen.
    fn unconstrain_popup(&self, popup: &PopupSurface) {
        let kind = PopupKind::Xdg(popup.clone());
        let window = find_popup_root_surface(&kind)
            .ok()
            .and_then(|root| self.window_of(&root))
            .and_then(|id| self.window(id));
        let Some(managed) = window else {
            return;
        };
        let mut room = self.screen_of(managed);
        room.loc -= managed.content_corner() + get_popup_toplevel_coords(&kind);
        popup.with_pending_state(|state| state.geometry = state.positioner.get_unconstrained_geometry(room));
    }
}

/// Sends the current state, which the protocol wants even when nothing changed.
fn answer(toplevel: &ToplevelSurface) {
    if toplevel.is_initial_configure_sent() {
        toplevel.send_configure();
    }
}

impl XdgShellHandler for Compositor {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.protocols.xdg_shell
    }

    fn client_pong(&mut self, client: ShellClient) {
        self.client_answered(&client);
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        self.add_window(Window::new_wayland_window(surface));
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.remove_window(id);
        }
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        if let Err(error) = self.popups.track_popup(PopupKind::Xdg(surface)) {
            warn!(%error, "Could not track a popup");
        }
    }

    fn reposition_request(&mut self, surface: PopupSurface, positioner: PositionerState, token: u32) {
        surface.with_pending_state(|state| {
            state.geometry = positioner.get_geometry();
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn grab(&mut self, surface: PopupSurface, _seat: WlSeat, serial: Serial) {
        if self.is_locked {
            surface.send_popup_done();
            return;
        }
        let kind = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&kind) else {
            return;
        };
        let seat = self.seat.clone();
        let mut grab = match self
            .popups
            .grab_popup(KeyboardFocus::Surface(root), kind, &seat, serial)
        {
            Ok(grab) => grab,
            Err(error) => {
                debug!(%error, "A popup could not take input");
                return;
            }
        };
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        let previous = grab.previous_serial().unwrap_or(serial);
        let is_keyboard_taken = keyboard.is_grabbed() && !keyboard.has_grab(serial) && !keyboard.has_grab(previous);
        let is_pointer_taken = pointer.is_grabbed() && !pointer.has_grab(serial) && !pointer.has_grab(previous);
        if is_keyboard_taken || is_pointer_taken {
            grab.ungrab(PopupUngrabStrategy::All);
            return;
        }
        keyboard.set_focus(self, grab.current_grab(), serial);
        keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
    }

    fn move_request(&mut self, surface: ToplevelSurface, _seat: WlSeat, serial: Serial) {
        if let Some(id) = self.toplevel_id(&surface)
            && self.is_held_with(serial)
        {
            self.start_drag(id, DragKind::Move);
        }
    }

    fn resize_request(&mut self, surface: ToplevelSurface, _seat: WlSeat, serial: Serial, edge: ResizeEdge) {
        if let Some(id) = self.toplevel_id(&surface)
            && self.is_held_with(serial)
        {
            self.start_drag(id, DragKind::Resize(edges(edge)));
        }
    }

    fn show_window_menu(
        &mut self,
        surface: ToplevelSurface,
        _seat: WlSeat,
        _serial: Serial,
        location: Point<i32, Logical>,
    ) {
        if let Some(managed) = self.toplevel_id(&surface).and_then(|id| self.window(id)) {
            let position = managed.content_corner() + location;
            self.show_menu(MenuPlace::Window(managed.id), position.to_f64());
        }
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.request_placement(&surface, Placement::Maximized);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        let placement = self
            .toplevel_id(&surface)
            .and_then(|id| self.window(id))
            .map(|managed| managed.placement);
        if placement == Some(Placement::Maximized) {
            self.request_placement(&surface, Placement::Floating);
        } else {
            answer(&surface);
        }
    }

    fn fullscreen_request(&mut self, surface: ToplevelSurface, output: Option<WlOutput>) {
        let wanted = output.as_ref().and_then(Output::from_resource);
        if let Some((output, id)) = wanted.zip(self.toplevel_id(&surface))
            && self.window(id).is_some_and(|managed| managed.is_mapped)
        {
            self.place_window_on(id, Placement::Fullscreen, area_of(&output));
            self.tidy_workspaces();
        }
        self.request_placement(&surface, Placement::Fullscreen);
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.leave_fullscreen(id);
        }
        answer(&surface);
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        if let Some(id) = self.toplevel_id(&surface) {
            self.minimize_window(id);
        }
    }

    fn app_id_changed(&mut self, _surface: ToplevelSurface) {
        self.queue_redraw();
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.queue_redraw();
    }
}
