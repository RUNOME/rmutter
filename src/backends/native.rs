//! Shows the desktop on a screen of this computer.

use std::{io, path::Path};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
        },
        drm::{
            DrmDevice, DrmDeviceFd, DrmEvent, DrmEventMetadata, DrmEventTime, DrmNode, NodeType, VrrSupport,
            compositor::{FrameFlags, PrimaryPlaneElement},
            exporter::gbm::GbmFramebufferExporter,
            output::{DrmOutput, DrmOutputManager, DrmOutputRenderElements},
        },
        egl::{EGLContext, EGLDevice, EGLDisplay, context::ContextPriority},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::gles::GlesRenderer,
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::{UdevBackend, UdevEvent, all_gpus, primary_gpu},
    },
    desktop::utils::OutputPresentationFeedback,
    input::{
        keyboard::LedState,
        tablet::{TabletDescriptor, TabletSeatTrait},
    },
    output::{Mode, Output, OutputModeSource, PhysicalProperties, Scale},
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        drm::{
            Device as _,
            control::{Device as _, Mode as DrmMode, ModeFlags, ModeTypeFlags, connector, crtc},
        },
        input::{Device as InputDevice, DeviceCapability, Libinput},
        rustix::fs::OFlags,
        wayland_protocols::wp::presentation_time::server::wp_presentation_feedback::Kind as FrameKind,
        wayland_server::backend::GlobalId,
    },
    utils::{Clock, DeviceFd, Monotonic, Time, Transform},
    wayland::{
        drm_syncobj::{DrmSyncobjState, supports_syncobj_eventfd},
        presentation::Refresh,
    },
};
use smithay_drm_extras::drm_scanner::{DrmScanEvent, DrmScanner};
use tracing::{debug, error, info, warn};

use super::{BACKDROP, Backend, bridge::Bridge, share_graphics};
use crate::{
    compositor::{FrameElement, cursor::CursorPictures},
    core::{
        arrangement::ScreenMode,
        controllers,
        gray::{ColorMatrix, gray_matrix},
        preferences::Preferences,
        screens::is_built_in,
        state::{Compositor, StartError},
        warmth::{color_shares, level_table},
    },
    wayland::timing::frame_time,
};

type AnyError = Box<dyn std::error::Error>;
type Allocator = GbmAllocator<DrmDeviceFd>;
type Exporter = GbmFramebufferExporter<DrmDeviceFd>;
type ScreenManager = DrmOutputManager<Allocator, Exporter, OutputPresentationFeedback, DrmDeviceFd>;

/// Wide color first, then the formats every card supports.
const COLOR_FORMATS: [Fourcc; 4] = [
    Fourcc::Abgr2101010,
    Fourcc::Argb2101010,
    Fourcc::Abgr8888,
    Fourcc::Argb8888,
];

/// A graphics card with its screens.
struct Card {
    node: DrmNode,
    renderer: GlesRenderer,
    manager: ScreenManager,
    scanner: DrmScanner,
    events: RegistrationToken,
}

/// A screen that is plugged in, whether or not the desktop is on it.
struct Connection {
    card: DrmNode,
    connector: connector::Info,
    crtc: crtc::Handle,
}

impl Connection {
    fn name(&self) -> String {
        connector_name(&self.connector)
    }

    fn is_for(&self, screen: &Screen) -> bool {
        self.card == screen.card && self.crtc == screen.crtc
    }
}

/// A screen that shows a part of the desktop.
struct Screen {
    card: DrmNode,
    /// Brings the picture here when the main card has no part in this screen.
    bridge: Option<Bridge>,
    crtc: crtc::Handle,
    output: Output,
    global: GlobalId,
    drm_output: DrmOutput<Allocator, Exporter, OutputPresentationFeedback, DrmDeviceFd>,
    /// Whether the screen can wait for a program that draws at its own pace.
    can_vary_refresh: bool,
    /// Set from drawing a frame until the screen shows it.
    is_waiting: bool,
    /// Whether something changed since the last frame.
    needs_frame: bool,
}

pub(crate) struct NativeBackend {
    session: LibSeatSession,
    /// The name of the seat whose cards are used.
    seat: String,
    /// The first one draws for all of them and is never missing.
    cards: Vec<Card>,
    connections: Vec<Connection>,
    screens: Vec<Screen>,
    keyboards: Vec<InputDevice>,
    pointers: Vec<InputDevice>,
    /// False while another virtual terminal is shown.
    is_active: bool,
}

