//! Opening, focusing, arranging and closing windows.

use smithay::{
    desktop::{Window, WindowSurfaceType, space::SpaceElement},
    output::Output,
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel::State as ToplevelFlag,
        },
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
    xwayland::X11Surface,
};
use tracing::warn;

use super::{
    drag::{DragKind, anchored_location},
    frame::{FramePart, part_at},
    keybindings::ShellAction,
    placement::{centered_over, comfortable_frame, first_position, kept_inside, opens_maximized, placed_area},
    state::Compositor,
    window::{ManagedWindow, Placement, Side, WindowId},
    workspaces::Step,
};

use crate::x11::KeyboardFocus;

impl Compositor {
    /// Returns the windows that are open, from back to front.
    pub fn windows(&self) -> impl DoubleEndedIterator<Item = &ManagedWindow> {
        self.windows.iter().filter(|managed| managed.is_mapped)
    }

    pub fn window(&self, id: WindowId) -> Option<&ManagedWindow> {
        self.windows.iter().find(|managed| managed.id == id)
    }

    pub(crate) fn window_mut(&mut self, id: WindowId) -> Option<&mut ManagedWindow> {
        self.windows.iter_mut().find(|managed| managed.id == id)
    }

    pub fn focused_window(&self) -> Option<WindowId> {
        self.focused
    }

    /// Returns the open windows from most to least recently used.
    pub fn recent_windows(&self) -> Vec<WindowId> {
        self.focus_order
            .iter()
            .copied()
            .filter(|id| self.window(*id).is_some_and(|managed| managed.is_mapped))
            .collect()
    }

    /// Returns whether a window covers the whole main screen on the workspace in view.
    pub fn has_fullscreen_window(&self) -> bool {
        self.is_covered(self.seen_by_shell(self.screen()))
    }

    /// Returns whether a window covers a whole screen, given as the area the shell sees.
    pub fn is_covered(&self, screen: Rectangle<i32, Logical>) -> bool {
        self.visible_windows()
            .rfind(|managed| self.is_on_screen(managed, screen))
            .is_some_and(|managed| managed.placement == Placement::Fullscreen)
    }

    /// Returns whether a screen shows nothing but one window, so its program can set the pace.
    pub(crate) fn has_one_window_only(&self, output: &Output) -> bool {
        let front = self
            .visible_windows()
            .rfind(|managed| self.output_of(managed) == Some(output));
        !self.is_locked && front.is_some_and(|managed| managed.placement == Placement::Fullscreen)
    }

    pub(crate) fn visible_windows(&self) -> impl DoubleEndedIterator<Item = &ManagedWindow> {
        // Windows on other screens follow the active workspace, so the number decides for them too.
        let active = self.workspaces.active();
        self.windows()
            .filter(move |managed| managed.workspace == active && !managed.is_minimized)
    }

    pub(crate) fn window_of(&self, surface: &WlSurface) -> Option<WindowId> {
        self.windows
            .iter()
            .find(|managed| managed.surface().as_ref() == Some(surface))
            .map(|managed| managed.id)
    }

    /// Returns what is in front at a position, apart from the shell.
    pub(crate) fn hit_at(&self, position: Point<f64, Logical>) -> Option<Hit> {
        if self.is_locked {
            return None;
        }
        if let Some(suggestion) = self.suggestion_at(position) {
            return Some(suggestion);
        }
        let popup = self.x11.popups.iter().rev().find_map(|popup| {
            let origin = popup.last_configure().loc;
            let found = popup.surface_under(position, origin, WindowSurfaceType::ALL);
            let (surface, start) = found?;
            Some(Hit::Popup(surface, start.to_f64()))
        });
        popup.or_else(|| {
            self.visible_windows()
                .rev()
                .find_map(|managed| hit_window(managed, position))
        })
    }

