//! Pointer pictures from the installed theme, for when no other desktop draws the pointer.

use std::{collections::HashMap, env, fs};

use rtk::{Canvas, Color, Point as ShellPoint, Size as ShellSize};
use smithay::{
    backend::{allocator::Fourcc, renderer::element::memory::MemoryRenderBuffer},
    input::pointer::CursorIcon,
    utils::{Logical, Physical, Point, Size, Transform},
};
use xcursor::{
    CursorTheme,
    parser::{Image, parse_xcursor},
};

pub(crate) const DEFAULT_SIZE_PX: u32 = 24;
const PIXEL_BYTES: usize = 4;

/// A pointer ready to be drawn at one scale.
#[derive(Clone)]
pub(crate) struct CursorPicture {
    pub buffer: MemoryRenderBuffer,
    pub size: Size<i32, Logical>,
    /// The spot of the picture that points.
    pub hotspot: Point<i32, Physical>,
}

pub(crate) struct CursorPictures {
    theme: CursorTheme,
    size_px: u32,
    /// Pictures by shape and by the bits of their scale.
    loaded: HashMap<(CursorIcon, u64), CursorPicture>,
}

impl CursorPictures {
    pub fn load() -> Self {
        let name = env::var("XCURSOR_THEME").unwrap_or_else(|_| "Adwaita".to_owned());
        let size = env::var("XCURSOR_SIZE").ok().and_then(|size| size.parse().ok());
        Self {
            theme: CursorTheme::load(&name),
            size_px: size.unwrap_or(DEFAULT_SIZE_PX),
            loaded: HashMap::new(),
        }
    }

    pub fn picture(&mut self, icon: CursorIcon, scale: f64) -> CursorPicture {
        let key = (icon, scale.to_bits());
        if let Some(picture) = self.loaded.get(&key) {
            return picture.clone();
        }
        let picture = self
            .image(icon, scale)
            .map_or_else(|| dot(scale), |image| from_image(&image, scale));
        self.loaded.insert(key, picture.clone());
        picture
    }

    /// Returns the picture of the theme that fits a scale best.
    pub fn image(&self, icon: CursorIcon, scale: f64) -> Option<Image> {
        let size_px = (f64::from(self.size_px) * scale).round() as u32;
        let mut names = std::iter::once(icon.name())
            .chain(icon.alt_names().iter().copied())
            .chain(["default", "left_ptr"]);
        let path = names.find_map(|name| self.theme.load_icon(name))?;
        let images = parse_xcursor(&fs::read(path).ok()?)?;
        images.into_iter().min_by_key(|image| image.size.abs_diff(size_px))
    }
}

/// Adds empty pixels to the right and below so the picture fills whole desktop pixels and is never stretched.
fn from_image(image: &Image, scale: f64) -> CursorPicture {
    let whole = |length_px: u32| (f64::from(length_px) / scale).ceil() as i32;
    let size = Size::<i32, Logical>::from((whole(image.width), whole(image.height)));
    let buffer_size: Size<i32, Physical> = size.to_f64().to_physical(scale).to_i32_round();
    let width_px = (buffer_size.w as usize).max(image.width as usize);
    let height_px = (buffer_size.h as usize).max(image.height as usize);
    let row_bytes = width_px * PIXEL_BYTES;
    let mut pixels = vec![0; row_bytes * height_px];
    let image_row_bytes = image.width.max(1) as usize * PIXEL_BYTES;
    for (target, source) in pixels
        .chunks_exact_mut(row_bytes)
        .zip(image.pixels_rgba.chunks_exact(image_row_bytes))
    {
        target[..image_row_bytes].copy_from_slice(source);
    }
    let buffer_size = (width_px as i32, height_px as i32);
    CursorPicture {
        buffer: MemoryRenderBuffer::from_slice(&pixels, Fourcc::Abgr8888, buffer_size, 1, Transform::Normal, None),
        size,
        hotspot: (image.xhot as i32, image.yhot as i32).into(),
    }
}

/// Draws a plain pointer for computers without a pointer theme.
fn dot(scale: f64) -> CursorPicture {
    const SIZE: f32 = 16.0;
    const RADIUS: f32 = 6.0;
    const EDGE_WIDTH: f32 = 1.5;
    let mut canvas = Canvas::new(ShellSize::new(SIZE, SIZE), scale as f32);
    let center = ShellPoint::new(SIZE / 2.0, SIZE / 2.0);
    canvas.fill_circle(center, RADIUS, Color::BLACK);
    canvas.fill_circle(center, RADIUS - EDGE_WIDTH, Color::WHITE);
    let buffer_size = (canvas.width_px() as i32, canvas.height_px() as i32);
    CursorPicture {
        buffer: MemoryRenderBuffer::from_slice(
            canvas.pixels(),
            Fourcc::Abgr8888,
            buffer_size,
            1,
            Transform::Normal,
            None,
        ),
        size: (SIZE as i32, SIZE as i32).into(),
        hotspot: (buffer_size.0 / 2, buffer_size.1 / 2).into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fills_whole_desktop_pixels() {
        let image = Image {
            size: 25,
            width: 25,
            height: 25,
            xhot: 3,
            yhot: 4,
            delay: 0,
            pixels_rgba: vec![u8::MAX; 25 * 25 * PIXEL_BYTES],
            pixels_argb: Vec::new(),
        };
        let picture = from_image(&image, 1.25);
        assert_eq!(picture.size, (20, 20).into());
        assert_eq!(picture.hotspot, (3, 4).into());
    }

    #[test]
    fn a_missing_theme_still_gives_a_pointer() {
        let picture = dot(2.0);
        assert_eq!(picture.hotspot, (16, 16).into());
    }
}