impl NativeBackend {
    /// Takes over the screen and the input devices of the seat this session belongs to.
    pub fn start(state: &mut Compositor) -> Result<(), StartError> {
        let (mut session, session_events) = LibSeatSession::new()
            .map_err(|error| StartError::new("take over the screen, which needs a login on this terminal", error))?;
        let seat = session.seat();
        let udev = UdevBackend::new(&seat).map_err(|error| StartError::new("watch graphics cards", error))?;
        let graphics =
            open_main_card(&mut session, &seat).map_err(|error| StartError::new("use the graphics card", error))?;
        let mut libinput = Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
        libinput
            .udev_assign_seat(&seat)
            .map_err(|()| StartError::new("open the input devices", "the seat was refused"))?;
        let input = LibinputInputBackend::new(libinput.clone());

        share_graphics(state, &graphics.renderer, Some(graphics.render_node));
        let device = graphics.manager.device().device_fd().clone();
        if supports_syncobj_eventfd(&device) {
            state.protocols.syncobj = Some(DrmSyncobjState::new::<Compositor>(&state.display, device));
        }
        state.cursor_pictures = Some(CursorPictures::load());
        let watch = |error: &dyn std::fmt::Display| StartError::new("watch the screen and input devices", error);
        let main = Card::watch(graphics, state).map_err(|error| watch(&error))?;
        state.backend = Some(Backend::Native(Box::new(Self {
            session,
            seat,
            cards: vec![main],
            connections: Vec::new(),
            screens: Vec::new(),
            keyboards: Vec::new(),
            pointers: Vec::new(),
            is_active: true,
        })));

        state
            .handle
            .insert_source(input, |event, (), state| state.device_event(event))
            .map_err(|error| watch(&error))?;
        state
            .handle
            .insert_source(session_events, move |event, (), state| match event {
                SessionEvent::PauseSession => {
                    state.stop_repeat();
                    libinput.suspend();
                    state.with_native(|_, native| native.pause());
                }
                SessionEvent::ActivateSession => {
                    if libinput.resume().is_err() {
                        error!("Could not open the input devices again");
                    }
                    state.with_native(|state, native| native.resume(state));
                }
            })
            .map_err(|error| watch(&error))?;
        state
            .handle
            .insert_source(udev, |event, _, state| state.card_event(event))
            .map_err(|error| watch(&error))?;
        if let Err(error) = controllers::watch(&state.handle) {
            warn!(%error, "The screen may turn off while a game controller is used");
        }
        state.with_native(|state, native| {
            native.find_cards(state);
            native.find_screens(state);
        });
        Ok(())
    }

    pub fn renderer(&mut self) -> &mut GlesRenderer {
        &mut self.cards[0].renderer
    }

    pub fn switch_terminal(&mut self, number: i32) {
        if let Err(error) = self.session.change_vt(number) {
            warn!(%error, number, "Could not switch the virtual terminal");
        }
    }

    /// Gives all screens the colors the user wants now.
    pub fn show_colors(&self, state: &Compositor) {
        if !self.is_active {
            return;
        }
        for screen in &self.screens {
            let Some(card) = self.cards.iter().find(|card| card.node == screen.card) else {
                continue;
            };
            let device = card.manager.device();
            let crtc = screen.drm_output.crtc();
            let changed = device.get_crtc(crtc).and_then(|info| {
                let length = info.gamma_length() as usize;
                let [red, green, blue] = color_shares(state.warmth_kelvin).map(|share| level_table(length, share));
                device.set_gamma(crtc, &red, &green, &blue)?;
                set_color_matrix(device, crtc, state.is_gray.then(gray_matrix))
            });
            if let Err(error) = changed {
                warn!(%error, name = screen.output.name(), "The screen keeps its colors");
            }
        }
    }

    pub fn show_leds(&mut self, leds: LedState) {
        for keyboard in &mut self.keyboards {
            keyboard.led_update(leds.into());
        }
    }

    fn pause(&mut self) {
        self.is_active = false;
        for card in &mut self.cards {
            card.manager.pause();
        }
    }

    fn resume(&mut self, state: &mut Compositor) {
        self.is_active = true;
        for card in &mut self.cards {
            if let Err(error) = card.manager.lock().activate(false) {
                error!(%error, card = %card.node, "Could not use the screens again");
            }
        }
        for screen in &mut self.screens {
            // The frame that was on its way when the session paused never arrives.
            screen.is_waiting = false;
        }
        // Cards and screens may have been changed while another terminal was shown.
        self.find_cards(state);
        self.find_screens(state);
        state.queue_redraw();
    }

