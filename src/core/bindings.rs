//! Shortcuts the user chose instead of the usual ones.

use smithay::input::keyboard::{Keysym, ModifiersState, xkb};

use super::{
    keybindings::{LaunchKey, Magnify, MediaKey, PicturePart, ShellAction, Shortcut},
    screens::Direction,
    window::{Placement, Side},
    workspaces::Step,
};

/// Keys that are pressed together.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct KeyChord {
    pub has_super: bool,
    pub has_ctrl: bool,
    pub has_alt: bool,
    pub has_shift: bool,
    pub key: Keysym,
}

impl KeyChord {
    /// Finds a key by its name, such as `F5`, `Left` or `comma`.
    pub fn find_key(name: &str) -> Option<Keysym> {
        let key = xkb::keysym_from_name(name, xkb::KEYSYM_NO_FLAGS);
        (key != Keysym::NoSymbol).then_some(key)
    }

    fn matches_key(&self, typed: Keysym, key: Keysym) -> bool {
        let is_tab = key == Keysym::ISO_Left_Tab && self.key == Keysym::Tab;
        is_tab || self.key == key || self.key == typed
    }

    fn matches_modifiers(&self, modifiers: &ModifiersState) -> bool {
        self.has_super == modifiers.logo && self.has_ctrl == modifiers.ctrl && self.has_alt == modifiers.alt
    }
}

/// What a chosen shortcut does.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BoundAction {
    /// Something the desktop does, by its name in [`action_names`].
    Named(String),
    /// A command of the user, counted from zero.
    Command(usize),
}

/// Everything the user changed about the shortcuts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Bindings {
    pub chords: Vec<(KeyChord, BoundAction)>,
    /// The names of actions whose usual keys do nothing any more.
    pub changed: Vec<String>,
}

const fn shell(action: ShellAction) -> Shortcut {
    Shortcut::Shell(action)
}

const fn media(key: MediaKey) -> Shortcut {
    Shortcut::Shell(ShellAction::Media(key))
}

const fn launch(key: LaunchKey) -> Shortcut {
    Shortcut::Shell(ShellAction::Launch(key))
}

const fn picture(part: PicturePart) -> Shortcut {
    Shortcut::Shell(ShellAction::TakePicture(part))
}

