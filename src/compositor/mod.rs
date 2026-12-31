//! Turns what the shell wants to show into something the graphics card can draw.

pub(crate) mod cursor;
mod inset;

use rtk::{Canvas, Rect};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                AsRenderElements, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
                utils::{CropRenderElement, RescaleRenderElement},
            },
            gles::GlesRenderer,
        },
    },
    input::pointer::{CursorImageStatus, CursorImageSurfaceData},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    render_elements,
    utils::{Logical, Physical, Point, Rectangle, Scale, Transform},
    wayland::compositor::with_states,
};
use tracing::warn;

use self::inset::InsetElement;
use crate::core::{
    capture::Picture,
    frame::TitleBar,
    screens::area_of,
    state::Compositor,
    window::{Placement, WindowId},
};

/// A picture the shell drew, kept on the graphics card between frames.
#[derive(Clone, Debug)]
pub struct Texture {
    buffer: MemoryRenderBuffer,
    width_px: i32,
    height_px: i32,
}

impl Texture {
    pub fn new(canvas: &Canvas) -> Self {
        let size_px = (canvas.width_px() as i32, canvas.height_px() as i32);
        Self::from_pixels(canvas.pixels(), size_px, Fourcc::Abgr8888)
    }

    /// Shows a picture that was taken.
    pub fn from_picture(picture: &Picture) -> Self {
        let format = if picture.is_opaque {
            Fourcc::Xbgr8888
        } else {
            Fourcc::Abgr8888
        };
        let size_px = (picture.width_px as i32, picture.height_px as i32);
        Self::from_pixels(&picture.pixels_rgba, size_px, format)
    }

    fn from_pixels(pixels: &[u8], (width_px, height_px): (i32, i32), format: Fourcc) -> Self {
        let size_px = (width_px, height_px);
        let buffer = MemoryRenderBuffer::from_slice(pixels, format, size_px, 1, Transform::Normal, None);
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
    Scaled = InsetElement<RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>>,
    Texture = MemoryRenderBufferRenderElement<GlesRenderer>,
}

render_elements! {
    /// Something on the screen, which the magnifier may have made larger.
    pub(crate) FrameElement<=GlesRenderer>;
    Whole = RescaleRenderElement<SceneElement>,
    /// Something on a screen that shows the picture of a main screen with another shape.
    Cropped = CropRenderElement<RescaleRenderElement<SceneElement>>,
}

/// Sizes that differ less than this are drawn without scaling, which keeps text sharp.
const SCALE_TOLERANCE: f64 = 0.002;

/// The part of the desktop that is drawn.
#[derive(Clone, Copy)]
struct View {
    origin: Point<i32, Logical>,
    scale: f64,
}

impl View {
    /// Returns where a position on the desktop lies in the picture.
    fn physical(self, x: f32, y: f32) -> Point<i32, Physical> {
        let position: Point<f64, Logical> = (f64::from(x), f64::from(y)).into();
        self.place(position)
    }

    fn place(self, position: Point<f64, Logical>) -> Point<i32, Physical> {
        (position - self.origin.to_f64()).to_physical(self.scale).to_i32_round()
    }
}

impl Compositor {
    /// Returns the pointer as if it were at another place, which the shell sees, on a picture that starts somewhere.
    pub(crate) fn pointer_at(
        &mut self,
        renderer: &mut GlesRenderer,
        origin: Point<i32, Logical>,
        scale: f64,
        place: Point<f64, Logical>,
    ) -> Vec<SceneElement> {
        let place = place + self.screen().loc.to_f64();
        let shift = self.pointer.current_location() - place;
        let view = View {
            origin: origin + shift.to_i32_round(),
            scale,
        };
        let mut elements = Vec::new();
        self.add_pointer_pictures(renderer, view, &mut elements);
        elements
    }

    /// Returns what a screen shows now, which the magnifier enlarges around the pointer.
    pub(crate) fn frame(&mut self, renderer: &mut GlesRenderer, output: &Output) -> Vec<FrameElement> {
        let elements = self.scene(renderer, output, true);
        let area = area_of(output);
        let pointer = self.pointer.current_location();
        let is_enlarged = area.to_f64().contains(pointer);
        let factor = if is_enlarged { self.magnification } else { 1.0 };
        let view = View {
            origin: area.loc,
            scale: output.current_scale().fractional_scale(),
        };
        let center = view.place(pointer);
        let enlarged = elements
            .into_iter()
            .map(|element| RescaleRenderElement::from_element(element, center, factor));
        if !self.mirrors.contains(output) {
            return enlarged.map(FrameElement::from).collect();
        }
        // The margins beside the picture stay black, whatever the desktop has next to the main screen.
        let main = self.screen();
        let corner = view.place(main.loc.to_f64());
        let picture = Rectangle::new(corner, main.size.to_f64().to_physical(view.scale).to_i32_round());
        enlarged
            .filter_map(|element| CropRenderElement::from_element(element, view.scale, picture))
            .map(FrameElement::from)
            .collect()
    }