    /// Returns the window that a dialog belongs to.
    pub(super) fn parent_of(&self, id: WindowId) -> Option<&ManagedWindow> {
        let child = &self.window(id)?.window;
        if let Some(toplevel) = child.toplevel() {
            return self.window(self.window_of(&toplevel.parent()?)?);
        }
        let parent = child.x11_surface()?.is_transient_for()?;
        self.windows().find(|managed| {
            managed
                .window
                .x11_surface()
                .is_some_and(|surface| surface.window_id() == parent)
        })
    }

    /// Returns a window and all dialogs that belong to it or to each other, each after its parent.
    fn family_of(&self, id: WindowId) -> Vec<WindowId> {
        let mut family = vec![id];
        let mut position = 0;
        while let Some(parent) = family.get(position).copied() {
            let is_dialog = |other: &WindowId| self.parent_of(*other).is_some_and(|managed| managed.id == parent);
            // Programs can say that two windows belong to each other, so none is listed twice.
            let is_new = |other: &WindowId| !family.contains(other);
            let ids = self.windows.iter().map(|managed| managed.id);
            let dialogs: Vec<WindowId> = ids.filter(is_new).filter(is_dialog).collect();
            family.extend(dialogs);
            position += 1;
        }
        family
    }

    /// Returns the window that a question is about, or the window itself if it asks nothing.
    fn asked_window(&self, id: WindowId) -> WindowId {
        let mut asked = id;
        for _ in 0..self.windows.len() {
            let parent = self
                .window(asked)
                .filter(|managed| managed.is_modal())
                .and_then(|managed| self.parent_of(managed.id));
            let Some(parent) = parent else {
                break;
            };
            asked = parent.id;
        }
        asked
    }

    /// Returns the question that has to be answered before a window can be used, or the window itself.
    fn window_to_use(&self, id: WindowId) -> WindowId {
        let mut used = id;
        for _ in 0..self.windows.len() {
            let is_question = |managed: &&ManagedWindow| {
                managed.is_modal() && self.parent_of(managed.id).is_some_and(|parent| parent.id == used)
            };
            let Some(question) = self.windows().rev().find(is_question) else {
                break;
            };
            used = question.id;
        }
        used
    }

    /// Puts a window in front of the others, with its dialogs in front of it.
    fn raise(&mut self, id: WindowId) {
        for member in self.family_of(id) {
            self.raise_alone(member);
        }
    }

    fn raise_alone(&mut self, id: WindowId) {
        let Some(index) = self.windows.iter().position(|managed| managed.id == id) else {
            return;
        };
        let is_above = |managed: &ManagedWindow| managed.is_above || managed.placement == Placement::Fullscreen;
        let managed = self.windows.remove(index);
        let place = if is_above(&managed) {
            self.windows.len()
        } else {
            // The windows that stay in front are the last ones.
            let last_below = self.windows.iter().rposition(|other| !other.is_above);
            last_below.map_or(0, |index| index + 1)
        };
        self.windows.insert(place, managed);
    }

    /// Hides a window with its dialogs, or shows them again, and returns whether that changed something.
    fn set_minimized(&mut self, id: WindowId, is_minimized: bool) -> bool {
        let mut has_changed = false;
        for member in self.family_of(id) {
            if let Some(managed) = self.window_mut(member) {
                has_changed |= managed.is_minimized != is_minimized;
                managed.is_minimized = is_minimized;
                tell_x11_hidden(managed, is_minimized);
            }
        }
        has_changed
    }

    pub(crate) fn add_window(&mut self, window: Window) {
        self.last_window_id += 1;
        let id = WindowId(self.last_window_id);
        self.windows
            .push(ManagedWindow::new(id, window, self.workspaces.active()));
    }

    /// Answers the first message of a new window, before it has drawn anything.
    pub(crate) fn send_first_configure(&mut self, id: WindowId) {
        let screen = self.screen_with_pointer();
        let work_area = self.work_area(screen);
        let bounds = work_area.size;
        let area = self
            .window(id)
            .and_then(|managed| placed_area(managed.placement, work_area, screen));
        if let Some(managed) = self.window_mut(id) {
            managed.location = screen.loc;
        }
        let Some(toplevel) = self.window(id).and_then(|managed| managed.window.toplevel()) else {
            return;
        };
        let size = area.map(|area| {
            self.window(id)
                .map_or(area.size, |managed| managed.content_size(area.size))
        });
        toplevel.with_pending_state(|state| {
            state.bounds = Some(bounds);
            state.size = size;
        });
        toplevel.send_configure();
    }

