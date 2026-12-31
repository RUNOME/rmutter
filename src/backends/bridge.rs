//! Brings what the main graphics card draws to a screen on another card.

use smithay::{
    backend::{
        allocator::{
            Allocator, Fourcc, Modifier,
            dmabuf::{AsDmabuf, Dmabuf},
            gbm::GbmAllocator,
        },
        drm::DrmDeviceFd,
        renderer::{
            Bind, ImportDma, ImportMem,
            damage::OutputDamageTracker,
            element::{
                Kind, RenderElementStates,
                texture::{TextureRenderBuffer, TextureRenderElement},
            },
            gles::{GlesRenderer, GlesTexture},
        },
    },
    output::Output,
    utils::{Physical, Rectangle, Size, Transform},
};
use tracing::info;

use super::BACKDROP;
use crate::{
    compositor::FrameElement,
    core::capture::{FORMAT, buffer_size, create_texture, draw_into, size_px},
};

/// The one arrangement of pixels that all cards understand.
const SHARED_FORMAT: Fourcc = Fourcc::Xrgb8888;

/// How the pixels get from one card to the other.
enum Way {
    /// Both cards use the same memory.
    Shared(Dmabuf),
    /// The processor copies each picture, which always works.
    Copied(GlesTexture),
}

pub(super) struct Bridge {
    size: Size<i32, Physical>,
    damage: OutputDamageTracker,
    way: Way,
    /// The picture as the other card knows it.
    shown: TextureRenderBuffer<GlesTexture>,
    is_drawn: bool,
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Makes memory that both cards can use, or returns why there is none.
fn share(
    allocator: &GbmAllocator<DrmDeviceFd>,
    other: &mut GlesRenderer,
    size: Size<i32, Physical>,
) -> Result<(Dmabuf, GlesTexture), String> {
    let (width, height) = size_px(size)?;
    let mut allocator = allocator.clone();
    let buffer = allocator.create_buffer(width, height, SHARED_FORMAT, &[Modifier::Linear]);
    let buffer = buffer.map_err(text)?.export().map_err(text)?;
    let texture = other.import_dmabuf(&buffer, None).map_err(text)?;
    Ok((buffer, texture))
}

impl Bridge {
    /// Prepares pictures for a screen, from the card that draws to the card with the screen.
    pub fn new(
        output: &Output,
        (main, allocator): (&mut GlesRenderer, &GbmAllocator<DrmDeviceFd>),
        other: &mut GlesRenderer,
    ) -> Result<Self, String> {
        let size = output.current_mode().ok_or("the screen shows nothing")?.size;
        let shared = share(allocator, other, size).and_then(|(mut buffer, texture)| {
            main.bind(&mut buffer).map_err(text)?;
            Ok((buffer, texture))
        });
        let (way, texture) = match shared {
            Ok((buffer, texture)) => (Way::Shared(buffer), texture),
            Err(reason) => {
                info!(
                    reason,
                    name = output.name(),
                    "The processor copies pictures to this screen"
                );
                let (width, height) = size_px(size)?;
                let empty = vec![0; (width * height) as usize * 4];
                let texture = other.import_memory(&empty, FORMAT, buffer_size(size), false);
                (Way::Copied(create_texture(main, size)?), texture.map_err(text)?)
            }
        };
        Ok(Self {
            size,
            damage: OutputDamageTracker::from_output(output),
            way,
            shown: TextureRenderBuffer::from_texture(other, texture, 1, Transform::Normal, None),
            is_drawn: false,
        })
    }

    /// Draws what changed with the main card and gives it to the other one.
    pub fn draw(
        &mut self,
        main: &mut GlesRenderer,
        other: &mut GlesRenderer,
        elements: &[FrameElement],
    ) -> Result<RenderElementStates, String> {
        // The same memory is used for every picture, so it always holds the last one.
        let age = usize::from(self.is_drawn);
        let whole = Rectangle::from_size(buffer_size(self.size));
        let states = match &mut self.way {
            Way::Shared(buffer) => {
                let mut target = main.bind(buffer).map_err(text)?;
                let drawn = self.damage.render_output(main, &mut target, age, elements, BACKDROP);
                let drawn = drawn.map_err(text)?;
                // The other card does not know when this one is done.
                drawn.sync.wait().map_err(text)?;
                if drawn.damage.is_some() {
                    let changed = self.shown.render().draw(|_| Ok::<_, String>(vec![whole]));
                    changed?;
                }
                drawn.states
            }
            Way::Copied(texture) => {
                let mut copied = Ok(());
                let states = draw_into(
                    main,
                    (texture, self.size, BACKDROP),
                    (&mut self.damage, age),
                    elements,
                    |pixels| {
                        copied = self.shown.update_from_memory(other, pixels, whole, None).map_err(text);
                    },
                )?;
                copied?;
                states
            }
        };
        self.is_drawn = true;
        Ok(states)
    }

    /// Returns the picture for the card with the screen.
    pub fn element(&self) -> TextureRenderElement<GlesTexture> {
        TextureRenderElement::from_texture_render_buffer((0.0, 0.0), &self.shown, None, None, None, Kind::Unspecified)
    }
}
