//! Reacts to what X11 programs do with their windows.

use std::os::fd::OwnedFd;

use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Rectangle},
    wayland::{
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, current_data_device_selection_userdata,
                request_data_device_client_selection, set_data_device_selection,
            },
            primary_selection::{
                clear_primary_selection, current_primary_selection_userdata, request_primary_client_selection,
                set_primary_selection,
            },
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XwmHandler,
        xwm::{Reorder, ResizeEdge, WmWindowProperty, XwmId},
    },
};
use tracing::warn;

use super::{KeyboardFocus, X11};
use crate::core::{
    drag::{DragKind, Edges},
    state::Compositor,
    window::{Placement, WindowId},
};
use crate::wayland::data::{SelectionOwner, write_selection};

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
    fn x11_window_id(&self, surface: &X11Surface) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|managed| managed.window.x11_surface() == Some(surface))
            .map(|managed| managed.id)
    }

    fn place_x11(&mut self, surface: &X11Surface, placement: Placement) {
        if let Some(id) = self.x11_window_id(surface) {
            self.place_window(id, placement);
        }
    }

    /// Forgets a window or popup that is no longer shown.
    fn x11_window_left(&mut self, surface: &X11Surface) {
        self.x11.popups.retain(|popup| popup != surface);
        if let Some(id) = self.x11_window_id(surface) {
            self.remove_window(id);
        }
        self.queue_redraw();
    }
}

impl XWaylandShellHandler for Compositor {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.protocols.xwayland_shell
    }

    /// Shows a window that drew its first picture before it was known which window the picture belongs to.
    fn surface_associated(&mut self, _xwm: XwmId, surface: WlSurface, _window: X11Surface) {
        self.root_committed(&surface);
        self.queue_redraw();
    }
}