    /// Returns everything on one screen, front to back.
    pub(crate) fn scene(
        &mut self,
        renderer: &mut GlesRenderer,
        output: &Output,
        shows_pointer: bool,
    ) -> Vec<SceneElement> {
        let mut elements = Vec::new();
        let area = area_of(output);
        let scale = output.current_scale().fractional_scale();
        let view = View {
            origin: area.loc,
            scale,
        };
        if shows_pointer {
            self.add_pointer_pictures(renderer, view, &mut elements);
        }
        if !self.shell_has_keyboard() {
            self.add_x11_popups(renderer, view, &mut elements);
        }
        let is_mirror = self.mirrors.contains(output);
        let is_main = is_mirror || self.output.as_ref() == Some(output);
        let area = self.seen_by_shell(area);
        let view = View {
            origin: area.loc,
            scale,
        };
        if is_main {
            for (surface, place) in self.shell_suggestions() {
                let corner = view.place(place.to_f64());
                let parts =
                    render_elements_from_surface_tree(renderer, &surface, corner, scale, 1.0, Kind::Unspecified);
                elements.extend(scaled_parts(parts, corner, 1.0, scale));
            }
        }
        let actors = self
            .with_shell(|shell, compositor| {
                if is_main {
                    let size = compositor.screen().size;
                    let main_scale = compositor.output.as_ref().map(Output::current_scale);
                    // Mirrors take the pictures of the main screen, because new ones would replace those.
                    let scale = main_scale.map_or(scale, |scale| scale.fractional_scale());
                    shell.paint(compositor, rtk::Size::new(size.w as f32, size.h as f32), scale as f32)
                } else {
                    shell.paint_other_screen(compositor, area, scale as f32)
                }
            })
            .unwrap_or_default();
        for actor in &actors {
            match actor {
                Actor::Texture { texture, rect, opacity } => {
                    elements.extend(texture_element(renderer, texture, *rect, *opacity, view));
                }
                // No mistake of the shell may show a program on a locked desktop.
                Actor::Window { .. } if self.is_locked => {}
                Actor::Window { id, rect, opacity } => {
                    self.add_title_bar(renderer, *id, *rect, *opacity, view, &mut elements);
                    self.add_window_picture(renderer, *id, *rect, *opacity, view, &mut elements);
                }
            }
        }
        elements
    }

    /// Returns a window with its frame and nothing behind it, front to back.
    pub(crate) fn window_scene(
        &mut self,
        renderer: &mut GlesRenderer,
        (id, frame): (WindowId, Rectangle<i32, Logical>),
        scale: f64,
        shows_pointer: bool,
    ) -> Vec<SceneElement> {
        let mut elements = Vec::new();
        let view = View {
            origin: frame.loc,
            scale,
        };
        if shows_pointer {
            self.add_pointer_pictures(renderer, view, &mut elements);
        }
        let place = frame.to_f64();
        let rect = Rect::new(
            place.loc.x as f32,
            place.loc.y as f32,
            place.size.w as f32,
            place.size.h as f32,
        );
        self.add_title_bar(renderer, id, rect, 1.0, view, &mut elements);
        self.add_window_picture(renderer, id, rect, 1.0, view, &mut elements);
        elements
    }

    /// Adds the menus and tooltips of X11 programs.
    fn add_x11_popups(&self, renderer: &mut GlesRenderer, view: View, elements: &mut Vec<SceneElement>) {
        for popup in self.x11.popups.iter().rev() {
            if let Some(surface) = popup.wl_surface() {
                let (corner, scale) = (view.place(popup.last_configure().loc.to_f64()), view.scale);
                let parts =
                    render_elements_from_surface_tree(renderer, &surface, corner, scale, 1.0, Kind::Unspecified);
                elements.extend(scaled_parts(parts, corner, 1.0, scale));
            }
        }
    }

