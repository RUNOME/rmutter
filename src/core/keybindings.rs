//! Key combinations the desktop uses itself.

use smithay::input::keyboard::{Keysym, ModifiersState};

use super::{
    screens::Direction,
    window::{Placement, Side},
    workspaces::Step,
};

/// Keys for sound, brightness and players, which work even on a locked desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    Mute,
    MicrophoneMute,
    BrightnessUp,
    BrightnessDown,
    PlayPause,
    NextTrack,
    PreviousTrack,
    Stop,
    /// Switches the touchpad off and on.
    Touchpad,
    TouchpadOn,
    TouchpadOff,
    KeyboardLightUp,
    KeyboardLightDown,
    /// Switches the light of the keyboard off and on.
    KeyboardLight,
}

/// Keys that open a kind of program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LaunchKey {
    Files,
    Browser,
    Mail,
    Calculator,
    Settings,
    Player,
}

impl LaunchKey {
    fn from_keysym(key: Keysym) -> Option<Self> {
        Some(match key {
            Keysym::XF86_Explorer | Keysym::XF86_MyComputer => LaunchKey::Files,
            Keysym::XF86_WWW | Keysym::XF86_HomePage => LaunchKey::Browser,
            Keysym::XF86_Mail => LaunchKey::Mail,
            Keysym::XF86_Calculator => LaunchKey::Calculator,
            Keysym::XF86_Tools => LaunchKey::Settings,
            Keysym::XF86_AudioMedia => LaunchKey::Player,
            _ => return None,
        })
    }
}

impl MediaKey {
    fn from_keysym(key: Keysym) -> Option<Self> {
        Some(match key {
            Keysym::XF86_AudioRaiseVolume => MediaKey::VolumeUp,
            Keysym::XF86_AudioLowerVolume => MediaKey::VolumeDown,
            Keysym::XF86_AudioMute => MediaKey::Mute,
            Keysym::XF86_AudioMicMute => MediaKey::MicrophoneMute,
            Keysym::XF86_MonBrightnessUp => MediaKey::BrightnessUp,
            Keysym::XF86_MonBrightnessDown => MediaKey::BrightnessDown,
            Keysym::XF86_AudioPlay | Keysym::XF86_AudioPause => MediaKey::PlayPause,
            Keysym::XF86_AudioNext => MediaKey::NextTrack,
            Keysym::XF86_AudioPrev => MediaKey::PreviousTrack,
            Keysym::XF86_AudioStop => MediaKey::Stop,
            Keysym::XF86_TouchpadToggle => MediaKey::Touchpad,
            Keysym::XF86_TouchpadOn => MediaKey::TouchpadOn,
            Keysym::XF86_TouchpadOff => MediaKey::TouchpadOff,
            Keysym::XF86_KbdBrightnessUp => MediaKey::KeyboardLightUp,
            Keysym::XF86_KbdBrightnessDown => MediaKey::KeyboardLightDown,
            Keysym::XF86_KbdLightOnOff => MediaKey::KeyboardLight,
            _ => return None,
        })
    }

    /// Returns whether holding the key goes on changing something.
    pub(crate) fn repeats(self) -> bool {
        matches!(
            self,
            MediaKey::VolumeUp
                | MediaKey::VolumeDown
                | MediaKey::BrightnessUp
                | MediaKey::BrightnessDown
                | MediaKey::KeyboardLightUp
                | MediaKey::KeyboardLightDown
        )
    }
}