impl XwmHandler for Compositor {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.x11
            .wm
            .as_mut()
            .expect("X11 events only arrive while its window manager runs")
    }

    fn ping_acked(&mut self, _xwm: XwmId, surface: X11Surface, _timestamp: u32) {
        self.x11_window_answered(&surface);
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Err(error) = surface.set_mapped(true) {
            warn!(%error, "Could not show an X11 window");
            return;
        }
        if self.x11_window_id(&surface).is_none() {
            let (is_fullscreen, is_maximized) = (surface.is_fullscreen(), surface.is_maximized());
            self.add_window(Window::new_x11_window(surface.clone()));
            if is_fullscreen {
                self.place_x11(&surface, Placement::Fullscreen);
            } else if is_maximized {
                self.place_x11(&surface, Placement::Maximized);
            }
        }
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11.popups.push(surface);
        self.queue_redraw();
    }

    fn unmapped_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_window_left(&surface);
        if !surface.is_override_redirect()
            && let Err(error) = surface.set_mapped(false)
        {
            warn!(%error, "Could not hide an X11 window");
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.x11_window_left(&surface);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        _x: Option<i32>,
        _y: Option<i32>,
        width: Option<u32>,
        height: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut wanted = surface.last_configure();
        let managed = self.x11_window_id(&surface).and_then(|id| self.window(id));
        if managed.is_none_or(|managed| managed.placement == Placement::Floating) {
            wanted.size.w = width.map_or(wanted.size.w, |width| width as i32);
            wanted.size.h = height.map_or(wanted.size.h, |height| height as i32);
        }
        if let Err(error) = surface.configure(wanted) {
            warn!(%error, "Could not answer an X11 window that wants another size");
        }
        self.queue_redraw();
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        _surface: X11Surface,
        _geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        self.queue_redraw();
    }

    fn property_notify(&mut self, _xwm: XwmId, _surface: X11Surface, property: WmWindowProperty) {
        if matches!(
            property,
            WmWindowProperty::Title | WmWindowProperty::Class | WmWindowProperty::MotifHints
        ) {
            self.queue_redraw();
        }
    }

    fn maximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.place_x11(&surface, Placement::Maximized);
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.place_x11(&surface, Placement::Floating);
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        self.place_x11(&surface, Placement::Fullscreen);
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(id) = self.x11_window_id(&surface) {
            self.leave_fullscreen(id);
        }
    }

    fn minimize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(id) = self.x11_window_id(&surface) {
            self.minimize_window(id);
        }
    }

    fn unminimize_request(&mut self, _xwm: XwmId, surface: X11Surface) {
        if let Some(id) = self.x11_window_id(&surface) {
            self.activate_window(id);
        }
    }

    fn active_window_request(
        &mut self,
        _xwm: XwmId,
        surface: X11Surface,
        _timestamp: u32,
        current: Option<X11Surface>,
    ) {
        // Only the program in use may hand the focus to another window.
        let focused = self
            .focused
            .and_then(|id| self.window(id))
            .and_then(|managed| managed.window.x11_surface());
        if current.is_some()
            && focused == current.as_ref()
            && let Some(id) = self.x11_window_id(&surface)
        {
            self.activate_window(id);
        }
    }

    fn resize_request(&mut self, _xwm: XwmId, surface: X11Surface, _button: u32, edge: ResizeEdge) {
        if let Some(id) = self.x11_window_id(&surface)
            && self.pointer.is_grabbed()
        {
            self.start_drag(id, DragKind::Resize(edges(edge)));
        }
    }

    fn move_request(&mut self, _xwm: XwmId, surface: X11Surface, _button: u32) {
        if let Some(id) = self.x11_window_id(&surface)
            && self.pointer.is_grabbed()
        {
            self.start_drag(id, DragKind::Move);
        }
    }

    /// X11 programs may read the clipboard only while one of them is in use.
    fn allow_selection_access(&mut self, xwm: XwmId, _selection: SelectionTarget) -> bool {
        matches!(self.keyboard.current_focus(), Some(KeyboardFocus::X11(surface)) if surface.xwm_id() == Some(xwm))
    }

    fn send_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_type: String, fd: OwnedFd) {
        if selection == SelectionTarget::Clipboard
            && let Some(owner) = current_data_device_selection_userdata(&self.seat)
            && let SelectionOwner::Shell(bytes) = &*owner
        {
            write_selection(bytes.clone(), fd);
            return;
        }
        let sent = match selection {
            SelectionTarget::Clipboard => {
                request_data_device_client_selection(&self.seat, mime_type, fd).map_err(|error| error.to_string())
            }
            SelectionTarget::Primary => {
                request_primary_client_selection(&self.seat, mime_type, fd).map_err(|error| error.to_string())
            }
        };
        if let Err(error) = sent {
            warn!(error, "Could not give the clipboard to an X11 program");
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        match selection {
            SelectionTarget::Clipboard => {
                set_data_device_selection(&self.display, &self.seat, mime_types, SelectionOwner::X11)
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display, &self.seat, mime_types, SelectionOwner::X11)
            }
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        let is_x11 = |owner: &SelectionOwner| matches!(owner, SelectionOwner::X11);
        let is_from_x11 = match selection {
            SelectionTarget::Clipboard => {
                current_data_device_selection_userdata(&self.seat).is_some_and(|owner| is_x11(&owner))
            }
            SelectionTarget::Primary => {
                current_primary_selection_userdata(&self.seat).is_some_and(|owner| is_x11(&owner))
            }
        };
        match selection {
            SelectionTarget::Clipboard if is_from_x11 => clear_data_device_selection(&self.display, &self.seat),
            SelectionTarget::Primary if is_from_x11 => clear_primary_selection(&self.display, &self.seat),
            SelectionTarget::Clipboard | SelectionTarget::Primary => {}
        }
    }

    fn disconnected(&mut self, _xwm: XwmId) {
        warn!("Xwayland stopped, so it starts again");
        self.x11 = X11::default();
        let left: Vec<WindowId> = self
            .windows
            .iter()
            .filter(|managed| managed.window.is_x11())
            .map(|managed| managed.id)
            .collect();
        for id in left {
            self.remove_window(id);
        }
        // The old one has to give up its display number first.
        self.handle.insert_idle(Compositor::start_xwayland);
    }
}
