//! Decides where windows go.

use smithay::utils::{Logical, Point, Rectangle, Size};

use super::window::{Placement, Side};

/// Distance between windows that would otherwise open on top of each other.
const CASCADE_STEP_PX: i32 = 36;
/// Share of the work area above which a new window opens maximized.
const AUTO_MAXIMIZE_SHARE: f64 = 0.8;
/// Largest share of each side of the work area that such a window takes once it is restored.
const RESTORED_SHARE: f64 = 0.75;
/// Distance from the edge of the screen at which a dragged window snaps.
const SNAP_DISTANCE_PX: f64 = 4.0;

type Area = Rectangle<i32, Logical>;

/// Space at the edges of the screen that windows leave free.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Insets {
    pub top: i32,
    pub bottom: i32,
    pub left: i32,
    pub right: i32,
}

impl Insets {
    pub fn within(self, screen: Area) -> Area {
        let width = (screen.size.w - self.left - self.right).max(1);
        let height = (screen.size.h - self.top - self.bottom).max(1);
        Rectangle::new(
            (screen.loc.x + self.left, screen.loc.y + self.top).into(),
            (width, height).into(),
        )
    }

    /// Returns whether windows have less room than with other insets.
    pub(crate) fn is_tighter_than(self, other: Self) -> bool {
        self.bottom > other.bottom || self.left > other.left || self.right > other.right
    }
}

/// Returns the area a placement fills, or None when the window picks its own.
pub fn placed_area(placement: Placement, work_area: Area, screen: Area) -> Option<Area> {
    let half = work_area.size.w / 2;
    match placement {
        Placement::Floating => None,
        Placement::Maximized => Some(work_area),
        Placement::Fullscreen => Some(screen),
        Placement::Tiled(Side::Left) => Some(Rectangle::new(work_area.loc, (half, work_area.size.h).into())),
        Placement::Tiled(Side::Right) => Some(Rectangle::new(
            (work_area.loc.x + half, work_area.loc.y).into(),
            (work_area.size.w - half, work_area.size.h).into(),
        )),
        Placement::Stacked(side, row) => {
            let column = placed_area(Placement::Tiled(side), work_area, screen)?;
            // The rounding goes to the next window, so no row of the screen stays empty.
            let edge = |place: usize| work_area.size.h * place as i32 / row.count.max(1) as i32;
            let (top, bottom) = (edge(row.place), edge(row.place + 1));
            let corner = (column.loc.x, column.loc.y + top);
            Some(Rectangle::new(corner.into(), (column.size.w, bottom - top).into()))
        }
    }
}

/// Centers a new window and steps aside for windows that already start there.
pub fn first_position(size: Size<i32, Logical>, work_area: Area, taken: &[Point<i32, Logical>]) -> Point<i32, Logical> {
    let centered = |start: i32, room: i32, length: i32| start + ((room - length) / 2).max(0);
    let mut position: Point<i32, Logical> = (
        centered(work_area.loc.x, work_area.size.w, size.w),
        centered(work_area.loc.y, work_area.size.h, size.h),
    )
        .into();
    while taken.contains(&position) {
        let next = position + Point::from((CASCADE_STEP_PX, CASCADE_STEP_PX));
        let fits = next.x + size.w <= work_area.loc.x + work_area.size.w
            && next.y + size.h <= work_area.loc.y + work_area.size.h;
        if !fits {
            break;
        }
        position = next;
    }
    position
}

pub fn opens_maximized(size: Size<i32, Logical>, work_area: Area) -> bool {
    let area = |size: Size<i32, Logical>| f64::from(size.w) * f64::from(size.h);
    area(size) >= area(work_area.size) * AUTO_MAXIMIZE_SHARE
}

/// Returns where a dialog goes so that it is in the middle of its parent and on the screen.
pub fn centered_over(parent: Area, size: Size<i32, Logical>, work_area: Area) -> Point<i32, Logical> {
    let centered = |start: i32, room: i32, length: i32| start + (room - length) / 2;
    let x = centered(parent.loc.x, parent.size.w, size.w);
    let y = centered(parent.loc.y, parent.size.h, size.h);
    kept_inside(Rectangle::new((x, y).into(), size), work_area)
}

/// Returns the closest position where a window is on the screen, or at least its title bar when it is too large.
pub fn kept_inside(frame: Area, work_area: Area) -> Point<i32, Logical> {
    let limited = |value: i32, start: i32, room: i32, length: i32| value.min(start + room - length).max(start);
    Point::from((
        limited(frame.loc.x, work_area.loc.x, work_area.size.w, frame.size.w),
        limited(frame.loc.y, work_area.loc.y, work_area.size.h, frame.size.h),
    ))
}