/// The part of the screen the user wants a picture of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PicturePart {
    /// The user picks an area first.
    Chosen,
    Screen,
    ActiveWindow,
}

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
    Media(MediaKey),
    TakePicture(PicturePart),
    /// Asks what to record, or ends the recording.
    RecordScreen,
    /// The list of messages with the calendar.
    ToggleMessages,
    ToggleSystemMenu,
    /// Asks for a command to run.
    RunCommand,
    /// Asks before the session ends.
    LogOut,
    /// Opens an application of the dash, counted from zero.
    OpenPinned(usize),
    OpenTerminal,
    Launch(LaunchKey),
    /// Shows the keyboard on the screen after a finger pulled it up.
    ShowKeyboard,
    /// Another workspace came into view.
    WorkspaceChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Shortcut {
    Shell(ShellAction),
    Close,
    Minimize,
    WindowMenu,
    ShowDesktop,
    /// Goes through the windows of the program in use.
    SwitchWithinApp {
        is_backward: bool,
    },
    Place(Placement),
    /// Goes back to the size before the window filled an area.
    Restore,
    SwitchWorkspace(Step),
    MoveToWorkspace(Step),
    MoveToScreen(Direction),
    /// Ends that a program gets the shortcuts of the desktop.
    TakeShortcutsBack,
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
    if let Some(media) = MediaKey::from_keysym(typed) {
        return Some(Shortcut::Shell(ShellAction::Media(media)));
    }
    if let Some(launch) = LaunchKey::from_keysym(typed) {
        return Some(Shortcut::Shell(ShellAction::Launch(launch)));
    }
    if key == Keysym::Print {
        let part = match (modifiers.alt, modifiers.shift) {
            (true, _) => PicturePart::ActiveWindow,
            (false, true) => PicturePart::Screen,
            (false, false) => PicturePart::Chosen,
        };
        return Some(Shortcut::Shell(ShellAction::TakePicture(part)));
    }
    let is_tab = matches!(key, Keysym::Tab | Keysym::ISO_Left_Tab);
    if is_tab && (modifiers.alt || modifiers.logo) {
        let is_backward = modifiers.shift;
        return Some(Shortcut::Shell(ShellAction::SwitchWindows { is_backward }));
    }
    let is_above_tab = matches!(key, Keysym::grave | Keysym::dead_grave);
    if is_above_tab && (modifiers.alt || modifiers.logo) {
        let is_backward = modifiers.shift;
        return Some(Shortcut::SwitchWithinApp { is_backward });
    }
    if modifiers.logo {
        return super_shortcut(modifiers, key);
    }
    if modifiers.alt && modifiers.ctrl {
        let step = match key {
            Keysym::Left => Step::Previous,
            Keysym::Right => Step::Next,
            Keysym::Delete => return Some(Shortcut::Shell(ShellAction::LogOut)),
            Keysym::t => return Some(Shortcut::Shell(ShellAction::OpenTerminal)),
            Keysym::r if modifiers.shift => return Some(Shortcut::Shell(ShellAction::RecordScreen)),
            _ => return None,
        };
        return Some(workspace_shortcut(modifiers, step));
    }
    if !modifiers.alt {
        return None;
    }
    match key {
        Keysym::F2 => Some(Shortcut::Shell(ShellAction::RunCommand)),
        Keysym::F4 => Some(Shortcut::Close),
        Keysym::space => Some(Shortcut::WindowMenu),
        _ => None,
    }
}

fn workspace_shortcut(modifiers: &ModifiersState, step: Step) -> Shortcut {
    if modifiers.shift {
        Shortcut::MoveToWorkspace(step)
    } else {
        Shortcut::SwitchWorkspace(step)
    }
}

fn super_shortcut(modifiers: &ModifiersState, key: Keysym) -> Option<Shortcut> {
    let digits = Keysym::_1.raw()..=Keysym::_9.raw();
    if digits.contains(&key.raw()) {
        let place = (key.raw() - digits.start()) as usize;
        return Some(Shortcut::Shell(ShellAction::OpenPinned(place)));
    }
    Some(match key {
        Keysym::Escape => Shortcut::TakeShortcutsBack,
        Keysym::d => Shortcut::ShowDesktop,
        Keysym::e => Shortcut::Shell(ShellAction::Launch(LaunchKey::Files)),
        Keysym::i | Keysym::comma => Shortcut::Shell(ShellAction::Launch(LaunchKey::Settings)),
        Keysym::s => Shortcut::Shell(ShellAction::ToggleSystemMenu),
        Keysym::v | Keysym::n => Shortcut::Shell(ShellAction::ToggleMessages),
        Keysym::a => Shortcut::Shell(ShellAction::ToggleAppGrid),
        Keysym::h => Shortcut::Minimize,
        Keysym::l => Shortcut::Shell(ShellAction::Lock),
        Keysym::Up if modifiers.shift => Shortcut::MoveToScreen(Direction::Up),
        Keysym::Down if modifiers.shift => Shortcut::MoveToScreen(Direction::Down),
        Keysym::Left if modifiers.shift => Shortcut::MoveToScreen(Direction::Left),
        Keysym::Right if modifiers.shift => Shortcut::MoveToScreen(Direction::Right),
        Keysym::Home => workspace_shortcut(modifiers, Step::First),
        Keysym::End => workspace_shortcut(modifiers, Step::Last),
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
    fn media_keys_work_with_any_modifier() {
        let action = press(false, false, false, true, Keysym::XF86_AudioRaiseVolume);
        assert_eq!(action, Some(Shortcut::Shell(ShellAction::Media(MediaKey::VolumeUp))));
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
