//! What a desktop shell provides to the compositor.

use smithay::{
    backend::input::TouchSlot as Finger,
    input::keyboard::Keysym,
    utils::{Logical, Rectangle},
};

use super::{
    capture::Picture, frame::TitleBar, input::MouseButton, keybindings::ShellAction, placement::Insets,
    state::Compositor,
};
use crate::compositor::{Actor, Texture};

/// A key pressed while the shell has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Keysym,
    /// The character the key types, if any.
    pub character: Option<char>,
}

/// Draws the desktop and reacts to input that is not for a program, in positions that start at the main screen.
pub trait Shell {
    /// Reports once that programs can connect.
    fn started(&mut self, compositor: &mut Compositor);

    /// Returns the space at the screen edges that windows leave free.
    fn insets(&self) -> Insets;

    /// Returns everything on the main screen, front to back.
    fn paint(&mut self, compositor: &mut Compositor, screen: rtk::Size, scale: f32) -> Vec<Actor>;

    /// Returns everything on a screen without the panel, front to back, in positions on the desktop.
    fn paint_other_screen(
        &mut self,
        _compositor: &mut Compositor,
        _area: Rectangle<i32, Logical>,
        _scale: f32,
    ) -> Vec<Actor> {
        Vec::new()
    }

    /// Draws the title bar of a window that has none of its own.
    fn title_bar(&mut self, title_bar: TitleBar, scale: f32) -> Texture;

    /// Returns whether the next frame will differ without any input.
    fn is_animating(&self) -> bool;

    /// Returns whether key presses go to the shell instead of the focused window.
    fn has_keyboard(&self) -> bool;

    /// Returns whether the pointer is over something the shell drew.
    fn pointer_moved(&mut self, compositor: &mut Compositor, position: rtk::Point) -> bool;

    /// Returns whether the shell used the button.
    fn button(
        &mut self,
        compositor: &mut Compositor,
        position: rtk::Point,
        button: MouseButton,
        is_pressed: bool,
    ) -> bool;

    /// Returns whether the shell used a finger that touched the screen, which it then keeps until the finger leaves.
    fn finger_down(&mut self, _compositor: &mut Compositor, _finger: Finger, _position: rtk::Point) -> bool {
        false
    }

    fn finger_up(&mut self, _compositor: &mut Compositor, _finger: Finger) {}

    /// Scrolls by a number of wheel notches and returns whether the shell used it.
    fn scrolled(&mut self, compositor: &mut Compositor, position: rtk::Point, notches: f64) -> bool;

    fn key(&mut self, compositor: &mut Compositor, press: KeyPress);

    fn action(&mut self, compositor: &mut Compositor, action: ShellAction);

    /// Returns whether X11 programs may run here.
    fn allows_x11(&self) -> bool {
        true
    }

    /// Receives the picture that was asked for with [`Compositor::take_picture`], or nothing when that failed.
    fn picture_taken(&mut self, _compositor: &mut Compositor, _picture: Option<Picture>) {}
}
