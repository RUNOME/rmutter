//! Ways to reach a screen and input devices.

mod bridge;
pub(crate) mod native;
pub(crate) mod nested;

use std::time::Duration;

use smithay::{
    backend::{
        drm::DrmNode,
        renderer::{ImportDma, ImportMemWl, gles::GlesRenderer},
    },
    desktop::utils::send_frames_surface_tree,
    input::pointer::CursorImageStatus,
    output::Output,
    wayland::dmabuf::DmabufFeedbackBuilder,
    xwayland::X11Surface,
};

use self::{native::NativeBackend, nested::NestedBackend};
use crate::core::{state::Compositor, window::ManagedWindow};

/// The color behind everything.
pub(crate) const BACKDROP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

/// Where the desktop appears, with a scale that the user cannot change if one is given.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Display {
    /// In a window of another desktop.
    Window { scale: Option<f64> },
    /// On the screen of this computer.
    Screen { scale: Option<f64> },
}

pub(crate) enum Backend {
    Nested(Box<NestedBackend>),
    Native(Box<NativeBackend>),
}

impl Backend {
    pub fn renderer(&mut self) -> &mut GlesRenderer {
        match self {
            Backend::Nested(nested) => nested.renderer(),
            Backend::Native(native) => native.renderer(),
        }
    }

    /// Draws a frame when something changed and the last one has had its time.
    pub fn draw(&mut self, state: &mut Compositor) {
        match self {
            Backend::Nested(nested) => nested.draw(state),
            Backend::Native(native) => native.draw(state),
        }
    }
}

/// Lets programs hand over pictures without copying them.
fn share_graphics(state: &mut Compositor, renderer: &GlesRenderer, node: Option<DrmNode>) {
    state.protocols.shm.update_formats(renderer.shm_formats());
    let formats = renderer.dmabuf_formats();
    let feedback = node.and_then(|node| DmabufFeedbackBuilder::new(node.dev_id(), formats.clone()).build().ok());
    let dmabuf = &mut state.protocols.dmabuf;
    match feedback {
        Some(feedback) => dmabuf.create_global_with_default_feedback::<Compositor>(&state.display, &feedback),
        None => dmabuf.create_global::<Compositor>(&state.display, formats),
    };
}

impl Compositor {
    /// Tells the programs on a screen that they may draw again.
    fn send_frames(&self, output: &Output) {
        let time = self.start_time.elapsed();
        let is_here = |managed: &&ManagedWindow| self.output_of(managed) == Some(output);
        for managed in self.windows().filter(is_here) {
            managed
                .window
                .send_frame(output, time, Some(Duration::ZERO), |_, _| Some(output.clone()));
        }
        if self.output.as_ref() == Some(output) {
            for (surface, _) in self.shell_suggestions() {
                send_frames_surface_tree(&surface, output, time, Some(Duration::ZERO), |_, _| {
                    Some(output.clone())
                });
            }
        }
        // The pointer and what follows it draw at the pace of the screen they are on.
        if self.output_at(self.pointer.current_location()) != Some(output) {
            return;
        }
        let cursor = match &self.cursor {
            CursorImageStatus::Surface(surface) => Some(surface),
            _ => None,
        };
        let popups: Vec<_> = self.x11.popups.iter().filter_map(X11Surface::wl_surface).collect();
        for surface in cursor.into_iter().chain(&self.drag_icon).chain(&popups) {
            send_frames_surface_tree(surface, output, time, Some(Duration::ZERO), |_, _| Some(output.clone()));
        }
    }
}
