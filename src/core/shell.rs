//! What a desktop shell provides to the compositor.

use smithay::{
    backend::input::TouchSlot as Finger,
    input::{keyboard::Keysym, pointer::CursorIcon},
    utils::{Logical, Rectangle},
};

use super::{
    capture::Picture, frame::TitleBar, input::MouseButton, keybindings::ShellAction, placement::Insets,
    state::Compositor, swipe::Swipe, window::WindowId,
};
use crate::compositor::{Actor, Texture};

/// A key pressed while the shell has the keyboard.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyPress {
    pub key: Keysym,
    /// The character the key types, if any.
    pub character: Option<char>,
}

/// A key that a screen reader may hear.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyReport {
    pub key: Keysym,
    /// The number of the key on the keyboard.
    pub code: u32,
    pub is_pressed: bool,
    /// One bit for each modifier in the order of X11, such as 1 for Shift.
    pub modifiers: u32,
}

/// What an input method made of the keys that were typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TypedText {
    pub finished: String,
    /// Text that can still turn into something else, which replaces the unfinished text before it.
    pub unfinished: String,
}

/// What a menu was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuPlace {
    /// The free part of the desktop.
    Desktop,
    Window(WindowId),
    /// The window in use, whose menu was opened with the keyboard.
    FocusedWindow(WindowId),
}

/// Draws the desktop and reacts to input that is not for a program, in positions that start at the main screen.
pub trait Shell {
    /// Reports once that programs can connect.
    fn started(&mut self, compositor: &mut Compositor);

    /// Returns the space at the screen edges that windows leave free.
    fn insets(&self) -> Insets;

    /// Returns the space at the edges of the screens without the panel that windows leave free.
    fn other_insets(&self) -> Insets {
        Insets::default()
    }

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

    /// Returns whether a list is open that takes the keys of shortcuts too, such as the arrows with Super held.
    fn has_switcher(&self) -> bool {
        false
    }

    /// Returns whether the pointer is over something the shell drew.
    fn pointer_moved(&mut self, compositor: &mut Compositor, position: rtk::Point) -> bool;

    /// Returns the shape of the pointer over something the shell drew.
    fn pointer_shape(&self) -> CursorIcon {
        CursorIcon::Default
    }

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

    /// Opens the menu for the free desktop or a window at a position.
    fn show_menu(&mut self, _compositor: &mut Compositor, _place: MenuPlace, _position: rtk::Point) {}

    fn finger_up(&mut self, _compositor: &mut Compositor, _finger: Finger) {}

    /// Returns whether one finger on a touchscreen swipes here instead of dragging something.
    fn swipes_with_one_finger(&self, _position: rtk::Point) -> bool {
        false
    }

    /// Returns whether two fingers on a touchpad that move sideways swipe here instead of scrolling.
    fn swipes_with_two_fingers(&self) -> bool {
        false
    }

    /// Follows several fingers that swipe over the desktop.
    fn swiped(&mut self, _compositor: &mut Compositor, _swipe: Swipe) {}

    /// Forgets what a button or finger went down on, because it turned out to mean something else.
    fn press_taken_back(&mut self) {}

    /// Scrolls by a number of wheel notches and returns whether the shell used it.
    fn scrolled(&mut self, compositor: &mut Compositor, position: rtk::Point, notches: f64) -> bool;

    fn key(&mut self, compositor: &mut Compositor, press: KeyPress);

    /// Hears about every key before anything else and returns whether nobody else gets it.
    fn watch_key(&mut self, _key: KeyReport) -> bool {
        false
    }

    /// Returns where text is typed into the shell with the help of input methods, which must not see passwords.
    fn text_place(&self) -> Option<rtk::Rect> {
        None
    }

    fn text_typed(&mut self, _compositor: &mut Compositor, _typed: TypedText) {}

    fn action(&mut self, compositor: &mut Compositor, action: ShellAction);

    /// Hears that a program gets the shortcuts of the desktop until the user presses Super and Escape.
    fn shortcuts_given(&mut self, _compositor: &mut Compositor) {}

    /// Hears that the program of a window does not answer any more.
    fn stopped_answering(&mut self, _compositor: &mut Compositor, _window: WindowId) {}

    /// Hears that the program of a window answered, whether or not it was missed.
    fn answers_again(&mut self, _window: WindowId) {}

    /// Returns whether X11 programs may run here.
    fn allows_x11(&self) -> bool {
        true
    }

    /// Receives pictures in the order they were asked for, such as with [`Compositor::take_picture`].
    ///
    /// There is none when that failed.
    fn picture_taken(&mut self, _compositor: &mut Compositor, _picture: Option<Picture>) {}
}
