//! Pictures of the screen.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Logical, Point, Rectangle, Transform},
};
use tracing::warn;

use super::{screens::area_of, state::Compositor};
use crate::backends::BACKDROP;

/// Everything on one screen except for the pointer.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Where the shell sees the screen.
    pub area: Rectangle<i32, Logical>,
    pub scale: f64,
    pub width_px: u32,
    pub height_px: u32,
    /// Four bytes for each pixel in rows from the top.
    pub pixels_rgba: Vec<u8>,
}

impl Compositor {
    /// Hands a picture of the screen at a position the shell sees to the shell as soon as nothing else is drawn.
    pub fn take_picture(&mut self, position: Point<f64, Logical>) {
        self.handle.insert_idle(move |state| {
            let Some(mut backend) = state.backend.take() else {
                return;
            };
            state.is_taking_picture = true;
            let picture = state.draw_picture(backend.renderer(), position);
            state.is_taking_picture = false;
            state.backend = Some(backend);
            match picture {
                Ok(picture) => {
                    state.with_shell(|shell, compositor| shell.picture_taken(compositor, picture));
                }
                Err(error) => warn!(%error, "Could not take a picture of the screen"),
            }
            state.queue_redraw();
        });
    }

    fn draw_picture(
        &mut self,
        renderer: &mut GlesRenderer,
        position: Point<f64, Logical>,
    ) -> Result<Picture, Box<dyn std::error::Error>> {
        // Every graphics driver can draw to this format and hand it back.
        const FORMAT: Fourcc = Fourcc::Abgr8888;
        let output = self
            .output_at(position + self.screen().loc.to_f64())
            .cloned()
            .ok_or("there is no screen")?;
        let mode = output.current_mode().ok_or("the screen shows nothing")?;
        let turned = output.current_transform();
        let scale = output.current_scale().fractional_scale();
        let size = turned.transform_size(mode.size);
        let buffer_size = size.to_logical(1).to_buffer(1, Transform::Normal);
        let elements = self.scene(renderer, &output);
        let mut texture: GlesTexture = renderer.create_buffer(FORMAT, buffer_size)?;
        let mut target = renderer.bind(&mut texture)?;
        let mut damage = OutputDamageTracker::new(size, scale, Transform::Normal);
        let drawn = damage.render_output(renderer, &mut target, 0, &elements, BACKDROP);
        drawn.map_err(|error| error.to_string())?.sync.wait()?;
        let copy = renderer.copy_framebuffer(&target, Rectangle::from_size(buffer_size), FORMAT)?;
        Ok(Picture {
            area: self.seen_by_shell(area_of(&output)),
            scale,
            width_px: u32::try_from(size.w)?,
            height_px: u32::try_from(size.h)?,
            pixels_rgba: renderer.map_texture(&copy)?.to_vec(),
        })
    }
}
