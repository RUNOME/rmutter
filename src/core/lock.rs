//! Keeps programs off the screen and away from the input while the desktop is locked.

use std::time::{Duration, Instant};

use smithay::utils::SERIAL_COUNTER;

use super::{
    keybindings::{ShellAction, Shortcut},
    state::Compositor,
};

/// Returns whether a shortcut works on a locked desktop, where nothing may show or change a program.
pub(crate) fn works_locked(shortcut: Shortcut) -> bool {
    matches!(
        shortcut,
        Shortcut::SwitchTerminal(_)
            | Shortcut::Magnify(_)
            | Shortcut::Shell(ShellAction::Media(_) | ShellAction::PowerButton)
    )
}

/// Returns whether a shortcut stays with the desktop while a program gets all others.
pub(crate) fn stays_with_desktop(shortcut: Shortcut) -> bool {
    works_locked(shortcut) || shortcut == Shortcut::TakeShortcutsBack
}

/// Returns whether a shortcut works while a switcher is open, which takes the keys of all others.
pub(crate) fn works_in_switcher(shortcut: Shortcut) -> bool {
    let is_switching = matches!(
        shortcut,
        Shortcut::Shell(
            ShellAction::SwitchWindows { .. }
                | ShellAction::SwitchScreens { .. }
                | ShellAction::SwitchLayout { .. }
                | ShellAction::SwitchPart { .. }
        )
    );
    is_switching || works_locked(shortcut)
}

impl Compositor {
    /// Hides every program until the shell unlocks the desktop.
    pub fn lock(&mut self) {
        if self.is_locked {
            return;
        }
        self.is_locked = true;
        self.stop_window_input();
        self.stop_repeat();
        self.drag_icon = None;
        let (keyboard, pointer) = (self.keyboard.clone(), self.pointer.clone());
        keyboard.unset_grab(self);
        pointer.unset_grab(
            self,
            SERIAL_COUNTER.next_serial(),
            smithay::backend::input::InputTime::now(),
        );
        keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
        self.refresh_pointer();
        self.queue_redraw();
    }

    /// Gives the screen and the keyboard back to the programs.
    pub fn unlock(&mut self) {
        if !self.is_locked {
            return;
        }
        self.is_locked = false;
        self.focus_again();
        self.refresh_pointer();
        self.queue_redraw();
    }

    pub fn is_locked(&self) -> bool {
        self.is_locked
    }

    /// Returns whether letters are typed as capitals.
    pub fn is_caps_lock_on(&self) -> bool {
        self.keyboard.modifier_state().caps_lock
    }

    /// Returns how long nobody has used the computer, which is zero while a video plays.
    pub fn idle_time(&self) -> Duration {
        if self.is_kept_awake() {
            return Duration::ZERO;
        }
        Instant::now().saturating_duration_since(self.input.last_used)
    }

    /// Returns whether a window in view asks to keep the screen on.
    pub(crate) fn is_kept_awake(&self) -> bool {
        !self.is_locked
            && self.idle_inhibitors.iter().any(|surface| {
                self.visible_windows()
                    .any(|managed| managed.surface().as_ref() == Some(surface))
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::{keybindings::MediaKey, workspaces::Step};

    #[test]
    fn a_locked_desktop_only_allows_harmless_keys() {
        assert!(works_locked(Shortcut::SwitchTerminal(3)));
        assert!(works_locked(Shortcut::Shell(ShellAction::Media(MediaKey::Mute))));
        for shortcut in [
            Shortcut::Close,
            Shortcut::Restore,
            Shortcut::SwitchWorkspace(Step::Next),
            Shortcut::Shell(ShellAction::ToggleOverview),
            Shortcut::Shell(ShellAction::Lock),
        ] {
            assert!(!works_locked(shortcut), "{shortcut:?}");
        }
    }
}