    /// Draws a frame on every screen that shows the last one, when something changed.
    pub fn draw(&mut self, state: &mut Compositor) {
        if !self.is_active {
            return;
        }
        if std::mem::take(&mut state.input.needs_redraw) {
            self.screens.iter_mut().for_each(|screen| screen.needs_frame = true);
        }
        let Some((main, others)) = self.cards.split_first_mut() else {
            return;
        };
        let ready = |screen: &&mut Screen| screen.needs_frame && !screen.is_waiting;
        for screen in self.screens.iter_mut().filter(ready) {
            screen.needs_frame = false;
            screen.is_waiting = true;
            let other = others.iter_mut().find(|card| card.node == screen.card);
            let drawn = match other {
                Some(other) => draw_frame_for(state, screen, main, &mut other.renderer),
                None => draw_frame(state, screen, &mut main.renderer),
            };
            let has_new_frame = drawn.unwrap_or_else(|error| {
                warn!(%error, "Could not draw a frame, trying again");
                screen.drm_output.reset_buffers();
                screen.needs_frame = true;
                false
            });
            if !has_new_frame {
                // Without a frame the screen reports nothing, so a timer sets the pace.
                wait_one_frame(state, screen);
            }
            state.send_frames(&screen.output);
            state.release_pictures(&screen.output);
        }
        if state.is_shell_animating() {
            state.queue_redraw();
        }
    }

    fn screen_on(&mut self, card: DrmNode, crtc: crtc::Handle) -> Option<&mut Screen> {
        self.screens
            .iter_mut()
            .find(|screen| screen.card == card && screen.crtc == crtc)
    }

    /// Records that a screen shows its last frame.
    fn frame_shown(&mut self, card: DrmNode, crtc: crtc::Handle, metadata: Option<DrmEventMetadata>) {
        let Some(screen) = self.screen_on(card, crtc) else {
            return;
        };
        screen.is_waiting = false;
        match screen.drm_output.frame_submitted() {
            Ok(Some(mut listeners)) => screen.report_frame(&mut listeners, metadata),
            Ok(None) => {}
            Err(error) => warn!(%error, "A frame was not shown"),
        }
    }

    /// Opens cards that are not used yet, which can be plugged in at any time.
    fn find_cards(&mut self, state: &mut Compositor) {
        let paths = match all_gpus(&self.seat) {
            Ok(paths) => paths,
            Err(error) => {
                warn!(%error, "Could not look for graphics cards");
                return;
            }
        };
        for path in paths {
            let is_known = |node: DrmNode| self.cards.iter().any(|card| card.node == node);
            if DrmNode::from_path(&path).is_ok_and(is_known) {
                continue;
            }
            let opened = prepare_card(&mut self.session, &path).and_then(|graphics| Card::watch(graphics, state));
            match opened {
                Ok(card) => self.cards.push(card),
                Err(error) => warn!(%error, ?path, "Screens on this graphics card stay dark"),
            }
        }
    }

    /// Forgets a card that was unplugged, unless it is the one that draws.
    fn card_removed(&mut self, state: &mut Compositor, device_id: u64) {
        let Some(index) = self.cards.iter().position(|card| card.node.dev_id() == device_id) else {
            return;
        };
        if index == 0 {
            error!("The graphics card is gone, so the desktop ends");
            state.quit();
            return;
        }
        let gone = self.cards.remove(index);
        state.handle.remove(gone.events);
        self.connections.retain(|known| known.card != gone.node);
        self.open_and_close_screens(state);
    }

    /// Looks for screens that were connected or disconnected and spreads the desktop over them.
    fn find_screens(&mut self, state: &mut Compositor) {
        for card in &mut self.cards {
            match card.scanner.scan_connectors(card.manager.device()) {
                Ok(events) => {
                    for event in events {
                        connection_changed(&mut self.connections, card.node, event);
                    }
                }
                Err(error) => warn!(%error, card = %card.node, "Could not look for screens"),
            }
        }
        self.open_and_close_screens(state);
    }

