//! How the user wants the screens to be used and how they lie next to each other.

use smithay::{
    output::Mode,
    utils::{Logical, Point, Rectangle, Size, Transform},
};

type Area = Rectangle<i32, Logical>;

/// Where a screen lies as seen from the main one.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenSide {
    Left,
    #[default]
    Right,
    Above,
    Below,
}

/// How a screen stands on the desk.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenTurn {
    #[default]
    None,
    /// The top of the screen points to the left.
    Left,
    /// The top of the screen points to the right.
    Right,
    UpsideDown,
}

impl ScreenTurn {
    pub(crate) fn transform(self) -> Transform {
        match self {
            ScreenTurn::None => Transform::Normal,
            ScreenTurn::Left => Transform::_270,
            ScreenTurn::Right => Transform::_90,
            ScreenTurn::UpsideDown => Transform::_180,
        }
    }
}

/// A picture size with the number of pictures in 1000 seconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ScreenMode {
    pub width_px: i32,
    pub height_px: i32,
    pub refresh_mhz: i32,
}

impl From<Mode> for ScreenMode {
    fn from(mode: Mode) -> Self {
        Self {
            width_px: mode.size.w,
            height_px: mode.size.h,
            refresh_mhz: mode.refresh,
        }
    }
}

/// What the user chose for one screen.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ScreenPreference {
    /// The name of the connector, such as `HDMI-A-1`.
    pub name: String,
    pub is_main: bool,
    pub is_off: bool,
    pub side: ScreenSide,
    pub turn: ScreenTurn,
    /// Nothing for what the screen prefers.
    pub mode: Option<ScreenMode>,
    /// How large everything is drawn, or nothing for what the desktop chooses.
    pub scale: Option<f64>,
    /// Whether the screen keeps its pace even for a game that draws at another one.
    pub has_fixed_refresh: bool,
}

/// Returns the largest or smallest of some edges.
fn outermost(edges: impl Iterator<Item = i32>, is_largest: bool) -> i32 {
    let edge = if is_largest { edges.max() } else { edges.min() };
    edge.unwrap_or_default()
}

/// Puts screens around the main one so that they touch, and returns the corners starting with the main one.
pub(crate) fn arrange(
    main: Size<i32, Logical>,
    others: &[(ScreenSide, Size<i32, Logical>)],
) -> Vec<Point<i32, Logical>> {
    let mut placed = vec![Area::from_size(main)];
    for (side, size) in others {
        let (row, column) = (0..size.h, 0..size.w);
        let in_row = placed
            .iter()
            .filter(|area| area.loc.y < row.end && area.loc.y + area.size.h > row.start);
        let in_column = placed
            .iter()
            .filter(|area| area.loc.x < column.end && area.loc.x + area.size.w > column.start);
        let corner = match side {
            ScreenSide::Left => (outermost(in_row.map(|area| area.loc.x), false) - size.w, 0),
            ScreenSide::Right => (outermost(in_row.map(|area| area.loc.x + area.size.w), true), 0),
            ScreenSide::Above => (0, outermost(in_column.map(|area| area.loc.y), false) - size.h),
            ScreenSide::Below => (0, outermost(in_column.map(|area| area.loc.y + area.size.h), true)),
        };
        placed.push(Area::new(corner.into(), *size));
    }
    // X11 programs cannot be clicked at negative positions.
    let left = outermost(placed.iter().map(|area| area.loc.x), false);
    let top = outermost(placed.iter().map(|area| area.loc.y), false);
    let start = Point::from((left, top));
    placed.iter().map(|area| area.loc - start).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAIN: (i32, i32) = (1600, 1000);

    fn places(others: &[(ScreenSide, (i32, i32))]) -> Vec<Area> {
        let others: Vec<_> = others.iter().map(|(side, size)| (*side, (*size).into())).collect();
        let corners = arrange(MAIN.into(), &others);
        let sizes = std::iter::once(MAIN.into()).chain(others.iter().map(|(_, size)| *size));
        corners
            .into_iter()
            .zip(sizes)
            .map(|(loc, size)| Area::new(loc, size))
            .collect()
    }

    #[test]
    fn the_picture_turns_against_the_screen() {
        // The upper left corner of the picture of a screen that was turned left is at its upper right.
        let corner = |turn: ScreenTurn| {
            let picture = turn.transform().transform_size(Size::<i32, Logical>::from(MAIN));
            let pixel = Rectangle::new((0, 0).into(), (1, 1).into());
            turn.transform().invert().transform_rect_in(pixel, &picture).loc
        };
        assert_eq!(corner(ScreenTurn::Left), (MAIN.0 - 1, 0).into());
        assert_eq!(corner(ScreenTurn::Right), (0, MAIN.1 - 1).into());
    }

    #[test]
    fn a_screen_on_the_left_moves_the_main_one_to_the_right() {
        let places = places(&[(ScreenSide::Left, (800, 600))]);
        assert_eq!(places[0].loc, (800, 0).into());
        assert_eq!(places[1].loc, (0, 0).into());
    }

    #[test]
    fn screens_on_the_same_side_line_up() {
        let places = places(&[(ScreenSide::Right, (800, 600)), (ScreenSide::Right, (640, 480))]);
        assert_eq!(places[1].loc, (1600, 0).into());
        assert_eq!(places[2].loc, (2400, 0).into());
    }

    #[test]
    fn screens_never_cover_each_other_or_start_before_zero() {
        use ScreenSide::{Above, Below, Left, Right};
        let sizes = [(800, 600), (1200, 1920), (3000, 500)];
        for first in [Left, Right, Above, Below] {
            for second in [Left, Right, Above, Below] {
                for third in [Left, Right, Above, Below] {
                    let sides = [first, second, third];
                    let others: Vec<_> = sides.into_iter().zip(sizes).collect();
                    let places = places(&others);
                    for (index, place) in places.iter().enumerate() {
                        assert!(place.loc.x >= 0 && place.loc.y >= 0, "{sides:?}");
                        let is_covered = places[..index].iter().any(|other| other.overlaps(*place));
                        assert!(!is_covered, "{sides:?} cover each other");
                    }
                }
            }
        }
    }
}