    fn add_title_bar(
        &mut self,
        renderer: &mut GlesRenderer,
        id: WindowId,
        rect: Rect,
        opacity: f32,
        view: View,
        elements: &mut Vec<SceneElement>,
    ) {
        let Some(managed) = self.window(id).filter(|managed| managed.title_bar_height() > 0) else {
            return;
        };
        let width = managed.frame().size.w as f32;
        let height = managed.title_bar_height() as f32 * rect.width / width.max(1.0);
        let title_bar = TitleBar {
            window: id,
            title: managed.title(),
            width,
            is_active: self.focused_window() == Some(id),
            fills_area: managed.placement() != Placement::Floating,
            can_resize: managed.can_resize(),
            hovered: self
                .input
                .hovered_frame
                .and_then(|(window, part)| (window == id).then_some(part)),
        };
        let texture = self.with_shell(|shell, _| shell.title_bar(title_bar, view.scale as f32));
        if let Some(texture) = texture {
            let place = Rect::new(rect.x, rect.y, rect.width, height);
            elements.extend(texture_element(renderer, &texture, place, opacity, view));
        }
    }

    fn add_window_picture(
        &self,
        renderer: &mut GlesRenderer,
        id: WindowId,
        rect: Rect,
        opacity: f32,
        view: View,
        elements: &mut Vec<SceneElement>,
    ) {
        let Some(managed) = self.window(id) else {
            return;
        };
        let geometry = managed.window.geometry();
        let frame = managed.frame();
        let shrink = rect.width / frame.size.w.max(1) as f32;
        let title_bar_height = managed.title_bar_height() as f32 * shrink;
        let corner = view.physical(rect.x, rect.y + title_bar_height);
        let scale = view.scale;
        let margin: Point<i32, Physical> = geometry.loc.to_f64().to_physical(scale).to_i32_round();
        let factor = f64::from(rect.width) / f64::from(geometry.size.w.max(1));
        let output_scale = Scale::from(scale);
        if (factor - 1.0).abs() < SCALE_TOLERANCE {
            let parts = managed
                .window
                .render_elements(renderer, corner - margin, output_scale, opacity);
            elements.extend(scaled_parts(parts, corner, 1.0, scale));
            return;
        }
        let Some(surface) = managed.surface() else {
            return;
        };
        let parts = render_elements_from_surface_tree(
            renderer,
            &surface,
            corner - margin,
            output_scale,
            opacity,
            Kind::Unspecified,
        );
        elements.extend(scaled_parts(parts, corner, factor, scale));
    }

    fn add_pointer_pictures(&mut self, renderer: &mut GlesRenderer, view: View, elements: &mut Vec<SceneElement>) {
        let position = self.pointer.current_location();
        let scale = view.scale;
        // Fingers need no pointer.
        let is_shown = !self.input.is_touched;
        if let (true, CursorImageStatus::Named(icon), Some(pictures)) =
            (is_shown, &self.cursor, &mut self.cursor_pictures)
        {
            let picture = pictures.picture(*icon, scale);
            let corner: Point<i32, Physical> = view.place(position) - picture.hotspot;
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
        let mut add = |surface: &WlSurface, hotspot: Point<i32, Logical>, kind: Kind| {
            let corner = view.place(position - hotspot.to_f64());
            let parts: Vec<SceneElement> =
                render_elements_from_surface_tree(renderer, surface, corner, scale, 1.0, kind);
            elements.extend(parts);
        };
        if let (true, CursorImageStatus::Surface(surface)) = (is_shown, &self.cursor) {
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

/// Scales the parts of a window around its corner.
fn scaled_parts(
    parts: Vec<WaylandSurfaceRenderElement<GlesRenderer>>,
    corner: Point<i32, Physical>,
    factor: f64,
    output_scale: f64,
) -> impl Iterator<Item = SceneElement> {
    let fits_pixels = factor == 1.0 && output_scale == 1.0;
    parts.into_iter().map(move |part| {
        if fits_pixels {
            SceneElement::from(part)
        } else {
            let scaled = RescaleRenderElement::from_element(part, corner, factor);
            InsetElement::new(scaled, output_scale).into()
        }
    })
}

fn texture_element(
    renderer: &mut GlesRenderer,
    texture: &Texture,
    rect: Rect,
    opacity: f32,
    view: View,
) -> Option<SceneElement> {
    if rect.width < 1.0 || rect.height < 1.0 || opacity <= 0.0 {
        return None;
    }
    let source = Rectangle::from_size((f64::from(texture.width_px), f64::from(texture.height_px)).into());
    let size = (rect.width.round() as i32, rect.height.round() as i32);
    MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        view.physical(rect.x, rect.y).to_f64(),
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