    /// Shows a window that drew its first picture.
    pub(crate) fn map_window(&mut self, id: WindowId) {
        let parent = self.parent_of(id);
        let is_placed = |managed: &&ManagedWindow| managed.placement != Placement::Floating;
        // A window that fills a screen already has the size of the one it was asked to open on.
        let screen = match parent.or_else(|| self.window(id).filter(is_placed)) {
            Some(managed) => self.screen_of(managed),
            None => self.screen_with_pointer(),
        };
        let work_area = self.work_area(screen);
        let is_on_all_workspaces = parent.is_some_and(ManagedWindow::is_on_all_workspaces);
        let parent = parent.map(ManagedWindow::frame);
        let taken: Vec<_> = self.visible_windows().map(|managed| managed.location).collect();
        let active = self.workspaces.active();
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.is_mapped = true;
        managed.remember_x11_shadows();
        managed.workspace = active;
        managed.is_on_all_workspaces |= is_on_all_workspaces;
        let size = managed.frame().size;
        let can_resize = managed.can_resize();
        let is_floating = managed.placement == Placement::Floating;
        let position = parent.map_or_else(
            || first_position(size, work_area, &taken),
            |parent| centered_over(parent, size, work_area),
        );
        if is_floating {
            managed.location = position;
        } else {
            let area = placed_area(managed.placement, work_area, screen);
            managed.location = area.map_or(position, |area| area.loc);
        }
        managed.tell_x11_place();
        self.tell_windows_their_screens();
        if is_floating && can_resize && opens_maximized(size, work_area) {
            self.place_window_on(id, Placement::Maximized, screen);
            if let Some(managed) = self.window_mut(id) {
                managed.restore = Some(comfortable_frame(size, work_area));
            }
        }
        self.tidy_workspaces();
        self.activate_window(id);
        self.tile_new_window(id);
    }

    /// Reacts to a new picture of a window that is already open.
    pub(crate) fn window_drawn(&mut self, id: WindowId) {
        let is_dragged = self.drag.is_some_and(|drag| drag.window == id);
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.window.refresh();
        managed.remember_x11_shadows();
        managed.refresh_x11_place();
        let Some(anchor) = managed.anchor else {
            return;
        };
        managed.location = anchored_location(anchor.start, anchor.edges, managed.frame().size);
        let is_x11_behind = managed
            .window
            .x11_surface()
            .is_some_and(|surface| surface.pending_configure().is_some() || surface.buffered_configure().is_some());
        let is_still_resizing = is_x11_behind
            || managed.window.toplevel().is_some_and(|toplevel| {
                toplevel.with_committed_state(|state| {
                    state.is_some_and(|state| state.states.contains(ToplevelFlag::Resizing))
                })
            });
        if !is_dragged && !is_still_resizing {
            managed.anchor = None;
        }
    }

    pub(crate) fn unmap_window(&mut self, id: WindowId) {
        if let Some(managed) = self.window_mut(id) {
            managed.is_mapped = false;
        }
        self.window_gone(id);
    }

    pub(crate) fn remove_window(&mut self, id: WindowId) {
        self.windows.retain(|managed| managed.id != id);
        self.window_gone(id);
    }

    fn window_gone(&mut self, id: WindowId) {
        self.focus_order.retain(|other| *other != id);
        if self.drag.is_some_and(|drag| drag.window == id) {
            self.drag = None;
        }
        if self.focused == Some(id) {
            self.focus_most_recent();
        }
        self.tidy_workspaces();
        self.tile_windows();
        self.refresh_pointer();
        self.queue_redraw();
    }

