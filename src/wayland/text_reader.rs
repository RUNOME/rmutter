//! A small Wayland program inside the desktop that receives the text an input method makes for the shell.

use std::{io, os::unix::net::UnixStream, thread};

use smithay::reexports::calloop::channel::Sender;
use tracing::warn;
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_compositor::WlCompositor, wl_registry::WlRegistry, wl_seat::WlSeat, wl_surface::WlSurface},
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{ContentHint, ContentPurpose, Event, ZwpTextInputV3},
};

use crate::core::shell::TypedText;

type ReaderError = Box<dyn std::error::Error>;

#[derive(Debug)]
pub(crate) enum Report {
    /// The number of the surface that takes the keyboard for the shell.
    Surface(u32),
    Typed(TypedText),
}

struct Reader {
    reports: Sender<Report>,
    /// Text that counts once the desktop says that it is complete.
    pending: TypedText,
}

impl Reader {
    fn report(&self, report: Report) {
        if self.reports.send(report).is_err() {
            warn!("The desktop no longer takes text from the input method");
        }
    }
}

delegate_noop!(Reader: WlCompositor);
delegate_noop!(Reader: ZwpTextInputManagerV3);
delegate_noop!(Reader: ignore WlSeat);
delegate_noop!(Reader: ignore WlSurface);

impl Dispatch<WlRegistry, GlobalListContents> for Reader {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Reader {
    fn event(
        reader: &mut Self,
        text_input: &ZwpTextInputV3,
        event: Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            Event::Enter { .. } => {
                reader.pending = TypedText::default();
                text_input.enable();
                text_input.set_content_type(ContentHint::None, ContentPurpose::Normal);
                text_input.commit();
            }
            Event::PreeditString { text, .. } => reader.pending.unfinished = text.unwrap_or_default(),
            Event::CommitString { text } => reader.pending.finished = text.unwrap_or_default(),
            Event::Done { .. } => {
                let typed = std::mem::take(&mut reader.pending);
                reader.report(Report::Typed(typed));
            }
            _ => {}
        }
    }
}

/// Reads text until the desktop ends.
fn read(stream: UnixStream, reports: Sender<Report>) -> Result<(), ReaderError> {
    let connection = Connection::from_socket(stream)?;
    let (globals, mut events) = registry_queue_init::<Reader>(&connection)?;
    let queue = events.handle();
    let compositor: WlCompositor = globals.bind(&queue, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&queue, 1..=1, ())?;
    let manager: ZwpTextInputManagerV3 = globals.bind(&queue, 1..=1, ())?;
    let surface = compositor.create_surface(&queue, ());
    let _text_input = manager.get_text_input(&seat, &queue, ());
    let mut reader = Reader {
        reports,
        pending: TypedText::default(),
    };
    events.roundtrip(&mut reader)?;
    reader.report(Report::Surface(surface.id().protocol_id()));
    loop {
        events.blocking_dispatch(&mut reader)?;
    }
}

/// Starts to read text on a thread of its own, because the desktop has to answer meanwhile.
pub(crate) fn start(stream: UnixStream, reports: Sender<Report>) -> io::Result<()> {
    let run = move || {
        if let Err(error) = read(stream, reports) {
            warn!(%error, "The desktop no longer takes text from input methods");
        }
    };
    thread::Builder::new().name("text-reader".to_owned()).spawn(run)?;
    Ok(())
}