/// Every action that can have other keys, in its forward form.
const ACTIONS: &[(&str, Shortcut)] = &[
    ("all-apps", shell(ShellAction::ToggleAppGrid)),
    ("view-up", shell(ShellAction::ShiftOverview { is_up: true })),
    ("view-down", shell(ShellAction::ShiftOverview { is_up: false })),
    ("run-command", shell(ShellAction::RunCommand)),
    ("messages", shell(ShellAction::ToggleMessages)),
    ("newest-message", shell(ShellAction::FocusMessage)),
    ("system-menu", shell(ShellAction::ToggleSystemMenu)),
    ("switch-part", shell(ShellAction::SwitchPart { is_backward: false })),
    ("show-desktop", Shortcut::ShowDesktop),
    (
        "next-layout",
        shell(ShellAction::SwitchLayout {
            is_backward: false,
            is_held: true,
        }),
    ),
    (
        "switch-screens",
        shell(ShellAction::SwitchScreens {
            is_backward: false,
            is_held: true,
        }),
    ),
    ("rotation-lock", shell(ShellAction::ToggleRotationLock)),
    ("lock", shell(ShellAction::Lock)),
    ("log-out", shell(ShellAction::LogOut)),
    ("help", shell(ShellAction::ShowHelp)),
    ("files", launch(LaunchKey::Files)),
    ("terminal", shell(ShellAction::OpenTerminal)),
    ("settings", launch(LaunchKey::Settings)),
    ("browser", launch(LaunchKey::Browser)),
    ("mail", launch(LaunchKey::Mail)),
    ("calculator", launch(LaunchKey::Calculator)),
    (
        "switch-windows",
        shell(ShellAction::SwitchWindows { is_backward: false }),
    ),
    ("switch-app-windows", Shortcut::SwitchWithinApp { is_backward: false }),
    ("cycle-windows", Shortcut::CycleWindows { is_backward: false }),
    ("close", Shortcut::Close),
    ("minimize", Shortcut::Minimize),
    ("maximize", Shortcut::Place(Placement::Maximized)),
    ("restore", Shortcut::Restore),
    ("toggle-maximized", Shortcut::ToggleMaximized),
    ("move", Shortcut::MoveWindow),
    ("resize", Shortcut::ResizeWindow),
    ("left-half", Shortcut::Place(Placement::Tiled(Side::Left))),
    ("right-half", Shortcut::Place(Placement::Tiled(Side::Right))),
    ("tile-windows", shell(ShellAction::ToggleTiling)),
    ("screen-left", Shortcut::MoveToScreen(Direction::Left)),
    ("screen-right", Shortcut::MoveToScreen(Direction::Right)),
    ("screen-up", Shortcut::MoveToScreen(Direction::Up)),
    ("screen-down", Shortcut::MoveToScreen(Direction::Down)),
    ("window-menu", Shortcut::WindowMenu),
    ("workspace-next", Shortcut::SwitchWorkspace(Step::Next)),
    ("workspace-previous", Shortcut::SwitchWorkspace(Step::Previous)),
    ("workspace-first", Shortcut::SwitchWorkspace(Step::First)),
    ("workspace-last", Shortcut::SwitchWorkspace(Step::Last)),
    ("move-next", Shortcut::MoveToWorkspace(Step::Next)),
    ("move-previous", Shortcut::MoveToWorkspace(Step::Previous)),
    ("move-first", Shortcut::MoveToWorkspace(Step::First)),
    ("move-last", Shortcut::MoveToWorkspace(Step::Last)),
    ("picture-chosen", picture(PicturePart::Chosen)),
    ("picture-screen", picture(PicturePart::Screen)),
    ("picture-window", picture(PicturePart::ActiveWindow)),
    ("record", shell(ShellAction::RecordScreen)),
    ("volume-up", media(MediaKey::VolumeUp)),
    ("volume-down", media(MediaKey::VolumeDown)),
    ("mute", media(MediaKey::Mute)),
    ("microphone-mute", media(MediaKey::MicrophoneMute)),
    ("play-pause", media(MediaKey::PlayPause)),
    ("next-track", media(MediaKey::NextTrack)),
    ("previous-track", media(MediaKey::PreviousTrack)),
    ("brightness-up", media(MediaKey::BrightnessUp)),
    ("brightness-down", media(MediaKey::BrightnessDown)),
    ("magnifier", Shortcut::Magnify(Magnify::Toggle)),
    ("magnify-in", Shortcut::Magnify(Magnify::In)),
    ("magnify-out", Shortcut::Magnify(Magnify::Out)),
    ("screen-reader", shell(ShellAction::ToggleScreenReader)),
    ("take-shortcuts-back", Shortcut::TakeShortcutsBack),
];

/// Returns the names of all actions that can have other keys.
pub fn action_names() -> impl Iterator<Item = &'static str> {
    ACTIONS.iter().map(|(name, _)| *name)
}

/// Returns the action that some keys have as long as the user changes nothing.
pub fn usual_action(chord: KeyChord) -> Option<&'static str> {
    let modifiers = ModifiersState {
        logo: chord.has_super,
        ctrl: chord.has_ctrl,
        alt: chord.has_alt,
        shift: chord.has_shift,
        ..ModifiersState::default()
    };
    name_of(super::keybindings::shortcut(&modifiers, chord.key, chord.key)?)
}

/// Returns the form of a shortcut that goes in the wanted direction, or nothing when it has none.
fn directed(shortcut: Shortcut, is_backward: bool) -> Option<Shortcut> {
    Some(match shortcut {
        Shortcut::SwitchWithinApp { .. } => Shortcut::SwitchWithinApp { is_backward },
        Shortcut::CycleWindows { .. } => Shortcut::CycleWindows { is_backward },
        Shortcut::Shell(ShellAction::SwitchWindows { .. }) => shell(ShellAction::SwitchWindows { is_backward }),
        Shortcut::Shell(ShellAction::SwitchPart { .. }) => shell(ShellAction::SwitchPart { is_backward }),
        Shortcut::Shell(ShellAction::SwitchScreens { is_held, .. }) => {
            shell(ShellAction::SwitchScreens { is_backward, is_held })
        }
        Shortcut::Shell(ShellAction::SwitchLayout { is_held, .. }) => {
            shell(ShellAction::SwitchLayout { is_backward, is_held })
        }
        _ => return None,
    })
}

