//! What the compositor knows about each window.

use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        seat::WaylandFocus,
        shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData, dialog::ToplevelDialogHint},
    },
};

use tracing::warn;

use super::{drag::Edges, frame::TITLE_BAR_HEIGHT, room::Pushed, tiling::Tile};
use crate::x11::KeyboardFocus;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

/// One of several windows of the same height above each other, where the first is at the top.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Row {
    pub place: usize,
    pub count: usize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    Floating,
    Maximized,
    Tiled(Side),
    Stacked(Side, Row),
    Fullscreen,
}

/// The sides that stay in place while a window changes its size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ResizeAnchor {
    pub edges: Edges,
    pub start: Rectangle<i32, Logical>,
}

pub struct ManagedWindow {
    pub(crate) id: WindowId,
    pub(crate) window: Window,
    /// Top left corner of the visible frame, without shadows.
    pub(crate) location: Point<i32, Logical>,
    pub(crate) workspace: usize,
    pub(crate) placement: Placement,
    /// The frame to go back to after the window filled an area.
    pub(crate) restore: Option<Rectangle<i32, Logical>>,
    /// The placement to go back to after fullscreen.
    pub(crate) before_fullscreen: Placement,
    pub(crate) anchor: Option<ResizeAnchor>,
    pub(super) tile: Tile,
    /// Set while the window makes room for the desktop.
    pub(super) pushed: Option<Pushed>,
    pub(crate) is_minimized: bool,
    /// Whether a Wayland program leaves the title bar to the desktop.
    pub(super) has_desktop_frame: bool,
    /// Whether it stays in front of the windows without this.
    pub(crate) is_above: bool,
    /// Whether it is in view on every workspace.
    pub(crate) is_on_all_workspaces: bool,
    /// The offset and total size of the shadows an X11 program draws around a floating window.
    x11_shadows: Rectangle<i32, Logical>,
    /// Set once the program has drawn the window.
    pub(crate) is_mapped: bool,
}

impl ManagedWindow {
    pub(crate) fn new(id: WindowId, window: Window, workspace: usize) -> Self {
        Self {
            id,
            window,
            location: Point::default(),
            workspace,
            placement: Placement::Floating,
            restore: None,
            before_fullscreen: Placement::Floating,
            anchor: None,
            tile: Tile::new(id.0),
            pushed: None,
            is_minimized: false,
            has_desktop_frame: false,
            is_above: false,
            is_on_all_workspaces: false,
            x11_shadows: Rectangle::default(),
            is_mapped: false,
        }
    }

    pub fn id(&self) -> WindowId {
        self.id
    }

    /// Returns whether the window is a question that has to be answered before anything else.
    pub(crate) fn is_modal(&self) -> bool {
        if let Some(surface) = self.window.x11_surface() {
            return surface.is_modal();
        }
        let Some(toplevel) = self.window.toplevel() else {
            return false;
        };
        with_states(toplevel.wl_surface(), |states| {
            let data = states.data_map.get::<XdgToplevelSurfaceData>();
            data.and_then(|data| data.lock().ok())
                .is_some_and(|data| data.dialog_hint == ToplevelDialogHint::Modal)
        })
    }