    pub(crate) fn tidy_workspaces(&mut self) {
        // Some windows are in view on every workspace, so they keep none of them.
        let always_in_view: Vec<WindowId> = self
            .windows()
            .filter(|managed| managed.is_on_all_workspaces || !self.is_on_main_screen(managed))
            .map(ManagedWindow::id)
            .collect();
        let has_own_workspace = |managed: &&ManagedWindow| !always_in_view.contains(&managed.id);
        let occupied: Vec<usize> = self
            .windows()
            .filter(has_own_workspace)
            .map(|managed| managed.workspace)
            .collect();
        let new_numbers = self.workspaces.tidy(&occupied);
        let active = self.workspaces.active();
        for managed in &mut self.windows {
            if always_in_view.contains(&managed.id) {
                managed.workspace = active;
            } else if let Some(number) = new_numbers.get(managed.workspace) {
                managed.workspace = *number;
            }
        }
    }

    /// Brings a window to the front, along with its workspace.
    pub fn activate_window(&mut self, id: WindowId) {
        let Some(workspace) = self.window(id).map(|managed| managed.workspace) else {
            return;
        };
        let asked = self.asked_window(id);
        let was_minimized = self.set_minimized(asked, false);
        if self.workspaces.activate(workspace) {
            self.tidy_workspaces();
            self.workspace_changed();
        }
        self.raise(asked);
        self.raise(id);
        self.set_focus(Some(self.window_to_use(id)));
        if was_minimized {
            self.tile_windows();
        }
        self.refresh_pointer();
    }

    fn focus_most_recent(&mut self) {
        let next = self
            .focus_order
            .iter()
            .copied()
            .find(|id| self.visible_windows().any(|managed| managed.id == *id));
        self.set_focus(next);
    }

    /// Gives the keyboard back to the window in use.
    pub(crate) fn focus_again(&mut self) {
        self.set_focus(self.focused);
    }

