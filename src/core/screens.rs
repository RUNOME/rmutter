//! Which screens there are, and which one a window or the pointer is on.

use smithay::{
    backend::input::InputTime,
    desktop::space::SpaceElement,
    output::{Output, Scale as OutputScale},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Physical, Point, Rectangle, Size},
    wayland::{compositor::with_states, fractional_scale::with_fractional_scale},
};

use super::{
    arrangement::arrange,
    placement::{kept_inside, placed_area},
    state::Compositor,
    window::{ManagedWindow, WindowId},
    windows::apply_placement,
};

type Area = Rectangle<i32, Logical>;
type Position = Point<f64, Logical>;

/// The side of a screen where another one can be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// Returns the closest area that lies completely on one side of another.
fn area_beside(areas: &[Area], from: Area, direction: Direction) -> Option<Area> {
    let end = |area: Area| area.loc + area.size;
    let gap = |to: Area| match direction {
        Direction::Left => from.loc.x - end(to).x,
        Direction::Right => to.loc.x - end(from).x,
        Direction::Up => from.loc.y - end(to).y,
        Direction::Down => to.loc.y - end(from).y,
    };
    areas
        .iter()
        .copied()
        .filter(|area| *area != from && gap(*area) >= 0)
        .min_by_key(|area| gap(*area))
}

/// The last pixel of a screen still belongs to it.
const LAST_PIXEL: f64 = 1.0;

const MILLIMETERS_PER_INCH: f64 = 25.4;
/// Screens up to this density are shown without scaling.
const COMFORTABLE_DPI: f64 = 120.0;
const SCALE_STEP: f64 = 0.25;
const MAX_AUTOMATIC_SCALE: f64 = 3.0;

/// Picks a scale that keeps text readable on dense screens.
fn automatic_scale(width_px: i32, width_mm: i32) -> f64 {
    if width_mm <= 0 {
        return 1.0;
    }
    let dpi = f64::from(width_px) / (f64::from(width_mm) / MILLIMETERS_PER_INCH);
    let steps = (dpi / COMFORTABLE_DPI / SCALE_STEP).round();
    (steps * SCALE_STEP).clamp(1.0, MAX_AUTOMATIC_SCALE)
}

/// Returns the scale that fits a screen with its picture size.
pub(crate) fn automatic_scale_of(output: &Output) -> f64 {
    let width_px = output.current_mode().map_or(0, |mode| mode.size.w);
    automatic_scale(width_px, output.physical_properties().size.w)
}

/// Returns whether a connector belongs to the screen of a laptop or tablet.
pub fn is_built_in(name: &str) -> bool {
    ["eDP", "LVDS", "DSI"].iter().any(|kind| name.starts_with(kind))
}

