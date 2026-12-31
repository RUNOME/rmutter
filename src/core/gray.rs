//! Takes the colors away from the screens.

use super::state::Compositor;

const SIDE: usize = 3;

/// A table with a row for each color that comes out, in the number format of screen hardware.
pub(crate) type ColorMatrix = [u64; SIDE * SIDE];

/// How bright red, green and blue seem to people, by the standard for television BT.601.
const BRIGHTNESS_SHARES: [f64; SIDE] = [0.299, 0.587, 0.114];

/// Turns a share from 0 on into the number format, which has 32 bits after the point.
fn fixed_point(share: f64) -> u64 {
    const ONE: f64 = (1_u64 << 32) as f64;
    (share * ONE).round() as u64
}

/// Returns the matrix that gives all three colors the brightness of a pixel.
pub(crate) fn gray_matrix() -> ColorMatrix {
    std::array::from_fn(|place| fixed_point(BRIGHTNESS_SHARES[place % SIDE]))
}

impl Compositor {
    /// Shows everything in shades of gray, or in its colors again.
    pub fn set_gray(&mut self, is_gray: bool) {
        if self.is_gray == is_gray {
            return;
        }
        self.is_gray = is_gray;
        // The shell can call this while a frame is drawn, when the screen cannot change.
        self.handle.insert_idle(|state| {
            state.with_native(|state, native| native.show_colors(state));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_stays_white() {
        let matrix = gray_matrix();
        for row in matrix.chunks(SIDE) {
            assert!(row.iter().sum::<u64>().abs_diff(1 << 32) <= 1);
            assert!(
                row[1] > row[0] && row[0] > row[2],
                "green seems brightest and blue darkest"
            );
        }
    }
}
