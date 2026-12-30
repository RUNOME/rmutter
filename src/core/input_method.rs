//! Starts the program that helps to type other languages.

use std::{
    os::{fd::OwnedFd, unix::net::UnixStream},
    process::Stdio,
    sync::Arc,
};

use smithay::reexports::wayland_server::backend::DisconnectReason;
use tracing::warn;

use super::state::{ClientState, Compositor};

/// Programs find their connection to the desktop in the open file with this number, which is the standard input.
const SOCKET_VARIABLE: (&str, &str) = ("WAYLAND_SOCKET", "0");

impl Compositor {
    /// Starts the chosen input method and ends the one before it.
    pub(super) fn start_input_method(&mut self) {
        if !self.can_start_programs() {
            return;
        }
        if let Some(previous) = self.input_method.take() {
            let backend = self.display.backend_handle();
            backend.kill_client(previous.id(), DisconnectReason::ConnectionClosed);
        }
        let command = self.preferences.input_method.clone();
        if command.is_empty() {
            return;
        }
        self.start_shell_text();
        // Its own connection proves which program it is, so no other one can read what the user types.
        let (own_end, its_end) = match UnixStream::pair() {
            Ok(ends) => ends,
            Err(error) => {
                warn!(%error, "Could not make a connection for the input method");
                return;
            }
        };
        let state = ClientState {
            is_input_method: true,
            ..ClientState::default()
        };
        match self.display.insert_client(own_end, Arc::new(state)) {
            Ok(client) => self.input_method = Some(client),
            Err(error) => {
                warn!(%error, "The input method could not connect");
                return;
            }
        }
        let (name, value) = SOCKET_VARIABLE;
        self.launch_with(&command, |command| {
            command.stdin(Stdio::from(OwnedFd::from(its_end))).env(name, value)
        });
    }
}
