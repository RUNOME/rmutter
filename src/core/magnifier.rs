//! Enlarges the screen around the pointer for people who need larger pictures.

use super::{keybindings::Magnify, state::Compositor};

/// What the magnifier starts with.
const FIRST_FACTOR: f64 = 2.0;
const MAX_FACTOR: f64 = 16.0;
/// How much larger everything gets with one step.
const STEP: f64 = 1.25;

/// Returns how much larger everything is after a change, where 1 means that the magnifier is off.
fn changed(factor: f64, change: Magnify) -> f64 {
    let is_on = factor > 1.0;
    let wanted = match change {
        Magnify::Toggle if is_on => 1.0,
        Magnify::Toggle => FIRST_FACTOR,
        Magnify::In => factor * STEP,
        Magnify::Out => factor / STEP,
    };
    // Rounding must not leave the magnifier on after as many steps out as in.
    const OFF_BELOW: f64 = 1.01;
    if wanted < OFF_BELOW {
        1.0
    } else {
        wanted.min(MAX_FACTOR)
    }
}

impl Compositor {
    pub(crate) fn magnify(&mut self, change: Magnify) {
        self.magnification = changed(self.magnification, change);
        self.queue_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_many_steps_out_as_in_switch_the_magnifier_off() {
        let mut factor = 1.0;
        for _ in 0..5 {
            factor = changed(factor, Magnify::In);
        }
        assert!(factor > FIRST_FACTOR);
        for _ in 0..5 {
            factor = changed(factor, Magnify::Out);
        }
        assert_eq!(factor, 1.0);
        assert_eq!(changed(factor, Magnify::Out), 1.0, "nothing gets smaller than it is");
    }

    #[test]
    fn the_same_keys_switch_it_on_and_off() {
        let on = changed(1.0, Magnify::Toggle);
        assert_eq!(on, FIRST_FACTOR);
        assert_eq!(changed(on, Magnify::Toggle), 1.0);
        assert_eq!(changed(MAX_FACTOR, Magnify::In), MAX_FACTOR);
    }
}
