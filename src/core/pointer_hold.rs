//! Programs that keep the pointer in place, as games do to look around.

use smithay::{
    backend::input::InputTime,
    input::pointer::{PointerHandle, RelativeMotionEvent},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
    wayland::{
        compositor::RegionAttributes,
        pointer_constraints::{
            ConstraintRemove, PointerConstraint, PointerConstraintsHandler, with_pointer_constraint,
        },
    },
};

use super::{state::Compositor, windows::Hit};

type Position = Point<f64, Logical>;

/// How far the user moved the mouse.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Push {
    pub delta: Position,
    /// The distance before the desktop made fast movements longer.
    pub delta_raw: Position,
    pub time: InputTime,
}

/// What the program under the pointer allows it to do.
enum Hold {
    Free,
    Locked,
    /// The pointer stays on the surface, or in a part of it.
    Confined(Option<RegionAttributes>),
}

/// Goes as far as possible without leaving the allowed places, along each axis on its own.
fn confined(from: Position, to: Position, is_allowed: impl Fn(Position) -> bool) -> Position {
    [to, (to.x, from.y).into(), (from.x, to.y).into()]
        .into_iter()
        .find(|position| is_allowed(*position))
        .unwrap_or(from)
}

impl Compositor {
    /// Returns the surface of the window in use at a position, and where that surface starts.
    fn used_surface_at(&self, position: Position) -> Option<(WlSurface, Position)> {
        match self.hit_at(position)? {
            Hit::Surface(id, surface, origin) if self.focused == Some(id) => Some((surface, origin)),
            _ => None,
        }
    }

    fn pointed_surface(&self) -> Option<WlSurface> {
        self.pointer.current_focus().map(|focus| focus.surface)
    }

    fn hold_on(&self, surface: &WlSurface, inside: Position) -> Hold {
        with_pointer_constraint(surface, &self.pointer, |constraint| {
            let Some(constraint) = constraint.filter(|constraint| constraint.is_active()) else {
                return Hold::Free;
            };
            let applies = |region: &RegionAttributes| region.contains(inside.to_i32_round());
            match &*constraint {
                // The region of a lock only decides where it can begin.
                PointerConstraint::Locked(_) => Hold::Locked,
                PointerConstraint::Confined(confined) if confined.region().is_none_or(applies) => {
                    Hold::Confined(confined.region().cloned())
                }
                PointerConstraint::Confined(_) => Hold::Free,
            }
        })
    }

    /// Returns whether a program keeps the pointer in place on its surface.
    pub(crate) fn is_pointer_locked(&self, surface: &WlSurface) -> bool {
        with_pointer_constraint(surface, &self.pointer, |constraint| {
            constraint.is_some_and(|constraint| {
                constraint.is_active() && matches!(&*constraint, PointerConstraint::Locked(_))
            })
        })
    }

    /// Moves the pointer to where the mouse was pushed, as far as the program under it allows.
    pub(crate) fn pointer_pushed(&mut self, push: Push, wanted: Position) {
        let position = self.pointer.current_location();
        // A program only holds the pointer while the pointer is on it and not on a menu of the desktop.
        let focus = self
            .used_surface_at(position)
            .filter(|(surface, _)| self.drag.is_none() && self.pointed_surface().as_ref() == Some(surface));
        let pointer = self.pointer.clone();
        let moved = RelativeMotionEvent {
            delta: push.delta,
            delta_unaccel: push.delta_raw,
            time: push.time,
        };
        let target = focus
            .clone()
            .map(|(surface, origin)| (self.pointer_focus(surface), origin));
        pointer.relative_motion(self, target, &moved);
        let Some((surface, origin)) = focus else {
            self.pointer_moved(wanted, push.time);
            return;
        };
        match self.hold_on(&surface, position - origin) {
            Hold::Free => self.pointer_moved(wanted, push.time),
            Hold::Locked => pointer.frame(self),
            Hold::Confined(region) => {
                let reached = confined(position, wanted, |place| {
                    let is_inside = |region: &RegionAttributes| region.contains((place - origin).to_i32_round());
                    region.as_ref().is_none_or(is_inside)
                        && self.used_surface_at(place).is_some_and(|(other, _)| other == surface)
                });
                self.pointer_moved(reached, push.time);
            }
        }
    }

    /// Lets the window in use hold the pointer once the pointer is where the program wants it.
    pub(crate) fn update_pointer_hold(&mut self) {
        let Some(surface) = self.pointed_surface() else {
            return;
        };
        let position = self.pointer.current_location();
        let used = self.used_surface_at(position).filter(|(used, _)| *used == surface);
        with_pointer_constraint(&surface, &self.pointer, |constraint| {
            let Some(constraint) = constraint else {
                return;
            };
            match used {
                Some((_, origin)) => {
                    let inside = (position - origin).to_i32_round();
                    if constraint.region().is_none_or(|region| region.contains(inside)) {
                        constraint.activate();
                    }
                }
                // Another window is in use now, although the pointer is still on this one.
                None => constraint.deactivate(),
            }
        });
    }
}

impl PointerConstraintsHandler for Compositor {
    fn new_constraint(&mut self, _surface: &WlSurface, _pointer: &PointerHandle<Self>) {
        self.update_pointer_hold();
    }

    /// Puts the pointer where the program showed its own one.
    fn remove_constraint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>, removed: ConstraintRemove) {
        let hint = self.input.pointer_hint.take().filter(|(hinted, _)| hinted == surface);
        if let (ConstraintRemove::Destroyed(PointerConstraint::Locked(_)), Some((_, inside))) = (removed, hint)
            && let Some((_, origin)) = self
                .used_surface_at(pointer.current_location())
                .filter(|(used, _)| used == surface)
        {
            pointer.set_location(self.on_screen(origin + inside));
        }
    }

    fn cursor_position_hint(&mut self, surface: &WlSurface, pointer: &PointerHandle<Self>, location: Position) {
        let is_active = with_pointer_constraint(surface, pointer, |constraint| {
            constraint.is_some_and(|constraint| constraint.is_active())
        });
        if is_active {
            self.input.pointer_hint = Some((surface.clone(), location));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_confined_pointer_slides_along_the_edge() {
        const WIDTH: f64 = 100.0;
        let is_allowed = |place: Position| place.x < WIDTH && place.y < WIDTH;
        let from = Position::from((90.0, 50.0));
        assert_eq!(confined(from, (95.0, 60.0).into(), is_allowed), (95.0, 60.0).into());
        assert_eq!(confined(from, (120.0, 60.0).into(), is_allowed), (90.0, 60.0).into());
        assert_eq!(confined(from, (95.0, 120.0).into(), is_allowed), (95.0, 50.0).into());
        assert_eq!(confined(from, (120.0, 120.0).into(), is_allowed), from);
    }
}
