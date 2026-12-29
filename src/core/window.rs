//! What the compositor knows about each window.

use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, Rectangle, Size},
    wayland::{
        compositor::with_states,
        seat::WaylandFocus,
        shell::xdg::{SurfaceCachedState, XdgToplevelSurfaceData},
    },
};

use super::drag::Edges;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowId(pub(crate) u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Placement {
    #[default]
    Floating,
    Maximized,
    Tiled(Side),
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
    pub(crate) is_minimized: bool,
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
            is_minimized: false,
            is_mapped: false,
        }
    }

    pub fn id(&self) -> WindowId {
        self.id
    }

    pub fn workspace(&self) -> usize {
        self.workspace
    }

    pub fn placement(&self) -> Placement {
        self.placement
    }

    pub fn is_minimized(&self) -> bool {
        self.is_minimized
    }

    /// Returns the visible frame on the desktop, without shadows.
    pub fn frame(&self) -> Rectangle<i32, Logical> {
        Rectangle::new(self.location, self.window.geometry().size)
    }

    pub fn title(&self) -> String {
        self.name(|attributes| attributes.title.clone())
    }

    /// Returns the name of the desktop entry the window belongs to.
    pub fn app_id(&self) -> String {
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
        let Some(surface) = self.surface() else {
            return Default::default();
        };
        with_states(&surface, |states| {
            let mut cached = states.cached_state.get::<SurfaceCachedState>();
            let limits = cached.current();
            (limits.min_size, limits.max_size)
        })
    }
}