    /// Follows what the user chose for the screens.
    pub fn set_up_screens(&mut self, state: &mut Compositor) {
        if !self.is_active {
            // Screens cannot change while another terminal is shown, and are looked at again after that.
            return;
        }
        self.open_and_close_screens(state);
        for index in 0..self.screens.len() {
            self.set_up_screen(state, index);
        }
        self.spread_desktop(state);
        self.show_colors(state);
        state.queue_redraw();
    }

    /// Returns the screens to use, which leaves out the one of a closed laptop unless it is the only one.
    fn wanted_connections(&self, state: &Compositor) -> Vec<usize> {
        let is_on = |index: &usize| !state.preferences.screen(&self.connections[*index].name()).is_off;
        let is_in_sight = |index: &usize| !state.is_lid_closed || !is_built_in(&self.connections[*index].name());
        let on: Vec<_> = (0..self.connections.len()).filter(is_on).collect();
        let on = if on.is_empty() {
            (0..self.connections.len()).collect()
        } else {
            on
        };
        let in_sight: Vec<_> = on.iter().copied().filter(is_in_sight).collect();
        if in_sight.is_empty() { on } else { in_sight }
    }

    fn open_and_close_screens(&mut self, state: &mut Compositor) {
        state.connected_screens = self.connections.iter().map(Connection::name).collect();
        let wanted = self.wanted_connections(state);
        let connections = &self.connections;
        let is_gone = |screen: &mut Screen| {
            let is_same = |known: &Connection| known.is_for(screen) && known.name() == screen.output.name();
            !wanted.iter().any(|index| is_same(&connections[*index]))
        };
        let gone: Vec<Screen> = self.screens.extract_if(.., is_gone).collect();
        let had_screens = !self.screens.is_empty();
        let mut has_changed = !gone.is_empty();
        for screen in gone {
            info!(name = screen.output.name(), "Screen no longer used");
            state.display.remove_global::<Compositor>(screen.global);
        }
        for index in wanted {
            let connection = &self.connections[index];
            if self.screens.iter().any(|screen| connection.is_for(screen)) {
                continue;
            }
            match self.open_screen(state, index) {
                Ok(screen) => {
                    self.screens.push(screen);
                    has_changed = true;
                }
                Err(error) => error!(%error, "Could not use a screen"),
            }
        }
        if self.screens.is_empty() {
            // The main output stays known after its screen is gone, so windows keep their places.
            warn!("No screen is connected");
        } else if has_changed {
            self.spread_desktop(state);
            if !had_screens {
                state.center_pointer();
            }
        }
    }

    /// Turns a screen and changes its picture size when the user chose something else.
    fn set_up_screen(&mut self, state: &Compositor, index: usize) {
        let screen = &mut self.screens[index];
        let choice = state.preferences.screen(&screen.output.name());
        let Some(card) = self.cards.iter_mut().find(|card| card.node == screen.card) else {
            return;
        };
        let modes = self
            .connections
            .iter()
            .find(|known| known.is_for(screen))
            .map(|known| known.connector.modes());
        if let Some(drm_mode) = modes.and_then(|modes| wanted_mode(modes, choice.mode))
            && screen.output.current_mode() != Some(Mode::from(drm_mode))
        {
            let elements = DrmOutputRenderElements::<_, FrameElement>::default();
            match screen.drm_output.use_mode(drm_mode, &mut card.renderer, &elements) {
                Ok(()) => screen
                    .output
                    .change_current_state(Some(Mode::from(drm_mode)), None, None, None),
                Err(error) => warn!(%error, name = screen.output.name(), "Could not change the picture size"),
            }
        }
        if screen.output.current_transform() != choice.turn.transform() {
            screen
                .output
                .change_current_state(None, Some(choice.turn.transform()), None, None);
        }
        // The old pictures may have another size or direction.
        screen.bridge = None;
        screen.needs_frame = true;
    }

    /// Makes the screen the user chose the main one, or else the built-in one, or the first.
    fn spread_desktop(&self, state: &mut Compositor) {
        let is_chosen = |screen: &&Screen| state.preferences.screen(&screen.output.name()).is_main;
        let is_of_laptop = |screen: &&Screen| is_built_in(&screen.output.name());
        let chosen = self.screens.iter().find(is_chosen);
        let usual = self.screens.iter().find(is_of_laptop).or(self.screens.first());
        let Some(main) = chosen.or(usual) else {
            return;
        };
        let others = self.screens.iter().filter(|screen| screen.output != main.output);
        let others: Vec<_> = others.map(|screen| screen.output.clone()).collect();
        let main_scale = Scale::Fractional(state.wanted_scale(&main.output, true));
        state.change_screens(|state| {
            main.output.change_current_state(None, None, Some(main_scale), None);
            for output in &others {
                let scale = state.wanted_scale(output, false);
                output.change_current_state(None, None, Some(Scale::Fractional(scale)), None);
            }
            state.output = Some(main.output.clone());
            let is_mirroring = state.preferences.is_mirroring;
            (state.other_outputs, state.mirrors) = if is_mirroring {
                (Vec::new(), others)
            } else {
                (others, Vec::new())
            };
        });
    }

