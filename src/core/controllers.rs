//! Notices the use of game controllers, which send nothing to the desktop otherwise.

use std::{
    fs::File,
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
    time::Instant,
};

use smithay::reexports::{
    calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic},
    rustix::fs::OFlags,
    udev::{Device, Enumerator, EventType, MonitorBuilder, MonitorSocket},
};
use tracing::{debug, warn};

use super::state::Compositor;

/// How the kernel lays out one event, with two numbers for the time before the rest.
const EVENT_BYTES: usize = size_of::<[usize; 2]>() + 8;
const KIND_OFFSET: usize = size_of::<[usize; 2]>();
const EVENTS_AT_ONCE: usize = 64;
const KIND_BUTTON: u16 = 1;
const KIND_AXIS: u16 = 3;
/// The axes of the directional pad, which rest exactly in the middle unlike worn sticks.
const PAD_AXES: std::ops::RangeInclusive<u16> = 0x10..=0x17;

/// Returns whether events show that somebody uses a controller.
fn is_use(events: &[u8]) -> bool {
    events.as_chunks::<EVENT_BYTES>().0.iter().any(|event| {
        let number = |offset: usize| u16::from_ne_bytes([event[KIND_OFFSET + offset], event[KIND_OFFSET + offset + 1]]);
        let (kind, code) = (number(0), number(2));
        kind == KIND_BUTTON || (kind == KIND_AXIS && PAD_AXES.contains(&code))
    })
}

fn is_controller(device: &Device) -> bool {
    device
        .property_value("ID_INPUT_JOYSTICK")
        .is_some_and(|value| value == "1")
}

/// Watches the controllers that are connected now and later.
pub(crate) fn watch(handle: &LoopHandle<'static, Compositor>) -> io::Result<()> {
    let monitor = MonitorBuilder::new()?.match_subsystem("input")?.listen()?;
    let source = Generic::new(monitor, Interest::READ, Mode::Level);
    handle
        .insert_source(source, |_, monitor, state| {
            follow_changes(monitor, &state.handle);
            Ok(PostAction::Continue)
        })
        .map_err(|error| io::Error::other(error.to_string()))?;
    let mut known = Enumerator::new()?;
    known.match_subsystem("input")?;
    for device in known.scan_devices()? {
        open(handle, &device);
    }
    Ok(())
}

fn follow_changes(monitor: &MonitorSocket, handle: &LoopHandle<'static, Compositor>) {
    for event in monitor.iter() {
        if event.event_type() == EventType::Add {
            open(handle, &event.device());
        }
    }
}

fn open(handle: &LoopHandle<'static, Compositor>, device: &Device) {
    let node = device.devnode().filter(|_| is_controller(device));
    let is_event_node = |node: &&Path| {
        let name = node.file_name().unwrap_or_default();
        name.to_string_lossy().starts_with("event")
    };
    let Some(node) = node.filter(is_event_node) else {
        return;
    };
    let opened = File::options()
        .read(true)
        .custom_flags((OFlags::NONBLOCK | OFlags::CLOEXEC).bits() as i32)
        .open(node);
    let file = match opened {
        Ok(file) => file,
        Err(error) => {
            warn!(%error, ?node, "The screen may turn off while this controller is used");
            return;
        }
    };
    debug!(?node, "Found a game controller");
    let watched = handle.insert_source(Generic::new(file, Interest::READ, Mode::Level), |_, file, state| {
        let mut events = [0; EVENT_BYTES * EVENTS_AT_ONCE];
        // Reading works on a shared file, and the event loop does not hand out more.
        let mut file: &File = file;
        match file.read(&mut events) {
            Ok(count) if is_use(&events[..count]) => state.note_use(),
            Ok(1..) => {}
            Err(error) if error.kind() == io::ErrorKind::WouldBlock => {}
            // The controller was unplugged.
            Ok(0) | Err(_) => return Ok(PostAction::Remove),
        }
        Ok(PostAction::Continue)
    });
    if let Err(error) = watched {
        warn!(%error, "The screen may turn off while a controller is used");
    }
}

impl Compositor {
    /// Remembers that somebody uses the computer right now.
    pub fn note_use(&mut self) {
        self.input.last_used = Instant::now();
        self.protocols.idle_notifier.notify_activity(&self.seat);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(kind: u16, code: u16) -> Vec<u8> {
        const VALUE: i32 = 1;
        let mut bytes = vec![0; KIND_OFFSET];
        bytes.extend(kind.to_ne_bytes());
        bytes.extend(code.to_ne_bytes());
        bytes.extend(VALUE.to_ne_bytes());
        bytes
    }

    #[test]
    fn buttons_count_but_worn_sticks_do_not() {
        const SOUTH_BUTTON: u16 = 0x130;
        const LEFT_STICK: u16 = 0;
        let stick = event(KIND_AXIS, LEFT_STICK);
        assert!(!is_use(&stick));
        assert!(!is_use(&event(0, 0)), "the end of a group of events is no use");
        assert!(is_use(&event(KIND_AXIS, 0x11)));
        assert!(is_use(&[stick, event(KIND_BUTTON, SOUTH_BUTTON)].concat()));
        assert!(!is_use(&[]));
    }
}
