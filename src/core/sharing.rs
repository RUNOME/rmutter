//! Hands pictures of a screen or a window to the shell for as long as somebody watches them.

use std::time::{Duration, Instant};

use smithay::{
    backend::renderer::{
        damage::OutputDamageTracker,
        gles::{GlesRenderer, GlesTexture},
    },
    output::Output,
    reexports::calloop::timer::{TimeoutAction, Timer},
    utils::{Logical, Physical, Rectangle, Size, Transform},
};
use tracing::{error, warn};

use super::{
    capture::{create_texture, draw_into, size_px},
    screens::area_of,
    state::Compositor,
    window::{ManagedWindow, WindowId},
    windows::Hit,
};
use crate::{
    backends::{BACKDROP, Backend},
    compositor::{SceneElement, cursor::CursorPictures},
};

const MAX_FRAMES_PER_SECOND: u32 = 30;
/// Buffer age of a texture that still holds the last frame.
const LAST_FRAME: usize = 1;
/// Buffer age that draws everything.
const NO_FRAME: usize = 0;

/// What somebody may watch.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum ShareSource {
    /// A screen by its name.
    Screen(String),
    Window(WindowId),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ShareId(u64);

/// A screen that can be shared.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ScreenInfo {
    pub name: String,
    /// Where the shell sees the screen.
    pub area: Rectangle<i32, Logical>,
    pub is_main: bool,
}

/// One picture of what is shared.
pub struct Frame<'a> {
    pub width_px: u32,
    pub height_px: u32,
    /// Four bytes for each pixel in rows from the top.
    pub pixels_rgba: &'a [u8],
}

/// Takes the pictures of one share.
pub trait FrameSink {
    /// Returns whether somebody watches right now, because pictures cost time.
    fn is_wanted(&self) -> bool;

    fn show(&mut self, frame: Frame<'_>);

    /// Reports that the screen or window is gone and no picture follows.
    fn ended(&mut self);
}

/// The texture that the frames of one share are drawn into, one over the other.
struct Canvas {
    texture: GlesTexture,
    size: Size<i32, Physical>,
    scale: f64,
    damage: OutputDamageTracker,
    has_frame: bool,
}

struct Share {
    source: ShareSource,
    shows_pointer: bool,
    sink: Box<dyn FrameSink>,
    canvas: Option<Canvas>,
    /// Whether the desktop changed since the last frame.
    is_stale: bool,
    drawn_at: Option<Instant>,
}

#[derive(Default)]
pub(crate) struct Sharing {
    /// A share is missing from its place while it is drawn.
    shares: Vec<(ShareId, Option<Share>)>,
    last_id: u64,
    is_timer_set: bool,
    /// Pictures of the pointer when another desktop draws the real one.
    cursor_pictures: Option<CursorPictures>,
}

impl Sharing {
    /// Records that the desktop may look different now.
    pub fn desktop_changed(&mut self) {
        for share in self.shares.iter_mut().filter_map(|(_, share)| share.as_mut()) {
            share.is_stale = true;
        }
    }

    fn slot(&mut self, id: ShareId) -> Option<&mut Option<Share>> {
        let entry = self.shares.iter_mut().find(|(other, _)| *other == id);
        entry.map(|(_, share)| share)
    }
}

/// Returns the time until a frame may follow the last one.
fn until_next_frame(drawn_at: Option<Instant>, now: Instant) -> Duration {
    let frame_time = Duration::from_secs(1) / MAX_FRAMES_PER_SECOND;
    drawn_at.map_or(Duration::ZERO, |drawn_at| {
        frame_time.saturating_sub(now.saturating_duration_since(drawn_at))
    })
}

impl Canvas {
    fn new(renderer: &mut GlesRenderer, size: Size<i32, Physical>, scale: f64) -> Result<Self, String> {
        Ok(Self {
            texture: create_texture(renderer, size)?,
            size,
            scale,
            damage: OutputDamageTracker::new(size, scale, Transform::Normal),
            has_frame: false,
        })
    }

    /// Draws what changed and hands the picture over, unless it looks like the last one.
    fn draw(
        &mut self,
        renderer: &mut GlesRenderer,
        elements: &[SceneElement],
        sink: &mut dyn FrameSink,
    ) -> Result<(), String> {
        let age = if self.has_frame { LAST_FRAME } else { NO_FRAME };
        // A frame that fails halfway leaves the texture in an unknown state.
        self.has_frame = false;
        let (width_px, height_px) = size_px(self.size)?;
        draw_into(
            renderer,
            (&mut self.texture, self.size, BACKDROP),
            (&mut self.damage, age),
            elements,
            |pixels_rgba| {
                sink.show(Frame {
                    width_px,
                    height_px,
                    pixels_rgba,
                });
            },
        )?;
        self.has_frame = true;
        Ok(())
    }
}

impl Compositor {
    /// Lists the screens, starting with the main one.
    pub fn screens(&self) -> Vec<ScreenInfo> {
        self.outputs()
            .map(|output| ScreenInfo {
                name: output.name(),
                area: self.seen_by_shell(area_of(output)),
                is_main: self.output.as_ref() == Some(output),
            })
            .collect()
    }

    /// Returns the size of the pictures of a screen or window, or nothing when it is gone.
    pub fn share_size_px(&self, source: &ShareSource) -> Option<(u32, u32)> {
        size_px(self.extent_of(source)?.0).ok()
    }

    /// Sends pictures of a screen or window until the share is stopped or its source is gone.
    pub fn share(&mut self, source: ShareSource, shows_pointer: bool, sink: Box<dyn FrameSink>) -> ShareId {
        self.sharing.last_id += 1;
        let id = ShareId(self.sharing.last_id);
        let share = Share {
            source,
            shows_pointer,
            sink,
            canvas: None,
            is_stale: true,
            drawn_at: None,
        };
        self.sharing.shares.push((id, Some(share)));
        self.queue_redraw();
        id
    }