/// Returns the frame a window goes back to when it was too large to open at its own size.
pub fn comfortable_frame(size: Size<i32, Logical>, work_area: Area) -> Area {
    let limited = |length: i32, room: i32| length.min((f64::from(room) * RESTORED_SHARE).round() as i32);
    let size = Size::from((limited(size.w, work_area.size.w), limited(size.h, work_area.size.h)));
    Rectangle::new(first_position(size, work_area, &[]), size)
}

/// Returns the placement a window takes when it is dropped at a position.
pub fn snap_target(pointer: Point<f64, Logical>, work_area: Area) -> Option<Placement> {
    let area = work_area.to_f64();
    if pointer.y <= area.loc.y {
        Some(Placement::Maximized)
    } else if pointer.x <= area.loc.x + SNAP_DISTANCE_PX {
        Some(Placement::Tiled(Side::Left))
    } else if pointer.x >= area.loc.x + area.size.w - SNAP_DISTANCE_PX {
        Some(Placement::Tiled(Side::Right))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen() -> Area {
        Rectangle::from_size((1000, 800).into())
    }

    fn work_area() -> Area {
        Insets {
            top: 32,
            ..Insets::default()
        }
        .within(screen())
    }

    #[test]
    fn the_work_area_starts_below_the_panel() {
        assert_eq!(work_area(), Rectangle::new((0, 32).into(), (1000, 768).into()));
    }

    #[test]
    fn a_bar_at_the_side_moves_and_narrows_the_work_area() {
        let insets = Insets {
            left: 60,
            ..Insets::default()
        };
        assert_eq!(
            insets.within(screen()),
            Rectangle::new((60, 0).into(), (940, 800).into())
        );
        assert!(insets.is_tighter_than(Insets::default()));
        assert!(!Insets::default().is_tighter_than(insets));
    }

    #[test]
    fn tiled_halves_cover_an_odd_width() {
        let odd = Rectangle::new((0, 0).into(), (1001, 700).into());
        let left = placed_area(Placement::Tiled(Side::Left), odd, odd).expect("a half has an area");
        let right = placed_area(Placement::Tiled(Side::Right), odd, odd).expect("a half has an area");
        assert_eq!(left.size.w + right.size.w, 1001);
        assert_eq!(left.loc.x + left.size.w, right.loc.x);
    }

    #[test]
    fn a_second_window_opens_beside_the_first() {
        let size = Size::from((400, 300));
        let first = first_position(size, work_area(), &[]);
        let second = first_position(size, work_area(), &[first]);
        assert_eq!(first, (300, 266).into());
        assert_eq!(second, (336, 302).into());
    }

    #[test]
    fn a_window_larger_than_the_screen_keeps_its_title_bar_visible() {
        assert_eq!(first_position((2000, 2000).into(), work_area(), &[]), (0, 32).into());
    }

    #[test]
    fn only_large_windows_open_maximized() {
        assert!(opens_maximized((980, 700).into(), work_area()));
        assert!(!opens_maximized((600, 400).into(), work_area()));
    }

    #[test]
    fn dialogs_open_over_their_parent_but_stay_on_the_screen() {
        let size = Size::from((200, 100));
        let in_the_middle = Rectangle::new((300, 300).into(), (400, 300).into());
        assert_eq!(centered_over(in_the_middle, size, work_area()), (400, 400).into());
        let off_the_left = Rectangle::new((-500, 300).into(), (400, 300).into());
        assert_eq!(centered_over(off_the_left, size, work_area()).x, 0);
    }

    #[test]
    fn a_window_that_was_too_large_is_restored_on_the_screen() {
        let frame = comfortable_frame((4000, 300).into(), work_area());
        assert_eq!(frame, Rectangle::new((125, 266).into(), (750, 300).into()));
    }

    #[test]
    fn windows_come_back_when_the_screen_shrinks() {
        let lost = Rectangle::new((900, 700).into(), (300, 200).into());
        let position = kept_inside(lost, work_area());
        assert!(work_area().contains_rect(Rectangle::new(position, lost.size)));
        let visible = Rectangle::new((100, 100).into(), (300, 200).into());
        assert_eq!(kept_inside(visible, work_area()), visible.loc);
    }

    #[test]
    fn windows_snap_at_three_edges() {
        assert_eq!(
            snap_target((500.0, 10.0).into(), work_area()),
            Some(Placement::Maximized)
        );
        assert_eq!(
            snap_target((1.0, 400.0).into(), work_area()),
            Some(Placement::Tiled(Side::Left))
        );
        assert_eq!(
            snap_target((999.0, 400.0).into(), work_area()),
            Some(Placement::Tiled(Side::Right))
        );
        assert_eq!(snap_target((500.0, 799.0).into(), work_area()), None);
    }
}
