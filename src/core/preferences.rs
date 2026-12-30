//! What the user chose for the screen, the pointer and the keyboard.

use std::time::Duration;

use smithay::{
    input::keyboard::XkbConfig,
    output::{Output, Scale},
    reexports::input::Device,
};
use tracing::{debug, warn};

use super::{
    arrangement::ScreenPreference,
    bindings::Bindings,
    pointers::{self, MousePreferences, TouchpadPreferences},
    screens::automatic_scale_of,
    state::Compositor,
};

/// How a held key does the same again.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyRepeat {
    pub delay: Duration,
    pub interval: Duration,
}

/// How long a key is held before it repeats.
const USUAL_REPEAT_DELAY: Duration = Duration::from_millis(500);
/// Thirty letters in a second.
const USUAL_REPEAT_INTERVAL: Duration = Duration::from_millis(33);

impl Default for KeyRepeat {
    fn default() -> Self {
        Self {
            delay: USUAL_REPEAT_DELAY,
            interval: USUAL_REPEAT_INTERVAL,
        }
    }
}

/// Returns repeats in one second and the delay in milliseconds, where no repeats stand for never.
pub(crate) fn repeat_info(repeat: Option<KeyRepeat>) -> (i32, i32) {
    let shown = repeat.unwrap_or_default();
    let delay_ms = i32::try_from(shown.delay.as_millis()).unwrap_or(i32::MAX);
    let rate = repeat.map_or(0.0, |repeat| 1.0 / repeat.interval.as_secs_f64());
    (rate.round() as i32, delay_ms)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    /// How large everything is drawn on the main screen, or nothing for what fits it.
    pub scale: Option<f64>,
    pub mouse: MousePreferences,
    pub touchpad: TouchpadPreferences,
    /// Whether the right button is the main one.
    pub is_left_handed: bool,
    /// Nothing when a held key acts only once.
    pub key_repeat: Option<KeyRepeat>,
    /// Whether windows fill a part of the screen when they are dragged to its edge.
    pub has_active_edges: bool,
    /// Whether several windows stand side by side on their own.
    pub tiles_windows: bool,
    /// Names of a layout and its variant, where nothing means the one of the computer.
    pub keyboard_layout: (String, String),
    /// The command of the program that helps to type other languages, or nothing for none.
    pub input_method: Vec<String>,
    /// What was chosen for screens, whether or not they are connected.
    pub screens: Vec<ScreenPreference>,
    /// Whether all screens show the same.
    pub is_mirroring: bool,
    /// Shortcuts with other keys than usual.
    pub bindings: Bindings,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            scale: None,
            mouse: MousePreferences::default(),
            touchpad: TouchpadPreferences::default(),
            is_left_handed: false,
            key_repeat: Some(KeyRepeat::default()),
            has_active_edges: true,
            tiles_windows: false,
            keyboard_layout: (String::new(), String::new()),
            input_method: Vec::new(),
            screens: Vec::new(),
            is_mirroring: false,
            bindings: Bindings::default(),
        }
    }
}

/// Adds a layout with Latin letters behind another one, which lets shortcuts work while other letters are typed.
fn with_latin(layout: &str, variant: &str) -> (String, String) {
    const LATIN: &str = "us";
    if layout.is_empty() || layout == LATIN {
        (layout.to_owned(), variant.to_owned())
    } else {
        (format!("{layout},{LATIN}"), format!("{variant},"))
    }
}

impl Preferences {
    /// Sets up a mouse or touchpad, as far as the device allows it.
    pub(crate) fn apply_to(&self, device: &mut Device) {
        pointers::set_up(device, &self.mouse, &self.touchpad, self.is_left_handed);
    }
}

impl Preferences {
    /// Returns what was chosen for a screen.
    pub(crate) fn screen(&self, name: &str) -> ScreenPreference {
        let chosen = self.screens.iter().find(|screen| screen.name == name);
        chosen.cloned().unwrap_or_default()
    }
}

impl Compositor {
    pub fn preferences(&self) -> &Preferences {
        &self.preferences
    }

    /// Uses other preferences from now on.
    pub fn set_preferences(&mut self, preferences: Preferences) {
        if self.preferences == preferences {
            return;
        }
        let has_new_layout = self.preferences.keyboard_layout != preferences.keyboard_layout;
        let has_new_input_method = self.preferences.input_method != preferences.input_method;
        let has_new_repeat = self.preferences.key_repeat != preferences.key_repeat;
        let has_new_screens = self.preferences.screens != preferences.screens
            || self.preferences.is_mirroring != preferences.is_mirroring;
        let has_new_tiling = self.preferences.tiles_windows != preferences.tiles_windows;
        self.preferences = preferences;
        // The shell can call this while a frame is drawn, when the screen cannot change.
        self.handle.insert_idle(move |state| {
            if has_new_layout {
                state.load_keyboard_layout();
            }
            if has_new_repeat {
                let (rate, delay_ms) = repeat_info(state.preferences.key_repeat);
                state.keyboard.change_repeat_info(rate, delay_ms);
            }
            if has_new_input_method {
                state.start_input_method();
            }
            state.with_native(|state, native| {
                native.set_up_pointers(&state.preferences);
                if has_new_screens {
                    native.set_up_screens(state);
                }
            });
            state.update_scale();
            if has_new_tiling {
                state.tiling_switched();
            }
        });
    }

    fn load_keyboard_layout(&mut self) {
        let (layout, variant) = self.preferences.keyboard_layout.clone();
        let (all_layouts, all_variants) = with_latin(&layout, &variant);
        let config = XkbConfig {
            layout: &all_layouts,
            variant: &all_variants,
            ..XkbConfig::default()
        };
        let keyboard = self.keyboard.clone();
        if let Err(error) = keyboard.set_xkb_config(self, config) {
            warn!(%error, %layout, %variant, "Could not load a keyboard layout, so the last one stays");
        }
    }

    /// Returns the scale the user wants for a screen, or else the one that fits it.
    pub(crate) fn wanted_scale(&self, output: &Output, is_main: bool) -> f64 {
        let for_main = self.preferences.scale.filter(|_| is_main);
        self.forced_scale
            .or(self.preferences.screen(&output.name()).scale)
            .or(for_main)
            .unwrap_or_else(|| automatic_scale_of(output))
    }

    /// Draws the screens in the sizes the user chose.
    fn update_scale(&mut self) {
        let is_main = |output: &Output| self.output.as_ref() == Some(output);
        let changed: Vec<(Output, f64)> = self
            .outputs()
            .map(|output| (output.clone(), self.wanted_scale(output, is_main(output))))
            .filter(|(output, scale)| output.current_scale().fractional_scale() != *scale)
            .collect();
        if changed.is_empty() {
            return;
        }
        debug!(?changed, "Changing the scale");
        self.change_screens(|_| {
            for (output, scale) in changed {
                output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
            }
        });
        self.center_pointer();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layouts_without_latin_letters_get_them_for_shortcuts() {
        let texts = |layout: &str, variant: &str| (layout.to_owned(), variant.to_owned());
        assert_eq!(with_latin("ru", ""), texts("ru,us", ","));
        assert_eq!(with_latin("us", "intl"), texts("us", "intl"));
        assert_eq!(with_latin("", ""), texts("", ""));
    }

    #[test]
    fn programs_hear_how_often_a_held_key_repeats() {
        assert_eq!(repeat_info(Some(KeyRepeat::default())), (30, 500));
        assert_eq!(repeat_info(None), (0, 500));
    }
}
