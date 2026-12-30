//! Lets the input method help with text that is typed into the shell itself, such as a search.

use std::{collections::HashMap, error::Error, os::unix::net::UnixStream, sync::Arc};

use smithay::{
    backend::input::KeyState,
    desktop::{
        PopupManager, WindowSurfaceType,
        utils::{bbox_from_surface_tree, under_from_surface_tree},
    },
    input::keyboard::Keycode,
    reexports::{
        calloop::channel::{self, Event},
        wayland_server::{Client, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle},
    wayland::{input_method::InputMethodSeat, text_input::TextInputSeat},
};
use tracing::warn;

use super::{
    input::KeyUse,
    shell::{KeyPress, TypedText},
    state::{ClientState, Compositor},
    windows::Hit,
};
use crate::wayland::{
    input_method::beside_text,
    text_reader::{self, Report},
};

#[derive(Default)]
pub(crate) struct ShellText {
    /// The connection that takes text for the shell, once an input method was needed.
    client: Option<Client>,
    /// What has the keyboard while text goes to the shell.
    surface: Option<WlSurface>,
    is_active: bool,
    /// Keys the input method was asked about, which it gives back when it has no use for them.
    offered_keys: HashMap<Keycode, KeyPress>,
}

impl ShellText {
    /// Returns what gets the keyboard instead of a window.
    pub fn focus(&self) -> Option<&WlSurface> {
        self.surface.as_ref().filter(|_| self.is_active)
    }
}

impl Compositor {
    /// Prepares the shell for text from an input method.
    pub(super) fn start_shell_text(&mut self) {
        if self.shell_text.client.is_some() {
            return;
        }
        match self.connect_shell_text() {
            Ok(client) => self.shell_text.client = Some(client),
            Err(error) => warn!(%error, "Input methods do not work in the desktop's own search"),
        }
    }

    fn connect_shell_text(&mut self) -> Result<Client, Box<dyn Error>> {
        let (own_end, its_end) = UnixStream::pair()?;
        let (sender, reports) = channel::channel();
        let client = self.display.insert_client(own_end, Arc::new(ClientState::default()))?;
        self.handle
            .insert_source(reports, |event, (), state| {
                if let Event::Msg(report) = event {
                    state.follow_text_reader(report);
                }
            })
            .map_err(|error| error.error)?;
        text_reader::start(its_end, sender)?;
        Ok(client)
    }

    fn follow_text_reader(&mut self, report: Report) {
        match report {
            Report::Surface(number) => {
                let client = self.shell_text.client.as_ref();
                let surface = client.and_then(|client| client.object_from_protocol_id(&self.display, number).ok());
                self.shell_text.surface = surface;
            }
            Report::Typed(typed) if self.is_text_for_shell() => self.type_into_shell(typed),
            Report::Typed(_) => {}
        }
    }

    fn type_into_shell(&mut self, typed: TypedText) {
        self.with_shell(|shell, compositor| shell.text_typed(compositor, typed));
        self.queue_redraw();
    }

    /// Moves the keyboard between the windows and the shell when the shell starts or stops to take text.
    pub(super) fn follow_shell_text(&mut self) {
        let can_help = self.input_method.is_some() && self.shell_text.surface.is_some() && !self.is_locked;
        let is_active = can_help && self.shell_text_place().is_some();
        if is_active == self.shell_text.is_active {
            return;
        }
        self.shell_text.is_active = is_active;
        self.shell_text.offered_keys.clear();
        self.focus_again();
        if !is_active {
            self.type_into_shell(TypedText::default());
        }
    }

    /// Returns whether text from the input method goes to the shell now.
    pub(crate) fn is_text_for_shell(&self) -> bool {
        let focus = self.shell_text.focus();
        focus.is_some() && self.seat.text_input().focus().as_ref() == focus
    }

    /// Asks the input method about a key for the shell and returns whether it answers later.
    pub(super) fn offer_key(&mut self, code: Keycode, press: KeyPress) -> bool {
        let is_offered = self.is_text_for_shell() && self.seat.input_method().keyboard_grabbed();
        if is_offered {
            self.shell_text.offered_keys.insert(code, press);
        }
        is_offered
    }

    /// Takes back a key that the input method has no use for.
    pub(crate) fn key_returned(&mut self, code: Keycode, key_state: KeyState) {
        if key_state == KeyState::Released {
            return;
        }
        if let Some(press) = self.shell_text.offered_keys.remove(&code) {
            self.use_held_key(code, KeyUse::Shell(press));
        }
    }

    /// Returns the suggestions for text in the shell and where they are on the desktop.
    pub(crate) fn shell_suggestions(&self) -> Vec<(WlSurface, Point<i32, Logical>)> {
        let Some((surface, text)) = self.shell_text.focus().zip(self.shell_text_place()) else {
            return Vec::new();
        };
        let room = self.screen();
        let text = Rectangle::new(text.loc + room.loc, text.size);
        PopupManager::popups_for_surface(surface)
            .map(|(popup, _)| {
                let popup = popup.wl_surface().clone();
                let size = bbox_from_surface_tree(&popup, Point::<i32, Logical>::default()).size;
                let place = beside_text(text, size, room);
                (popup, place)
            })
            .collect()
    }

    /// Returns the suggestion for the shell at a position, which is in front of the shell.
    pub(super) fn suggestion_at(&self, position: Point<f64, Logical>) -> Option<Hit> {
        self.shell_suggestions().into_iter().find_map(|(popup, place)| {
            let (surface, start) = under_from_surface_tree(&popup, position, place, WindowSurfaceType::ALL)?;
            Some(Hit::Popup(surface, start.to_f64()))
        })
    }
}
