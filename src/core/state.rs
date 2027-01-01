//! The state shared by every part of the compositor.

use std::{
    fmt,
    process::{Child, Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};

use smithay::{
    backend::input::InputTime,
    desktop::PopupManager,
    input::{
        Seat,
        keyboard::{KeyboardHandle, XkbConfig},
        pointer::{CursorImageStatus, MotionEvent, PointerHandle},
    },
    output::Output,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, LoopSignal, Mode, PostAction, RegistrationToken,
            generic::Generic,
            ping::{Ping, make_ping},
            timer::{TimeoutAction, Timer},
        },
        wayland_server::{
            Client, Display, DisplayHandle,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{compositor::CompositorClientState, socket::ListeningSocketSource},
};
use tracing::{info, warn};

use super::{
    answers::WaitingAnswers,
    drag::Drag,
    input::InputState,
    placement::Insets,
    preferences::{KeyRepeat, Preferences, repeat_info},
    room::LessRoom,
    screens::area_of,
    sharing::Sharing,
    shell::Shell,
    shell_text::ShellText,
    window::ManagedWindow,
    window::WindowId,
    workspaces::Workspaces,
};
use crate::{
    backends::{Backend, Display as Target, native::NativeBackend, nested::NestedBackend},
    compositor::cursor::CursorPictures,
    wayland::Protocols,
    x11::X11,
};

/// How often finished programs are collected.
const CHILD_CHECK_INTERVAL: Duration = Duration::from_secs(5);

/// Why the compositor could not start.
#[derive(Debug)]
pub struct StartError {
    step: &'static str,
    reason: String,
}

impl StartError {
    pub(crate) fn new(step: &'static str, reason: impl fmt::Display) -> Self {
        Self {
            step,
            reason: reason.to_string(),
        }
    }
}

impl fmt::Display for StartError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "could not {}: {}", self.step, self.reason)
    }
}

impl std::error::Error for StartError {}

/// Data kept for each connected program.
#[derive(Default)]
pub(crate) struct ClientState {
    pub compositor: CompositorClientState,
    /// Whether this is the input method, which may read and send keys.
    pub is_input_method: bool,
}

impl ClientData for ClientState {
    fn initialized(&self, _id: ClientId) {}
    fn disconnected(&self, _id: ClientId, _reason: DisconnectReason) {}
}

/// Lets other threads draw the screen again, so the shell sees what they did.
#[derive(Clone, Debug)]
pub struct Waker(Ping);

impl Waker {
    pub fn wake(&self) {
        self.0.ping();
    }
}

pub struct Compositor {
    pub(crate) display: DisplayHandle,
    pub(crate) handle: LoopHandle<'static, Compositor>,
    pub(crate) signal: LoopSignal,
    socket_name: String,
    pub(crate) backend: Option<Backend>,
    /// Whether the lid of a laptop covers its screen.
    pub(crate) is_lid_closed: bool,
    /// Whether a laptop is folded to a tablet, or nothing when no switch tells.
    pub(crate) is_folded: Option<bool>,
    /// The main screen, which has the panel and the workspaces.
    pub(crate) output: Option<Output>,
    /// The other screens from left to right.
    pub(crate) other_outputs: Vec<Output>,
    /// Screens that show the same as the main one.
    pub(crate) mirrors: Vec<Output>,
    /// The names of all screens with a cable, also of those that are switched off.
    pub(crate) connected_screens: Vec<String>,
    /// How much larger the magnifier shows everything, where 1 means that it is off.
    pub(crate) magnification: f64,
    pub(crate) protocols: Protocols,
    pub(crate) popups: PopupManager,
    pub(crate) seat: Seat<Compositor>,
    pub(crate) pointer: PointerHandle<Compositor>,
    pub(crate) keyboard: KeyboardHandle<Compositor>,
    pub(crate) input: InputState,
    pub(crate) cursor: CursorImageStatus,
    /// Pictures of the pointer, unless another desktop draws it.
    pub(crate) cursor_pictures: Option<CursorPictures>,
    pub(crate) drag_icon: Option<WlSurface>,
    /// When the user chose something that another program shows in its window.
    pub(crate) window_expected_at: Option<Instant>,
    pub(crate) drag: Option<Drag>,
    /// Every window from back to front.
    pub(crate) windows: Vec<ManagedWindow>,
    /// Windows from most to least recently used.
    pub(crate) focus_order: Vec<WindowId>,
    pub(crate) focused: Option<WindowId>,
    pub(crate) last_window_id: u64,
    pub(crate) workspaces: Workspaces,
    pub(crate) preferences: Preferences,
    /// The color of the screens in the evening, or nothing for the usual one.
    pub(crate) warmth_kelvin: Option<u32>,
    /// Whether the screens show no colors.
    pub(crate) is_gray: bool,
    pub(crate) sharing: Sharing,
    /// The scale from the command line.
    pub(crate) forced_scale: Option<f64>,
    /// None while the shell itself is running.
    shell: Option<Box<dyn Shell>>,
    pub(crate) x11: X11,
    pub(crate) is_locked: bool,
    /// Surfaces that ask to keep the screen on.
    pub(crate) idle_inhibitors: Vec<WlSurface>,
    /// Set once the shell knows that programs can start.
    is_ready: bool,
    waker: Waker,
    insets: Insets,
    /// The free space on the screens without the panel.
    other_insets: Insets,
    /// The windows that went away to show the desktop.
    pub(super) hidden_for_desktop: Vec<WindowId>,
    children: Vec<Child>,
    pub(super) input_method: Option<Client>,
    pub(crate) shell_text: ShellText,
    redraw_timer: Option<(Instant, RegistrationToken)>,
    pub(super) waiting_answers: WaitingAnswers,
    pub(crate) start_time: Instant,
}

