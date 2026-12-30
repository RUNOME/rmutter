//! The lid of a laptop, and the hinge that makes it a tablet.

use smithay::backend::input::{InputBackend, Switch, SwitchState, SwitchToggleEvent};
use tracing::debug;

use super::state::Compositor;

impl Compositor {
    pub(super) fn switch_changed<B: InputBackend>(&mut self, event: &B::SwitchToggleEvent) {
        let is_on = event.state() == SwitchState::On;
        match event.switch() {
            Some(Switch::Lid) => self.lid_moved(is_on),
            Some(Switch::TabletMode) => {
                self.is_folded = Some(is_on);
                self.queue_redraw();
            }
            _ => {}
        }
    }

    /// Returns whether the computer is held like a tablet, as far as it can tell.
    pub fn may_be_tablet(&self) -> bool {
        self.is_folded.unwrap_or(true)
    }

    /// Switches the screen of a laptop off while its lid is closed and another screen is connected.
    fn lid_moved(&mut self, is_closed: bool) {
        debug!(is_closed, "The lid moved");
        if std::mem::replace(&mut self.is_lid_closed, is_closed) != is_closed {
            self.with_native(|state, native| native.set_up_screens(state));
        }
    }
}
