//! Support for X11 programs, which talk to this compositor through Xwayland.

mod focus;
mod pointer_focus;
mod scale;
mod windows;

use std::{os::fd::OwnedFd, process::Stdio, time::Duration};

use smithay::{
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::Client,
    },
    wayland::selection::SelectionTarget,
    xwayland::{X11Surface, X11Wm, XWayland, XWaylandEvent},
};
use tracing::{info, warn};

pub(crate) use self::{focus::KeyboardFocus, pointer_focus::PointerFocus};
use crate::core::state::Compositor;

/// How long programs wait for Xwayland before they start without it.
const START_TIME: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(crate) struct X11 {
    pub wm: Option<X11Wm>,
    /// The connection of Xwayland to this compositor.
    client: Option<Client>,
    display_number: Option<u32>,
    /// Menus and tooltips, which place themselves, from back to front.
    pub popups: Vec<X11Surface>,
}

impl X11 {
    /// Returns the name that X11 programs connect to.
    pub fn display_name(&self) -> Option<String> {
        self.display_number.map(|number| format!(":{number}"))
    }

    pub fn offer_selection(&mut self, target: SelectionTarget, mime_types: Option<Vec<String>>) {
        if let Some(wm) = &mut self.wm
            && let Err(error) = wm.new_selection(target, mime_types)
        {
            warn!(%error, "Could not share the clipboard with X11 programs");
        }
    }

    pub fn send_selection(&mut self, target: SelectionTarget, mime_type: String, fd: OwnedFd) {
        if let Some(wm) = &mut self.wm
            && let Err(error) = wm.send_selection(target, mime_type, fd)
        {
            warn!(%error, "Could not read the clipboard of an X11 program");
        }
    }
}

impl Compositor {
    /// Starts Xwayland and lets programs start once it is ready or has failed.
    pub(crate) fn start_xwayland(&mut self) {
        let no_variables = std::iter::empty::<(String, String)>();
        let no_arguments = std::iter::empty::<String>();
        let started = XWayland::spawn(
            &self.display,
            None,
            no_variables,
            no_arguments,
            true,
            Stdio::null(),
            Stdio::null(),
            |_| (),
        );
        let (xwayland, client) = match started {
            Ok(started) => started,
            Err(error) => {
                warn!(%error, "X11 programs will not run because Xwayland could not start");
                self.programs_can_start();
                return;
            }
        };
        let is_watched = self.handle.insert_source(xwayland, move |event, _, state| match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => {
                match X11Wm::start_wm(state.handle.clone(), &state.display, x11_socket, client.clone()) {
                    Ok(wm) => state.xwayland_ready(wm, display_number, client.clone()),
                    Err(error) => warn!(%error, "X11 programs will not run because their windows cannot be managed"),
                }
                state.programs_can_start();
            }
            XWaylandEvent::Error => {
                warn!("X11 programs will not run because Xwayland stopped");
                state.programs_can_start();
            }
        });
        if let Err(error) = is_watched {
            warn!(%error, "Could not watch Xwayland");
            self.programs_can_start();
            return;
        }
        let deadline = Timer::from_duration(START_TIME);
        let is_watched = self.handle.insert_source(deadline, |_, (), state| {
            state.programs_can_start();
            TimeoutAction::Drop
        });
        if let Err(error) = is_watched {
            warn!(%error, "Could not limit how long Xwayland takes");
            self.programs_can_start();
        }
    }

    fn xwayland_ready(&mut self, wm: X11Wm, display_number: u32, client: Client) {
        self.x11.wm = Some(wm);
        self.x11.client = Some(client);
        self.x11.display_number = Some(display_number);
        self.update_x11_screen();
        info!(display_number, "Ready for X11 programs");
    }

    /// Orders the X11 windows as they are on the screen, so clicks reach the window that is in front.
    pub(crate) fn match_x11_stacking(&mut self) {
        let Some(wm) = &mut self.x11.wm else {
            return;
        };
        let windows = self.windows.iter().filter_map(|managed| managed.window.x11_surface());
        if let Err(error) = wm.update_stacking_order_upwards(windows.chain(&self.x11.popups)) {
            warn!(%error, "Could not order the X11 windows");
        }
    }
}
