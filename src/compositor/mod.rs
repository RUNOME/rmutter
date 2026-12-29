//! Turns what the shell wants to show into something the graphics card can draw.

pub(crate) mod cursor;

use rtk::{Canvas, Rect};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                AsRenderElements, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::RescaleRenderElement,
            },
            gles::GlesRenderer,
        },
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Physical, Point, Rectangle, Scale, Transform},
    wayland::compositor::with_states,
};
use tracing::warn;

use crate::core::{state::Compositor, window::WindowId};

/// A picture the shell drew, kept on the graphics card between frames.
#[derive(Clone, Debug)]
pub struct Texture {
    buffer: MemoryRenderBuffer,
    width_px: i32,
    height_px: i32,
}

impl Texture {
    pub fn new(canvas: &Canvas) -> Self {
        let (width_px, height_px) = (canvas.width_px() as i32, canvas.height_px() as i32);
        let buffer = MemoryRenderBuffer::from_slice(
            canvas.pixels(),
            Fourcc::Abgr8888,
            (width_px, height_px),
            1,
            Transform::Normal,
            None,
        );
        Self {
            buffer,
            width_px,
            height_px,
        }
    }
}

/// One thing on the screen.
#[derive(Clone, Debug)]
pub enum Actor {
    Texture {
        texture: Texture,
        rect: Rect,
        opacity: f32,
    },
    /// A live window whose frame is stretched over a rectangle.
    Window {
        id: WindowId,
        rect: Rect,
        opacity: f32,
    },
}

impl Actor {
    pub fn texture(texture: &Texture, rect: Rect) -> Self {
        Self::faded(texture, rect, 1.0)
    }

    pub fn faded(texture: &Texture, rect: Rect, opacity: f32) -> Self {
        Actor::Texture {
            texture: texture.clone(),
            rect,
            opacity,
        }
    }
}

render_elements! {
    pub(crate) SceneElement<=GlesRenderer>;
    Surface = WaylandSurfaceRenderElement<GlesRenderer>,
    Scaled = RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Texture = MemoryRenderBufferRenderElement<GlesRenderer>,
}

/// Sizes that differ less than this are drawn without scaling, which keeps text sharp.
const SCALE_TOLERANCE: f64 = 0.002;

fn physical(x: f32, y: f32, scale: f64) -> Point<i32, Physical> {
    Point::from((
        (f64::from(x) * scale).round() as i32,
        (f64::from(y) * scale).round() as i32,
    ))
}

impl Compositor {
    /// Returns everything on the screen, front to back.
    pub(crate) fn scene(&mut self, renderer: &mut GlesRenderer, scale: f64) -> Vec<SceneElement> {
        let mut elements = Vec::new();
        self.add_pointer_pictures(renderer, scale, &mut elements);
        let screen = self.screen().size;
        let screen = rtk::Size::new(screen.w as f32, screen.h as f32);
        let actors = self
            .with_shell(|shell, compositor| shell.paint(compositor, screen, scale as f32))
            .unwrap_or_default();
        for actor in &actors {
            match actor {
                Actor::Texture { texture, rect, opacity } => {
                    elements.extend(texture_element(renderer, texture, *rect, *opacity, scale));
                }
                Actor::Window { id, rect, opacity } => {
                    self.add_window_picture(renderer, *id, *rect, *opacity, scale, &mut elements);
                }
            }
        }
        elements
    }

    fn add_window_picture(
        &self,
        renderer: &mut GlesRenderer,
        id: WindowId,
        rect: Rect,
        opacity: f32,
        scale: f64,
        elements: &mut Vec<SceneElement>,
    ) {
        let Some(managed) = self.window(id) else {
            return;
        };
        let geometry = managed.window.geometry();
        let corner = physical(rect.x, rect.y, scale);
        let margin: Point<i32, Physical> = geometry.loc.to_f64().to_physical(scale).to_i32_round();
        let factor = f64::from(rect.width) / f64::from(geometry.size.w.max(1));
        let output_scale = Scale::from(scale);
        if (factor - 1.0).abs() < SCALE_TOLERANCE {
            let parts: Vec<SceneElement> =
                managed
                    .window
                    .render_elements(renderer, corner - margin, output_scale, opacity);
            elements.extend(parts);
            return;
        }
        let Some(surface) = managed.surface() else {
            return;
        };
        let parts: Vec<WaylandSurfaceRenderElement<GlesRenderer>> = render_elements_from_surface_tree(
            renderer,
            &surface,
            corner - margin,
            output_scale,
            opacity,
            Kind::Unspecified,
        );
        let scaled = parts
            .into_iter()
            .map(|part| RescaleRenderElement::from_element(part, corner, factor).into());
        elements.extend(scaled);
    }

    fn add_pointer_pictures(&mut self, renderer: &mut GlesRenderer, scale: f64, elements: &mut Vec<SceneElement>) {
        let position = self.pointer.current_location();
        if let (CursorImageStatus::Named(icon), Some(pictures)) = (&self.cursor, &mut self.cursor_pictures) {
            let picture = pictures.picture(*icon, scale);
            let corner: Point<i32, Physical> = position.to_physical(scale).to_i32_round() - picture.hotspot;
            let element = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                corner.to_f64(),
                &picture.buffer,
                None,
                None,
                Some(picture.size),
                Kind::Cursor,
            );
            match element {
                Ok(element) => elements.push(element.into()),
                Err(error) => warn!(%error, "Could not draw the pointer"),
            }
        }
        let mut add = |surface: &WlSurface, hotspot: Point<i32, smithay::utils::Logical>, kind: Kind| {
            let corner = (position - hotspot.to_f64()).to_physical(scale).to_i32_round();
            let parts: Vec<SceneElement> =
                render_elements_from_surface_tree(renderer, surface, corner, scale, 1.0, kind);
            elements.extend(parts);
        };
        if let CursorImageStatus::Surface(surface) = &self.cursor {
            let hotspot = with_states(surface, |states| {
                let attributes = states.data_map.get::<CursorImageSurfaceData>()?.lock().ok()?;
                Some(attributes.hotspot)
            });
            add(surface, hotspot.unwrap_or_default(), Kind::Cursor);
        }
        if let Some(icon) = &self.drag_icon {
            add(icon, Point::default(), Kind::Unspecified);
        }
    }
}

fn texture_element(
    renderer: &mut GlesRenderer,
    texture: &Texture,
    rect: Rect,
    opacity: f32,
    scale: f64,
) -> Option<SceneElement> {
    if rect.width < 1.0 || rect.height < 1.0 || opacity <= 0.0 {
        return None;
    }
    let source = Rectangle::from_size((f64::from(texture.width_px), f64::from(texture.height_px)).into());
    let size = (rect.width.round() as i32, rect.height.round() as i32);
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        physical(rect.x, rect.y, scale).to_f64(),
        &texture.buffer,
        Some(opacity),
        Some(source),
        Some(size.into()),
        Kind::Unspecified,
    )
    .inspect_err(|error| warn!(%error, "Could not draw part of the desktop"))
    .ok()
    .map(SceneElement::from)
}
