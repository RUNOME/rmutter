//! What the user chose for the screen, the pointer and the keyboard.

use smithay::{
    input::keyboard::XkbConfig, output::Scale, reexports::input::Device,
    wayland::fractional_scale::with_fractional_scale,
};
use tracing::{debug, warn};

use super::state::Compositor;

#[derive(Clone, Debug, PartialEq)]
pub struct Preferences {
    /// How large everything is drawn, or nothing for what fits the screen.
    pub scale: Option<f64>,
    /// From -1 for the slowest pointer to 1 for the fastest.
    pub pointer_speed: f64,
    /// Whether content follows the fingers on a touchpad.
    pub has_natural_scrolling: bool,
    pub has_tap_to_click: bool,
    /// Names of a layout and its variant, where nothing means the one of the computer.
    pub keyboard_layout: (String, String),
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            scale: None,
            pointer_speed: 0.0,
            has_natural_scrolling: true,
            has_tap_to_click: true,
            keyboard_layout: (String::new(), String::new()),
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
        self.preferences = preferences;
        // The shell can call this while a frame is drawn, when the screen cannot change.
        self.handle.insert_idle(move |state| {
            if has_new_layout {
                state.load_keyboard_layout();
            }
            state.with_native(|state, native| native.set_up_pointers(&state.preferences));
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

    /// Returns the scale for a screen that would choose the given one by itself.
    pub(crate) fn wanted_scale(&self, automatic: f64) -> f64 {
        self.forced_scale.or(self.preferences.scale).unwrap_or(automatic)
    }

    /// Draws everything in the size the user chose.
    fn update_scale(&mut self) {
        let Some(output) = self.output.clone() else {
            return;
        };
        let scale = self.wanted_scale(self.automatic_scale);
        if output.current_scale().fractional_scale() == scale {
            return;
        }
        debug!(scale, "Changing the scale");
        output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
        for managed in &self.windows {
            managed.window.with_surfaces(|_, states| {
                with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
            });
        }
        self.screen_changed();
        self.center_pointer();
    }
}
