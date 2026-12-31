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

use super::{screens::area_of, state::Compositor, window::WindowId};
use crate::{backends::BACKDROP, compositor::SceneElement};

/// Every graphics driver can draw to this format and hand it back.
pub(crate) const FORMAT: Fourcc = Fourcc::Abgr8888;

/// Everything on one screen, or one window.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// Where the shell sees the screen or window.
    pub area: Rectangle<i32, Logical>,
    pub scale: f64,
    pub width_px: u32,
    pub height_px: u32,
    /// Four bytes for each pixel in rows from the top.
    pub pixels_rgba: Vec<u8>,
    /// Whether nothing is see-through, unlike the corners of a window.
    pub is_opaque: bool,
}

/// What a picture is drawn from.
struct Subject {
    area: Rectangle<i32, Logical>,
    size: Size<i32, Physical>,
    scale: f64,
    elements: Vec<SceneElement>,
    is_opaque: bool,
}

type AnyError = Box<dyn std::error::Error>;

impl Subject {
    fn draw(self, renderer: &mut GlesRenderer) -> Result<Picture, AnyError> {
        const NOTHING_BEHIND: [f32; 4] = [0.0; 4];
        let background = if self.is_opaque { BACKDROP } else { NOTHING_BEHIND };
        let (width_px, height_px) = size_px(self.size)?;
        let mut texture = create_texture(renderer, self.size)?;
        let mut damage = OutputDamageTracker::new(self.size, self.scale, Transform::Normal);
        let mut pixels_rgba = Vec::new();
        let target = (&mut texture, self.size, background);
        draw_into(renderer, target, (&mut damage, 0), &self.elements, |pixels| {
            pixels_rgba = pixels.to_vec();
        })?;
        Ok(Picture {
            area: self.area,
            scale: self.scale,
            width_px,
            height_px,
            pixels_rgba,
            is_opaque: self.is_opaque,
        })
    }
}

impl Compositor {
    /// Hands a picture of the screen at a position the shell sees to the shell as soon as nothing else is drawn.
    ///
    /// The pointer is only on the picture if there is a place for it.
    pub fn take_picture(&mut self, position: Point<f64, Logical>, pointer: Option<Point<f64, Logical>>) {
        self.draw_later(move |state, renderer| state.screen_subject(renderer, position, pointer));
    }

    /// Hands a picture of a window to the shell, without anything that is before or behind it.
    pub fn take_window_picture(&mut self, id: WindowId, pointer: Option<Point<f64, Logical>>) {
        self.draw_later(move |state, renderer| state.window_subject(renderer, id, pointer));
    }

    fn draw_later(&mut self, find: impl FnOnce(&mut Self, &mut GlesRenderer) -> Result<Subject, AnyError> + 'static) {
        self.handle.insert_idle(move |state| {
            let Some(mut backend) = state.backend.take() else {
                return;
            };
            let renderer = backend.renderer();
            let picture = find(state, renderer).and_then(|subject| subject.draw(renderer));
            state.backend = Some(backend);
            if let Err(error) = &picture {
                warn!(%error, "Could not take a picture of the screen");
            }
            state.with_shell(|shell, compositor| shell.picture_taken(compositor, picture.ok()));
            state.queue_redraw();
        });
    }

    fn screen_subject(
        &mut self,
        renderer: &mut GlesRenderer,
        position: Point<f64, Logical>,
        pointer: Option<Point<f64, Logical>>,
    ) -> Result<Subject, AnyError> {
        let output = self
            .output_at(position + self.screen().loc.to_f64())
            .cloned()
            .ok_or("there is no screen")?;
        let mode = output.current_mode().ok_or("the screen shows nothing")?;
        let scale = output.current_scale().fractional_scale();
        let mut elements = pointer.map_or_else(Vec::new, |place| {
            self.pointer_at(renderer, area_of(&output).loc, scale, place)
        });
        elements.extend(self.scene(renderer, &output, false));
        Ok(Subject {
            area: self.seen_by_shell(area_of(&output)),
            size: output.current_transform().transform_size(mode.size),
            scale,
            elements,
            is_opaque: true,
        })
    }

    fn window_subject(
        &mut self,
        renderer: &mut GlesRenderer,
        id: WindowId,
        pointer: Option<Point<f64, Logical>>,
    ) -> Result<Subject, AnyError> {
        let managed = self.window(id).ok_or("the window is gone")?;
        let frame = managed.frame();
        let output = self.output_of(managed).ok_or("the window is on no screen")?;
        let scale = output.current_scale().fractional_scale();
        let area = self.seen_by_shell(frame);
        let pointer = pointer.filter(|place| area.to_f64().contains(*place));
        let mut elements = pointer.map_or_else(Vec::new, |place| self.pointer_at(renderer, frame.loc, scale, place));
        elements.extend(self.window_scene(renderer, (id, frame), scale, false));
        Ok(Subject {
            area,
            size: frame.size.to_f64().to_physical(scale).to_i32_round(),
            scale,
            elements,
            is_opaque: false,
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

/// Draws what changed over a background since the texture was used last and hands its pixels over, unless nothing did.
pub(crate) fn draw_into<E: RenderElement<GlesRenderer>>(
    renderer: &mut GlesRenderer,
    (texture, size, background): (&mut GlesTexture, Size<i32, Physical>, [f32; 4]),
    (damage, age): (&mut OutputDamageTracker, usize),
    elements: &[E],
    take: impl FnOnce(&[u8]),
) -> Result<RenderElementStates, String> {
    let mut target = renderer.bind(texture).map_err(|error| error.to_string())?;
    let drawn = damage.render_output(renderer, &mut target, age, elements, background);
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
