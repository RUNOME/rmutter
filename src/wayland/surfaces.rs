//! Surfaces, their pictures and what has the input focus.

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        input::InputTime,
        renderer::{
            ImportDma,
            utils::{on_commit_buffer_handler, with_renderer_surface_state},
        },
    },
    desktop::PopupKind,
    input::{Seat, SeatHandler, SeatState, keyboard::LedState, pointer::CursorImageStatus, tablet::TabletSeatHandler},
    reexports::calloop::Interest,
    reexports::wayland_server::{
        Client, Resource,
        protocol::{wl_buffer::WlBuffer, wl_pointer::WlPointer, wl_surface::WlSurface},
    },
    utils::{Logical, Point},
    wayland::{
        buffer::BufferHandler,
        compositor::{
            BufferAssignment, CompositorClientState, CompositorHandler, CompositorState, SurfaceAttributes,
            add_blocker, add_pre_commit_hook, get_parent, is_sync_subsurface, with_states,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier, get_dmabuf},
        drm_syncobj::{DrmSyncobjCachedState, DrmSyncobjHandler, DrmSyncobjState},
        fractional_scale::FractionalScaleHandler,
        output::OutputHandler,
        pointer_warp::PointerWarpHandler,
        seat::WaylandFocus,
        selection::{data_device::set_data_device_focus, primary_selection::set_primary_focus},
        shm::{ShmHandler, ShmState},
    },
    xwayland::XWaylandClientData,
};
use tracing::warn;

use crate::{
    core::{
        state::{ClientState, Compositor},
        windows::Hit,
    },
    x11::{KeyboardFocus, PointerFocus},
};

impl BufferHandler for Compositor {
    fn buffer_destroyed(&mut self, _buffer: &WlBuffer) {}
}

impl CompositorHandler for Compositor {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.protocols.compositor
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(xwayland) = client.get_data::<XWaylandClientData>() {
            return &xwayland.compositor_state;
        }
        &client
            .get_data::<ClientState>()
            .expect("every client is created with its state")
            .compositor
    }

    fn new_surface(&mut self, surface: &WlSurface) {
        add_pre_commit_hook::<Self, _>(surface, |state, _, surface| {
            state.wait_for_picture(surface);
            state.follow_picture_time(surface);
        });
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        if !is_sync_subsurface(surface) {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            self.root_committed(&root);
        }
        self.popups.commit(surface);
        self.popup_committed(surface);
        self.queue_redraw();
    }
}

impl Compositor {
    /// Holds back a commit until the graphics card has finished drawing its picture.
    fn wait_for_picture(&mut self, surface: &WlSurface) {
        let (finish_point, dmabuf) = with_states(surface, |states| {
            let mut sync = states.cached_state.get::<DrmSyncobjCachedState>();
            let finish_point = sync.pending().acquire_point.clone();
            let mut attributes = states.cached_state.get::<SurfaceAttributes>();
            let dmabuf = match attributes.pending().buffer.as_ref() {
                Some(BufferAssignment::NewBuffer(buffer)) => get_dmabuf(buffer).cloned().ok(),
                _ => None,
            };
            (finish_point, dmabuf)
        });
        let (Some(dmabuf), Some(client)) = (dmabuf, surface.client()) else {
            return;
        };
        let resume = move |state: &mut Compositor| {
            let display = state.display.clone();
            state.client_compositor_state(&client).blocker_cleared(state, &display);
        };
        if let Some((blocker, source)) = finish_point.and_then(|point| point.generate_blocker().ok()) {
            let resume = resume.clone();
            let is_watched = self.handle.insert_source(source, move |(), (), state| {
                resume(state);
                Ok(())
            });
            if is_watched.is_ok() {
                add_blocker(surface, blocker);
            }
        } else if let Ok((blocker, source)) = dmabuf.generate_blocker(Interest::READ) {
            let is_watched = self.handle.insert_source(source, move |(), _, state| {
                resume(state);
                Ok(())
            });
            if is_watched.is_ok() {
                add_blocker(surface, blocker);
            }
        }
    }

