//! Wayland compositor library: windows, workspaces, input and drawing, with the desktop itself left to a shell.

pub mod backends;
pub mod compositor;
pub mod core;
mod wayland;
mod x11;

pub use smithay::{
    backend::input::TouchSlot as Finger,
    input::{keyboard::Keysym, pointer::CursorIcon},
    utils::{Logical, Point, Rectangle, Size},
};

pub use crate::{
    backends::Display,
    compositor::{Actor, Texture},
    core::{
        arrangement::{ScreenMode, ScreenPreference, ScreenSide, ScreenTurn},
        bindings::{Bindings, BoundAction, KeyChord, action_names, usual_action},
        capture::Picture,
        frame::{FramePart, TITLE_BAR_HEIGHT, TitleBar, title_buttons},
        input::MouseButton,
        keybindings::{LaunchKey, MediaKey, PicturePart, ShellAction},
        placement::Insets,
        pointers::{MousePreferences, TouchpadPreferences},
        preferences::{KeyRepeat, Preferences},
        screen_keys::KeyNames,
        screens::{Direction, is_built_in},
        sharing::{Frame, FrameSink, ScreenInfo, ShareId, ShareSource},
        shell::{KeyPress, KeyReport, MenuPlace, Shell, TypedText},
        state::{Compositor, StartError, Waker},
        swipe::{Swipe, SwipeAxis},
        window::{ManagedWindow, Placement, Side, WindowId},
        workspaces::{Step, Workspaces},
    },
};