    fn open_screen(&mut self, state: &mut Compositor, index: usize) -> Result<Screen, AnyError> {
        let Connection { card, connector, crtc } = &self.connections[index];
        let is_main = self.cards[0].node == *card;
        let card = self.cards.iter_mut().find(|known| known.node == *card);
        let card = card.ok_or("the graphics card is gone")?;
        let name = connector_name(connector);
        let choice = state.preferences.screen(&name);
        let preferred = preferred_mode(connector.modes()).ok_or("the screen has no picture sizes")?;
        let drm_mode = wanted_mode(connector.modes(), choice.mode).unwrap_or(preferred);
        let mode = Mode::from(drm_mode);
        let size_mm = connector.size().unwrap_or((0, 0));
        let properties = PhysicalProperties {
            size: (size_mm.0 as i32, size_mm.1 as i32).into(),
            subpixel: connector.subpixel().into(),
            make: "Unknown".into(),
            model: "Unknown".into(),
            serial_number: String::new(),
        };
        let output = Output::new(name.clone(), properties);
        for known in connector.modes().iter().filter(|mode| is_usable(mode)) {
            output.add_mode(Mode::from(*known));
        }
        output.set_preferred(preferred.into());
        let turn = choice.turn.transform();
        output.change_current_state(Some(mode), Some(turn), None, Some((0, 0).into()));

        let device = card.manager.device();
        let mut planes = device.planes(crtc)?;
        if device.get_driver()?.name().to_string_lossy().contains("nvidia") {
            // The NVIDIA driver shows overlay planes incorrectly.
            planes.overlay.clear();
        }
        // Pictures from the main card are already turned and scaled.
        let source = if is_main {
            OutputModeSource::from(&output)
        } else {
            OutputModeSource::Static {
                size: mode.size,
                scale: 1.0.into(),
                transform: Transform::Normal,
            }
        };
        let drm_output = card
            .manager
            .lock()
            .initialize_output::<_, FrameElement>(
                *crtc,
                drm_mode,
                &[connector.handle()],
                source,
                Some(planes),
                &mut card.renderer,
                &DrmOutputRenderElements::default(),
            )
            .map_err(|error| error.to_string())?;
        let refresh_support = drm_output.with_compositor(|compositor| compositor.vrr_supported(connector.handle()));
        // Screens that go dark for a moment to change the pace are left alone.
        let can_vary_refresh = matches!(refresh_support, Ok(VrrSupport::Supported));
        info!(
            name,
            width = mode.size.w,
            height = mode.size.h,
            can_vary_refresh,
            "Screen connected"
        );
        let global = output.create_global::<Compositor>(&state.display);
        Ok(Screen {
            card: card.node,
            bridge: None,
            crtc: *crtc,
            output,
            global,
            drm_output,
            can_vary_refresh,
            is_waiting: false,
            needs_frame: true,
        })
    }
}

/// An open graphics card and what is needed to draw with it.
struct Graphics {
    card: DrmNode,
    render_node: DrmNode,
    renderer: GlesRenderer,
    manager: ScreenManager,
    events: smithay::backend::drm::DrmDeviceNotifier,
}

impl Card {
    /// Follows what the card reports about its screens.
    fn watch(graphics: Graphics, state: &Compositor) -> Result<Self, AnyError> {
        let node = graphics.card;
        let events = state
            .handle
            .insert_source(graphics.events, move |event, metadata, state| {
                state.screen_event(node, event, metadata.take());
            })
            .map_err(|error| error.to_string())?;
        Ok(Self {
            node,
            renderer: graphics.renderer,
            manager: graphics.manager,
            scanner: DrmScanner::new(),
            events,
        })
    }
}

