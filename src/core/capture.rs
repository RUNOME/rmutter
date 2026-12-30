//! Pictures of the screen.

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{RenderElement, RenderElementStates},
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Buffer, Logical, Physical, Point, Rectangle, Size, Transform},
};
use tracing::warn;

use super::{screens::area_of, state::Compositor};
use crate::backends::BACKDROP;

/// Every graphics driver can draw to this format and hand it back.
pub(crate) const FORMAT: Fourcc = Fourcc::Abgr8888;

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
    ///
    /// The pointer is only on the picture if there is a place for it.
    pub fn take_picture(&mut self, position: Point<f64, Logical>, pointer: Option<Point<f64, Logical>>) {
        self.handle.insert_idle(move |state| {
            let Some(mut backend) = state.backend.take() else {
                return;
            };
            let picture = state.draw_picture(backend.renderer(), position, pointer);
            state.backend = Some(backend);
            if let Err(error) = &picture {
                warn!(%error, "Could not take a picture of the screen");
            }
            state.with_shell(|shell, compositor| shell.picture_taken(compositor, picture.ok()));
            state.queue_redraw();
        });
    }

    fn draw_picture(
        &mut self,
        renderer: &mut GlesRenderer,
        position: Point<f64, Logical>,
        pointer: Option<Point<f64, Logical>>,
    ) -> Result<Picture, Box<dyn std::error::Error>> {
        let output = self
            .output_at(position + self.screen().loc.to_f64())
            .cloned()
            .ok_or("there is no screen")?;
        let mode = output.current_mode().ok_or("the screen shows nothing")?;
        let scale = output.current_scale().fractional_scale();
        let size = output.current_transform().transform_size(mode.size);
        let (width_px, height_px) = size_px(size)?;
        let mut elements = pointer.map_or_else(Vec::new, |place| self.pointer_at(renderer, &output, place));
        elements.extend(self.scene(renderer, &output, false));
        let mut texture = create_texture(renderer, size)?;
        let mut damage = OutputDamageTracker::new(size, scale, Transform::Normal);
        let mut pixels_rgba = Vec::new();
        draw_into(renderer, (&mut texture, size), (&mut damage, 0), &elements, |pixels| {
            pixels_rgba = pixels.to_vec();
        })?;
        Ok(Picture {
            area: self.seen_by_shell(area_of(&output)),
            scale,
            width_px,
            height_px,
            pixels_rgba,
        })
    }
}

pub(crate) fn buffer_size(size: Size<i32, Physical>) -> Size<i32, Buffer> {
    size.to_logical(1).to_buffer(1, Transform::Normal)
}

pub(crate) fn size_px(size: Size<i32, Physical>) -> Result<(u32, u32), String> {
    let number = |length: i32| u32::try_from(length).map_err(|error| error.to_string());
    Ok((number(size.w)?, number(size.h)?))
}

pub(crate) fn create_texture(renderer: &mut GlesRenderer, size: Size<i32, Physical>) -> Result<GlesTexture, String> {
    let texture = renderer.create_buffer(FORMAT, buffer_size(size));
    texture.map_err(|error| error.to_string())
}

/// Draws what changed since the texture was used last and hands its pixels over, unless nothing did.
pub(crate) fn draw_into<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    (texture, size): (&mut GlesTexture, Size<i32, Physical>),
    (damage, age): (&mut OutputDamageTracker, usize),
    elements: &[E],
    take: impl FnOnce(&[u8]),
) -> Result<RenderElementStates, String> {
    let mut target = renderer.bind(texture).map_err(|error| error.to_string())?;
    let drawn = damage.render_output(renderer, &mut target, age, elements, BACKDROP);
    let drawn = drawn.map_err(|error| error.to_string())?;
    if drawn.damage.is_none() {
        return Ok(drawn.states);
    }
    drawn.sync.wait().map_err(|error| error.to_string())?;
    let whole = Rectangle::from_size(buffer_size(size));
    let copy = renderer.copy_framebuffer(&target, whole, FORMAT);
    let copy = copy.map_err(|error| error.to_string())?;
    take(renderer.map_texture(&copy).map_err(|error| error.to_string())?);
    Ok(drawn.states)
}