    fn set_focus(&mut self, id: Option<WindowId>) {
        self.focused = id;
        if let Some(id) = id {
            self.focus_order.retain(|other| *other != id);
            self.focus_order.insert(0, id);
        }
        for managed in &self.windows {
            managed.window.set_activated(Some(managed.id) == id);
            if let Some(toplevel) = managed.window.toplevel()
                && toplevel.is_initial_configure_sent()
            {
                toplevel.send_pending_configure();
            }
        }
        self.match_x11_stacking();
        // A locked desktop remembers the window but gives it no keys.
        let window_focus = id
            .filter(|_| !self.is_locked)
            .and_then(|id| self.window(id))
            .and_then(ManagedWindow::keyboard_focus);
        let shell_focus = self.shell_text.focus().cloned().map(KeyboardFocus::Surface);
        let focus = shell_focus.filter(|_| !self.is_locked).or(window_focus);
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, focus, SERIAL_COUNTER.next_serial());
        self.update_pointer_hold();
        self.queue_redraw();
    }

    /// Asks a program to close a window.
    pub fn close_window(&mut self, id: WindowId) {
        let Some(managed) = self.window(id) else {
            return;
        };
        if let Some(toplevel) = managed.window.toplevel() {
            toplevel.send_close();
        } else if let Some(surface) = managed.window.x11_surface()
            && let Err(error) = surface.close()
        {
            warn!(%error, "Could not close an X11 window");
        }
        self.expect_closing(id);
    }

    pub fn minimize_window(&mut self, id: WindowId) {
        // A window cannot be used while its question is hidden, so both go together.
        let asked = self.asked_window(id);
        self.set_minimized(asked, true);
        if self
            .focused
            .is_some_and(|focused| self.window(focused).is_some_and(ManagedWindow::is_minimized))
        {
            self.focus_most_recent();
        }
        self.tile_windows();
        self.refresh_pointer();
        self.queue_redraw();
    }

    /// Lets a window fill an area, or go back to its own size.
    pub fn place_window(&mut self, id: WindowId, placement: Placement) {
        if let (Placement::Tiled(side), true) = (placement, self.preferences.tiles_windows) {
            self.snap_window(id, side);
            return;
        }
        if placement == Placement::Floating {
            self.take_out_of_tile(id);
        }
        if let Some(managed) = self.window(id) {
            self.place_window_on(id, placement, self.screen_of(managed));
        }
        self.tile_windows();
    }

    /// Lets a window fill an area of a screen, or go back to its own size on it.
    pub(crate) fn place_window_on(&mut self, id: WindowId, placement: Placement, screen: Rectangle<i32, Logical>) {
        let work_area = self.work_area(screen);
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        if managed.placement == placement {
            return;
        }
        if managed.placement == Placement::Floating && managed.is_mapped {
            managed.restore = Some(managed.frame());
        }
        if placement == Placement::Fullscreen {
            managed.before_fullscreen = managed.placement;
        }
        managed.placement = placement;
        managed.anchor = None;
        // The screen may have become smaller since the window had this place.
        let restored = managed
            .restore
            .map(|frame| Rectangle::new(kept_inside(frame, work_area), frame.size));
        let area = placed_area(placement, work_area, screen).or(restored);
        if let Some(area) = area {
            managed.location = area.loc;
        }
        if placement == Placement::Floating {
            managed.restore = None;
        }
        apply_placement(managed, area.map(|area| area.size));
        self.tell_windows_their_screens();
        self.refresh_pointer();
        self.queue_redraw();
    }

    pub(crate) fn leave_fullscreen(&mut self, id: WindowId) {
        let previous = self
            .window(id)
            .map(|managed| (managed.placement, managed.before_fullscreen));
        if let Some((Placement::Fullscreen, before)) = previous {
            self.place_window(id, before);
        }
    }

    /// Fits windows again after the screen changed its size.
    pub(crate) fn screen_changed(&mut self) {
        let screens: Vec<_> = self.windows.iter().map(|managed| self.screen_of(managed)).collect();
        let work_areas: Vec<_> = screens.iter().map(|screen| self.work_area(*screen)).collect();
        for (managed, (screen, work_area)) in self.windows.iter_mut().zip(screens.into_iter().zip(work_areas)) {
            if let Some(area) = placed_area(managed.placement, work_area, screen) {
                managed.location = area.loc;
                apply_placement(managed, Some(area.size));
            } else {
                managed.location = kept_inside(managed.frame(), work_area);
            }
        }
        self.tidy_workspaces();
        self.tile_windows();
        self.tell_windows_their_screens();
        self.update_x11_screen();
        self.queue_redraw();
    }

    pub fn activate_workspace(&mut self, index: usize) {
        if self.workspaces.activate(index) {
            self.tidy_workspaces();
            self.focus_most_recent();
            self.workspace_changed();
            self.refresh_pointer();
        }
    }

    /// Tells the shell about the new workspace once it is not running.
    fn workspace_changed(&mut self) {
        self.handle.insert_idle(|state| {
            state.with_shell(|shell, compositor| shell.action(compositor, ShellAction::WorkspaceChanged));
        });
        self.queue_redraw();
    }

    pub(crate) fn step_workspace(&mut self, step: Step) {
        if let Some(index) = self.workspaces.neighbor(step) {
            self.activate_workspace(index);
        }
    }

    /// Takes a window to another workspace without following it.
    pub fn move_to_workspace(&mut self, id: WindowId, workspace: usize) {
        let last = self.workspaces.count() - 1;
        for member in self.family_of(self.asked_window(id)) {
            if let Some(managed) = self.window_mut(member) {
                managed.workspace = workspace.min(last);
            }
        }
        self.tidy_workspaces();
        if self.visible_windows().all(|managed| Some(managed.id) != self.focused) {
            self.focus_most_recent();
        }
        self.tile_windows();
        self.queue_redraw();
    }

    /// Keeps a window in front of the others, or stops that.
    pub fn set_above(&mut self, id: WindowId, is_above: bool) {
        if let Some(managed) = self.window_mut(id) {
            managed.is_above = is_above;
        }
        self.tile_windows();
        self.raise(id);
        self.match_x11_stacking();
        self.queue_redraw();
    }

    /// Keeps a window and its dialogs in view on every workspace, or stops that.
    pub fn set_on_all_workspaces(&mut self, id: WindowId, is_on_all: bool) {
        for member in self.family_of(self.asked_window(id)) {
            if let Some(managed) = self.window_mut(member) {
                managed.is_on_all_workspaces = is_on_all;
            }
        }
        self.tidy_workspaces();
        self.tile_windows();
        self.queue_redraw();
    }

    /// Lets a window follow the pointer until the next click.
    pub fn move_with_pointer(&mut self, id: WindowId) {
        self.activate_window(id);
        self.start_drag(id, DragKind::Move);
    }

    /// Lets the closest corner of a window follow the pointer until the next click.
    pub fn resize_with_pointer(&mut self, id: WindowId) {
        self.activate_window(id);
        let edges = self.nearest_edges(id, self.pointer.current_location());
        self.start_drag(id, DragKind::Resize(edges));
    }

    /// Takes away every window in view, or brings those back when all are away.
    pub fn toggle_desktop(&mut self) {
        let in_view: Vec<WindowId> = self.visible_windows().map(|managed| managed.id).collect();
        if !in_view.is_empty() {
            for id in &in_view {
                self.minimize_window(*id);
            }
            self.hidden_for_desktop = in_view;
            return;
        }
        for id in std::mem::take(&mut self.hidden_for_desktop) {
            if self.window(id).is_some_and(|managed| managed.is_minimized) {
                self.activate_window(id);
            }
        }
    }

    /// Goes to the next window of the program in use.
    pub(crate) fn switch_within_app(&mut self, is_backward: bool) {
        let app_of = |id: WindowId| self.window(id).map(ManagedWindow::app_id);
        let Some(app) = self.focused.and_then(app_of) else {
            return;
        };
        let mut same: Vec<WindowId> = self.visible_windows().map(|managed| managed.id).collect();
        same.retain(|id| app_of(*id).as_ref() == Some(&app));
        same.sort_unstable();
        self.activate_next(&same, is_backward);
    }

    /// Goes to the next window in view, whichever program it belongs to.
    pub(crate) fn cycle_windows(&mut self, is_backward: bool) {
        let mut in_view: Vec<WindowId> = self.visible_windows().map(|managed| managed.id).collect();
        in_view.sort_unstable();
        self.activate_next(&in_view, is_backward);
    }

    fn activate_next(&mut self, windows: &[WindowId], is_backward: bool) {
        let Some(place) = windows.iter().position(|id| Some(*id) == self.focused) else {
            return;
        };
        let step = if is_backward { windows.len() - 1 } else { 1 };
        self.activate_window(windows[(place + step) % windows.len()]);
    }

    /// Draws a title bar around the window of a Wayland program, or leaves that to the program.
    pub(crate) fn set_desktop_frame(&mut self, id: WindowId, is_wanted: bool) {
        let Some(screen) = self.window(id).map(|managed| self.screen_of(managed)) else {
            return;
        };
        let work_area = self.work_area(screen);
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.has_desktop_frame = is_wanted;
        let area = placed_area(managed.placement, work_area, screen);
        let size = area.map(|area| managed.content_size(area.size));
        let Some(toplevel) = managed.window.toplevel() else {
            return;
        };
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(if is_wanted {
                DecorationMode::ServerSide
            } else {
                DecorationMode::ClientSide
            });
            if size.is_some() {
                state.size = size;
            }
        });
        if toplevel.is_initial_configure_sent() {
            toplevel.send_configure();
        }
        self.refresh_pointer();
        self.queue_redraw();
    }

    pub(crate) fn step_window_workspace(&mut self, step: Step) {
        let Some((id, index)) = self.focused.zip(self.workspaces.neighbor(step)) else {
            return;
        };
        if let Some(managed) = self.window_mut(id) {
            managed.workspace = index;
        }
        self.activate_window(id);
        self.tile_windows();
    }
}

