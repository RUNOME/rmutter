//! The Wayland protocols programs can use.

pub(crate) mod data;
mod decoration;
mod idle;
pub(crate) mod input_method;
mod shortcuts;
mod surfaces;
pub(crate) mod text_reader;
pub(crate) mod timing;
mod xdg_shell;

use smithay::{
    input::SeatState,
    reexports::{calloop::LoopHandle, wayland_server::DisplayHandle},
    utils::{ClockSource, Monotonic},
    wayland::{
        alpha_modifier::AlphaModifierState,
        commit_timing::CommitTimingManagerState,
        compositor::CompositorState,
        content_type::ContentTypeState,
        cursor_shape::CursorShapeManagerState,
        dmabuf::DmabufState,
        drm_syncobj::DrmSyncobjState,
        fifo::FifoManagerState,
        fixes::FixesState,
        fractional_scale::FractionalScaleManagerState,
        idle_inhibit::IdleInhibitManagerState,
        idle_notify::IdleNotifierState,
        input_method::InputMethodManagerState,
        keyboard_shortcuts_inhibit::KeyboardShortcutsInhibitState,
        output::OutputManagerState,
        pointer_constraints::PointerConstraintsState,
        pointer_gestures::PointerGesturesState,
        pointer_warp::PointerWarpManager,
        presentation::PresentationState,
        relative_pointer::RelativePointerManagerState,
        selection::{data_device::DataDeviceState, primary_selection::PrimarySelectionState},
        shell::xdg::dialog::{XdgDialogHandler, XdgDialogState},
        shell::xdg::{XdgShellState, decoration::XdgDecorationState},
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        tablet_manager::TabletManagerState,
        text_input::TextInputManagerState,
        viewporter::ViewporterState,
        virtual_keyboard::VirtualKeyboardManagerState,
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
    pub idle_notifier: IdleNotifierState<Compositor>,
    pub primary_selection: PrimarySelectionState,
    pub seat: SeatState<Compositor>,
    pub shm: ShmState,
    pub shortcuts_inhibit: KeyboardShortcutsInhibitState,
    /// Lets programs say when their pictures are finished, if the graphics card supports it.
    pub syncobj: Option<DrmSyncobjState>,
    pub xdg_activation: XdgActivationState,
    pub xdg_foreign: XdgForeignState,
    pub xdg_shell: XdgShellState,
    pub xwayland_shell: XWaylandShellState,
}

impl Protocols {
    pub fn new(display: &DisplayHandle, handle: &LoopHandle<'static, Compositor>) -> Self {
        AlphaModifierState::new::<Compositor>(display);
        CommitTimingManagerState::new::<Compositor>(display);
        ContentTypeState::new::<Compositor>(display);
        CursorShapeManagerState::new::<Compositor>(display);
        FifoManagerState::new::<Compositor>(display);
        FixesState::new::<Compositor>(display);
        FractionalScaleManagerState::new::<Compositor>(display);
        IdleInhibitManagerState::new::<Compositor>(display);
        InputMethodManagerState::new::<Compositor, _>(display, input_method::may_use_keys);
        OutputManagerState::new_with_xdg_output::<Compositor>(display);
        PointerConstraintsState::new::<Compositor>(display);
        PointerGesturesState::new::<Compositor>(display);
        PointerWarpManager::new::<Compositor>(display);
        PresentationState::new::<Compositor>(display, Monotonic::ID as u32);
        RelativePointerManagerState::new::<Compositor>(display);
        SinglePixelBufferState::new::<Compositor>(display);
        TabletManagerState::new::<Compositor>(display);
        TextInputManagerState::new::<Compositor>(display);
        ViewporterState::new::<Compositor>(display);
        XdgDecorationState::new::<Compositor>(display);
        XdgDialogState::new::<Compositor>(display);
        VirtualKeyboardManagerState::new::<Compositor, _>(display, input_method::may_use_keys);
        Self {
            compositor: CompositorState::new::<Compositor>(display),
            data_device: DataDeviceState::new::<Compositor>(display),
            dmabuf: DmabufState::new(),
            idle_notifier: IdleNotifierState::new(display, handle.clone()),
            primary_selection: PrimarySelectionState::new::<Compositor>(display),
            seat: SeatState::new(),
            shm: ShmState::new::<Compositor>(display, Vec::new()),
            shortcuts_inhibit: KeyboardShortcutsInhibitState::new::<Compositor>(display),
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

/// Windows say for themselves whether they are questions, which is read when it matters.
impl XdgDialogHandler for Compositor {}

smithay::delegate_dispatch2!(Compositor);