/// Opens the main graphics card, or the first one that works.
fn open_main_card(session: &mut LibSeatSession, seat: &str) -> Result<Graphics, AnyError> {
    let mut paths = all_gpus(seat)?;
    if let Some(primary) = primary_gpu(seat)? {
        paths.retain(|path| *path != primary);
        paths.insert(0, primary);
    }
    let mut last_error = AnyError::from("no graphics card was found");
    for path in paths {
        match prepare_card(session, &path) {
            Ok(graphics) => return Ok(graphics),
            Err(error) => {
                warn!(%error, ?path, "Skipped a graphics card");
                last_error = error;
            }
        }
    }
    Err(last_error)
}

#[expect(unsafe_code, reason = "drawing contexts are created from raw handles")]
fn prepare_card(session: &mut LibSeatSession, path: &Path) -> Result<Graphics, AnyError> {
    let card = DrmNode::from_path(path)?;
    let flags = OFlags::RDWR | OFlags::CLOEXEC | OFlags::NOCTTY | OFlags::NONBLOCK;
    let file = DrmDeviceFd::new(DeviceFd::from(session.open(path, flags)?));
    let (device, events) = DrmDevice::new(file.clone(), true)?;
    let gbm = GbmDevice::new(file)?;
    // SAFETY: the display keeps its own handle to the open card.
    let display = unsafe { EGLDisplay::new(gbm.clone())? };
    let drawing_device = EGLDevice::device_for_display(&display)?;
    if drawing_device.is_software() {
        warn!("This card has no hardware drawing, so the processor draws the desktop");
    }
    let render_node = drawing_device
        .try_get_render_node()
        .ok()
        .flatten()
        .or_else(|| card.node_with_type(NodeType::Render).and_then(Result::ok))
        .unwrap_or(card);
    let context = EGLContext::new_with_priority(&display, ContextPriority::High)?;
    let formats = context.dmabuf_render_formats().clone();
    // SAFETY: the context is new and only this renderer uses it.
    let renderer = unsafe { GlesRenderer::new(context)? };
    let allocator = GbmAllocator::new(gbm.clone(), GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT);
    let exporter = GbmFramebufferExporter::new(gbm.clone(), Some(render_node).into());
    info!(%card, %render_node, "Using this graphics card");
    Ok(Graphics {
        card,
        render_node,
        renderer,
        manager: DrmOutputManager::new(device, allocator, exporter, Some(gbm), COLOR_FORMATS, formats),
        events,
    })
}

impl Screen {
    /// Lets a game in full screen set the pace, unless the user does not want that.
    fn follow_pace(&self, state: &Compositor) {
        let choice = state.preferences.screen(&self.output.name());
        let may_vary = self.can_vary_refresh && !choice.has_fixed_refresh;
        let varies = may_vary && state.has_one_window_only(&self.output);
        let changed = self.drm_output.with_compositor(|compositor| {
            if compositor.vrr_enabled() == varies {
                return Ok(());
            }
            debug!(
                varies,
                name = self.output.name(),
                "Changing how the screen follows programs"
            );
            compositor.use_vrr(varies)
        });
        if let Err(error) = changed {
            warn!(%error, "The screen keeps its pace");
        }
    }

    /// Tells programs when the screen showed their pictures.
    fn report_frame(&self, listeners: &mut OutputPresentationFeedback, metadata: Option<DrmEventMetadata>) {
        let frame_time = frame_time(&self.output);
        let varies = self.drm_output.with_compositor(|compositor| compositor.vrr_enabled());
        let refresh = if varies {
            Refresh::variable(frame_time)
        } else {
            Refresh::fixed(frame_time)
        };
        let sequence = metadata.as_ref().map_or(0, |metadata| u64::from(metadata.sequence));
        let measured = metadata.and_then(|metadata| match metadata.time {
            DrmEventTime::Monotonic(time) if !time.is_zero() => Some(Time::<Monotonic>::from(time)),
            _ => None,
        });
        let flags = if measured.is_some() {
            FrameKind::Vsync | FrameKind::HwClock | FrameKind::HwCompletion
        } else {
            FrameKind::Vsync
        };
        let time = measured.unwrap_or_else(|| Clock::<Monotonic>::new().now());
        listeners.presented(time, refresh, sequence, flags);
    }
}