impl Compositor {
    /// Runs a desktop until the user leaves it.
    pub fn run(shell: Box<dyn Shell>, target: Target) -> Result<(), StartError> {
        let mut event_loop: EventLoop<'static, Compositor> =
            EventLoop::try_new().map_err(|error| StartError::new("create the event loop", error))?;
        let mut state = Self::new(&event_loop, shell)?;
        match target {
            Target::Window { scale } => {
                state.forced_scale = scale;
                NestedBackend::start(&mut state)?;
            }
            Target::Screen { scale } => {
                state.forced_scale = scale;
                NativeBackend::start(&mut state)?;
            }
        }
        if state.with_shell(|shell, _| shell.allows_x11()).unwrap_or(true) {
            state.start_xwayland();
        } else {
            state.programs_can_start();
        }
        event_loop
            .run(None, &mut state, Compositor::after_events)
            .map_err(|error| StartError::new("keep the event loop running", error))
    }

    /// Reports that programs can start, which only counts the first time.
    pub(crate) fn programs_can_start(&mut self) {
        if !self.is_ready {
            self.is_ready = true;
            info!(socket = self.socket_name, "Ready for programs");
            self.with_shell(|shell, compositor| shell.started(compositor));
            self.start_input_method();
        }
    }

    /// Returns a handle that lets other threads draw the screen again.
    pub fn waker(&self) -> Waker {
        self.waker.clone()
    }

    /// Returns the variables that lead programs to this desktop.
    pub fn program_variables(&self) -> Vec<(&'static str, String)> {
        let x11 = self.x11.display_name().map(|name| ("DISPLAY", name));
        std::iter::once(("WAYLAND_DISPLAY", self.socket_name.clone()))
            .chain(x11)
            .collect()
    }

