//! What the user chose for the screen, the pointer and the keyboard.

use smithay::{
    input::keyboard::XkbConfig,
    output::{Output, Scale},
    reexports::input::Device,
};
use tracing::{debug, warn};

use super::{arrangement::ScreenPreference, screens::automatic_scale_of, state::Compositor};

#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    /// How large everything is drawn on the main screen, or nothing for what fits it.
    pub scale: Option<f64>,
    /// From -1 for the slowest pointer to 1 for the fastest.
    pub pointer_speed: f64,
    /// Whether content follows the fingers on a touchpad.
    pub has_natural_scrolling: bool,
    pub has_tap_to_click: bool,
    /// Whether windows fill a part of the screen when they are dragged to its edge.
    pub has_active_edges: bool,
    /// Names of a layout and its variant, where nothing means the one of the computer.
    pub keyboard_layout: (String, String),
    /// The command of the program that helps to type other languages, or nothing for none.
    pub input_method: Vec<String>,
    /// What was chosen for screens, whether or not they are connected.
    pub screens: Vec<ScreenPreference>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            scale: None,
            pointer_speed: 0.0,
            has_natural_scrolling: true,
            has_tap_to_click: true,
            has_active_edges: true,
            keyboard_layout: (String::new(), String::new()),
            input_method: Vec::new(),
            screens: Vec::new(),
        }
    }
}

impl Preferences {
    /// Sets up a mouse or touchpad, as far as the device allows it.
    pub(crate) fn apply_to(&self, device: &mut Device) {
        let is_touchpad = device.config_tap_finger_count() > 0;
        let mut results = Vec::new();
        if is_touchpad {
            results.push(device.config_tap_set_enabled(self.has_tap_to_click));
            if device.config_scroll_has_natural_scroll() {
                results.push(device.config_scroll_set_natural_scroll_enabled(self.has_natural_scrolling));
            }
        }
        if device.config_accel_is_available() {
            results.push(device.config_accel_set_speed(self.pointer_speed));
        }
        for error in results.into_iter().filter_map(Result::err) {
            warn!(?error, name = %device.name(), "Could not set up an input device");
        }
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
        let has_new_screens = self.preferences.screens != preferences.screens;
        self.preferences = preferences;
        // The shell can call this while a frame is drawn, when the screen cannot change.
        self.handle.insert_idle(move |state| {
            if has_new_layout {
                state.load_keyboard_layout();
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
        });
    }

    fn load_keyboard_layout(&mut self) {
        let (layout, variant) = self.preferences.keyboard_layout.clone();
        let config = XkbConfig {
            layout: &layout,
            variant: &variant,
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
