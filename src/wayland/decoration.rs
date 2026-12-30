//! Draws title bars for programs that leave them to the desktop.

use smithay::{
    reexports::wayland_protocols::xdg::decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode,
    wayland::shell::xdg::{ToplevelSurface, decoration::XdgDecorationHandler},
};

use crate::core::state::Compositor;

impl Compositor {
    fn choose_frame(&mut self, toplevel: &ToplevelSurface, is_wanted: bool) {
        if let Some(id) = self.window_of(toplevel.wl_surface()) {
            self.set_desktop_frame(id, is_wanted);
        }
    }
}

impl XdgDecorationHandler for Compositor {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.choose_frame(&toplevel, true);
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: Mode) {
        self.choose_frame(&toplevel, mode != Mode::ClientSide);
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.choose_frame(&toplevel, true);
    }

    fn decoration_destroyed(&mut self, toplevel: ToplevelSurface) {
        self.choose_frame(&toplevel, false);
    }
}
