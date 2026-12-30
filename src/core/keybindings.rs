//! Key combinations the desktop uses itself.

use smithay::input::keyboard::{Keysym, ModifiersState};

use super::{
    bindings::Bindings,
    screens::Direction,
    window::{Placement, Side},
    workspaces::Step,
};

/// Keys for sound, brightness and players, which work even on a locked desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MediaKey {
    VolumeUp,
    VolumeDown,
    /// Changes the volume by a small step.
    PreciseVolumeUp,
    PreciseVolumeDown,
    Mute,
    MicrophoneMute,
    BrightnessUp,
    BrightnessDown,
    /// Goes to the next of a few levels, and from the last one to the first.
    BrightnessCycle,
    PlayPause,
    NextTrack,
    PreviousTrack,
    Stop,
    Rewind,
    FastForward,
    RepeatTracks,
    ShuffleTracks,
    /// Switches the touchpad off and on.
    Touchpad,
    TouchpadOn,
    TouchpadOff,
    KeyboardLightUp,
    KeyboardLightDown,
    /// Switches the light of the keyboard off and on.
    KeyboardLight,
    /// Shows the charge of the battery.
    Battery,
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
    fn from_keysym(key: Keysym, is_precise: bool) -> Option<Self> {
        Some(match key {
            Keysym::XF86_AudioRaiseVolume if is_precise => MediaKey::PreciseVolumeUp,
            Keysym::XF86_AudioLowerVolume if is_precise => MediaKey::PreciseVolumeDown,
            Keysym::XF86_AudioRaiseVolume => MediaKey::VolumeUp,
            Keysym::XF86_AudioLowerVolume => MediaKey::VolumeDown,
            Keysym::XF86_AudioMute => MediaKey::Mute,
            Keysym::XF86_AudioMicMute => MediaKey::MicrophoneMute,
            Keysym::XF86_MonBrightnessUp => MediaKey::BrightnessUp,
            Keysym::XF86_MonBrightnessDown => MediaKey::BrightnessDown,
            Keysym::XF86_MonBrightnessCycle => MediaKey::BrightnessCycle,
            Keysym::XF86_AudioPlay | Keysym::XF86_AudioPause => MediaKey::PlayPause,
            Keysym::XF86_AudioNext => MediaKey::NextTrack,
            Keysym::XF86_AudioPrev => MediaKey::PreviousTrack,
            Keysym::XF86_AudioStop => MediaKey::Stop,
            Keysym::XF86_AudioRewind => MediaKey::Rewind,
            Keysym::XF86_AudioForward => MediaKey::FastForward,
            Keysym::XF86_AudioRepeat => MediaKey::RepeatTracks,
            Keysym::XF86_AudioRandomPlay => MediaKey::ShuffleTracks,
            Keysym::XF86_Battery => MediaKey::Battery,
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
                | MediaKey::PreciseVolumeUp
                | MediaKey::PreciseVolumeDown
                | MediaKey::Rewind
                | MediaKey::FastForward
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
    /// The Super key was pressed alone, where a second press soon after goes on to the applications.
    ToggleOverview,
    ToggleAppGrid,
    /// Goes one view towards the applications or back towards the desktop.
    ShiftOverview {
        is_up: bool,
    },
    /// Shows the overview to search in it.
    Search,
    /// Goes through the open windows while the modifier is held.
    SwitchWindows {
        is_backward: bool,
    },
    /// Goes through the ways to use a second screen.
    SwitchScreens {
        is_backward: bool,
        /// Whether a modifier is held, whose end makes the choice.
        is_held: bool,
    },
    /// Goes through the keyboard layouts.
    SwitchLayout {
        is_backward: bool,
        is_held: bool,
    },
    /// Goes through the parts of the desktop that take the keyboard.
    SwitchPart {
        is_backward: bool,
    },
    /// The modifier of a switcher was let go.
    FinishSwitch,
    /// The user wants to lock the desktop.
    Lock,
    Media(MediaKey),
    TakePicture(PicturePart),
    /// Asks what to record, or ends the recording.
    RecordScreen,
    /// The list of messages with the calendar.
    ToggleMessages,
    /// Goes to the newest message with the keyboard.
    FocusMessage,
    ToggleSystemMenu,
    /// Asks for a command to run.
    RunCommand,
    /// Asks before the session ends.
    LogOut,
    /// Opens an application of the dash, counted from zero.
    OpenPinned(usize),
    /// Opens another window of an application of the dash.
    OpenPinnedAgain(usize),
    OpenTerminal,
    Launch(LaunchKey),
    ShowHelp,
    ToggleScreenReader,
    /// Lets the screen turn with the computer, or keeps it as it is.
    ToggleRotationLock,
    ToggleTiling,
    /// Runs a command of the user, counted from zero.
    RunOwnCommand(usize),
    /// Turns the screen of the laptop by a quarter.
    TurnScreen,
    PowerButton,
    /// Shows the keyboard on the screen after a finger pulled it up.
    ShowKeyboard,
    /// Another workspace came into view.
    WorkspaceChanged,
}

/// How the magnifier changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Magnify {
    Toggle,
    In,
    Out,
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
    /// Goes through all windows in view without showing a list.
    CycleWindows {
        is_backward: bool,
    },
    /// Lets the arrow keys and the pointer move the window.
    MoveWindow,
    /// Lets the arrow keys and the pointer change the size of the window.
    ResizeWindow,
    ToggleMaximized,
    Magnify(Magnify),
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
    dedicated_key(modifiers, typed).or_else(|| usual_shortcut(modifiers, key))
}

/// Returns what a key press means to the desktop of a user who may have changed the shortcuts.
pub(crate) fn chosen_shortcut(
    bindings: &Bindings,
    modifiers: &ModifiersState,
    typed: Keysym,
    key: Keysym,
) -> Option<Shortcut> {
    let usual = || usual_shortcut(modifiers, key).filter(|shortcut| bindings.is_usual(*shortcut));
    bindings
        .chosen(modifiers, typed, key)
        .or_else(|| dedicated_key(modifiers, typed))
        .or_else(usual)
}

/// Returns what a key does that has a purpose printed on it.
fn dedicated_key(modifiers: &ModifiersState, typed: Keysym) -> Option<Shortcut> {
    if let Some(number) = terminal(typed) {
        return Some(Shortcut::SwitchTerminal(number));
    }
    if let Some(media) = MediaKey::from_keysym(typed, modifiers.shift) {
        return Some(Shortcut::Shell(ShellAction::Media(media)));
    }
    if let Some(action) = special_key(modifiers, typed) {
        return Some(Shortcut::Shell(action));
    }
    LaunchKey::from_keysym(typed).map(|launch| Shortcut::Shell(ShellAction::Launch(launch)))
}

/// Returns what keys mean as long as the user did not change them.
fn usual_shortcut(modifiers: &ModifiersState, key: Keysym) -> Option<Shortcut> {
    if key == Keysym::Print {
        let part = match (modifiers.alt, modifiers.shift) {
            (true, _) => PicturePart::ActiveWindow,
            (false, true) => PicturePart::Screen,
            (false, false) => PicturePart::Chosen,
        };
        return Some(Shortcut::Shell(ShellAction::TakePicture(part)));
    }
    let is_backward = modifiers.shift;
    let is_tab = matches!(key, Keysym::Tab | Keysym::ISO_Left_Tab);
    if modifiers.ctrl && modifiers.alt && (is_tab || key == Keysym::Escape) {
        return Some(Shortcut::Shell(ShellAction::SwitchPart { is_backward }));
    }
    if is_tab && (modifiers.alt || modifiers.logo) {
        return Some(Shortcut::Shell(ShellAction::SwitchWindows { is_backward }));
    }
    let is_above_tab = matches!(key, Keysym::grave | Keysym::dead_grave);
    if is_above_tab && (modifiers.alt || modifiers.logo) {
        return Some(Shortcut::SwitchWithinApp { is_backward });
    }
    if modifiers.logo && modifiers.alt {
        return super_alt_shortcut(modifiers, key);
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
        Keysym::F5 => Some(Shortcut::Restore),
        Keysym::F6 => Some(Shortcut::SwitchWithinApp { is_backward }),
        Keysym::F7 => Some(Shortcut::MoveWindow),
        Keysym::F8 => Some(Shortcut::ResizeWindow),
        Keysym::F10 => Some(Shortcut::ToggleMaximized),
        Keysym::Escape => Some(Shortcut::CycleWindows { is_backward }),
        Keysym::space => Some(Shortcut::WindowMenu),
        _ => None,
    }
}

/// Returns what a key does that only has this one purpose.
fn special_key(modifiers: &ModifiersState, typed: Keysym) -> Option<ShellAction> {
    let is_backward = modifiers.shift;
    Some(match typed {
        Keysym::XF86_ScreenSaver => ShellAction::Lock,
        Keysym::XF86_Search => ShellAction::Search,
        Keysym::XF86_Display => ShellAction::SwitchScreens {
            is_backward,
            is_held: false,
        },
        Keysym::XF86_Keyboard => ShellAction::SwitchLayout {
            is_backward,
            is_held: false,
        },
        Keysym::XF86_RotateWindows => ShellAction::TurnScreen,
        Keysym::XF86_RotationLockToggle => ShellAction::ToggleRotationLock,
        Keysym::XF86_PowerOff => ShellAction::PowerButton,
        _ => return None,
    })
}

/// Returns what a key held with Super and Alt means.
fn super_alt_shortcut(modifiers: &ModifiersState, key: Keysym) -> Option<Shortcut> {
    Some(match key {
        Keysym::Left => workspace_shortcut(modifiers, Step::Previous),
        Keysym::Right => workspace_shortcut(modifiers, Step::Next),
        Keysym::Up => Shortcut::Shell(ShellAction::ShiftOverview { is_up: true }),
        Keysym::Down => Shortcut::Shell(ShellAction::ShiftOverview { is_up: false }),
        Keysym::s => Shortcut::Shell(ShellAction::ToggleScreenReader),
        Keysym::_8 => Shortcut::Magnify(Magnify::Toggle),
        Keysym::equal | Keysym::plus => Shortcut::Magnify(Magnify::In),
        Keysym::minus => Shortcut::Magnify(Magnify::Out),
        _ => return None,
    })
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
        let action = if modifiers.ctrl {
            ShellAction::OpenPinnedAgain(place)
        } else {
            ShellAction::OpenPinned(place)
        };
        return Some(Shortcut::Shell(action));
    }
    let is_backward = modifiers.shift;
    let is_held = true;
    Some(match key {
        Keysym::space => Shortcut::Shell(ShellAction::SwitchLayout { is_backward, is_held }),
        Keysym::o => Shortcut::Shell(ShellAction::ToggleRotationLock),
        Keysym::y => Shortcut::Shell(ShellAction::ToggleTiling),
        Keysym::p => Shortcut::Shell(ShellAction::SwitchScreens { is_backward, is_held }),
        Keysym::F1 => Shortcut::Shell(ShellAction::ShowHelp),
        Keysym::Escape => Shortcut::TakeShortcutsBack,
        Keysym::d => Shortcut::ShowDesktop,
        Keysym::e => Shortcut::Shell(ShellAction::Launch(LaunchKey::Files)),
        Keysym::i | Keysym::comma => Shortcut::Shell(ShellAction::Launch(LaunchKey::Settings)),
        Keysym::s => Shortcut::Shell(ShellAction::ToggleSystemMenu),
        Keysym::v | Keysym::m => Shortcut::Shell(ShellAction::ToggleMessages),
        Keysym::n => Shortcut::Shell(ShellAction::FocusMessage),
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
        Keysym::Page_Up | Keysym::KP_Page_Up => workspace_shortcut(modifiers, Step::Previous),
        Keysym::Page_Down | Keysym::KP_Page_Down => workspace_shortcut(modifiers, Step::Next),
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

    /// Presses a key with modifiers written as letters, where s is Super, a Alt, c Ctrl and u Shift.
    fn chord(modifiers: &str, key: Keysym) -> Option<Shortcut> {
        let has = |letter: char| modifiers.contains(letter);
        press(has('s'), has('a'), has('c'), has('u'), key)
    }

    #[test]
    fn media_keys_work_with_any_modifier() {
        let media = |key| Some(Shortcut::Shell(ShellAction::Media(key)));
        let louder = Keysym::XF86_AudioRaiseVolume;
        assert_eq!(chord("", louder), media(MediaKey::VolumeUp));
        assert_eq!(chord("a", louder), media(MediaKey::VolumeUp));
        assert_eq!(chord("u", louder), media(MediaKey::PreciseVolumeUp));
        assert_eq!(chord("c", Keysym::XF86_AudioNext), media(MediaKey::NextTrack));
    }

    #[test]
    fn the_shortcuts_people_know_from_gnome_work() {
        use ShellAction as Action;
        let backward = |is_backward| Shortcut::SwitchWithinApp { is_backward };
        let layout = |is_backward| Action::SwitchLayout {
            is_backward,
            is_held: true,
        };
        let expected = [
            ("a", Keysym::F4, Shortcut::Close),
            ("a", Keysym::F5, Shortcut::Restore),
            ("a", Keysym::F6, backward(false)),
            ("au", Keysym::F6, backward(true)),
            ("a", Keysym::F7, Shortcut::MoveWindow),
            ("a", Keysym::F8, Shortcut::ResizeWindow),
            ("a", Keysym::F10, Shortcut::ToggleMaximized),
            ("a", Keysym::space, Shortcut::WindowMenu),
            ("a", Keysym::Escape, Shortcut::CycleWindows { is_backward: false }),
            ("s", Keysym::Escape, Shortcut::TakeShortcutsBack),
            ("s", Keysym::Home, Shortcut::SwitchWorkspace(Step::First)),
            ("su", Keysym::End, Shortcut::MoveToWorkspace(Step::Last)),
            ("s", Keysym::KP_Page_Up, Shortcut::SwitchWorkspace(Step::Previous)),
            ("sa", Keysym::Right, Shortcut::SwitchWorkspace(Step::Next)),
            ("sau", Keysym::Left, Shortcut::MoveToWorkspace(Step::Previous)),
            ("cau", Keysym::Right, Shortcut::MoveToWorkspace(Step::Next)),
            ("sa", Keysym::_8, Shortcut::Magnify(Magnify::Toggle)),
            ("sa", Keysym::equal, Shortcut::Magnify(Magnify::In)),
            ("sa", Keysym::minus, Shortcut::Magnify(Magnify::Out)),
        ];
        for (modifiers, key, shortcut) in expected {
            assert_eq!(chord(modifiers, key), Some(shortcut), "{modifiers} {key:?}");
        }
        let actions = [
            ("s", Keysym::a, Action::ToggleAppGrid),
            ("s", Keysym::m, Action::ToggleMessages),
            ("s", Keysym::n, Action::FocusMessage),
            ("s", Keysym::space, layout(false)),
            ("su", Keysym::space, layout(true)),
            ("s", Keysym::_3, Action::OpenPinned(2)),
            ("sc", Keysym::_3, Action::OpenPinnedAgain(2)),
            ("sa", Keysym::Up, Action::ShiftOverview { is_up: true }),
            ("sa", Keysym::Down, Action::ShiftOverview { is_up: false }),
            ("sa", Keysym::s, Action::ToggleScreenReader),
            ("s", Keysym::F1, Action::ShowHelp),
            ("ca", Keysym::Tab, Action::SwitchPart { is_backward: false }),
            ("cau", Keysym::Escape, Action::SwitchPart { is_backward: true }),
            ("cau", Keysym::r, Action::RecordScreen),
            ("", Keysym::XF86_PowerOff, Action::PowerButton),
            ("", Keysym::XF86_ScreenSaver, Action::Lock),
        ];
        for (modifiers, key, action) in actions {
            assert_eq!(
                chord(modifiers, key),
                Some(Shortcut::Shell(action)),
                "{modifiers} {key:?}"
            );
        }
    }

    #[test]
    fn typing_is_never_a_shortcut() {
        let keys = [
            Keysym::a,
            Keysym::Tab,
            Keysym::Left,
            Keysym::F4,
            Keysym::F7,
            Keysym::F10,
            Keysym::Escape,
            Keysym::space,
        ];
        for key in keys {
            assert_eq!(chord("", key), None);
            assert_eq!(chord("u", key), None);
            assert_eq!(chord("c", key), None);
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
