//! Which screens there are, and which one a window or the pointer is on.

use smithay::{
    desktop::space::SpaceElement,
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle},
    wayland::{compositor::with_states, fractional_scale::with_fractional_scale},
};

use super::{
    state::Compositor,
    window::{ManagedWindow, WindowId},
};

type Area = Rectangle<i32, Logical>;
type Position = Point<f64, Logical>;

/// The last pixel of a screen still belongs to it.
const LAST_PIXEL: f64 = 1.0;

/// The scale that fits a screen, kept together with it.
struct AutomaticScale(f64);

pub(crate) fn remember_automatic_scale(output: &Output, scale: f64) {
    output.user_data().insert_if_missing(|| AutomaticScale(scale));
}

pub(crate) fn automatic_scale_of(output: &Output) -> f64 {
    output.user_data().get::<AutomaticScale>().map_or(1.0, |scale| scale.0)
}

/// Returns the part of the desktop a screen shows, in logical pixels.
pub(crate) fn area_of(output: &Output) -> Area {
    let scale = output.current_scale().fractional_scale();
    let size = output
        .current_mode()
        .map(|mode| mode.size.to_f64().to_logical(scale).to_i32_round());
    Rectangle::new(output.current_location(), size.unwrap_or_default())
}

/// Returns the closest position inside of an area.
fn limited(area: Area, position: Position) -> Position {
    let area = area.to_f64();
    let limit = |value: f64, start: f64, length: f64| value.clamp(start, start + (length - LAST_PIXEL).max(0.0));
    Point::from((
        limit(position.x, area.loc.x, area.size.w),
        limit(position.y, area.loc.y, area.size.h),
    ))
}

/// Returns the number of the area that contains a position, or else the closest one.
fn closest(areas: &[Area], position: Position) -> Option<usize> {
    let distance = |area: &Area| {
        let way = limited(*area, position) - position;
        way.x.hypot(way.y)
    };
    let numbers = 0..areas.len();
    numbers.min_by(|one, other| distance(&areas[*one]).total_cmp(&distance(&areas[*other])))
}

/// Moves the pointer without letting it leave the screens.
fn pointer_step(areas: &[Area], from: Position, wanted: Position) -> Position {
    if areas.iter().any(|area| area.to_f64().contains(wanted)) {
        return wanted;
    }
    closest(areas, from).map_or(wanted, |current| limited(areas[current], wanted))
}

fn middle(area: Area) -> Position {
    let area = area.to_f64();
    area.loc + area.size.downscale(2.0).to_point()
}

impl Compositor {
    /// Returns every screen, starting with the main one.
    pub(crate) fn outputs(&self) -> impl Iterator<Item = &Output> {
        self.output.iter().chain(&self.other_outputs)
    }

    fn areas(&self) -> Vec<Area> {
        self.outputs().map(area_of).collect()
    }

    /// Returns the screen at a position, or the closest one.
    pub(crate) fn output_at(&self, position: Position) -> Option<&Output> {
        let number = closest(&self.areas(), position)?;
        self.outputs().nth(number)
    }

    /// Returns the screen that shows the middle of a window.
    pub(crate) fn output_of(&self, managed: &ManagedWindow) -> Option<&Output> {
        self.output_at(middle(managed.frame()))
    }

    /// Returns the area of the screen at a position.
    pub(crate) fn screen_at(&self, position: Position) -> Area {
        self.output_at(position).map(area_of).unwrap_or_default()
    }

    /// Returns the area of the screen a window is on.
    pub(crate) fn screen_of(&self, managed: &ManagedWindow) -> Area {
        self.output_of(managed).map(area_of).unwrap_or_default()
    }

    pub(crate) fn screen_with_pointer(&self) -> Area {
        self.screen_at(self.pointer.current_location())
    }

    /// Returns whether a window belongs to the main screen, which has the workspaces.
    pub fn is_on_main_screen(&self, managed: &ManagedWindow) -> bool {
        self.other_outputs.is_empty() || self.output_of(managed) == self.output.as_ref()
    }