    fn new(event_loop: &EventLoop<'static, Compositor>, shell: Box<dyn Shell>) -> Result<Self, StartError> {
        let display: Display<Compositor> =
            Display::new().map_err(|error| StartError::new("create the Wayland display", error))?;
        let handle = event_loop.handle();
        let display_handle = display.handle();
        let mut protocols = Protocols::new(&display_handle, &handle);
        let mut seat = protocols.seat.new_wl_seat(&display_handle, "seat0");
        let pointer = seat.add_pointer();
        let (repeats, repeat_delay_ms) = repeat_info(Some(KeyRepeat::default()));
        let keyboard = seat
            .add_keyboard(XkbConfig::default(), repeat_delay_ms, repeats)
            .map_err(|error| StartError::new("load the keyboard layout", error))?;
        let socket_name = listen(display, &handle)?;
        let timer = Timer::from_duration(CHILD_CHECK_INTERVAL);
        handle
            .insert_source(timer, |_, (), state| {
                state.collect_children();
                TimeoutAction::ToDuration(CHILD_CHECK_INTERVAL)
            })
            .map_err(|error| StartError::new("watch started programs", error))?;
        let (ping, wake_ups) = make_ping().map_err(|error| StartError::new("listen to other threads", error))?;
        handle
            .insert_source(wake_ups, |(), (), state| state.queue_redraw())
            .map_err(|error| StartError::new("listen to other threads", error))?;
        let waker = Waker(ping);
        Ok(Self {
            display: display_handle,
            handle,
            signal: event_loop.get_signal(),
            socket_name,
            backend: None,
            is_lid_closed: false,
            is_folded: None,
            output: None,
            other_outputs: Vec::new(),
            mirrors: Vec::new(),
            connected_screens: Vec::new(),
            magnification: 1.0,
            protocols,
            popups: PopupManager::default(),
            seat,
            pointer,
            keyboard,
            input: InputState::default(),
            cursor: CursorImageStatus::default_named(),
            cursor_pictures: None,
            drag_icon: None,
            window_expected_at: None,
            drag: None,
            windows: Vec::new(),
            focus_order: Vec::new(),
            focused: None,
            last_window_id: 0,
            workspaces: Workspaces::default(),
            preferences: Preferences::default(),
            warmth_kelvin: None,
            is_gray: false,
            sharing: Sharing::default(),
            forced_scale: None,
            insets: shell.insets(),
            other_insets: shell.other_insets(),
            hidden_for_desktop: Vec::new(),
            shell: Some(shell),
            x11: X11::default(),
            is_locked: false,
            idle_inhibitors: Vec::new(),
            is_ready: false,
            waker,
            children: Vec::new(),
            input_method: None,
            shell_text: ShellText::default(),
            redraw_timer: None,
            waiting_answers: WaitingAnswers::new(),
            start_time: Instant::now(),
        })
    }

    /// Calls the shell, which may change the compositor while it runs.
    pub(crate) fn with_shell<T>(&mut self, call: impl FnOnce(&mut dyn Shell, &mut Compositor) -> T) -> Option<T> {
        let mut shell = self.shell.take()?;
        let result = call(shell.as_mut(), self);
        let (insets, other_insets) = (shell.insets(), shell.other_insets());
        let before = std::mem::replace(&mut self.insets, insets);
        let before_elsewhere = std::mem::replace(&mut self.other_insets, other_insets);
        if before != insets || before_elsewhere != other_insets {
            let less_room = LessRoom {
                on_main: insets.is_tighter_than(before),
                elsewhere: other_insets.is_tighter_than(before_elsewhere),
            };
            self.handle.insert_idle(move |state| state.room_changed(less_room));
            self.waker.wake();
        }
        self.shell = Some(shell);
        Some(result)
    }

    pub(crate) fn shell_has_keyboard(&self) -> bool {
        self.is_locked || self.shell.as_ref().is_some_and(|shell| shell.has_keyboard())
    }

    pub(crate) fn has_switcher(&self) -> bool {
        self.shell.as_ref().is_some_and(|shell| shell.has_switcher())
    }

    pub(crate) fn is_shell_animating(&self) -> bool {
        self.shell.as_ref().is_some_and(|shell| shell.is_animating())
    }

    /// Returns where the shell takes text, counted from the corner of the main screen.
    pub(super) fn shell_text_place(&self) -> Option<Rectangle<i32, Logical>> {
        let place = self.shell.as_ref()?.text_place()?;
        let corner = (place.x.round() as i32, place.y.round() as i32);
        let size = (place.width.round() as i32, place.height.round() as i32);
        Some(Rectangle::new(corner.into(), size.into()))
    }

    fn after_events(&mut self) {
        self.follow_shell_text();
        let is_kept_awake = self.is_kept_awake();
        self.protocols.idle_notifier.set_is_inhibited(is_kept_awake);
        self.popups.cleanup();
        if let Some(mut backend) = self.backend.take() {
            backend.draw(self);
            self.draw_shares(&mut backend);
            self.backend = Some(backend);
        }
        if let Err(error) = self.display.flush_clients() {
            warn!(%error, "Could not send events to programs");
        }
    }

    /// Draws the screen again soon.
    pub fn queue_redraw(&mut self) {
        self.input.needs_redraw = true;
        self.sharing.desktop_changed();
    }

