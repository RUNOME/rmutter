//! Key combinations the desktop uses itself.

use smithay::input::keyboard::{Keysym, ModifiersState};

use super::{
    window::{Placement, Side},
    workspaces::Step,
};

/// Something the user asked the shell for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShellAction {
    ToggleOverview,
    ToggleAppGrid,
    /// Goes through the open windows while the modifier is held.
    SwitchWindows {
        is_backward: bool,
    },
    /// The modifier of the window switcher was let go.
    FinishSwitch,
    /// The user wants to lock the desktop.
    Lock,
    /// Another workspace came into view.
    WorkspaceChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Shell(ShellAction),
    Close,
    Minimize,
    Place(Placement),
    /// Goes back to the size before the window filled an area.
    Restore,
    SwitchWorkspace(Step),
    MoveToWorkspace(Step),
    /// Shows another virtual terminal, counted from one.
    SwitchTerminal(i32),
}

/// Returns the virtual terminal that a key held with Ctrl and Alt stands for.
fn terminal(typed: Keysym) -> Option<i32> {
    let first = Keysym::XF86_Switch_VT_1.raw();
    let last = Keysym::XF86_Switch_VT_12.raw();
    (first..=last)
        .contains(&typed.raw())
        .then(|| (typed.raw() - first) as i32 + 1)
}

/// Returns what a key press means to the desktop.
///
/// The typed key depends on the modifiers while the other one does not.
pub(crate) fn shortcut(modifiers: &ModifiersState, typed: Keysym, key: Keysym) -> Option<Shortcut> {
    if let Some(number) = terminal(typed) {
        return Some(Shortcut::SwitchTerminal(number));
    }
    let is_tab = matches!(key, Keysym::Tab | Keysym::ISO_Left_Tab);
    if is_tab && (modifiers.alt || modifiers.logo) {
        let is_backward = modifiers.shift;
        return Some(Shortcut::Shell(ShellAction::SwitchWindows { is_backward }));
    }
    if modifiers.logo {
        return super_shortcut(modifiers, key);
    }
    if modifiers.alt && modifiers.ctrl {
        let step = match key {
            Keysym::Left => Step::Previous,
            Keysym::Right => Step::Next,
            _ => return None,
        };
        return Some(workspace_shortcut(modifiers, step));
    }
    (modifiers.alt && key == Keysym::F4).then_some(Shortcut::Close)
}

fn workspace_shortcut(modifiers: &ModifiersState, step: Step) -> Shortcut {
    if modifiers.shift {
        Shortcut::MoveToWorkspace(step)
    } else {
        Shortcut::SwitchWorkspace(step)
    }
}

fn super_shortcut(modifiers: &ModifiersState, key: Keysym) -> Option<Shortcut> {
    Some(match key {
        Keysym::a => Shortcut::Shell(ShellAction::ToggleAppGrid),
        Keysym::h => Shortcut::Minimize,
        Keysym::l => Shortcut::Shell(ShellAction::Lock),
        Keysym::Up => Shortcut::Place(Placement::Maximized),
        Keysym::Down => Shortcut::Restore,
        Keysym::Left => Shortcut::Place(Placement::Tiled(Side::Left)),
        Keysym::Right => Shortcut::Place(Placement::Tiled(Side::Right)),
        Keysym::Page_Up => workspace_shortcut(modifiers, Step::Previous),
        Keysym::Page_Down => workspace_shortcut(modifiers, Step::Next),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(logo: bool, alt: bool, ctrl: bool, shift: bool, key: Keysym) -> Option<Shortcut> {
        let modifiers = ModifiersState {
            logo,
            alt,
            ctrl,
            shift,
            ..ModifiersState::default()
        };
        shortcut(&modifiers, key, key)
    }

    #[test]
    fn function_keys_switch_terminals() {
        let third = press(false, true, true, false, Keysym::XF86_Switch_VT_3);
        assert_eq!(third, Some(Shortcut::SwitchTerminal(3)));
    }

    #[test]
    fn typing_is_never_a_shortcut() {
        for key in [Keysym::a, Keysym::Tab, Keysym::Left, Keysym::F4] {
            assert_eq!(press(false, false, false, false, key), None);
        }
    }

    #[test]
    fn shift_reverses_the_window_switcher() {
        let action = press(false, true, false, true, Keysym::ISO_Left_Tab);
        let expected = ShellAction::SwitchWindows { is_backward: true };
        assert_eq!(action, Some(Shortcut::Shell(expected)));
    }

    #[test]
    fn shift_takes_the_window_to_the_next_workspace() {
        let next = Keysym::Page_Down;
        assert_eq!(
            press(true, false, false, false, next),
            Some(Shortcut::SwitchWorkspace(Step::Next))
        );
        assert_eq!(
            press(true, false, false, true, next),
            Some(Shortcut::MoveToWorkspace(Step::Next))
        );
    }
}
