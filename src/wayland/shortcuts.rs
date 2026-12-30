//! Programs that want every key for themselves, such as games and views of other computers.

use smithay::wayland::keyboard_shortcuts_inhibit::{
    KeyboardShortcutsInhibitHandler, KeyboardShortcutsInhibitState, KeyboardShortcutsInhibitor,
    KeyboardShortcutsInhibitorSeat,
};

use crate::core::state::Compositor;

impl KeyboardShortcutsInhibitHandler for Compositor {
    fn keyboard_shortcuts_inhibit_state(&mut self) -> &mut KeyboardShortcutsInhibitState {
        &mut self.protocols.shortcuts_inhibit
    }

    fn new_inhibitor(&mut self, _inhibitor: KeyboardShortcutsInhibitor) {
        self.offer_shortcuts();
    }
}

impl Compositor {
    /// Returns the request of the window in use to get every key.
    fn shortcuts_request(&self) -> Option<KeyboardShortcutsInhibitor> {
        let surface = self.focused.and_then(|id| self.window(id))?.surface()?;
        self.seat.keyboard_shortcuts_inhibitor_for_surface(&surface)
    }

    /// Returns whether the window in use gets the keys of the desktop.
    pub(crate) fn has_given_shortcuts(&self) -> bool {
        !self.is_locked
            && !self.shell_has_keyboard()
            && self.shortcuts_request().is_some_and(|request| request.is_active())
    }

    /// Gives the keys of the desktop to the window in use if it wants them, and says how to get them back.
    pub(crate) fn offer_shortcuts(&self) {
        self.handle.insert_idle(|state| {
            let Some(request) = state.shortcuts_request().filter(|request| !request.is_active()) else {
                return;
            };
            request.activate();
            state.with_shell(|shell, compositor| shell.shortcuts_given(compositor));
            state.queue_redraw();
        });
    }

    /// Lets the desktop use its shortcuts again until the window gets the focus the next time.
    pub(crate) fn take_shortcuts_back(&self) {
        if let Some(request) = self.shortcuts_request() {
            request.inactivate();
        }
    }
}
