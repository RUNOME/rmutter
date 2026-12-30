//! Warm screen colors for the evening.

use super::state::Compositor;

/// The color of daylight, which leaves the screen as it is.
const DAYLIGHT_KELVIN: u32 = 6500;

/// How much of red, green and blue is left, from 0 to 1.
pub(crate) type ColorShares = [f64; 3];

/// Returns the color of a glowing body with a temperature up to daylight, by Tanner Helland's approximation.
#[allow(clippy::unreadable_literal)]
fn glow_color(kelvin: u32) -> ColorShares {
    const BRIGHTEST: f64 = 255.0;
    let hundreds = f64::from(kelvin) / 100.0;
    let green = 99.4708025861 * hundreds.ln() - 161.1195681661;
    let blue = if hundreds <= 19.0 {
        0.0
    } else {
        138.5177312231 * (hundreds - 10.0).ln() - 305.0447927307
    };
    [BRIGHTEST, green, blue].map(|level| (level / BRIGHTEST).clamp(0.0, 1.0))
}

/// Returns what is left of each color on a screen with a temperature.
pub(crate) fn color_shares(kelvin: Option<u32>) -> ColorShares {
    let white = glow_color(DAYLIGHT_KELVIN);
    let wanted = glow_color(kelvin.unwrap_or(DAYLIGHT_KELVIN).min(DAYLIGHT_KELVIN));
    std::array::from_fn(|channel| (wanted[channel] / white[channel]).min(1.0))
}

/// Returns the table with which a screen turns the levels of one color into darker ones.
pub(crate) fn level_table(length: usize, share: f64) -> Vec<u16> {
    let last = length.saturating_sub(1).max(1) as f64;
    let level = |index: usize| (index as f64 / last * share * f64::from(u16::MAX)).round() as u16;
    (0..length).map(level).collect()
}

impl Compositor {
    /// Makes all screens warmer, or shows the colors as they are.
    pub fn set_warmth(&mut self, kelvin: Option<u32>) {
        if self.warmth_kelvin == kelvin {
            return;
        }
        self.warmth_kelvin = kelvin;
        // The shell can call this while a frame is drawn, when the screen cannot change.
        self.handle.insert_idle(|state| {
            state.with_native(|state, native| native.show_warmth(state));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warm_screens_lose_blue_first() {
        assert_eq!(color_shares(None), [1.0; 3]);
        let [red, green, blue] = color_shares(Some(2700));
        assert!(red == 1.0 && green < red && blue < green && blue > 0.0);
        let [_, _, warmer] = color_shares(Some(2000));
        assert!(warmer < blue);
    }

    #[test]
    fn tables_go_from_black_to_the_share_of_white() {
        assert_eq!(level_table(3, 1.0), [0, 32_768, u16::MAX]);
        assert_eq!(level_table(256, 0.5).last(), Some(&32_768));
        assert!(level_table(0, 1.0).is_empty());
    }
}
