//! What the user chose for mice and touchpads.

use smithay::reexports::input::{AccelProfile, ClickMethod, Device, DeviceConfigResult, ScrollMethod, SendEventsMode};
use tracing::warn;

#[derive(Clone, Debug, PartialEq)]
pub struct MousePreferences {
    /// From -1 for the slowest pointer to 1 for the fastest.
    pub speed: f64,
    /// Whether the pointer goes further when the mouse moves faster.
    pub has_acceleration: bool,
    /// Whether content follows the wheel instead of the view.
    pub has_natural_scrolling: bool,
}

impl Default for MousePreferences {
    fn default() -> Self {
        Self {
            speed: 0.0,
            has_acceleration: true,
            has_natural_scrolling: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct TouchpadPreferences {
    pub is_on: bool,
    /// Whether the touchpad rests while a mouse is connected.
    pub is_off_with_mouse: bool,
    pub is_off_while_typing: bool,
    /// From -1 for the slowest pointer to 1 for the fastest.
    pub speed: f64,
    /// Whether content follows the fingers.
    pub has_natural_scrolling: bool,
    /// Whether one finger at the edge scrolls instead of two fingers anywhere.
    pub has_edge_scrolling: bool,
    pub has_tap_to_click: bool,
    /// Whether the lower right corner is the right button, instead of a press with two fingers.
    pub has_corner_click: bool,
}

impl Default for TouchpadPreferences {
    fn default() -> Self {
        Self {
            is_on: true,
            is_off_with_mouse: false,
            is_off_while_typing: true,
            speed: 0.0,
            has_natural_scrolling: true,
            has_edge_scrolling: false,
            has_tap_to_click: true,
            has_corner_click: false,
        }
    }
}

fn is_touchpad(device: &Device) -> bool {
    device.config_tap_finger_count() > 0 || !device.config_click_methods().is_empty()
}

/// Sets up a mouse or touchpad, as far as the device allows it.
pub(crate) fn set_up(
    device: &mut Device,
    mouse: &MousePreferences,
    touchpad: &TouchpadPreferences,
    is_left_handed: bool,
) {
    let mut results = if is_touchpad(device) {
        set_up_touchpad(device, touchpad)
    } else {
        set_up_mouse(device, mouse)
    };
    if device.config_left_handed_is_available() {
        results.push(device.config_left_handed_set(is_left_handed));
    }
    for error in results.into_iter().filter_map(Result::err) {
        warn!(?error, name = %device.name(), "Could not set up an input device");
    }
}

fn set_up_mouse(device: &mut Device, wanted: &MousePreferences) -> Vec<DeviceConfigResult> {
    let mut results = Vec::new();
    if device.config_accel_is_available() {
        let profile = if wanted.has_acceleration {
            AccelProfile::Adaptive
        } else {
            AccelProfile::Flat
        };
        if device.config_accel_profiles().contains(&profile) {
            results.push(device.config_accel_set_profile(profile));
        }
        results.push(device.config_accel_set_speed(wanted.speed));
    }
    if device.config_scroll_has_natural_scroll() {
        results.push(device.config_scroll_set_natural_scroll_enabled(wanted.has_natural_scrolling));
    }
    results
}

fn set_up_touchpad(device: &mut Device, wanted: &TouchpadPreferences) -> Vec<DeviceConfigResult> {
    let mut results = Vec::new();
    let mode = match (wanted.is_on, wanted.is_off_with_mouse) {
        (false, _) => SendEventsMode::DISABLED,
        (true, true) => SendEventsMode::DISABLED_ON_EXTERNAL_MOUSE,
        (true, false) => SendEventsMode::ENABLED,
    };
    // Every device can be on, which is the empty set of flags.
    if device.config_send_events_modes().contains(mode) {
        results.push(device.config_send_events_set_mode(mode));
    }
    if device.config_dwt_is_available() {
        results.push(device.config_dwt_set_enabled(wanted.is_off_while_typing));
    }
    if device.config_accel_is_available() {
        results.push(device.config_accel_set_speed(wanted.speed));
    }
    if device.config_tap_finger_count() > 0 {
        results.push(device.config_tap_set_enabled(wanted.has_tap_to_click));
    }
    if device.config_scroll_has_natural_scroll() {
        results.push(device.config_scroll_set_natural_scroll_enabled(wanted.has_natural_scrolling));
    }
    let scrolling = if wanted.has_edge_scrolling {
        ScrollMethod::Edge
    } else {
        ScrollMethod::TwoFinger
    };
    if device.config_scroll_methods().contains(&scrolling) {
        results.push(device.config_scroll_set_method(scrolling));
    }
    let clicking = if wanted.has_corner_click {
        ClickMethod::ButtonAreas
    } else {
        ClickMethod::Clickfinger
    };
    if device.config_click_methods().contains(&clicking) {
        results.push(device.config_click_set_method(clicking));
    }
    results
}
