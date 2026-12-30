//! Moving and resizing windows with the pointer.

use smithay::utils::{Logical, Point, Rectangle, Size};

use super::window::WindowId;

/// Smallest size a window can be dragged to.
const MIN_WINDOW_SIZE_PX: i32 = 64;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Edges {
    pub left: bool,
    pub right: bool,
    pub top: bool,
    pub bottom: bool,
}

#[derive(Clone, Copy, Debug)]
pub enum DragKind {
    Move,
    Resize(Edges),
}

#[derive(Clone, Copy, Debug)]
pub struct Drag {
    pub window: WindowId,
    pub kind: DragKind,
    pub pointer_start: Point<f64, Logical>,
    /// Whether the window stood beside others when the drag began.
    pub was_tiled: bool,
    pub frame_start: Rectangle<i32, Logical>,
}

fn limited(length: i32, min: i32, max: i32) -> i32 {
    let max = if max == 0 { i32::MAX } else { max };
    length.min(max).max(min.max(MIN_WINDOW_SIZE_PX))
}

/// Returns the size of a frame after its edges followed the pointer.
pub fn resized(
    start: Size<i32, Logical>,
    edges: Edges,
    moved: Point<f64, Logical>,
    (min, max): (Size<i32, Logical>, Size<i32, Logical>),
) -> Size<i32, Logical> {
    let change = |distance: f64, is_start: bool, is_end: bool| match (is_start, is_end) {
        (true, _) => -distance.round() as i32,
        (_, true) => distance.round() as i32,
        (false, false) => 0,
    };
    let width = start.w + change(moved.x, edges.left, edges.right);
    let height = start.h + change(moved.y, edges.top, edges.bottom);
    (limited(width, min.w, max.w), limited(height, min.h, max.h)).into()
}

/// Returns where a frame starts when the edges that were not dragged stay in place.
pub fn anchored_location(
    start: Rectangle<i32, Logical>,
    edges: Edges,
    size: Size<i32, Logical>,
) -> Point<i32, Logical> {
    let x = if edges.left {
        start.loc.x + start.size.w - size.w
    } else {
        start.loc.x
    };
    let y = if edges.top {
        start.loc.y + start.size.h - size.h
    } else {
        start.loc.y
    };
    (x, y).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOP_LEFT: Edges = Edges {
        left: true,
        right: false,
        top: true,
        bottom: false,
    };

    fn no_limits() -> (Size<i32, Logical>, Size<i32, Logical>) {
        Default::default()
    }

    #[test]
    fn dragging_the_top_left_corner_out_makes_the_window_larger() {
        let size = resized((300, 200).into(), TOP_LEFT, (-10.0, -20.0).into(), no_limits());
        assert_eq!(size, (310, 220).into());
    }

    #[test]
    fn the_opposite_corner_stays_in_place() {
        let start = Rectangle::new((100, 100).into(), (300, 200).into());
        let location = anchored_location(start, TOP_LEFT, (310, 220).into());
        assert_eq!(location, (90, 80).into());
    }

    #[test]
    fn programs_can_limit_the_size() {
        let limits = ((200, 150).into(), (400, 0).into());
        let small = resized((300, 200).into(), TOP_LEFT, (500.0, 500.0).into(), limits);
        let large = resized((300, 200).into(), TOP_LEFT, (-500.0, -500.0).into(), limits);
        assert_eq!(small, (200, 150).into());
        assert_eq!(large, (400, 700).into());
    }
}
