//! Puts the windows of a workspace side by side on their own.

use smithay::{
    utils::{Logical, Rectangle, Size},
    xwayland::xwm::WmWindowType,
};

use super::{
    drag::DragKind,
    placement::placed_area,
    state::Compositor,
    window::{ManagedWindow, Placement, Row, Side, WindowId},
};

/// More windows than this would be too small to use, so the others float.
const MOST_TILES: usize = 6;

/// What a window remembers while it stands beside others.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Tile {
    /// Windows with a lower rank come first.
    rank: u64,
    /// The placement to go back to once the window is alone, which is set only beside others.
    before: Option<Placement>,
    /// Whether the user took the window out to place it freely.
    is_loose: bool,
}

impl Tile {
    pub(crate) fn new(rank: u64) -> Self {
        Self {
            rank,
            ..Self::default()
        }
    }

    pub(super) fn is_beside_others(&self) -> bool {
        self.before.is_some()
    }

    /// Lets the window stand beside others again after the user took it out.
    pub(super) fn put_back(&mut self) {
        self.is_loose = false;
    }
}

/// Returns the side of a window by its place, which it keeps while more windows open.
fn side_at(place: usize) -> Side {
    const SIDES: [Side; MOST_TILES] = [
        Side::Left,
        Side::Right,
        Side::Right,
        Side::Left,
        Side::Right,
        Side::Left,
    ];
    SIDES[place % SIDES.len()]
}

/// Returns the placement of one of several windows, which share two columns.
fn tile_placement(place: usize, count: usize) -> Placement {
    let side = side_at(place);
    let on_side = |places: std::ops::Range<usize>| places.filter(|other| side_at(*other) == side).count();
    let row = Row {
        place: on_side(0..place),
        count: on_side(0..count),
    };
    if row.count == 1 {
        Placement::Tiled(side)
    } else {
        Placement::Stacked(side, row)
    }
}

fn side_of(placement: Placement) -> Option<Side> {
    match placement {
        Placement::Tiled(side) | Placement::Stacked(side, _) => Some(side),
        _ => None,
    }
}

/// Returns whether a program can draw its window in a size, where zero stands for no limit.
fn allows(limits: (Size<i32, Logical>, Size<i32, Logical>), size: Size<i32, Logical>) -> bool {
    let (min, max) = limits;
    let is_within = |length: i32, min: i32, max: i32| length >= min && (max == 0 || length <= max);
    is_within(size.w, min.w, max.w) && is_within(size.h, min.h, max.h)
}

/// The windows of one workspace on one screen, in the order of their places.
struct Group {
    screen: Rectangle<i32, Logical>,
    workspace: usize,
    windows: Vec<WindowId>,
}

impl Compositor {
    /// Returns whether a window is one that people work in, unlike a question or a small tool.
    fn may_tile(&self, managed: &ManagedWindow) -> bool {
        let surface = managed.window.x11_surface();
        let kind = surface.and_then(|surface| surface.window_type());
        managed.is_mapped
            && !managed.is_minimized
            && !managed.is_above
            && !managed.is_on_all_workspaces
            && !managed.tile.is_loose
            && managed.can_resize()
            && kind.is_none_or(|kind| kind == WmWindowType::Normal)
            && !managed.is_modal()
            && self.parent_of(managed.id).is_none()
    }

    /// Returns the groups of windows that have at least two beside each other.
    fn tile_groups(&self) -> Vec<Group> {
        let mut groups: Vec<Group> = Vec::new();
        let mut tiling: Vec<&ManagedWindow> = self.windows().filter(|managed| self.may_tile(managed)).collect();
        tiling.sort_by_key(|managed| managed.tile.rank);
        for managed in tiling {
            let (screen, workspace) = (self.screen_of(managed), managed.workspace);
            let is_same = |group: &&mut Group| group.screen == screen && group.workspace == workspace;
            match groups.iter_mut().find(is_same) {
                Some(group) => group.windows.push(managed.id),
                None => groups.push(Group {
                    screen,
                    workspace,
                    windows: vec![managed.id],
                }),
            }
        }
        for group in &mut groups {
            self.leave_out_misfits(group);
        }
        groups.retain(|group| group.windows.len() > 1);
        groups
    }

    /// Takes out windows whose programs cannot draw them as small as their place, the newest first.
    fn leave_out_misfits(&self, group: &mut Group) {
        let work_area = self.work_area(group.screen);
        group.windows.truncate(MOST_TILES);
        loop {
            let count = group.windows.len();
            let is_misfit = |place: usize, id: WindowId| {
                let area = placed_area(tile_placement(place, count), work_area, group.screen);
                let limits = self.window(id).map(ManagedWindow::size_limits);
                area.zip(limits)
                    .is_some_and(|(area, limits)| !allows(limits, area.size))
            };
            let misfit = (0..count).rfind(|place| is_misfit(*place, group.windows[*place]));
            let Some(place) = misfit.filter(|_| count > 1) else {
                return;
            };
            group.windows.remove(place);
        }
    }

    /// Puts windows side by side, or gives them their own places back where one is alone.
    pub(crate) fn tile_windows(&mut self) {
        self.tile_around(None);
    }

    /// Makes a place for a new window, for which even a maximized window moves aside.
    pub(super) fn tile_new_window(&mut self, id: WindowId) {
        let groups = if self.preferences.tiles_windows {
            self.tile_groups()
        } else {
            Vec::new()
        };
        let other = groups.iter().find_map(|group| match group.windows[..] {
            [other, new] if new == id => Some(other),
            _ => None,
        });
        let is_right = |managed: &ManagedWindow| managed.placement == Placement::Tiled(Side::Right);
        if let Some(other) = other.filter(|other| self.window(*other).is_some_and(is_right)) {
            // The user put the other window there, so the new one takes the free half.
            self.swap_ranks(id, other);
        }
        self.tile_around(Some(id));
    }