/// What the pointer is over, apart from the shell.
pub(crate) enum Hit {
    /// The surface of a program and where that surface starts.
    Surface(WindowId, WlSurface, Point<f64, Logical>),
    /// A menu or tooltip of an X11 program, or suggestions for text in the shell.
    Popup(WlSurface, Point<f64, Logical>),
    /// A title bar or border this desktop draws.
    Frame(WindowId, FramePart),
}

fn hit_window(managed: &ManagedWindow, position: Point<f64, Logical>) -> Option<Hit> {
    let origin = managed.surface_origin();
    let found = managed
        .window
        .surface_under(position - origin.to_f64(), WindowSurfaceType::ALL);
    if let Some((surface, offset)) = found {
        return Some(Hit::Surface(managed.id, surface, (offset + origin).to_f64()));
    }
    if managed.title_bar_height() == 0 {
        return None;
    }
    let frame = managed.frame();
    let inside = position - frame.loc.to_f64();
    let size = rtk::Size::new(frame.size.w as f32, frame.size.h as f32);
    let can_resize = managed.can_resize() && managed.placement == Placement::Floating;
    let part = part_at(
        size,
        rtk::Point::new(inside.x as f32, inside.y as f32),
        managed.can_resize(),
    )?;
    let is_usable = can_resize || !matches!(part, FramePart::Border(_));
    is_usable.then_some(Hit::Frame(managed.id, part))
}