    /// Draws the screen again after a while, or earlier if something else asked for that.
    pub fn redraw_after(&mut self, delay: Duration) {
        let due_at = Instant::now() + delay;
        if let Some((earlier, token)) = self.redraw_timer.take() {
            if earlier <= due_at {
                self.redraw_timer = Some((earlier, token));
                return;
            }
            self.handle.remove(token);
        }
        let timer = self.handle.insert_source(Timer::from_duration(delay), |_, (), state| {
            state.redraw_timer = None;
            state.queue_redraw();
            TimeoutAction::Drop
        });
        match timer {
            Ok(token) => self.redraw_timer = Some((due_at, token)),
            Err(error) => warn!(%error, "Could not schedule a redraw"),
        }
    }

    /// Returns the main screen in logical pixels, which another screen can push away from the origin.
    pub fn screen(&self) -> Rectangle<i32, Logical> {
        self.output.as_ref().map(area_of).unwrap_or_default()
    }

    /// Returns the part of a screen that maximized windows fill.
    pub(crate) fn work_area(&self, screen: Rectangle<i32, Logical>) -> Rectangle<i32, Logical> {
        if screen == self.screen() {
            self.insets.within(screen)
        } else {
            self.other_insets.within(screen)
        }
    }

    pub fn workspaces(&self) -> &Workspaces {
        &self.workspaces
    }

    pub(super) fn can_start_programs(&self) -> bool {
        self.is_ready
    }

    /// Starts a program inside this desktop.
    pub fn launch(&mut self, command: &[String]) {
        self.launch_with(command, |command| command.stdin(Stdio::null()));
    }

    /// Starts a program after a change to how it starts.
    pub(super) fn launch_with(&mut self, command: &[String], change: impl FnOnce(&mut Command) -> &mut Command) {
        let Some((program, arguments)) = command.split_first() else {
            return;
        };
        let mut command = Command::new(program);
        command
            .args(arguments)
            .env_remove("DISPLAY")
            .env("XDG_ACTIVATION_TOKEN", self.new_start_token())
            .envs(self.program_variables())
            .env("XDG_SESSION_TYPE", "wayland")
            .env("XDG_CURRENT_DESKTOP", "RUNOME:GNOME");
        match change(&mut command).spawn() {
            Ok(child) => self.children.push(child),
            Err(error) => warn!(%error, program, "Could not start a program"),
        }
    }

    fn collect_children(&mut self) {
        self.children.retain_mut(|child| match child.try_wait() {
            Ok(status) => status.is_none(),
            Err(error) => {
                warn!(%error, "Could not check on a program");
                false
            }
        });
    }

    /// Ends the desktop.
    pub fn quit(&self) {
        self.signal.stop();
    }

    /// Tells the pointer what is under it after windows changed.
    pub(crate) fn refresh_pointer(&mut self) {
        let position = self.pointer.current_location();
        self.pointer_moved(position, InputTime::now());
    }

    pub(crate) fn send_motion(
        &mut self,
        position: Point<f64, Logical>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        time: InputTime,
    ) {
        let focus = focus.map(|(surface, origin)| (self.pointer_focus(surface), origin));
        let pointer = self.pointer.clone();
        let event = MotionEvent {
            location: position,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        pointer.motion(self, focus, &event);
        pointer.frame(self);
    }
}

/// Accepts programs and returns the name they connect to.
fn listen(display: Display<Compositor>, handle: &LoopHandle<'static, Compositor>) -> Result<String, StartError> {
    let socket = ListeningSocketSource::new_auto().map_err(|error| StartError::new("open a Wayland socket", error))?;
    let name = socket.socket_name().to_string_lossy().into_owned();
    handle
        .insert_source(socket, |stream, (), state| {
            if let Err(error) = state.display.insert_client(stream, Arc::new(ClientState::default())) {
                warn!(%error, "A program could not connect");
            }
        })
        .map_err(|error| StartError::new("listen for programs", error))?;
    handle
        .insert_source(
            Generic::new(display, Interest::READ, Mode::Level),
            |_, display, state| {
                dispatch(display, state)?;
                Ok(PostAction::Continue)
            },
        )
        .map_err(|error| StartError::new("read messages from programs", error))?;
    Ok(name)
}

#[expect(unsafe_code, reason = "the event loop only gives access to its source this way")]
fn dispatch(
    display: &mut smithay::reexports::calloop::generic::NoIoDrop<Display<Compositor>>,
    state: &mut Compositor,
) -> std::io::Result<()> {
    // SAFETY: the display is not dropped here.
    let display = unsafe { display.get_mut() };
    display.dispatch_clients(state)?;
    Ok(())
}
