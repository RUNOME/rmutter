//! Opening, focusing, arranging and closing windows.

use smithay::{
    desktop::{Window, WindowSurfaceType, space::SpaceElement},
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel::State as ToplevelFlag,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
};

use super::{
    drag::anchored_location,
    keybindings::ShellAction,
    placement::{comfortable_frame, first_position, opens_maximized, placed_area},
    state::Compositor,
    window::{ManagedWindow, Placement, Side, WindowId},
    workspaces::Step,
};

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

    /// Returns whether a window covers the whole screen on the workspace in view.
    pub fn has_fullscreen_window(&self) -> bool {
        self.visible_windows()
            .next_back()
            .is_some_and(|managed| managed.placement == Placement::Fullscreen)
    }

    pub(crate) fn visible_windows(&self) -> impl DoubleEndedIterator<Item = &ManagedWindow> {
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

    /// Returns the program surface at a position and where that surface starts.
    pub(crate) fn surface_at(
        &self,
        position: Point<f64, Logical>,
    ) -> Option<(WindowId, WlSurface, Point<f64, Logical>)> {
        self.visible_windows().rev().find_map(|managed| {
            let origin = managed.location - managed.window.geometry().loc;
            let found = managed
                .window
                .surface_under(position - origin.to_f64(), WindowSurfaceType::ALL);
            let (surface, offset) = found?;
            Some((managed.id, surface, (offset + origin).to_f64()))
        })
    }

    pub(crate) fn add_window(&mut self, window: Window) {
        self.last_window_id += 1;
        let id = WindowId(self.last_window_id);
        self.windows
            .push(ManagedWindow::new(id, window, self.workspaces.active()));
    }

    /// Answers the first message of a new window, before it has drawn anything.
    pub(crate) fn send_first_configure(&mut self, id: WindowId) {
        let bounds = self.work_area().size;
        let area = self
            .window(id)
            .and_then(|managed| placed_area(managed.placement, self.work_area(), self.screen()));
        let Some(toplevel) = self.window(id).and_then(|managed| managed.window.toplevel()) else {
            return;
        };
        toplevel.with_pending_state(|state| {
            state.bounds = Some(bounds);
            state.size = area.map(|area| area.size);
        });
        toplevel.send_configure();
    }

    /// Shows a window that drew its first picture.
    pub(crate) fn map_window(&mut self, id: WindowId) {
        let work_area = self.work_area();
        let taken: Vec<_> = self.visible_windows().map(|managed| managed.location).collect();
        let active = self.workspaces.active();
        let output = self.output.clone();
        let screen = self.screen();
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.is_mapped = true;
        managed.workspace = active;
        let size = managed.window.geometry().size;
        let is_floating = managed.placement == Placement::Floating;
        let position = first_position(size, work_area, &taken);
        if is_floating {
            managed.location = position;
        } else {
            let area = placed_area(managed.placement, work_area, screen);
            managed.location = area.map_or(position, |area| area.loc);
        }
        if let Some(output) = &output {
            managed.window.output_enter(output, Rectangle::from_size(size));
        }
        let can_resize = {
            let (min, max) = managed.size_limits();
            max.w == 0 || max != min
        };
        if is_floating && can_resize && opens_maximized(size, work_area) {
            self.place_window(id, Placement::Maximized);
            if let Some(managed) = self.window_mut(id) {
                managed.restore = Some(comfortable_frame(size, work_area));
            }
        }
        self.tidy_workspaces();
        self.activate_window(id);
    }

    /// Reacts to a new picture of a window that is already open.
    pub(crate) fn window_drawn(&mut self, id: WindowId) {
        let is_dragged = self.drag.is_some_and(|drag| drag.window == id);
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.window.refresh();
        let Some(anchor) = managed.anchor else {
            return;
        };
        managed.location = anchored_location(anchor.start, anchor.edges, managed.window.geometry().size);
        let is_still_resizing = managed.window.toplevel().is_some_and(|toplevel| {
            toplevel
                .with_committed_state(|state| state.is_some_and(|state| state.states.contains(ToplevelFlag::Resizing)))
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
        self.refresh_pointer();
        self.queue_redraw();
    }

    fn tidy_workspaces(&mut self) {
        let occupied: Vec<usize> = self.windows().map(|managed| managed.workspace).collect();
        let new_numbers = self.workspaces.tidy(&occupied);
        for managed in &mut self.windows {
            if let Some(number) = new_numbers.get(managed.workspace) {
                managed.workspace = *number;
            }
        }
    }

    /// Brings a window to the front, along with its workspace.
    pub fn activate_window(&mut self, id: WindowId) {
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        managed.is_minimized = false;
        let workspace = managed.workspace;
        if self.workspaces.activate(workspace) {
            self.tidy_workspaces();
            self.workspace_changed();
        }
        if let Some(index) = self.windows.iter().position(|managed| managed.id == id) {
            let managed = self.windows.remove(index);
            self.windows.push(managed);
        }
        self.set_focus(Some(id));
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
        let surface = id.and_then(|id| self.window(id)).and_then(ManagedWindow::surface);
        let keyboard = self.keyboard.clone();
        keyboard.set_focus(self, surface, SERIAL_COUNTER.next_serial());
        self.queue_redraw();
    }

    /// Asks a program to close a window.
    pub fn close_window(&mut self, id: WindowId) {
        if let Some(toplevel) = self.window(id).and_then(|managed| managed.window.toplevel()) {
            toplevel.send_close();
        }
    }

    pub fn minimize_window(&mut self, id: WindowId) {
        if let Some(managed) = self.window_mut(id) {
            managed.is_minimized = true;
        }
        if self.focused == Some(id) {
            self.focus_most_recent();
        }
        self.refresh_pointer();
        self.queue_redraw();
    }

    /// Lets a window fill an area, or go back to its own size.
    pub fn place_window(&mut self, id: WindowId, placement: Placement) {
        let (work_area, screen) = (self.work_area(), self.screen());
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
        let area = placed_area(placement, work_area, screen).or(managed.restore);
        if let Some(area) = area {
            managed.location = area.loc;
        }
        if placement == Placement::Floating {
            managed.restore = None;
        }
        apply_placement(managed, area.map(|area| area.size));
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
        let (work_area, screen) = (self.work_area(), self.screen());
        for managed in &mut self.windows {
            if let Some(area) = placed_area(managed.placement, work_area, screen) {
                managed.location = area.loc;
                apply_placement(managed, Some(area.size));
            }
        }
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
        if let Some(managed) = self.window_mut(id) {
            managed.workspace = workspace.min(last);
        }
        self.tidy_workspaces();
        if self.focused == Some(id) {
            self.focus_most_recent();
        }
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
    }
}

/// Tells a program which area its window has to fill.
fn apply_placement(managed: &ManagedWindow, size: Option<Size<i32, Logical>>) {
    let Some(toplevel) = managed.window.toplevel() else {
        return;
    };
    let placement = managed.placement;
    let is_tiled = matches!(placement, Placement::Tiled(_));
    let flags = [
        (ToplevelFlag::Maximized, placement == Placement::Maximized),
        (ToplevelFlag::Fullscreen, placement == Placement::Fullscreen),
        (ToplevelFlag::TiledTop, is_tiled),
        (ToplevelFlag::TiledBottom, is_tiled),
        (ToplevelFlag::TiledLeft, placement == Placement::Tiled(Side::Left)),
        (ToplevelFlag::TiledRight, placement == Placement::Tiled(Side::Right)),
    ];
    toplevel.with_pending_state(|state| {
        for (flag, is_set) in flags {
            if is_set {
                state.states.set(flag);
            } else {
                state.states.unset(flag);
            }
        }
        state.size = size;
    });
    if toplevel.is_initial_configure_sent() {
        toplevel.send_pending_configure();
    }
}