fn tell_x11_hidden(managed: &ManagedWindow, is_hidden: bool) {
    if let Some(surface) = managed.window.x11_surface()
        && surface.is_hidden() != is_hidden
        && let Err(error) = surface.set_hidden(is_hidden)
    {
        warn!(%error, "Could not tell an X11 program whether its window is shown");
    }
}

fn apply_x11_placement(managed: &ManagedWindow, surface: &X11Surface, size: Option<Size<i32, Logical>>) {
    let told = surface
        .set_maximized(managed.placement == Placement::Maximized)
        .and_then(|()| surface.set_fullscreen(managed.placement == Placement::Fullscreen));
    if let Err(error) = told {
        warn!(%error, "Could not tell an X11 program how its window is placed");
    }
    let area = managed.x11_area(size.unwrap_or(managed.frame().size));
    if let Err(error) = surface.configure(area) {
        warn!(%error, "Could not give an X11 window its size");
    }
}

/// Tells a program which area its window has to fill.
pub(super) fn apply_placement(managed: &ManagedWindow, size: Option<Size<i32, Logical>>) {
    if let Some(surface) = managed.window.x11_surface() {
        apply_x11_placement(managed, surface, size);
        return;
    }
    let Some(toplevel) = managed.window.toplevel() else {
        return;
    };
    let placement = managed.placement;
    let (side, row) = match placement {
        Placement::Tiled(side) => (Some(side), None),
        Placement::Stacked(side, row) => (Some(side), Some(row)),
        _ => (None, None),
    };
    let flags = [
        (ToplevelFlag::Maximized, placement == Placement::Maximized),
        (ToplevelFlag::Fullscreen, placement == Placement::Fullscreen),
        (
            ToplevelFlag::TiledTop,
            side.is_some() && row.is_none_or(|row| row.place == 0),
        ),
        (
            ToplevelFlag::TiledBottom,
            side.is_some() && row.is_none_or(|row| row.place + 1 == row.count),
        ),
        (ToplevelFlag::TiledLeft, side == Some(Side::Left)),
        (ToplevelFlag::TiledRight, side == Some(Side::Right)),
    ];
    toplevel.with_pending_state(|state| {
        for (flag, is_set) in flags {
            if is_set {
                state.states.set(flag);
            } else {
                state.states.unset(flag);
            }
        }
        state.size = size.map(|size| managed.content_size(size));
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}