    pub fn stop_sharing(&mut self, id: ShareId) {
        self.sharing.shares.retain(|(other, _)| *other != id);
    }

    fn output_named(&self, name: &str) -> Option<&Output> {
        self.outputs().find(|output| output.name() == name)
    }

    /// Returns the size and scale of the pictures of a source.
    fn extent_of(&self, source: &ShareSource) -> Option<(Size<i32, Physical>, f64)> {
        match source {
            ShareSource::Screen(name) => {
                let output = self.output_named(name)?;
                let size = output.current_transform().transform_size(output.current_mode()?.size);
                Some((size, output.current_scale().fractional_scale()))
            }
            ShareSource::Window(id) => {
                let managed = self.window(*id)?;
                let scale = self.output_of(managed)?.current_scale().fractional_scale();
                Some((managed.frame().size.to_f64().to_physical(scale).to_i32_round(), scale))
            }
        }
    }

    /// Draws the shares that somebody watches and that have something new to show.
    pub(crate) fn draw_shares(&mut self, backend: &mut Backend) {
        let ids: Vec<ShareId> = self.sharing.shares.iter().map(|(id, _)| *id).collect();
        for id in ids {
            let Some(mut share) = self.sharing.slot(id).and_then(Option::take) else {
                continue;
            };
            let is_over = self.draw_share(backend, &mut share);
            if is_over {
                share.sink.ended();
                self.stop_sharing(id);
            } else if let Some(slot) = self.sharing.slot(id) {
                // The shell may have stopped the share while it was drawn.
                *slot = Some(share);
            }
        }
    }

    /// Returns whether the source is gone.
    fn draw_share(&mut self, backend: &mut Backend, share: &mut Share) -> bool {
        let Some((size, scale)) = self.extent_of(&share.source) else {
            return true;
        };
        if !share.sink.is_wanted() {
            // Whoever watches next needs a whole picture.
            share.canvas = None;
            share.is_stale = true;
            return false;
        }
        // No program may be seen while the desktop is locked, but its screens may.
        let is_hidden = self.is_locked && matches!(share.source, ShareSource::Window(_));
        if !share.is_stale || is_hidden || size.is_empty() {
            return false;
        }
        let now = Instant::now();
        let wait = until_next_frame(share.drawn_at, now);
        if !wait.is_zero() {
            self.draw_shares_after(wait);
            return false;
        }
        share.is_stale = false;
        share.drawn_at = Some(now);
        let renderer = backend.renderer();
        let elements = self.share_scene(renderer, share, scale);
        let is_same = |canvas: &Canvas| canvas.size == size && canvas.scale == scale;
        let canvas = share.canvas.take().filter(is_same);
        let canvas = canvas.map_or_else(|| Canvas::new(renderer, size, scale), Ok);
        let drawn = canvas.and_then(|mut canvas| {
            canvas.draw(renderer, &elements, share.sink.as_mut())?;
            Ok(canvas)
        });
        match drawn {
            Ok(canvas) => share.canvas = Some(canvas),
            Err(error) => warn!(error, "Could not draw a picture to share"),
        }
        false
    }

    /// Comes back to the shares after a while, because nothing else may happen until then.
    fn draw_shares_after(&mut self, delay: Duration) {
        if self.sharing.is_timer_set {
            return;
        }
        let timer = Timer::from_duration(delay);
        let set = self.handle.insert_source(timer, |_, (), state| {
            state.sharing.is_timer_set = false;
            TimeoutAction::Drop
        });
        match set {
            Ok(_) => self.sharing.is_timer_set = true,
            Err(error) => error!(%error, "Could not schedule the next shared picture"),
        }
    }

    /// Returns everything in the pictures of a share, front to back.
    fn share_scene(&mut self, renderer: &mut GlesRenderer, share: &Share, scale: f64) -> Vec<SceneElement> {
        let is_borrowing = share.shows_pointer && self.cursor_pictures.is_none();
        if is_borrowing {
            let pictures = self.sharing.cursor_pictures.take();
            self.cursor_pictures = Some(pictures.unwrap_or_else(CursorPictures::load));
        }
        let elements = match &share.source {
            ShareSource::Screen(name) => {
                let output = self.output_named(name).cloned();
                output.map(|output| self.scene(renderer, &output, share.shows_pointer))
            }
            ShareSource::Window(id) => {
                let shows_pointer = share.shows_pointer && self.is_pointer_over(*id);
                let frame = self.window(*id).map(ManagedWindow::frame);
                frame.map(|frame| self.window_scene(renderer, (*id, frame), scale, shows_pointer))
            }
        };
        if is_borrowing {
            self.sharing.cursor_pictures = self.cursor_pictures.take();
        }
        elements.unwrap_or_default()
    }

    /// Returns whether the pointer is over a part of a window that nothing covers.
    fn is_pointer_over(&self, id: WindowId) -> bool {
        match self.hit_at(self.pointer.current_location()) {
            Some(Hit::Surface(window, ..) | Hit::Frame(window, _)) => window == id,
            Some(Hit::Popup(..)) | None => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_keep_their_distance() {
        let start = Instant::now();
        assert_eq!(until_next_frame(None, start), Duration::ZERO);
        let soon = start + Duration::from_millis(10);
        assert_eq!(until_next_frame(Some(start), soon).as_millis(), 23);
        let late = start + Duration::from_millis(50);
        assert_eq!(until_next_frame(Some(start), late), Duration::ZERO);
    }
}
