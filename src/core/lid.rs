//! The lid of a laptop.

use smithay::backend::input::{InputBackend, Switch, SwitchState, SwitchToggleEvent};
use tracing::debug;

use super::state::Compositor;

impl Compositor {
    /// Switches the screen of a laptop off while its lid is closed and another screen is connected.
    pub(super) fn switch_changed<B: InputBackend>(&mut self, event: &B::SwitchToggleEvent) {
        if event.switch() != Some(Switch::Lid) {
            return;
        }
        let is_closed = event.state() == SwitchState::On;
        debug!(is_closed, "The lid moved");
        if std::mem::replace(&mut self.is_lid_closed, is_closed) != is_closed {
            self.with_native(|state, native| native.set_up_screens(state));
        }
    }
}
