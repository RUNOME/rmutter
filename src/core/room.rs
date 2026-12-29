//! Moves windows out of the way while the desktop needs more of the screen, such as for a keyboard.

use smithay::utils::{Logical, Rectangle, Size};

use super::{
    placement::{kept_inside, placed_area},
    state::Compositor,
    windows::apply_placement,
};

type Area = Rectangle<i32, Logical>;

/// Where a floating window was and where it was put instead.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pushed {
    from: Area,
    to: Area,
}

fn bottom(area: Area) -> i32 {
    area.loc.y + area.size.h
}

/// Moves a frame up until it ends above the bottom of an area, and makes it smaller when that is not enough.
fn above_bottom(frame: Area, room: Area, min_height: Option<i32>) -> Area {
    if bottom(frame) <= bottom(room) {
        return frame;
    }
    let height = min_height.map_or(frame.size.h, |min| frame.size.h.min(room.size.h).max(min));
    let size = Size::from((frame.size.w, height));
    let place = kept_inside(Rectangle::new(frame.loc, size), room);
    Rectangle::new((frame.loc.x, place.y).into(), size)
}

impl Compositor {
    /// Fits the windows of the main screen after the free space on it changed.
    pub(super) fn room_changed(&mut self, has_less_room: bool) {
        let screen = self.screen();
        let room = self.work_area(screen);
        let is_here: Vec<bool> = self
            .windows
            .iter()
            .map(|managed| self.screen_of(managed) == screen)
            .collect();
        for (managed, _) in self.windows.iter_mut().zip(is_here).filter(|(_, is_here)| *is_here) {
            if let Some(area) = placed_area(managed.placement, room, screen) {
                managed.location = area.loc;
                apply_placement(managed, Some(area.size));
                continue;
            }
            if !managed.is_mapped {
                continue;
            }
            let frame = managed.frame();
            // A window that the user moved in the meantime stays where it is.
            let pushed = managed.pushed.take().filter(|pushed| pushed.to.loc == frame.loc);
            let wanted = pushed.map_or(frame, |pushed| pushed.from);
            let min_height = managed.can_resize().then(|| managed.size_limits().0.h);
            let place = if has_less_room {
                above_bottom(wanted, room, min_height)
            } else {
                wanted
            };
            if place != wanted {
                managed.pushed = Some(Pushed {
                    from: wanted,
                    to: place,
                });
            }
            managed.location = place.loc;
            if place.size != frame.size {
                apply_placement(managed, Some(place.size));
            }
        }
        self.tell_windows_their_screens();
        self.refresh_pointer();
        self.queue_redraw();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area(y: i32, height: i32) -> Area {
        Rectangle::new((100, y).into(), (300, height).into())
    }

    fn room() -> Area {
        Rectangle::new((0, 32).into(), (1000, 568).into())
    }

    #[test]
    fn windows_move_up_only_as_far_as_needed() {
        assert_eq!(above_bottom(area(50, 200), room(), Some(0)), area(50, 200));
        assert_eq!(above_bottom(area(500, 200), room(), Some(0)), area(400, 200));
    }

    #[test]
    fn tall_windows_shrink_when_they_can() {
        assert_eq!(above_bottom(area(100, 800), room(), Some(200)), area(32, 568));
        assert_eq!(above_bottom(area(100, 800), room(), Some(700)), area(32, 700));
        assert_eq!(above_bottom(area(100, 800), room(), None), area(32, 800));
    }
}
