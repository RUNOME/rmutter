//! Programs that keep the screen on, such as video players.

use smithay::{reexports::wayland_server::protocol::wl_surface::WlSurface, wayland::idle_inhibit::IdleInhibitHandler};

use crate::core::state::Compositor;

impl IdleInhibitHandler for Compositor {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.retain(|other| *other != surface);
        // The time until the screen locks starts now, not when the video started.
        self.input.last_used = std::time::Instant::now();
    }
}