    pub fn workspace(&self) -> usize {
        self.workspace
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    /// Returns whether it stays in front of other windows.
    pub fn is_above(&self) -> bool {
        self.is_above
    }

    /// Returns whether it is in view on every workspace.
    pub fn is_on_all_workspaces(&self) -> bool {
        self.is_on_all_workspaces
    }

    pub fn is_minimized(&self) -> bool {
        self.is_minimized
    }

    /// Returns the visible frame on the desktop, without shadows.
    pub(crate) fn frame(&self) -> Rectangle<i32, Logical> {
        let mut size = self.window.geometry().size;
        size.h += self.title_bar_height();
        Rectangle::new(self.location, size)
    }

    /// Returns the height of the title bar this desktop draws, which is zero for most windows.
    pub fn title_bar_height(&self) -> i32 {
        let is_wanted = match self.window.x11_surface() {
            Some(surface) => !surface.is_decorated(),
            None => self.has_desktop_frame,
        };
        if is_wanted && self.placement != Placement::Fullscreen {
            TITLE_BAR_HEIGHT
        } else {
            0
        }
    }

    /// Returns the size a Wayland program has to draw for a frame with a title bar around it.
    pub(crate) fn content_size(&self, frame_size: Size<i32, Logical>) -> Size<i32, Logical> {
        (frame_size.w, (frame_size.h - self.title_bar_height()).max(1)).into()
    }

    /// Returns where the visible part of what the program draws starts, which is below the title bar.
    pub(crate) fn content_corner(&self) -> Point<i32, Logical> {
        self.location + Point::from((0, self.title_bar_height()))
    }

    /// Returns where the surface of the program starts, which includes its shadows.
    pub(crate) fn surface_origin(&self) -> Point<i32, Logical> {
        self.content_corner() - self.window.geometry().loc
    }

    /// Returns whether the program lets its window change its size.
    pub fn can_resize(&self) -> bool {
        let (min, max) = self.size_limits();
        max.w == 0 || max != min
    }

    /// Returns the area an X11 window takes, with its shadows, to fill a frame of a given size.
    pub(crate) fn x11_area(&self, frame_size: Size<i32, Logical>) -> Option<Rectangle<i32, Logical>> {
        self.window.x11_surface()?;
        let shadows = self.wanted_x11_shadows();
        let size = Size::from((
            (frame_size.w + shadows.size.w).max(1),
            (frame_size.h - self.title_bar_height() + shadows.size.h).max(1),
        ));
        let location = self.content_corner() - shadows.loc;
        Some(Rectangle::new(location, size))
    }

    /// Returns the shadows an X11 program draws in its current placement, as an offset and a total size.
    fn wanted_x11_shadows(&self) -> Rectangle<i32, Logical> {
        match self.placement {
            // Programs drop their shadows when they fill the screen, but only after they learn of it.
            Placement::Maximized | Placement::Fullscreen => Rectangle::default(),
            Placement::Floating | Placement::Tiled(_) | Placement::Stacked(..) => self.x11_shadows,
        }
    }

    /// Remembers the shadows of a floating window, because it has none while it fills the screen.
    pub(crate) fn remember_x11_shadows(&mut self) {
        if self.placement == Placement::Floating
            && let Some(surface) = self.window.x11_surface()
        {
            let geometry = surface.geometry();
            self.x11_shadows = Rectangle::new(geometry.loc, surface.bbox().size - geometry.size);
        }
    }

    /// Tells an X11 program where its window is, because it places its menus itself.
    pub(crate) fn tell_x11_place(&self) {
        let Some(surface) = self.window.x11_surface() else {
            return;
        };
        // The size stays the one last asked for, which the program may not have drawn yet.
        let area = Rectangle::new(self.surface_origin(), surface.last_configure().size);
        if let Err(error) = surface.configure(area) {
            warn!(%error, "Could not tell an X11 program where its window is");
        }
    }

    /// Returns whether an X11 program believes its window is somewhere else.
    fn is_x11_place_outdated(&self) -> bool {
        self.window.x11_surface().is_some_and(|surface| {
            surface.pending_configure().is_none() && surface.last_configure().loc != self.surface_origin()
        })
    }

    /// Corrects the place of an X11 window whose title bar or shadows changed.
    pub(crate) fn refresh_x11_place(&self) {
        if self.anchor.is_none() && self.is_x11_place_outdated() {
            self.tell_x11_place();
        }
    }

    pub(crate) fn keyboard_focus(&self) -> Option<KeyboardFocus> {
        if let Some(surface) = self.window.x11_surface() {
            return Some(KeyboardFocus::X11(Box::new(surface.clone())));
        }
        self.surface().map(KeyboardFocus::Surface)
    }

    pub fn title(&self) -> String {
        if let Some(surface) = self.window.x11_surface() {
            return surface.title();
        }
        self.name(|attributes| attributes.title.clone())
    }

    /// Returns the name of the desktop entry the window belongs to.
    pub fn app_id(&self) -> String {
        if let Some(surface) = self.window.x11_surface() {
            return surface.class();
        }
        self.name(|attributes| attributes.app_id.clone())
    }

    fn name(
        &self,
        read: impl FnOnce(&smithay::wayland::shell::xdg::XdgToplevelSurfaceRoleAttributes) -> Option<String>,
    ) -> String {
        let Some(surface) = self.surface() else {
            return String::new();
        };
        with_states(&surface, |states| {
            let attributes = states.data_map.get::<XdgToplevelSurfaceData>()?.lock().ok()?;
            read(&attributes)
        })
        .unwrap_or_default()
    }

    pub(crate) fn surface(&self) -> Option<WlSurface> {
        self.window.wl_surface().map(|surface| surface.into_owned())
    }

    /// Returns the smallest and largest size the program allows, where zero means no limit.
    pub(crate) fn size_limits(&self) -> (Size<i32, Logical>, Size<i32, Logical>) {
        if let Some(surface) = self.window.x11_surface() {
            let with_title_bar = |size: Size<i32, Logical>| Size::from((size.w, size.h + self.title_bar_height()));
            let limit = |size: Option<Size<i32, Logical>>| size.map(with_title_bar).unwrap_or_default();
            return (limit(surface.min_size()), limit(surface.max_size()));
        }
        let Some(surface) = self.surface() else {
            return Default::default();
        };
        with_states(&surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            let limits = cached.current();
            // Zero stands for no limit and stays zero.
            let with_title_bar = |size: Size<i32, Logical>| match size.h {
                0 => size,
                height => (size.w, height + self.title_bar_height()).into(),
            };
            (with_title_bar(limits.min_size), with_title_bar(limits.max_size))
        })
    }
}
