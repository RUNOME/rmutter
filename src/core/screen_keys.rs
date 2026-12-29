//! What a keyboard on the screen needs: names for its keys, text fields to appear for, and a way to press keys.

use smithay::{
    backend::input::{InputTime, KeyState},
    input::keyboard::{Keycode, Keysym, xkb},
    wayland::text_input::TextInputSeat,
};

use super::state::Compositor;

const SHIFT_KEY: Keycode = Keycode::new(50);
const ALTERNATE_KEY: Keycode = Keycode::new(108);

/// Says what the keys of a layout type.
pub struct KeyNames {
    keymap: xkb::Keymap,
}

impl KeyNames {
    /// Loads a layout and its variant, where nothing means the ones of the computer.
    pub fn load((layout, variant): &(String, String)) -> Option<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let keymap =
            xkb::Keymap::new_from_names(&context, "", "", layout, variant, None, xkb::KEYMAP_COMPILE_NO_FLAGS)?;
        Some(Self { keymap })
    }

    /// Returns what a key types while Shift or AltGr is held.
    pub fn symbol(&self, code: u32, is_shifted: bool, is_alternate: bool) -> Keysym {
        let mut state = xkb::State::new(&self.keymap);
        for (key, is_held) in [(SHIFT_KEY, is_shifted), (ALTERNATE_KEY, is_alternate)] {
            if is_held {
                state.update_key(key, xkb::KeyDirection::Down);
            }
        }
        state.key_get_one_sym(Keycode::new(code))
    }
}

impl Compositor {
    /// Presses or releases a key as if it were on a keyboard, once the shell is done with the current event.
    pub fn send_key(&mut self, code: u32, is_pressed: bool) {
        let key_state = if is_pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        self.handle
            .insert_idle(move |state| state.key_changed(Keycode::new(code), key_state, InputTime::now()));
        self.waker().wake();
    }

    /// Returns whether the user touched the screen last, and not a mouse or a keyboard.
    pub fn is_touched(&self) -> bool {
        self.input.is_touched
    }

    /// Asks programs to say when text can be typed, which they always do for an input method.
    pub fn follow_text_fields(&mut self, is_wanted: bool) {
        let is_alone = self.preferences.input_method.is_empty();
        self.seat
            .text_input()
            .set_compositor_input_method(is_wanted && is_alone);
    }

    /// Returns whether the focused program waits for text, as far as it says so.
    pub fn is_in_text_field(&self) -> bool {
        let mut is_active = false;
        self.seat.text_input().with_active_text_input(|_, _| is_active = true);
        is_active
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY_1: u32 = 10;
    const KEY_Q: u32 = 24;

    fn names(layout: &str) -> KeyNames {
        KeyNames::load(&(layout.to_owned(), String::new())).expect("the layout is installed")
    }

    #[test]
    fn keys_have_the_names_of_their_layout() {
        let german = names("de");
        assert_eq!(german.symbol(KEY_Q, false, false), Keysym::q);
        assert_eq!(german.symbol(KEY_Q, true, false), Keysym::Q);
        assert_eq!(german.symbol(KEY_Q, false, true), Keysym::at);
        assert_eq!(names("fr").symbol(KEY_1, false, false), Keysym::ampersand);
    }

    #[test]
    fn a_layout_that_does_not_exist_has_no_names() {
        assert!(KeyNames::load(&("nowhere".to_owned(), String::new())).is_none());
    }
}
