//! The title bar and borders of windows that do not draw their own.

use rtk::{Point, Rect, Size};
use smithay::input::pointer::CursorIcon;

use super::{drag::Edges, window::WindowId};

pub const TITLE_BAR_HEIGHT: i32 = 40;
/// Width of the invisible border around a window that resizes it.
const BORDER_WIDTH: f32 = 8.0;
/// Length of the border next to a corner that resizes in two directions.
const CORNER_LENGTH: f32 = 20.0;
const BUTTON_SIZE: f32 = 24.0;
const BUTTON_SPACING: f32 = 13.0;
const BUTTON_MARGIN: f32 = 8.0;

/// What the pointer can be over on a frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FramePart {
    Title,
    Minimize,
    Maximize,
    Close,
    Border(Edges),
}

/// What a shell needs to draw a title bar.
#[derive(Clone, Debug, PartialEq)]
pub struct TitleBar {
    pub window: WindowId,
    pub title: String,
    pub width: f32,
    pub is_active: bool,
    /// Whether the window fills an area, so its corners are not round.
    pub fills_area: bool,
    pub can_resize: bool,
    pub hovered: Option<FramePart>,
}

/// Returns the buttons of a title bar from right to left.
pub fn title_buttons(width: f32, can_resize: bool) -> Vec<(FramePart, Rect)> {
    let parts: &[FramePart] = if can_resize {
        &[FramePart::Close, FramePart::Maximize, FramePart::Minimize]
    } else {
        &[FramePart::Close, FramePart::Minimize]
    };
    let y = (TITLE_BAR_HEIGHT as f32 - BUTTON_SIZE) / 2.0;
    let first = width - BUTTON_MARGIN - BUTTON_SIZE;
    parts
        .iter()
        .enumerate()
        .map(|(index, part)| {
            let x = first - index as f32 * (BUTTON_SIZE + BUTTON_SPACING);
            (*part, Rect::new(x, y, BUTTON_SIZE, BUTTON_SIZE))
        })
        .collect()
}

/// Returns the part of a frame at a position measured from its top left corner.
pub(crate) fn part_at(frame: Size, position: Point, can_resize: bool) -> Option<FramePart> {
    let Point { x, y } = position;
    let is_inside = x >= 0.0 && y >= 0.0 && x < frame.width && y < frame.height;
    if is_inside {
        if y >= TITLE_BAR_HEIGHT as f32 {
            return None;
        }
        let button = title_buttons(frame.width, can_resize)
            .into_iter()
            .find(|(_, rect)| rect.contains(position));
        return Some(button.map_or(FramePart::Title, |(part, _)| part));
    }
    let is_near =
        x >= -BORDER_WIDTH && y >= -BORDER_WIDTH && x < frame.width + BORDER_WIDTH && y < frame.height + BORDER_WIDTH;
    if !can_resize || !is_near {
        return None;
    }
    let is_beside = x < 0.0 || x >= frame.width;
    let is_above_or_below = y < 0.0 || y >= frame.height;
    let near = |distance: f32, is_on_other_side: bool| distance < 0.0 || (is_on_other_side && distance < CORNER_LENGTH);
    Some(FramePart::Border(Edges {
        left: near(x, is_above_or_below),
        right: near(frame.width - x, is_above_or_below) || x >= frame.width,
        top: near(y, is_beside),
        bottom: near(frame.height - y, is_beside) || y >= frame.height,
    }))
}

impl FramePart {
    pub(crate) fn cursor(self) -> CursorIcon {
        let FramePart::Border(edges) = self else {
            return CursorIcon::Default;
        };
        match (edges.left, edges.right, edges.top, edges.bottom) {
            (true, _, true, _) => CursorIcon::NwResize,
            (_, true, true, _) => CursorIcon::NeResize,
            (true, _, _, true) => CursorIcon::SwResize,
            (_, true, _, true) => CursorIcon::SeResize,
            (true, ..) => CursorIcon::WResize,
            (_, true, ..) => CursorIcon::EResize,
            (_, _, true, _) => CursorIcon::NResize,
            _ => CursorIcon::SResize,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRAME: Size = Size::new(400.0, 300.0);

    fn at(x: f32, y: f32) -> Option<FramePart> {
        part_at(FRAME, Point::new(x, y), true)
    }

    #[test]
    fn the_title_bar_has_buttons() {
        assert_eq!(at(100.0, 10.0), Some(FramePart::Title));
        assert_eq!(at(380.0, 20.0), Some(FramePart::Close));
        assert_eq!(at(100.0, 200.0), None, "the program owns the rest");
    }

    #[test]
    fn borders_resize_from_outside() {
        let right = Edges {
            right: true,
            ..Edges::default()
        };
        let bottom_right = Edges { bottom: true, ..right };
        assert_eq!(at(403.0, 150.0), Some(FramePart::Border(right)));
        assert_eq!(at(403.0, 295.0), Some(FramePart::Border(bottom_right)));
        assert_eq!(at(395.0, 303.0), Some(FramePart::Border(bottom_right)));
        assert_eq!(at(420.0, 150.0), None);
    }

    #[test]
    fn windows_of_fixed_size_have_no_borders() {
        assert_eq!(part_at(FRAME, Point::new(403.0, 150.0), false), None);
        let parts = title_buttons(FRAME.width, false);
        assert!(parts.iter().all(|(part, _)| *part != FramePart::Maximize));
    }
}