    /// Returns the windows in view that reach into an area, from back to front.
    pub fn windows_in(&self, area: Area) -> impl DoubleEndedIterator<Item = &ManagedWindow> {
        self.visible_windows()
            .filter(move |managed| managed.frame().overlaps(area))
    }

    /// Returns the closest position that a screen shows.
    pub(crate) fn on_screen(&self, position: Position) -> Position {
        pointer_step(&self.areas(), self.pointer.current_location(), position)
    }

    /// Changes the screens and takes the windows along with the screen they are on.
    pub(crate) fn change_screens(&mut self, change: impl FnOnce(&mut Self)) {
        let homes: Vec<(WindowId, Option<Output>)> = self
            .windows
            .iter()
            .map(|managed| (managed.id, self.output_of(managed).cloned()))
            .collect();
        let old_places: Vec<_> = self.outputs().map(Output::current_location).collect();
        let old_outputs: Vec<Output> = self.outputs().cloned().collect();
        change(self);
        self.line_up_screens();
        for (id, home) in homes {
            let number = old_outputs.iter().position(|output| Some(output) == home.as_ref());
            let still_there = home.filter(|home| self.outputs().any(|output| output == home));
            if let Some((home, number)) = still_there.zip(number)
                && let Some(managed) = self.window_mut(id)
            {
                managed.location += home.current_location() - old_places[number];
            }
        }
        for gone in old_outputs {
            if !self.outputs().any(|output| *output == gone) {
                self.windows
                    .iter()
                    .for_each(|managed| managed.window.output_leave(&gone));
            }
        }
        self.screen_changed();
    }

    /// Puts the main screen at the origin and the others to the right of it.
    fn line_up_screens(&self) {
        let mut left = 0;
        for output in self.outputs() {
            output.change_current_state(None, None, None, Some((left, 0).into()));
            left += area_of(output).size.w;
        }
    }

    /// Tells programs which screens show their windows and how sharp to draw.
    pub(crate) fn tell_windows_their_screens(&self) {
        for managed in self.windows() {
            let frame = managed.frame();
            for output in self.outputs() {
                match area_of(output).intersection(frame) {
                    Some(mut overlap) => {
                        overlap.loc -= frame.loc;
                        managed.window.output_enter(output, overlap);
                    }
                    None => managed.window.output_leave(output),
                }
            }
            let Some(output) = self.output_of(managed) else {
                continue;
            };
            let scale = output.current_scale().fractional_scale();
            managed.window.with_surfaces(|_, states| {
                with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
            });
        }
    }

    /// Tells a new surface how sharp to draw before it is on a screen.
    pub(crate) fn suggest_scale(&self, surface: &WlSurface) {
        let Some(output) = self.output_at(self.pointer.current_location()) else {
            return;
        };
        let scale = output.current_scale().fractional_scale();
        with_states(surface, |states| {
            with_fractional_scale(states, |fractional| fractional.set_preferred_scale(scale));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A main screen with a smaller one to its right.
    fn two_screens() -> [Area; 2] {
        [
            Rectangle::from_size((1000, 800).into()),
            Rectangle::new((1000, 0).into(), (600, 400).into()),
        ]
    }

    #[test]
    fn positions_belong_to_the_closest_screen() {
        let find = |x: f64, y: f64| closest(&two_screens(), (x, y).into());
        assert_eq!(find(999.0, 700.0), Some(0));
        assert_eq!(find(1000.0, 100.0), Some(1));
        assert_eq!(find(1300.0, 500.0), Some(1));
        assert_eq!(closest(&[], (0.0, 0.0).into()), None);
    }

    #[test]
    fn the_pointer_crosses_only_where_screens_touch() {
        let step = |from: (f64, f64), to: (f64, f64)| pointer_step(&two_screens(), from.into(), to.into());
        assert_eq!(step((990.0, 100.0), (1010.0, 100.0)), (1010.0, 100.0).into());
        assert_eq!(step((990.0, 700.0), (1010.0, 700.0)), (999.0, 700.0).into());
        assert_eq!(step((1500.0, 300.0), (1900.0, 900.0)), (1599.0, 399.0).into());
    }
}
