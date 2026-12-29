//! Tells X11 programs the main screen and its scale, so they draw sharp pictures instead of being enlarged.

use std::thread;

use smithay::{
    input::pointer::CursorIcon,
    utils::{Point, Size},
    wayland::compositor::CompositorHandler,
    xwayland::xwm::settings::Value,
};
use tracing::warn;
use x11rb::{
    connection::Connection,
    protocol::xproto::{AtomEnum, ConnectionExt, PropMode},
    wrapper::ConnectionExt as _,
};

use crate::{
    compositor::cursor::{CursorPictures, DEFAULT_SIZE_PX},
    core::state::Compositor,
};

/// Dots per inch that programs treat as normal size.
const NORMAL_DPI: f64 = 96.0;
/// Settings hold dots per inch in parts of 1024.
const DPI_PARTS: f64 = 1024.0;
const DPI_RESOURCE: &str = "Xft.dpi";

impl Compositor {
    /// Gives X11 programs as many pixels as the screen has, while windows keep their size on the desktop.
    pub(crate) fn update_x11_screen(&mut self) {
        let (Some(client), Some(display_number)) = (self.x11.client.clone(), self.x11.display_number) else {
            return;
        };
        let scale = self
            .output
            .as_ref()
            .map_or(1.0, |output| output.current_scale().fractional_scale());
        self.client_compositor_state(&client).set_client_scale(scale);
        if let Some(wm) = &mut self.x11.wm {
            if let Err(error) = wm.set_randr_primary_output(self.output.as_ref()) {
                warn!(%error, "Could not tell X11 programs which screen is the main one");
            }
            if let Err(error) = wm.set_xsettings(settings(scale).into_iter()) {
                warn!(%error, "Could not tell X11 programs the scale of the screen");
            }
            if let Some(image) = CursorPictures::load().image(CursorIcon::Default, scale) {
                let size = Size::from((image.width as u16, image.height as u16));
                let hotspot = Point::from((image.xhot as u16, image.yhot as u16));
                if let Err(error) = wm.set_cursor(&image.pixels_rgba, size, hotspot) {
                    warn!(%error, "Could not set the pointer of X11 programs");
                }
            }
        }
        for managed in &self.windows {
            managed.tell_x11_place();
        }
        // The connection waits for Xwayland, which in turn needs this thread.
        thread::spawn(move || {
            if let Err(error) = write_resources(display_number, scale) {
                warn!(%error, "Could not store the scale of the screen for X11 programs");
            }
        });
    }
}

/// Returns the settings that toolkits follow while they run.
fn settings(scale: f64) -> [(String, Value); 4] {
    let window_factor = scale.floor().max(1.0);
    let dpi = NORMAL_DPI * scale * DPI_PARTS;
    let cursor_size = f64::from(DEFAULT_SIZE_PX) * scale / window_factor;
    let whole = |value: f64| Value::Integer(value.round() as i32);
    [
        ("Xft/DPI".to_owned(), whole(dpi)),
        ("Gdk/WindowScalingFactor".to_owned(), whole(window_factor)),
        ("Gdk/UnscaledDPI".to_owned(), whole(dpi / window_factor)),
        ("Gtk/CursorThemeSize".to_owned(), whole(cursor_size)),
    ]
}

/// Stores the scale where programs look when they start and keeps all other entries.
fn write_resources(display_number: u32, scale: f64) -> Result<(), Box<dyn std::error::Error>> {
    let (connection, screen) = x11rb::connect(Some(&format!(":{display_number}")))?;
    let root = connection.setup().roots[screen].root;
    let longest = u32::MAX / 4;
    let stored = connection
        .get_property(false, root, AtomEnum::RESOURCE_MANAGER, AtomEnum::STRING, 0, longest)?
        .reply()?;
    let resources = with_dpi(&String::from_utf8_lossy(&stored.value), scale);
    connection
        .change_property8(
            PropMode::REPLACE,
            root,
            AtomEnum::RESOURCE_MANAGER,
            AtomEnum::STRING,
            resources.as_bytes(),
        )?
        .check()?;
    Ok(())
}

fn with_dpi(resources: &str, scale: f64) -> String {
    let is_other = |line: &&str| line.split(':').next().map(str::trim) != Some(DPI_RESOURCE);
    let others: String = resources
        .lines()
        .filter(is_other)
        .map(|line| format!("{line}\n"))
        .collect();
    format!("{others}{DPI_RESOURCE}:\t{}\n", (NORMAL_DPI * scale).round())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_scale_replaces_only_its_own_entry() {
        let stored = "XTerm*faceSize:\t12\nXft.dpi:\t96\nXft.hinting:\t1\n";
        let expected = "XTerm*faceSize:\t12\nXft.hinting:\t1\nXft.dpi:\t120\n";
        assert_eq!(with_dpi(stored, 1.25), expected);
        assert_eq!(with_dpi("", 1.0), "Xft.dpi:\t96\n");
    }

    #[test]
    fn whole_scales_enlarge_windows_and_the_rest_enlarges_text() {
        const PARTS: i32 = DPI_PARTS as i32;
        let value = |scale: f64, name: &str| {
            let found = settings(scale).into_iter().find(|(setting, _)| setting == name);
            match found {
                Some((_, Value::Integer(value))) => value,
                _ => 0,
            }
        };
        assert_eq!(value(1.25, "Gdk/WindowScalingFactor"), 1);
        assert_eq!(value(1.25, "Gdk/UnscaledDPI"), 120 * PARTS);
        assert_eq!(value(2.0, "Gdk/WindowScalingFactor"), 2);
        assert_eq!(value(2.0, "Gdk/UnscaledDPI"), 96 * PARTS);
    }
}
