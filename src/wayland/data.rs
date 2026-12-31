//! Clipboard, drag and drop, and requests to come to the front.

use std::{fs::File, io::Write, os::fd::OwnedFd, sync::Arc, thread, time::Instant};

use smithay::{
    input::{
        Seat,
        dnd::{DnDGrab, DndGrabHandler, DndTarget, GrabType, Source},
        pointer::Focus,
    },
    reexports::wayland_server::protocol::{wl_data_device_manager::DndAction, wl_surface::WlSurface},
    utils::{Logical, Point, Serial},
    wayland::{
        selection::{
            SelectionHandler, SelectionSource, SelectionTarget,
            data_device::{DataDeviceHandler, DataDeviceState, WaylandDndGrabHandler, set_data_device_selection},
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
        },
        xdg_activation::{XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData},
    },
};

use tracing::{debug, warn};

use crate::core::state::Compositor;

/// Who answers when a program pastes something that no Wayland program copied.
#[derive(Clone, Debug)]
pub enum SelectionOwner {
    X11,
    Shell(Arc<Vec<u8>>),
}

/// How long a request to come to the front stays valid.
const ACTIVATION_TOKEN_SECONDS: u64 = 10;

impl SelectionHandler for Compositor {
    type SelectionUserData = SelectionOwner;

    fn new_selection(&mut self, target: SelectionTarget, source: Option<SelectionSource>, _seat: Seat<Self>) {
        self.x11
            .offer_selection(target, source.map(|source| source.mime_types()));
    }

    fn send_selection(
        &mut self,
        target: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        owner: &SelectionOwner,
    ) {
        match owner {
            SelectionOwner::X11 => self.x11.send_selection(target, mime_type, fd),
            SelectionOwner::Shell(bytes) => write_selection(bytes.clone(), fd),
        }
    }
}

/// Hands a selection of the shell to a program, which may read as slowly as it wants.
pub(crate) fn write_selection(bytes: Arc<Vec<u8>>, fd: OwnedFd) {
    let started = thread::Builder::new().name("clipboard".to_owned()).spawn(move || {
        if let Err(error) = File::from(fd).write_all(&bytes) {
            debug!(%error, "A program stopped reading the clipboard");
        }
    });
    if let Err(error) = started {
        warn!(%error, "The clipboard could not be handed over");
    }
}

impl Compositor {
    /// Puts something on the clipboard that programs can paste.
    pub fn copy(&mut self, mime_type: &str, bytes: Arc<Vec<u8>>) {
        let mime_types = vec![mime_type.to_owned()];
        self.x11
            .offer_selection(SelectionTarget::Clipboard, Some(mime_types.clone()));
        let owner = SelectionOwner::Shell(bytes);
        set_data_device_selection(&self.display, &self.seat, mime_types, owner);
    }
}

impl DataDeviceHandler for Compositor {
    fn data_device_state(&mut self) -> &mut DataDeviceState {
        &mut self.protocols.data_device
    }

    /// Lets the Ctrl and Shift keys decide whether dragged things are copied or moved.
    fn action_choice(&mut self, available: DndAction, preferred: DndAction) -> DndAction {
        let keys = self.keyboard.modifier_state();
        let wanted = match (keys.ctrl, keys.shift) {
            (true, _) => DndAction::Copy,
            (false, true) => DndAction::Move,
            (false, false) => preferred,
        };
        [wanted, preferred, DndAction::Copy, DndAction::Move]
            .into_iter()
            .find(|action| !action.is_empty() && available.contains(*action))
            .unwrap_or(DndAction::empty())
    }
}

impl PrimarySelectionHandler for Compositor {
    fn primary_selection_state(&mut self) -> &mut PrimarySelectionState {
        &mut self.protocols.primary_selection
    }
}

impl WaylandDndGrabHandler for Compositor {
    fn dnd_requested<S: Source>(
        &mut self,
        source: S,
        icon: Option<WlSurface>,
        seat: Seat<Self>,
        serial: Serial,
        kind: GrabType,
    ) {
        let pointer = self.pointer.clone();
        match (kind, pointer.grab_start_data()) {
            (GrabType::Pointer, Some(start)) => {
                self.drag_icon = icon;
                let grab = DnDGrab::new_pointer(&self.display.clone(), start, source, seat);
                pointer.set_grab(self, grab, serial, Focus::Keep);
            }
            _ => source.cancel(),
        }
    }
}

impl DndGrabHandler for Compositor {
    fn dropped(
        &mut self,
        _target: Option<DndTarget<'_, Self>>,
        _is_accepted: bool,
        _seat: Seat<Self>,
        _position: Point<f64, Logical>,
    ) {
        self.drag_icon = None;
        self.queue_redraw();
    }
}

/// Marks tokens of programs that the desktop itself started for the user.
struct FromDesktop;

impl Compositor {
    /// Returns what lets a program that starts now show its window over the others.
    pub fn new_start_token(&mut self) -> String {
        let tokens = &mut self.protocols.xdg_activation;
        tokens.retain_tokens(|_, data| data.timestamp.elapsed().as_secs() < ACTIVATION_TOKEN_SECONDS);
        let data = XdgActivationTokenData::default();
        data.user_data.insert_if_missing_threadsafe(|| FromDesktop);
        let (token, _) = tokens.create_external_token(data);
        token.to_string()
    }

    /// Lets the next window that asks for it come to the front, because the user chose something in another program.
    pub fn expect_window(&mut self) {
        self.window_expected_at = Some(Instant::now());
    }
}

impl XdgActivationHandler for Compositor {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.protocols.xdg_activation
    }

    /// Brings a window to the front only when the request follows from something the user did.
    fn request_activation(&mut self, _token: XdgActivationToken, data: XdgActivationTokenData, surface: WlSurface) {
        let last_input = [self.keyboard.last_enter(), self.pointer.last_enter()];
        let follows_input = data
            .serial
            .as_ref()
            .is_some_and(|(serial, _)| last_input.iter().flatten().any(|last| serial.is_no_older_than(last)));
        let is_recent = data.timestamp.elapsed().as_secs() < ACTIVATION_TOKEN_SECONDS;
        let is_from_desktop = data.user_data.get::<FromDesktop>().is_some();
        let is_expected = self
            .window_expected_at
            .is_some_and(|time| time.elapsed().as_secs() < ACTIVATION_TOKEN_SECONDS);
        if (follows_input || is_from_desktop || is_expected)
            && is_recent
            && let Some(id) = self.window_of(&surface)
        {
            self.window_expected_at = None;
            self.activate_window(id);
        }
    }
}
