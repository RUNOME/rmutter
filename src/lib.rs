//! Wayland compositor library: windows, workspaces, input and drawing, with the desktop itself left to a shell.

pub mod backends;
pub mod compositor;
pub mod core;
mod wayland;
mod x11;

pub use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

pub use crate::{
    backends::Display,
    compositor::{Actor, Texture},
    core::{
        frame::{FramePart, TITLE_BAR_HEIGHT, TitleBar, title_buttons},
        input::MouseButton,
        keybindings::{MediaKey, ShellAction},
        placement::Insets,
        shell::{KeyPress, Shell},
        state::{Compositor, StartError, Waker},
        window::{ManagedWindow, Placement, Side, WindowId},
        workspaces::{Step, Workspaces},
    },
};