/// Returns the part of the desktop a screen shows, in logical pixels.
pub(crate) fn area_of(output: &Output) -> Area {
    let scale = output.current_scale().fractional_scale();
    let size = output
        .current_mode()
        .map(|mode| output.current_transform().transform_size(mode.size))
        .map(|size| size.to_f64().to_logical(scale).to_i32_round());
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

/// Returns the closest position to one that no screen may show any more.
fn nearest(areas: &[Area], position: Position) -> Position {
    closest(areas, position).map_or(position, |number| limited(areas[number], position))
}

/// Moves the pointer without letting it leave the screens.
fn pointer_step(areas: &[Area], from: Position, wanted: Position) -> Position {
    if areas.iter().any(|area| area.to_f64().contains(wanted)) {
        return wanted;
    }
    closest(areas, from).map_or(wanted, |current| limited(areas[current], wanted))
}

pub(crate) fn middle(area: Area) -> Position {
    let area = area.to_f64();
    area.loc + area.size.downscale(2.0).to_point()
}

/// Returns the scale at which a picture of the desktop fits a screen, and how far it is from the corner there.
fn fit(screen_px: Size<i32, Physical>, desktop: Size<i32, Logical>) -> (f64, Point<i32, Logical>) {
    let share = |have: i32, need: i32| f64::from(have) / f64::from(need.max(1));
    let scale = share(screen_px.w, desktop.w).min(share(screen_px.h, desktop.h));
    let room = screen_px.to_f64().to_logical(scale).to_i32_round::<i32>();
    let margin = ((room.w - desktop.w) / 2, (room.h - desktop.h) / 2);
    (scale, margin.into())
}

impl Compositor {
    /// Returns the names of all screens with a cable, also of those that are switched off.
    pub fn connected_screens(&self) -> &[String] {
        &self.connected_screens
    }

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

    /// Returns the screen next to the one a window is on.
    fn screen_beside(&self, managed: &ManagedWindow, direction: Direction) -> Option<Area> {
        area_beside(&self.areas(), self.screen_of(managed), direction)
    }

    pub fn has_screen_beside(&self, managed: &ManagedWindow, direction: Direction) -> bool {
        self.screen_beside(managed, direction).is_some()
    }

    /// Takes a window to the next screen, where it fills the same part or keeps its size.
    pub fn move_to_screen(&mut self, id: WindowId, direction: Direction) {
        let place = |managed: &ManagedWindow| Some((self.screen_of(managed), self.screen_beside(managed, direction)?));
        let Some((from, to)) = self.window(id).and_then(place) else {
            return;
        };
        let work_area = self.work_area(to);
        let workspace = self.workspaces.active();
        let moved = |frame: Area| {
            let frame = Rectangle::new(frame.loc - from.loc + to.loc, frame.size);
            Rectangle::new(kept_inside(frame, work_area), frame.size)
        };
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.anchor = None;
        managed.workspace = workspace;
        managed.restore = managed.restore.map(moved);
        if let Some(area) = placed_area(managed.placement, work_area, to) {
            managed.location = area.loc;
            apply_placement(managed, Some(area.size));
        } else {
            managed.location = moved(managed.frame()).loc;
            managed.tell_x11_place();
        }
        self.tidy_workspaces();
        self.tell_windows_their_screens();
        self.activate_window(id);
        self.tile_windows();
        self.refresh_pointer();
        self.queue_redraw();
    }

    pub(crate) fn screen_with_pointer(&self) -> Area {
        self.screen_at(self.pointer.current_location())
    }

    /// Returns whether a window belongs to the main screen, which has the workspaces.
    pub fn is_on_main_screen(&self, managed: &ManagedWindow) -> bool {
        self.other_outputs.is_empty() || self.output_of(managed) == self.output.as_ref()
    }

    /// Returns whether a window belongs to a screen, given as the area the shell sees.
    pub fn is_on_screen(&self, managed: &ManagedWindow, screen: Area) -> bool {
        self.seen_by_shell(self.screen_of(managed)) == screen
    }

    /// Returns the areas of all screens the way the shell sees them, starting with the main one.
    pub fn screens_for_shell(&self) -> Vec<Area> {
        self.outputs()
            .map(|output| self.seen_by_shell(area_of(output)))
            .collect()
    }

    /// Returns an area the way the shell sees it, where the main screen starts at zero.
    pub(crate) fn seen_by_shell(&self, area: Area) -> Area {
        Rectangle::new(area.loc - self.screen().loc, area.size)
    }

    /// Returns where the shell draws a window.
    pub fn place_of(&self, managed: &ManagedWindow) -> Area {
        self.seen_by_shell(managed.frame())
    }

    /// Returns the windows in view that reach into an area the shell draws, from back to front.
    pub fn windows_in(&self, area: Area) -> impl DoubleEndedIterator<Item = &ManagedWindow> {
        let area = Rectangle::new(area.loc + self.screen().loc, area.size);
        self.visible_windows()
            .filter(move |managed| managed.frame().overlaps(area))
    }

    /// Returns the closest position that a screen shows.
    pub(crate) fn on_screen(&self, position: Position) -> Position {
        pointer_step(&self.areas(), self.pointer.current_location(), position)
    }

    /// Changes the screens and takes the windows and the pointer along with the screen they are on.
    pub(crate) fn change_screens(&mut self, change: impl FnOnce(&mut Self)) {
        let homes: Vec<(WindowId, Option<Output>)> = self
            .windows
            .iter()
            .map(|managed| (managed.id, self.output_of(managed).cloned()))
            .collect();
        let pointer = self.pointer.current_location();
        let pointer_home = self.output_at(pointer).cloned();
        let old_places: Vec<_> = self.outputs().map(Output::current_location).collect();
        let old_outputs: Vec<Output> = self.outputs().cloned().collect();
        change(self);
        self.line_up_screens();
        let way_of = |state: &Self, home: Option<Output>| {
            let home = home.filter(|home| state.outputs().any(|output| output == home))?;
            let number = old_outputs.iter().position(|output| *output == home)?;
            Some(home.current_location() - old_places[number])
        };
        for (id, home) in homes {
            if let Some(way) = way_of(self, home)
                && let Some(managed) = self.window_mut(id)
            {
                managed.location += way;
            }
        }
        let pointer = pointer + way_of(self, pointer_home).unwrap_or_default().to_f64();
        for gone in old_outputs {
            if !self.outputs().any(|output| *output == gone) {
                self.windows
                    .iter()
                    .for_each(|managed| managed.window.output_leave(&gone));
            }
        }
        self.screen_changed();
        self.pointer_moved(nearest(&self.areas(), pointer), InputTime::now());
    }

    /// Puts the other screens on the sides of the main one the user chose.
    fn line_up_screens(&self) {
        let with_side = |output: &Output| (self.preferences.screen(&output.name()).side, area_of(output).size);
        let others: Vec<_> = self.other_outputs.iter().map(with_side).collect();
        for (output, corner) in self.outputs().zip(arrange(self.screen().size, &others)) {
            output.change_current_state(None, None, None, Some(corner));
        }
        self.fit_mirrors();
    }

    /// Lets the screens that show the same as the main one show all of it as large as possible.
    fn fit_mirrors(&self) {
        let main = self.screen();
        for output in &self.mirrors {
            let Some(mode) = output.current_mode() else {
                continue;
            };
            let size = output.current_transform().transform_size(mode.size);
            let (scale, margin) = fit(size, main.size);
            let corner = main.loc - margin;
            output.change_current_state(None, None, Some(OutputScale::Fractional(scale)), Some(corner));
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

    #[test]
    fn a_mirrored_desktop_fits_the_other_screen() {
        let laptop = Size::from((1536, 960));
        let (scale, margin) = fit((1920, 1080).into(), laptop);
        assert_eq!(scale, 1.125);
        assert_eq!(margin, Point::from((85, 0)), "the wider screen has bars on both sides");
        assert_eq!(fit((3072, 1920).into(), laptop), (2.0, Point::default()));
    }

    #[test]
    fn the_closest_screen_on_a_side_is_found() {
        let screen = |x: i32, y: i32| Rectangle::new((x, y).into(), (100, 50).into());
        let (left, main, right, below) = (screen(-100, 0), screen(0, 0), screen(100, 10), screen(0, 50));
        let areas = [main, screen(200, 0), right, left, below];
        assert_eq!(area_beside(&areas, main, Direction::Right), Some(right));
        assert_eq!(area_beside(&areas, main, Direction::Left), Some(left));
        assert_eq!(area_beside(&areas, main, Direction::Down), Some(below));
        assert_eq!(area_beside(&areas, main, Direction::Up), None);
    }

    #[test]
    fn dense_screens_are_scaled_up() {
        assert_eq!(automatic_scale(1920, 527), 1.0, "24 inch full HD");
        assert_eq!(automatic_scale(1920, 309), 1.25, "14 inch full HD");
        assert_eq!(automatic_scale(3840, 344), 2.25, "15 inch 4K");
        assert_eq!(automatic_scale(1920, 344), 1.25, "15 inch 4K that shows full HD");
        assert_eq!(automatic_scale(1920, 0), 1.0, "projector without a size");
    }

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
    fn the_pointer_comes_back_from_a_screen_that_is_gone() {
        let main = &two_screens()[..1];
        assert_eq!(nearest(main, (1300.0, 100.0).into()), (999.0, 100.0).into());
        assert_eq!(nearest(main, (5.0, 6.0).into()), (5.0, 6.0).into());
    }

    #[test]
    fn the_pointer_crosses_only_where_screens_touch() {
        let step = |from: (f64, f64), to: (f64, f64)| pointer_step(&two_screens(), from.into(), to.into());
        assert_eq!(step((990.0, 100.0), (1010.0, 100.0)), (1010.0, 100.0).into());
        assert_eq!(step((990.0, 700.0), (1010.0, 700.0)), (999.0, 700.0).into());
        assert_eq!(step((1500.0, 300.0), (1900.0, 900.0)), (1599.0, 399.0).into());
    }
}