    fn tile_around(&mut self, opened: Option<WindowId>) {
        let is_moving = self.drag.is_some_and(|drag| matches!(drag.kind, DragKind::Move));
        if is_moving {
            return;
        }
        let groups = if self.preferences.tiles_windows {
            self.tile_groups()
        } else {
            Vec::new()
        };
        let is_tiled = |id: &WindowId| groups.iter().any(|group| group.windows.contains(id));
        let left_over = |managed: &&ManagedWindow| {
            managed.tile.is_beside_others() && !managed.is_minimized && !is_tiled(&managed.id)
        };
        let left_over: Vec<WindowId> = self.windows().filter(left_over).map(ManagedWindow::id).collect();
        for id in left_over {
            self.leave_tile(id);
        }
        for group in groups {
            let has_new = opened.is_some_and(|id| group.windows.contains(&id));
            let count = group.windows.len();
            for (place, id) in group.windows.into_iter().enumerate() {
                let fills_screen = self.window(id).is_some_and(|managed| match managed.placement {
                    Placement::Fullscreen => true,
                    Placement::Maximized => !has_new,
                    _ => false,
                });
                if !fills_screen {
                    self.enter_tile(id, tile_placement(place, count), group.screen);
                }
            }
        }
    }

    fn enter_tile(&mut self, id: WindowId, placement: Placement, screen: Rectangle<i32, Logical>) {
        if let Some(managed) = self.window_mut(id) {
            let current = managed.placement;
            managed.tile.before.get_or_insert(current);
        }
        self.place_window_on(id, placement, screen);
    }

    fn leave_tile(&mut self, id: WindowId) {
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        let before = managed.tile.before.take();
        let is_in_tile = side_of(managed.placement).is_some();
        if let Some(before) = before.filter(|_| is_in_tile)
            && let Some(managed) = self.window(id)
        {
            self.place_window_on(id, before, self.screen_of(managed));
        }
    }

    fn swap_ranks(&mut self, one: WindowId, other: WindowId) {
        let rank = |id: WindowId| self.window(id).map(|managed| managed.tile.rank);
        let Some((first, second)) = rank(one).zip(rank(other)) else {
            return;
        };
        for (id, rank) in [(one, second), (other, first)] {
            if let Some(managed) = self.window_mut(id) {
                managed.tile.rank = rank;
            }
        }
    }

    /// Lets a window leave its place beside others when the user places it freely.
    pub(super) fn take_out_of_tile(&mut self, id: WindowId) {
        if let Some(managed) = self.window_mut(id)
            && side_of(managed.placement).is_some()
            && managed.tile.before.take().is_some()
        {
            managed.tile.is_loose = true;
        }
    }

    /// Puts a window on a side, where it trades places with one that is there.
    pub(super) fn snap_window(&mut self, id: WindowId, side: Side) {
        if let Some(managed) = self.window_mut(id) {
            managed.tile.put_back();
        }
        let groups = self.tile_groups();
        let Some(group) = groups.iter().find(|group| group.windows.contains(&id)) else {
            if let Some(managed) = self.window(id) {
                self.place_window_on(id, Placement::Tiled(side), self.screen_of(managed));
            }
            return;
        };
        let count = group.windows.len();
        let is_there = |place: usize| side_of(tile_placement(place, count)) == Some(side);
        let mut place = group.windows.iter().position(|other| *other == id).unwrap_or_default();
        if !is_there(place)
            && let Some(taken) = (0..count).find(|place| is_there(*place))
        {
            self.swap_ranks(id, group.windows[taken]);
            place = taken;
        }
        self.enter_tile(id, tile_placement(place, count), group.screen);
        self.tile_windows();
    }

    /// Follows the switch for tiling, which also takes back the windows that were placed freely.
    pub(super) fn tiling_switched(&mut self) {
        for managed in &mut self.windows {
            managed.tile.put_back();
        }
        self.tile_windows();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Odd sizes show whether the rounding leaves a gap.
    const ODD_WIDTH_PX: i32 = 1281;
    const ODD_HEIGHT_PX: i32 = 801;

    #[test]
    fn tiles_cover_the_screen_without_overlapping() {
        let screen = Rectangle::from_size((ODD_WIDTH_PX, ODD_HEIGHT_PX).into());
        for count in 2..=MOST_TILES {
            let areas: Vec<_> = (0..count)
                .filter_map(|place| placed_area(tile_placement(place, count), screen, screen))
                .collect();
            let covered: i32 = areas.iter().map(|area| area.size.w * area.size.h).sum();
            assert_eq!(covered, screen.size.w * screen.size.h);
            for (index, area) in areas.iter().enumerate() {
                assert!(areas[index + 1..].iter().all(|other| !other.overlaps(*area)));
            }
        }
    }

    #[test]
    fn a_third_window_leaves_the_first_where_it_is() {
        let lower = Row { place: 1, count: 2 };
        assert_eq!(tile_placement(0, 2), tile_placement(0, 3));
        assert_eq!(tile_placement(2, 3), Placement::Stacked(Side::Right, lower));
        assert_eq!(tile_placement(3, 4), Placement::Stacked(Side::Left, lower));
    }

    #[test]
    fn zero_is_no_limit() {
        const LENGTH_PX: i32 = 600;
        let half: Size<i32, Logical> = (LENGTH_PX, LENGTH_PX).into();
        let no_limit = Size::default();
        assert!(allows((no_limit, no_limit), half));
        assert!(!allows(((LENGTH_PX + 1, 0).into(), no_limit), half));
        assert!(!allows((no_limit, (0, LENGTH_PX - 1).into()), half));
    }
}