fn connection_changed(connections: &mut Vec<Connection>, card: DrmNode, event: DrmScanEvent) {
    match event {
        DrmScanEvent::Connected {
            connector,
            crtc: Some(crtc),
        } => connections.push(Connection { card, connector, crtc }),
        DrmScanEvent::Connected { connector, crtc: None } => {
            let name = connector_name(&connector);
            warn!(name, "The graphics card cannot drive another screen");
        }
        DrmScanEvent::Changed { connector, .. } => {
            let is_same =
                |known: &&mut Connection| known.card == card && known.connector.handle() == connector.handle();
            if let Some(known) = connections.iter_mut().find(is_same) {
                known.connector = connector;
            }
        }
        DrmScanEvent::Disconnected { connector, .. } => {
            connections.retain(|known| known.card != card || known.connector.handle() != connector.handle());
        }
    }
}

/// Draws the desktop with the main card for a screen on another card.
fn draw_frame_for(
    state: &mut Compositor,
    screen: &mut Screen,
    main: &mut Card,
    other: &mut GlesRenderer,
) -> Result<bool, AnyError> {
    screen.follow_pace(state);
    let elements = state.frame(&mut main.renderer, &screen.output);
    let bridge = match &mut screen.bridge {
        Some(bridge) => bridge,
        empty => {
            let drawing = (&mut main.renderer, main.manager.allocator());
            empty.insert(Bridge::new(&screen.output, drawing, other)?)
        }
    };
    let states = bridge.draw(&mut main.renderer, other, &elements)?;
    let picture = [bridge.element()];
    let frame = screen
        .drm_output
        .render_frame(other, &picture, BACKDROP, FrameFlags::empty())
        .map_err(|error| error.to_string())?;
    if frame.needs_sync()
        && let PrimaryPlaneElement::Swapchain(element) = &frame.primary_element
    {
        element.sync.wait()?;
    }
    if frame.is_empty {
        return Ok(false);
    }
    let listeners = state.frame_listeners(&screen.output, &states);
    screen
        .drm_output
        .queue_frame(listeners)
        .map_err(|error| error.to_string())?;
    Ok(true)
}

/// Draws the desktop and returns whether the screen has something new to show.
fn draw_frame(state: &mut Compositor, screen: &mut Screen, renderer: &mut GlesRenderer) -> Result<bool, AnyError> {
    screen.follow_pace(state);
    let elements = state.frame(renderer, &screen.output);
    // Overlay planes stay unused because a window can be on the screen twice in the overview.
    let flags = FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT | FrameFlags::ALLOW_CURSOR_PLANE_SCANOUT;
    let frame = screen
        .drm_output
        .render_frame(renderer, &elements, BACKDROP, flags)
        .map_err(|error| error.to_string())?;
    if frame.needs_sync()
        && let PrimaryPlaneElement::Swapchain(element) = &frame.primary_element
    {
        element.sync.wait()?;
    }
    if frame.is_empty {
        return Ok(false);
    }
    let listeners = state.frame_listeners(&screen.output, &frame.states);
    screen
        .drm_output
        .queue_frame(listeners)
        .map_err(|error| error.to_string())?;
    Ok(true)
}

fn wait_one_frame(state: &Compositor, screen: &mut Screen) {
    let (card, crtc) = (screen.card, screen.crtc);
    let timer = state
        .handle
        .insert_source(Timer::from_duration(frame_time(&screen.output)), move |_, (), state| {
            if let Some(Backend::Native(native)) = &mut state.backend
                && let Some(screen) = native.screen_on(card, crtc)
            {
                screen.is_waiting = false;
            }
            TimeoutAction::Drop
        });
    if let Err(error) = timer {
        error!(%error, "Could not schedule the next frame");
        screen.is_waiting = false;
    }
}

/// Lets a screen mix its colors by a matrix, or shows them as they are.
fn set_color_matrix(device: &DrmDevice, crtc: crtc::Handle, matrix: Option<ColorMatrix>) -> io::Result<()> {
    const PROPERTY: &str = "CTM";
    const NO_MATRIX: u64 = 0;
    let properties = device.get_properties(crtc)?;
    let known = properties.iter().find_map(|(handle, value)| {
        let info = device.get_property(*handle).ok()?;
        (info.name().to_str() == Ok(PROPERTY)).then_some((*handle, *value))
    });
    let Some((property, old)) = known else {
        return match matrix {
            Some(_) => Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the graphics card cannot mix colors",
            )),
            None => Ok(()),
        };
    };
    let Some(matrix) = matrix else {
        return match old {
            NO_MATRIX => Ok(()),
            _ => device.set_property(crtc, property, NO_MATRIX),
        };
    };
    let blob: u64 = device.create_property_blob(&matrix)?.into();
    let shown = device.set_property(crtc, property, blob);
    // The screen keeps its own hold on the matrix.
    device.destroy_property_blob(blob)?;
    shown
}