    /// Handles a commit of a window, including its first and last picture.
    /// Reacts to a new picture of a window, or to the first one of a window that just got its surface.
    pub(crate) fn root_committed(&mut self, root: &WlSurface) {
        let Some(id) = self.window_of(root) else {
            return;
        };
        let Some(managed) = self.window(id) else {
            return;
        };
        let is_mapped = managed.is_mapped;
        managed.window.on_commit();
        let needs_configure = managed
            .window
            .toplevel()
            .is_some_and(|toplevel| !toplevel.is_initial_configure_sent());
        let has_picture = with_renderer_surface_state(root, |state| state.buffer().is_some()).unwrap_or(false);
        match (is_mapped, has_picture) {
            (false, true) => self.map_window(id),
            (true, false) => self.unmap_window(id),
            (true, true) => self.window_drawn(id),
            (false, false) if needs_configure => self.send_first_configure(id),
            (false, false) => {}
        }
    }

    fn popup_committed(&mut self, surface: &WlSurface) {
        match self.popups.find_popup(surface) {
            Some(PopupKind::Xdg(popup)) if !popup.is_initial_configure_sent() => {
                if let Err(error) = popup.send_configure() {
                    warn!(%error, "Could not place a popup");
                }
            }
            Some(PopupKind::InputMethod(popup)) => self.place_suggestions(&popup),
            Some(PopupKind::Xdg(_)) | None => {}
        }
    }
}

impl ShmHandler for Compositor {
    fn shm_state(&self) -> &ShmState {
        &self.protocols.shm
    }
}

impl DmabufHandler for Compositor {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.protocols.dmabuf
    }

    fn dmabuf_imported(&mut self, _global: &DmabufGlobal, dmabuf: Dmabuf, notifier: ImportNotifier) {
        let is_usable = self
            .backend
            .as_mut()
            .is_some_and(|backend| backend.renderer().import_dmabuf(&dmabuf, None).is_ok());
        if !is_usable {
            notifier.failed();
        } else if let Err(error) = notifier.successful::<Self>() {
            warn!(%error, "A program left before its picture was accepted");
        }
    }
}

impl FractionalScaleHandler for Compositor {
    fn new_fractional_scale(&mut self, surface: WlSurface) {
        self.suggest_scale(&surface);
    }
}

impl SeatHandler for Compositor {
    type KeyboardFocus = KeyboardFocus;
    type PointerFocus = PointerFocus;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.protocols.seat
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focus: Option<&KeyboardFocus>) {
        let surface = focus.and_then(WaylandFocus::wl_surface);
        let client = surface.and_then(|surface| self.display.get_client(surface.id()).ok());
        set_data_device_focus(&self.display, seat, client.clone());
        set_primary_focus(&self.display, seat, client);
        self.offer_shortcuts();
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, leds: LedState) {
        self.with_native(|_, native| native.show_leds(leds));
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor = image;
        self.queue_redraw();
    }
}

impl DrmSyncobjHandler for Compositor {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.protocols.syncobj.as_mut()
    }
}

impl TabletSeatHandler for Compositor {
    type ToolFocus = WlSurface;
}

impl OutputHandler for Compositor {}

impl PointerWarpHandler for Compositor {
    /// Moves the pointer for a program that has it already, as far as its window goes.
    fn warp_pointer(
        &mut self,
        surface: WlSurface,
        _pointer: WlPointer,
        place: Point<f64, Logical>,
        _serial: smithay::utils::Serial,
    ) {
        let origin_at = |position| match self.hit_at(position) {
            Some(Hit::Surface(_, found, origin)) if found == surface => Some(origin),
            _ => None,
        };
        let target = origin_at(self.pointer.current_location()).map(|origin| origin + place);
        if let Some(target) = target.filter(|target| origin_at(*target).is_some()) {
            self.pointer_moved(target, InputTime::now());
        }
    }
}
