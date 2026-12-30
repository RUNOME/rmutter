//! Input methods, which turn several key presses into one character of languages such as Chinese and Japanese.

use smithay::{
    backend::input::{Event, InputEvent, KeyboardKeyEvent},
    desktop::{PopupKind, PopupManager, utils::bbox_from_surface_tree},
    reexports::{
        wayland_protocols::wp::text_input::zv3::server::zwp_text_input_v3::{ContentHint, ContentPurpose},
        wayland_server::{Client, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
    wayland::{
        input_method::{InputMethodHandler, PopupSurface},
        text_input::TextInputActivation,
        virtual_keyboard::{VirtualKeyboardBackend, VirtualKeyboardHandler},
    },
};
use tracing::warn;

use crate::core::state::{ClientState, Compositor};

/// Returns whether a program may read and send keys, which only the input method the desktop started may.
pub(super) fn may_use_keys(client: &Client) -> bool {
    client
        .get_data::<ClientState>()
        .is_some_and(|state| state.is_input_method)
}

/// Returns where the suggestions go so that they are on the screen and leave the text free.
pub(crate) fn beside_text(
    text: Rectangle<i32, Logical>,
    size: Size<i32, Logical>,
    room: Rectangle<i32, Logical>,
) -> Point<i32, Logical> {
    let (right, bottom) = (room.loc.x + room.size.w, room.loc.y + room.size.h);
    let below = text.loc.y + text.size.h;
    let above = text.loc.y - size.h;
    let has_place_below = below + size.h <= bottom || above < room.loc.y;
    let y = if has_place_below { below } else { above };
    (text.loc.x.min(right - size.w).max(room.loc.x), y).into()
}

impl Compositor {
    /// Puts the suggestions of the input method next to the text cursor.
    pub(super) fn place_suggestions(&self, popup: &PopupSurface) {
        let Some(parent) = popup.get_parent() else {
            return;
        };
        let window = self.window_of(&parent.surface).and_then(|id| self.window(id));
        let Some(managed) = window else {
            return;
        };
        let mut room = self.work_area(self.screen_of(managed));
        room.loc -= managed.surface_origin();
        let size = bbox_from_surface_tree(popup.wl_surface(), Point::<i32, Logical>::default()).size;
        let place = beside_text(popup.text_input_rectangle(), size, room);
        // The popup keeps the shadow size its window had at first, which goes away when the window is maximized.
        popup.set_location(place + parent.location.loc - managed.window.geometry().loc);
    }
}

impl InputMethodHandler for Compositor {
    fn new_popup(&mut self, surface: PopupSurface) {
        self.place_suggestions(&surface);
        if let Err(error) = self.popups.track_popup(PopupKind::from(surface)) {
            warn!(%error, "Could not show the suggestions of the input method");
        }
    }

    fn dismiss_popup(&mut self, surface: PopupSurface) {
        if let Some(parent) = surface.get_parent().map(|parent| parent.surface.clone())
            && let Err(error) = PopupManager::dismiss_popup(&parent, &PopupKind::from(surface))
        {
            warn!(%error, "Could not hide the suggestions of the input method");
        }
        self.queue_redraw();
    }

    fn popup_repositioned(&mut self, surface: PopupSurface) {
        self.place_suggestions(&surface);
        self.queue_redraw();
    }

    fn parent_geometry(&self, parent: &WlSurface) -> Rectangle<i32, Logical> {
        let window = self.window_of(parent).and_then(|id| self.window(id));
        window.map(|managed| managed.window.geometry()).unwrap_or_default()
    }
}

impl TextInputActivation for Compositor {
    fn activated(&mut self, _content_type: Option<(ContentHint, ContentPurpose)>) {
        self.queue_redraw();
    }

    fn deactivated(&mut self) {
        self.queue_redraw();
    }
}

impl VirtualKeyboardHandler for Compositor {
    /// Passes on the keys the input method has no use for.
    fn process_virtual_keyboard_event(&mut self, event: InputEvent<VirtualKeyboardBackend>) {
        let InputEvent::Keyboard { event } = event else {
            return;
        };
        if self.is_text_for_shell() {
            self.key_returned(event.key_code(), event.state());
            return;
        }
        let keyboard = self.keyboard.clone();
        let serial = SERIAL_COUNTER.next_serial();
        // The desktop has seen the key already, and the input method must not get it a second time.
        keyboard.input_forward_bypassing_grab(self, event.key_code(), event.state(), serial, event.time(), true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_stay_on_the_screen_and_off_the_text() {
        let room = Rectangle::from_size((1000, 800).into());
        let size = Size::from((200, 100));
        let text = |x: i32, y: i32| Rectangle::new((x, y).into(), (2, 20).into());
        assert_eq!(beside_text(text(50, 60), size, room), (50, 80).into());
        assert_eq!(
            beside_text(text(950, 60), size, room),
            (800, 80).into(),
            "at the right edge"
        );
        assert_eq!(
            beside_text(text(50, 760), size, room),
            (50, 660).into(),
            "at the bottom"
        );
    }
}
