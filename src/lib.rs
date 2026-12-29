//! Wayland compositor library: windows, workspaces, input and drawing, with the desktop itself left to a shell.

pub mod backends;
pub mod compositor;
pub mod core;
mod wayland;

pub use smithay::{
    input::keyboard::Keysym,
    utils::{Logical, Point, Rectangle, Size},
};

pub use crate::{
    backends::Display,
    compositor::{Actor, Texture},
    core::{
        input::MouseButton,
        keybindings::ShellAction,
        placement::Insets,
        shell::{KeyPress, Shell},
        state::{Compositor, StartError},
        window::{ManagedWindow, Placement, Side, WindowId},
        workspaces::{Step, Workspaces},
    },
};