/// Returns the form of a shortcut that ends with the modifier, or by itself when none is held.
fn held(shortcut: Shortcut, is_held: bool) -> Shortcut {
    match shortcut {
        Shortcut::Shell(ShellAction::SwitchScreens { is_backward, .. }) => {
            shell(ShellAction::SwitchScreens { is_backward, is_held })
        }
        Shortcut::Shell(ShellAction::SwitchLayout { is_backward, .. }) => {
            shell(ShellAction::SwitchLayout { is_backward, is_held })
        }
        other => other,
    }
}

fn name_of(shortcut: Shortcut) -> Option<&'static str> {
    let forward = held(directed(shortcut, false).unwrap_or(shortcut), true);
    let found = ACTIONS.iter().find(|(_, action)| *action == forward);
    found.map(|(name, _)| *name)
}

impl Bindings {
    fn shortcut_of(action: &BoundAction) -> Option<Shortcut> {
        match action {
            BoundAction::Command(place) => Some(shell(ShellAction::RunOwnCommand(*place))),
            BoundAction::Named(wanted) => {
                let found = ACTIONS.iter().find(|(name, _)| name == wanted);
                found.map(|(_, shortcut)| *shortcut)
            }
        }
    }

    /// Returns what some pressed keys do because the user chose it.
    pub(crate) fn chosen(&self, modifiers: &ModifiersState, typed: Keysym, key: Keysym) -> Option<Shortcut> {
        let is_held = modifiers.alt || modifiers.logo;
        let fits = |chord: &KeyChord| chord.matches_modifiers(modifiers) && chord.matches_key(typed, key);
        let fitting = || self.chords.iter().filter(|(chord, _)| fits(chord));
        let exact = fitting().find(|(chord, _)| chord.has_shift == modifiers.shift);
        if let Some((_, action)) = exact {
            return Self::shortcut_of(action).map(|shortcut| held(shortcut, is_held));
        }
        // Shift goes backward in everything that has a direction.
        let mut backward = fitting()
            .filter(|(chord, _)| modifiers.shift && !chord.has_shift)
            .filter_map(|(_, action)| directed(Self::shortcut_of(action)?, true));
        backward.next().map(|shortcut| held(shortcut, is_held))
    }

    /// Returns whether a shortcut still has its usual keys.
    pub(crate) fn is_usual(&self, shortcut: Shortcut) -> bool {
        name_of(shortcut).is_none_or(|name| !self.changed.iter().any(|changed| changed == name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUPER_F: KeyChord = KeyChord {
        has_super: true,
        has_ctrl: false,
        has_alt: false,
        has_shift: false,
        key: Keysym::f,
    };

    fn with_super(has_shift: bool) -> ModifiersState {
        ModifiersState {
            logo: true,
            shift: has_shift,
            ..ModifiersState::default()
        }
    }

    fn bindings(action: BoundAction) -> Bindings {
        Bindings {
            chords: vec![(SUPER_F, action)],
            changed: vec!["show-desktop".to_owned()],
        }
    }

    #[test]
    fn chosen_keys_replace_the_usual_ones() {
        let bindings = bindings(BoundAction::Named("show-desktop".to_owned()));
        let found = bindings.chosen(&with_super(false), Keysym::f, Keysym::f);
        assert_eq!(found, Some(Shortcut::ShowDesktop));
        assert!(!bindings.is_usual(Shortcut::ShowDesktop));
        assert!(bindings.is_usual(Shortcut::Close));
    }

    #[test]
    fn shift_goes_backward_unless_it_was_chosen_itself() {
        let layouts = bindings(BoundAction::Named("next-layout".to_owned()));
        let backward = shell(ShellAction::SwitchLayout {
            is_backward: true,
            is_held: true,
        });
        assert_eq!(layouts.chosen(&with_super(true), Keysym::F, Keysym::f), Some(backward));
        let desktop = bindings(BoundAction::Named("show-desktop".to_owned()));
        assert_eq!(desktop.chosen(&with_super(true), Keysym::F, Keysym::f), None);
    }

    #[test]
    fn own_commands_have_keys_too() {
        let bindings = bindings(BoundAction::Command(1));
        let found = bindings.chosen(&with_super(false), Keysym::f, Keysym::f);
        assert_eq!(found, Some(shell(ShellAction::RunOwnCommand(1))));
    }

    #[test]
    fn keys_are_found_by_name() {
        assert_eq!(KeyChord::find_key("Page_Up"), Some(Keysym::Page_Up));
        assert_eq!(KeyChord::find_key("XF86AudioPlay"), Some(Keysym::XF86_AudioPlay));
        assert_eq!(KeyChord::find_key("no such key"), None);
    }
}
