//! Tells programs when their pictures were shown and keeps those waiting that draw ahead.

use std::{sync::PoisonError, time::Duration};

use smithay::{
    backend::renderer::element::RenderElementStates,
    desktop::utils::{OutputPresentationFeedback, surface_presentation_feedback_flags_from_states},
    output::Output,
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Client, Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Clock, Monotonic, Time},
    wayland::{
        commit_timing::{CommitTimerBarrierStateUserData, CommitTimerStateUserData},
        compositor::{CompositorHandler, SurfaceData, with_states},
        fifo::FifoBarrierCachedState,
    },
};
use tracing::warn;

use crate::core::{state::Compositor, window::ManagedWindow};

/// Lets the next picture of a surface through that waited for this one.
fn release_next_picture(states: &SurfaceData) -> bool {
    let barrier = states
        .cached_state
        .get::<FifoBarrierCachedState>()
        .current()
        .barrier
        .take();
    if let Some(barrier) = &barrier {
        barrier.signal();
    }
    barrier.is_some()
}

/// Lets the pictures of a surface through whose time has come.
fn release_due_pictures(states: &SurfaceData, now: Time<Monotonic>) -> bool {
    let Some(timers) = states.data_map.get::<CommitTimerBarrierStateUserData>() else {
        return false;
    };
    timers.lock().unwrap_or_else(PoisonError::into_inner).signal_until(now)
}

impl Compositor {
    /// Applies pictures of a program that do not have to wait any longer.
    fn pictures_released(&mut self, client: &Client) {
        let display = self.display.clone();
        self.client_compositor_state(client).blocker_cleared(self, &display);
    }

    /// Lets programs on a screen show the picture after the one that was just drawn.
    pub(crate) fn release_pictures(&mut self, output: &Output) {
        let mut clients: Vec<Client> = Vec::new();
        let is_here = |managed: &&ManagedWindow| self.output_of(managed) == Some(output);
        for managed in self.windows().filter(is_here) {
            managed.window.with_surfaces(|surface, states| {
                if release_next_picture(states) {
                    clients.extend(surface.client());
                }
            });
        }
        for client in clients {
            self.pictures_released(&client);
        }
    }

    /// Wakes up at the time a program chose for its next picture.
    pub(super) fn follow_picture_time(&mut self, surface: &WlSurface) {
        let wanted = with_states(surface, |states| {
            let timer = states.data_map.get::<CommitTimerStateUserData>()?;
            timer.borrow().timestamp
        });
        let Some(wanted) = wanted else {
            return;
        };
        let now = Clock::<Monotonic>::new().now();
        let wait = Time::elapsed(&now, Time::from(wanted));
        let surface = surface.clone();
        let started = self
            .handle
            .insert_source(Timer::from_duration(wait), move |_, (), state| {
                let now = Clock::<Monotonic>::new().now();
                if surface.is_alive()
                    && with_states(&surface, |states| release_due_pictures(states, now))
                    && let Some(client) = surface.client()
                {
                    state.pictures_released(&client);
                }
                TimeoutAction::Drop
            });
        if let Err(error) = started {
            warn!(%error, "A program may wait too long with its next picture");
        }
    }

    /// Collects who wants to know when the frame that was just drawn is on the screen.
    pub(crate) fn frame_listeners(&self, output: &Output, drawn: &RenderElementStates) -> OutputPresentationFeedback {
        let mut listeners = OutputPresentationFeedback::new(output);
        let is_here = |managed: &&ManagedWindow| self.output_of(managed) == Some(output);
        for managed in self.visible_windows().filter(is_here) {
            managed.window.take_presentation_feedback(
                &mut listeners,
                |_, _| Some(output.clone()),
                |surface, _| surface_presentation_feedback_flags_from_states(surface, None, drawn),
            );
        }
        listeners
    }
}

/// Returns how long a screen shows one frame.
pub(crate) fn frame_time(output: &Output) -> Duration {
    const MILLIHERTZ_PER_HERTZ: f64 = 1000.0;
    const USUAL_REFRESH_MHZ: i32 = 60_000;
    let refresh_mhz = output
        .current_mode()
        .map_or(USUAL_REFRESH_MHZ, |mode| mode.refresh.max(1));
    Duration::from_secs_f64(MILLIHERTZ_PER_HERTZ / f64::from(refresh_mhz))
}
