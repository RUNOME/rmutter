//! The Wayland protocols programs can use.

pub(crate) mod data;
mod idle;
mod surfaces;
mod xdg_shell;

use smithay::{
    input::SeatState,
    reexports::wayland_server::DisplayHandle,
    wayland::{
        compositor::CompositorState,
        cursor_shape::CursorShapeManagerState,
        dmabuf::DmabufState,
        drm_syncobj::DrmSyncobjState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        relative_pointer::RelativePointerManagerState,
        selection::{data_device::DataDeviceState, primary_selection::PrimarySelectionState},
        shell::xdg::XdgShellState,
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
        xdg_foreign::{XdgForeignHandler, XdgForeignState},
        xwayland_shell::XWaylandShellState,
    },
};

use crate::core::state::Compositor;

pub(crate) struct Protocols {
    pub compositor: CompositorState,
    pub data_device: DataDeviceState,
    pub dmabuf: DmabufState,
    pub primary_selection: PrimarySelectionState,
    pub seat: SeatState<Compositor>,
    pub shm: ShmState,
    /// Lets programs say when their pictures are finished, if the graphics card supports it.
    pub syncobj: Option<DrmSyncobjState>,
    pub xdg_activation: XdgActivationState,
    pub xdg_foreign: XdgForeignState,
    pub xdg_shell: XdgShellState,
    pub xwayland_shell: XWaylandShellState,
}

impl Protocols {
    pub fn new(display: &DisplayHandle) -> Self {
        CursorShapeManagerState::new::<Compositor>(display);
        FractionalScaleManagerState::new::<Compositor>(display);
        IdleInhibitManagerState::new::<Compositor>(display);
        OutputManagerState::new_with_xdg_output::<Compositor>(display);
        PointerConstraintsState::new::<Compositor>(display);
        PointerGesturesState::new::<Compositor>(display);
        RelativePointerManagerState::new::<Compositor>(display);
        SinglePixelBufferState::new::<Compositor>(display);
        ViewporterState::new::<Compositor>(display);
        Self {
            compositor: CompositorState::new::<Compositor>(display),
            data_device: DataDeviceState::new::<Compositor>(display),
            dmabuf: DmabufState::new(),
            primary_selection: PrimarySelectionState::new::<Compositor>(display),
            seat: SeatState::new(),
            shm: ShmState::new::<Compositor>(display, Vec::new()),
            syncobj: None,
            xdg_activation: XdgActivationState::new::<Compositor>(display),
            xdg_foreign: XdgForeignState::new::<Compositor>(display),
            xdg_shell: XdgShellState::new::<Compositor>(display),
            xwayland_shell: XWaylandShellState::new::<Compositor>(display),
        }
    }
}

/// Lets a dialog of one program belong to a window of another one.
impl XdgForeignHandler for Compositor {
    fn xdg_foreign_state(&mut self) -> &mut XdgForeignState {
        &mut self.protocols.xdg_foreign
    }
}

smithay::delegate_dispatch2!(Compositor);
