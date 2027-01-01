//! Notices programs that do not answer any more, so the user can end them.

use std::{collections::HashMap, process, time::Duration};

use smithay::{
    desktop::Window,
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        rustix::process::{Pid, Signal, kill_process},
        wayland_server::Resource,
    },
    utils::SERIAL_COUNTER,
    wayland::shell::{PingError, xdg::ShellClient},
    xwayland::{X11Surface, xwm::PingError as X11PingError},
};
use tracing::{info, warn};

use super::{state::Compositor, window::WindowId};

/// How long a program may take after a click into it, which can be while it loads something.
const PATIENCE: Duration = Duration::from_secs(10);
/// How long a program may take after it was asked to close.
const PATIENCE_TO_CLOSE: Duration = Duration::from_secs(5);

/// The windows whose programs were asked for an answer.
pub(super) type WaitingAnswers = HashMap<WindowId, RegistrationToken>;

/// Asks the program of a window for a sign of life and returns whether it can give one.
fn ask(window: &Window) -> bool {
    let serial = SERIAL_COUNTER.next_serial();
    if let Some(toplevel) = window.toplevel() {
        let asked = toplevel.client().send_ping(serial);
        // The answer to an earlier question is as good.
        return matches!(asked, Ok(()) | Err(PingError::PingAlreadyPending(_)));
    }
    let asked = window.x11_surface().map(|surface| surface.send_ping(serial.into()));
    matches!(asked, Some(Ok(()) | Err(X11PingError::PingAlreadyPending(_))))
}

impl Compositor {
    /// Waits for a sign of life after the user clicked into a window.
    pub(super) fn expect_answer(&mut self, id: WindowId) {
        self.expect_answer_within(id, PATIENCE);
    }

    /// Waits for a sign of life after a window was asked to close.
    pub(super) fn expect_closing(&mut self, id: WindowId) {
        if let Some(token) = self.waiting_answers.remove(&id) {
            self.handle.remove(token);
        }
        self.expect_answer_within(id, PATIENCE_TO_CLOSE);
    }

    fn expect_answer_within(&mut self, id: WindowId, patience: Duration) {
        if self.waiting_answers.contains_key(&id) || !self.window(id).is_some_and(|managed| ask(&managed.window)) {
            return;
        }
        let timer = self
            .handle
            .insert_source(Timer::from_duration(patience), move |_, (), state| {
                state.waiting_answers.remove(&id);
                if let Some(managed) = state.window(id) {
                    info!(app = managed.app_id(), "A program does not answer");
                    state.with_shell(|shell, compositor| shell.stopped_answering(compositor, id));
                    state.queue_redraw();
                }
                TimeoutAction::Drop
            });
        match timer {
            Ok(token) => drop(self.waiting_answers.insert(id, token)),
            Err(error) => warn!(%error, "Nobody notices whether a program answers"),
        }
    }

    fn windows_answered(&mut self, is_answered: impl Fn(&Window) -> bool) {
        let windows = self.windows.iter().filter(|managed| is_answered(&managed.window));
        let ids: Vec<WindowId> = windows.map(|managed| managed.id).collect();
        for id in ids {
            if let Some(token) = self.waiting_answers.remove(&id) {
                self.handle.remove(token);
            }
            self.with_shell(|shell, _| shell.answers_again(id));
        }
    }

    /// Hears from a program, which speaks for all of its windows.
    pub(crate) fn client_answered(&mut self, client: &ShellClient) {
        self.windows_answered(|window| window.toplevel().is_some_and(|toplevel| toplevel.client() == *client));
    }

    pub(crate) fn x11_window_answered(&mut self, surface: &X11Surface) {
        self.windows_answered(|window| window.x11_surface() == Some(surface));
    }

    /// Returns the process that shows a window.
    fn process_of(&self, window: &Window) -> Option<Pid> {
        let number = match window.x11_surface() {
            // The name that a window gives itself may belong to another process.
            Some(surface) => i32::try_from(surface.get_client_pid().ok()?).ok()?,
            None => {
                let client = window.toplevel()?.wl_surface().client()?;
                client.get_credentials(&self.display).ok()?.pid
            }
        };
        let is_other = u32::try_from(number).is_ok_and(|number| number != process::id());
        Pid::from_raw(number).filter(|_| number > 1 && is_other)
    }

    /// Ends the program of a window at once, which loses what is not saved.
    pub fn end_program(&mut self, id: WindowId) {
        let process = self.window(id).and_then(|managed| self.process_of(&managed.window));
        let Some(process) = process else {
            warn!("The program of a window is not known");
            return;
        };
        if let Err(error) = kill_process(process, Signal::KILL) {
            warn!(%error, "A program could not be ended");
        }
    }
}
