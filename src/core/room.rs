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

/// Moves a frame away from the sides and the bottom of an area, and makes it smaller when that is not enough.
fn moved_into(frame: Area, room: Area, min_size: Option<Size<i32, Logical>>) -> Area {
    let is_beside = frame.loc.x < room.loc.x || frame.loc.x + frame.size.w > room.loc.x + room.size.w;
    let is_below = frame.loc.y + frame.size.h > room.loc.y + room.size.h;
    let fitted = |length: i32, room: i32, min: Option<i32>| min.map_or(length, |min| length.min(room).max(min));
    let mut size = frame.size;
    if is_beside {
        size.w = fitted(size.w, room.size.w, min_size.map(|min| min.w));
    }
    if is_below {
        size.h = fitted(size.h, room.size.h, min_size.map(|min| min.h));
    }
    let inside = kept_inside(Rectangle::new(frame.loc, size), room);
    let place = (
        if is_beside { inside.x } else { frame.loc.x },
        if is_below { inside.y } else { frame.loc.y },
    );
    Rectangle::new(place.into(), size)
}

/// On which screens windows have less space than before.
#[derive(Clone, Copy, Debug)]
pub(super) struct LessRoom {
    pub on_main: bool,
    pub elsewhere: bool,
}

impl Compositor {
    /// Fits the windows after the free space on the screens changed.
    pub(super) fn room_changed(&mut self, less_room: LessRoom) {
        let main = self.screen();
        let screens: Vec<Area> = self.windows.iter().map(|managed| self.screen_of(managed)).collect();
        let rooms: Vec<Area> = screens.iter().map(|screen| self.work_area(*screen)).collect();
        for (managed, (screen, room)) in self.windows.iter_mut().zip(screens.into_iter().zip(rooms)) {
            let has_less_room = if screen == main {
                less_room.on_main
            } else {
                less_room.elsewhere
            };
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
            let min_size = managed.can_resize().then(|| managed.size_limits().0);
            let place = if has_less_room {
                moved_into(wanted, room, min_size)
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
    fn windows_leave_the_place_of_a_bar_at_the_side() {
        let room = Rectangle::new((150, 32).into(), (850, 568).into());
        let wide = Rectangle::new((0, 50).into(), (1000, 200).into());
        assert_eq!(moved_into(area(50, 200), room, None).loc, (150, 50).into());
        let fitted = moved_into(wide, room, Some(Size::default()));
        assert_eq!((fitted.loc.x, fitted.size.w), (150, 850));
    }

    #[test]
    fn windows_move_up_only_as_far_as_needed() {
        assert_eq!(moved_into(area(50, 200), room(), Some((0, 0).into())), area(50, 200));
        assert_eq!(moved_into(area(500, 200), room(), Some((0, 0).into())), area(400, 200));
    }

    #[test]
    fn tall_windows_shrink_when_they_can() {
        assert_eq!(moved_into(area(100, 800), room(), Some((0, 200).into())), area(32, 568));
        assert_eq!(moved_into(area(100, 800), room(), Some((0, 700).into())), area(32, 700));
        assert_eq!(moved_into(area(100, 800), room(), None), area(32, 800));
    }
}
