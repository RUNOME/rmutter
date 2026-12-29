//! Shows the desktop in a window of another desktop.

use std::time::Duration;

use smithay::{
    backend::{
        egl::EGLDevice,
        renderer::{ImportDma, ImportMemWl, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    desktop::utils::send_frames_surface_tree,
    input::pointer::CursorImageStatus,
    output::{Mode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{
            LoopSignal,
            timer::{TimeoutAction, Timer},
        },
        winit::cursor::Cursor,
    },
    utils::{Physical, Size, Transform},
    wayland::dmabuf::DmabufFeedbackBuilder,
};
use tracing::{error, warn};

use crate::core::state::{Compositor, StartError};

const REFRESH_MHZ: i32 = 60_000;
const FRAME_TIME: Duration = Duration::from_micros(16_667);
/// Buffer age that draws the whole window, for when the old picture is unknown.
const REDRAW_EVERYTHING: usize = 0;
/// Color behind the wallpaper.
const BACKDROP: [f32; 4] = [0.0, 0.0, 0.0, 1.0];

pub(crate) struct NestedBackend {
    graphics: WinitGraphicsBackend<GlesRenderer>,
    damage: OutputDamageTracker,
    output: Output,
    /// Set until the next frame may be drawn.
    is_waiting: bool,
}

/// Ends the desktop when the event source that owns it goes away, as it does once the outer desktop is gone.
struct StopOnDrop(LoopSignal);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.stop();
        self.0.wakeup();
    }
}

fn mode(size: Size<i32, Physical>) -> Mode {
    Mode {
        size,
        refresh: REFRESH_MHZ,
    }
}

impl NestedBackend {
    /// Opens the window and makes it the screen of the desktop.
    pub fn start(state: &mut Compositor, scale: f64) -> Result<(), StartError> {
        let (mut graphics, events) =
            winit::init::<GlesRenderer>().map_err(|error| StartError::new("open a window", error))?;
        graphics.window().set_title("RNOME");
        let properties = PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "RNOME".into(),
            model: "Nested".into(),
            serial_number: String::new(),
        };
        let output = Output::new("nested".to_owned(), properties);
        output.create_global::<Compositor>(&state.display);
        let size = mode(graphics.window_size());
        output.change_current_state(
            Some(size),
            Some(Transform::Flipped180),
            Some(Scale::Fractional(scale)),
            Some((0, 0).into()),
        );
        output.set_preferred(size);
        share_graphics(state, graphics.renderer());
        state.output = Some(output.clone());
        state.backend = Some(Self {
            damage: OutputDamageTracker::from_output(&output),
            graphics,
            output,
            is_waiting: false,
        });
        let stop_on_drop = StopOnDrop(state.signal.clone());
        state
            .handle
            .insert_source(events, move |event, (), state| {
                let _owned_by_source = &stop_on_drop;
                state.nested_event(event);
            })
            .map_err(|error| StartError::new("listen to the window", error))?;
        state.queue_redraw();
        Ok(())
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        self.graphics.renderer()
    }

    /// Draws a frame when something changed and the last one has had its time.
    pub fn draw(&mut self, state: &mut Compositor) {
        if self.is_waiting || !state.input.needs_redraw {
            return;
        }
        state.input.needs_redraw = false;
        self.is_waiting = true;
        self.show_cursor(&state.cursor);
        let scale = self.output.current_scale().fractional_scale();
        let buffer_age = self.graphics.buffer_age().unwrap_or(REDRAW_EVERYTHING);
        let damage = &mut self.damage;
        let drawn = self
            .graphics
            .bind()
            .map_err(|error| error.to_string())
            .and_then(|(renderer, mut framebuffer)| {
                let elements = state.scene(renderer, scale);
                damage
                    .render_output(renderer, &mut framebuffer, buffer_age, &elements, BACKDROP)
                    .map(|result| result.damage.cloned())
                    .map_err(|error| error.to_string())
            });
        match drawn {
            Ok(Some(damage)) => {
                if let Err(error) = self.graphics.submit(Some(&damage)) {
                    warn!(%error, "Could not show a frame");
                }
            }
            Ok(None) => {}
            Err(error) => warn!(error, "Could not draw a frame"),
        }
        state.send_frames(&self.output);
        if state.is_shell_animating() {
            state.queue_redraw();
        }
        let next_frame = state
            .handle
            .insert_source(Timer::from_duration(FRAME_TIME), |_, (), state| {
                if let Some(backend) = &mut state.backend {
                    backend.is_waiting = false;
                }
                TimeoutAction::Drop
            });
        if let Err(error) = next_frame {
            error!(%error, "Could not schedule the next frame");
        }
    }

    /// Lets the outer desktop draw the pointer unless a program draws its own.
    fn show_cursor(&self, cursor: &CursorImageStatus) {
        let window = self.graphics.window();
        match cursor {
            CursorImageStatus::Named(icon) => {
                window.set_cursor(Cursor::Icon(*icon));
                window.set_cursor_visible(true);
            }
            CursorImageStatus::Hidden | CursorImageStatus::Surface(_) => window.set_cursor_visible(false),
        }
    }
}

/// Lets programs hand over pictures without copying them.
fn share_graphics(state: &mut Compositor, renderer: &mut GlesRenderer) {
    state.protocols.shm.update_formats(renderer.shm_formats());
    let formats = renderer.dmabuf_formats();
    let node = EGLDevice::device_for_display(renderer.egl_context().display())
        .and_then(|device| device.try_get_render_node())
        .ok()
        .flatten();
    let feedback = node.and_then(|node| DmabufFeedbackBuilder::new(node.dev_id(), formats.clone()).build().ok());
    let dmabuf = &mut state.protocols.dmabuf;
    match feedback {
        Some(feedback) => dmabuf.create_global_with_default_feedback::<Compositor>(&state.display, &feedback),
        None => dmabuf.create_global::<Compositor>(&state.display, formats),
    };
}

impl Compositor {
    fn nested_event(&mut self, event: WinitEvent) {
        match event {
            WinitEvent::Resized { size, .. } => {
                if let Some(output) = &self.output {
                    output.change_current_state(Some(mode(size)), None, None, None);
                    output.set_preferred(mode(size));
                    self.screen_changed();
                }
            }
            WinitEvent::Input(event) => self.process_input(event),
            WinitEvent::Redraw => self.queue_redraw(),
            WinitEvent::CloseRequested => self.quit(),
            WinitEvent::Focus(_) => {}
        }
    }

    /// Tells programs that they may draw again.
    fn send_frames(&self, output: &Output) {
        let time = self.start_time.elapsed();
        for managed in self.windows() {
            managed
                .window
                .send_frame(output, time, Some(Duration::ZERO), |_, _| Some(output.clone()));
        }
        let cursor = match &self.cursor {
            CursorImageStatus::Surface(surface) => Some(surface),
            _ => None,
        };
        for surface in cursor.into_iter().chain(&self.drag_icon) {
            send_frames_surface_tree(surface, output, time, Some(Duration::ZERO), |_, _| Some(output.clone()));
        }
    }
}