fn connector_name(connector: &connector::Info) -> String {
    format!("{}-{}", connector.interface().as_str(), connector.interface_id())
}

/// Pictures made of two halves flicker, so they are never offered.
fn is_usable(mode: &DrmMode) -> bool {
    !mode.flags().contains(ModeFlags::INTERLACE)
}

/// Returns the picture size the user chose if the screen has it, or else the one the screen prefers.
fn wanted_mode(modes: &[DrmMode], chosen: Option<ScreenMode>) -> Option<DrmMode> {
    let is_chosen = |mode: &&DrmMode| is_usable(mode) && chosen == Some(Mode::from(**mode).into());
    modes.iter().find(is_chosen).copied().or_else(|| preferred_mode(modes))
}

fn preferred_mode(modes: &[DrmMode]) -> Option<DrmMode> {
    modes
        .iter()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .or_else(|| modes.first())
        .copied()
}

impl Compositor {
    /// Calls the backend, which may change the compositor while it runs.
    pub(crate) fn with_native(&mut self, call: impl FnOnce(&mut Compositor, &mut NativeBackend)) {
        match self.backend.take() {
            Some(Backend::Native(mut native)) => {
                call(self, &mut native);
                self.backend = Some(Backend::Native(native));
            }
            other => self.backend = other,
        }
    }

    fn screen_event(&mut self, card: DrmNode, event: DrmEvent, metadata: Option<DrmEventMetadata>) {
        match event {
            DrmEvent::VBlank(crtc) => self.with_native(|_, native| native.frame_shown(card, crtc, metadata)),
            DrmEvent::Error(error) => error!(%error, "The graphics card reported an error"),
        }
    }

    fn card_event(&mut self, event: UdevEvent) {
        match event {
            UdevEvent::Changed { device_id } => self.with_native(|state, native| {
                let is_used = native.cards.iter().any(|card| card.node.dev_id() == device_id);
                if is_used && native.is_active {
                    native.find_screens(state);
                }
            }),
            UdevEvent::Removed { device_id } => {
                self.with_native(|state, native| native.card_removed(state, device_id));
            }
            UdevEvent::Added { .. } => self.with_native(|state, native| {
                if native.is_active {
                    native.find_cards(state);
                    native.find_screens(state);
                }
            }),
        }
    }

    fn device_event(&mut self, event: InputEvent<LibinputInputBackend>) {
        match event {
            InputEvent::DeviceAdded { device } => self.with_native(|state, native| {
                if device.has_capability(DeviceCapability::Touch) && state.seat.get_touch().is_none() {
                    state.seat.add_touch();
                }
                if device.has_capability(DeviceCapability::Touch) {
                    state.input.touchscreen_size = device.size();
                }
                if device.has_capability(DeviceCapability::TabletTool) {
                    state.input.pen_tablet_size = device.size();
                    let tablets = state.seat.tablet_seat();
                    tablets.add_wp_tablet(&state.display, &TabletDescriptor::from(&device));
                }
                native.device_added(device, state.keyboard.led_state(), &state.preferences);
            }),
            InputEvent::DeviceRemoved { device } => self.with_native(|state, native| {
                if device.has_capability(DeviceCapability::TabletTool) {
                    let tablets = state.seat.tablet_seat();
                    tablets.remove_tablet(&TabletDescriptor::from(&device));
                    if tablets.count_tablets() == 0 {
                        tablets.clear_tools();
                    }
                }
                native.keyboards.retain(|known| *known != device);
                native.pointers.retain(|known| *known != device);
            }),
            other => self.process_input(other),
        }
    }
}

impl NativeBackend {
    pub fn set_up_pointers(&mut self, preferences: &Preferences) {
        for pointer in &mut self.pointers {
            preferences.apply_to(pointer);
        }
    }

    fn device_added(&mut self, mut device: InputDevice, leds: LedState, preferences: &Preferences) {
        if device.has_capability(DeviceCapability::Pointer) {
            preferences.apply_to(&mut device);
            self.pointers.push(device.clone());
        }
        if device.has_capability(DeviceCapability::Keyboard) {
            device.led_update(leds.into());
            self.keyboards.push(device);
        }
    }
}
