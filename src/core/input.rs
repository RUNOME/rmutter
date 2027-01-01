//! Keyboard and pointer input.

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent, InputTime, KeyState,
        KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent, TouchEvent, TouchSlot,
    },
    input::{
        keyboard::{FilterResult, Keycode, Keysym, KeysymHandle, ModifiersState},
        pointer::{AxisFrame, ButtonEvent, CursorIcon, CursorImageStatus},
    },
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        wayland_protocols::xdg::shell::server::xdg_toplevel::State as ToplevelFlag,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER, Size},
};
use tracing::warn;

use super::{
    drag::{Drag, DragKind, Edges, anchored_location, resized},
    frame::{FramePart, TITLE_BAR_HEIGHT},
    keybindings::{ShellAction, Shortcut, chosen_shortcut},
    lock::{stays_with_desktop, works_in_switcher, works_locked},
    placement::{placed_area, snap_target},
    pointer_hold::Push,
    screens::middle,
    shell::{KeyPress, KeyReport, MenuPlace},
    state::Compositor,
    swipe::SwipeTracker,
    touch::SurfaceSize,
    window::{ManagedWindow, Placement, ResizeAnchor, WindowId},
    windows::Hit,
};

/// Codes of mouse buttons in Linux input events.
pub(super) const BUTTON_LEFT: u32 = 0x110;
pub(super) const BUTTON_RIGHT: u32 = 0x111;
const BUTTON_MIDDLE: u32 = 0x112;
/// One wheel notch in high resolution scroll units.
const WHEEL_NOTCH: f64 = 120.0;
const PIXELS_PER_NOTCH: f64 = 15.0;
/// Longest time between the two clicks of a double click.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(400);
/// Distance the pointer moves before a maximized window comes loose.
const UNSNAP_DISTANCE_PX: f64 = 12.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Other,
}

impl MouseButton {
    fn from_code(code: u32) -> Self {
        match code {
            BUTTON_LEFT => MouseButton::Left,
            BUTTON_RIGHT => MouseButton::Right,
            BUTTON_MIDDLE => MouseButton::Middle,
            _ => MouseButton::Other,
        }
    }
}

pub(crate) struct InputState {
    /// When the user last did something.
    pub last_used: Instant,
    pub needs_redraw: bool,
    /// Keys the desktop used, so programs do not see them released.
    used_keys: HashSet<Keycode>,
    /// The key of the screen reader that would lock something, with the state before it.
    kept_locks: Option<(Keycode, ModifiersState)>,
    /// Buttons the shell used, so programs do not see them released.
    used_buttons: HashSet<u32>,
    /// Set while the Super key is down and nothing else was pressed.
    is_super_alone: bool,
    is_super_down: bool,
    /// The title bar button or border under the pointer.
    pub hovered_frame: Option<(WindowId, FramePart)>,
    /// The title bar button that is held down.
    pressed_frame: Option<(WindowId, FramePart)>,
    /// When and where a title bar was last clicked.
    title_click: Option<(WindowId, Instant)>,
    /// The key that is held down and does the same again and again.
    repeat: Option<(Keycode, RegistrationToken)>,
    /// Where a window lands if it is dropped now.
    pub snap: Option<Placement>,
    /// Where a program that locked the pointer shows its own one.
    pub pointer_hint: Option<(WlSurface, Point<f64, Logical>)>,
    /// The last place from a device that reports places instead of movements.
    last_place: Option<Point<f64, Logical>>,
    /// Whether the screen was touched after the last use of a mouse or a keyboard.
    pub is_touched: bool,
    /// Fingers the shell used, so programs do not see them.
    pub used_fingers: HashSet<TouchSlot>,
    /// Whether programs wait for the end of a group of touch events.
    pub has_open_touch_frame: bool,
    /// The finger that is used as a mouse.
    pub pointing_finger: Option<TouchSlot>,
    /// Where every finger on the screen is.
    pub fingers: HashMap<TouchSlot, Point<f64, Logical>>,
    /// Whether the fingers on the screen belong to the desktop until all of them left.
    pub is_swiping_screen: bool,
    /// Where a finger rests and what waits for it to rest long enough.
    pub long_press: Option<(Point<f64, Logical>, RegistrationToken)>,
    /// The finger that may pull the keyboard up, with where it started.
    pub pulling_finger: Option<(TouchSlot, Point<f64, Logical>)>,
    /// The swipe of several fingers over the desktop.
    pub swipe: Option<SwipeTracker>,
    /// Two fingers on a touchpad that may turn out to swipe.
    pub two_fingers: Option<SwipeTracker>,
    pub touchscreen_size: Option<SurfaceSize>,
    pub pen_tablet_size: Option<SurfaceSize>,
    /// The mouse button a pen holds down for a program that does not know pens.
    pub pen_button: Option<u32>,
}

impl Default for InputState {
    fn default() -> Self {
        Self {
            last_used: Instant::now(),
            needs_redraw: false,
            used_keys: HashSet::new(),
            kept_locks: None,
            used_buttons: HashSet::new(),
            is_super_alone: false,
            is_super_down: false,
            hovered_frame: None,
            pressed_frame: None,
            title_click: None,
            repeat: None,
            snap: None,
            pointer_hint: None,
            last_place: None,
            is_touched: false,
            used_fingers: HashSet::new(),
            has_open_touch_frame: false,
            pointing_finger: None,
            fingers: HashMap::new(),
            is_swiping_screen: false,
            long_press: None,
            pulling_finger: None,
            swipe: None,
            two_fingers: None,
            touchscreen_size: None,
            pen_tablet_size: None,
            pen_button: None,
        }
    }
}

impl InputState {
    /// Forgets what a button went down on, so letting go does nothing.
    pub fn forget_press(&mut self) {
        self.pressed_frame = None;
        self.title_click = None;
        self.snap = None;
    }
}

/// What to do with a key the desktop uses.
#[derive(Clone, Copy)]
pub(super) enum KeyUse {
    Shortcut(Shortcut),
    Shell(KeyPress),
    Drag(DragKey),
    Ignore,
}

/// What a key does to a window that is being moved or resized.
#[derive(Clone, Copy)]
pub(super) enum DragKey {
    Move(Point<f64, Logical>),
    Finish,
    Cancel,
}

impl DragKey {
    fn from_keysym(key: Keysym, modifiers: &ModifiersState) -> Option<Self> {
        const STEP_PX: f64 = 10.0;
        const SMALL_STEP_PX: f64 = 1.0;
        let step = if modifiers.ctrl { SMALL_STEP_PX } else { STEP_PX };
        let way = match key {
            Keysym::Left | Keysym::KP_Left => (-step, 0.0),
            Keysym::Right | Keysym::KP_Right => (step, 0.0),
            Keysym::Up | Keysym::KP_Up => (0.0, -step),
            Keysym::Down | Keysym::KP_Down => (0.0, step),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => return Some(DragKey::Finish),
            Keysym::Escape => return Some(DragKey::Cancel),
            _ => return None,
        };
        Some(DragKey::Move(way.into()))
    }
}

impl KeyUse {
    /// Returns whether holding the key does the same again.
    fn repeats(self) -> bool {
        match self {
            KeyUse::Shortcut(Shortcut::Shell(ShellAction::Media(key))) => key.repeats(),
            KeyUse::Shortcut(Shortcut::Shell(ShellAction::SwitchWindows { .. })) => true,
            // Holding Enter must not send a password again and again.
            KeyUse::Shell(press) => !matches!(press.key, Keysym::Return | Keysym::KP_Enter | Keysym::Escape),
            KeyUse::Drag(key) => matches!(key, DragKey::Move(_)),
            KeyUse::Shortcut(_) | KeyUse::Ignore => false,
        }
    }
}

/// Returns the bits X11 has for modifiers.
fn modifier_bits(modifiers: &ModifiersState) -> u32 {
    let ModifiersState {
        shift,
        caps_lock,
        ctrl,
        alt,
        num_lock,
        iso_level5_shift,
        logo,
        iso_level3_shift,
        ..
    } = *modifiers;
    let in_order = [
        shift,
        caps_lock,
        ctrl,
        alt,
        num_lock,
        iso_level5_shift,
        logo,
        iso_level3_shift,
    ];
    let bits = in_order.into_iter().enumerate();
    bits.map(|(place, is_on)| u32::from(is_on) << place).sum()
}

fn is_super(key: Keysym) -> bool {
    matches!(key, Keysym::Super_L | Keysym::Super_R)
}

impl Compositor {
    pub(crate) fn process_input<B: InputBackend>(&mut self, event: InputEvent<B>) {
        self.note_use();
        match &event {
            InputEvent::TouchDown { .. } => self.input.is_touched = true,
            InputEvent::Keyboard { .. }
            | InputEvent::PointerMotion { .. }
            | InputEvent::PointerMotionAbsolute { .. }
            | InputEvent::PointerButton { .. } => self.input.is_touched = false,
            _ => {}
        }
        match event {
            InputEvent::Keyboard { event } => self.key_changed(event.key_code(), event.state(), event.time()),
            InputEvent::PointerMotion { event } => {
                let push = Push {
                    delta: event.delta(),
                    delta_raw: event.delta_unaccel(),
                    time: event.time(),
                };
                let wanted = self.on_screen(self.pointer.current_location() + push.delta);
                self.pointer_pushed(push, wanted);
            }
            InputEvent::PointerMotionAbsolute { event } => {
                let place = event.position_transformed(self.screen().size) + self.screen().loc.to_f64();
                let delta = place - self.input.last_place.replace(place).unwrap_or(place);
                let push = Push {
                    delta,
                    delta_raw: delta,
                    time: event.time(),
                };
                self.pointer_pushed(push, place);
            }
            InputEvent::PointerButton { event } => {
                self.button_changed(event.button_code(), event.state(), event.time());
            }
            InputEvent::PointerAxis { event } => self.scrolled::<B>(&event),
            InputEvent::TouchDown { event } => self.touch_down::<B>(&event),
            InputEvent::TouchMotion { event } => self.touch_moved::<B>(&event),
            InputEvent::TouchUp { event } => self.touch_up(event.slot(), event.time()),
            InputEvent::TouchFrame { .. } => self.touch_frame(),
            InputEvent::TouchCancel { .. } => self.touch_cancelled(),
            InputEvent::TabletToolProximity { event } => self.pen_came_or_left::<B>(&event),
            InputEvent::TabletToolAxis { event } => self.pen_moved::<B>(&event),
            InputEvent::TabletToolTip { event } => self.pen_tip_changed::<B>(&event),
            InputEvent::TabletToolButton { event } => self.pen_button_changed::<B>(&event),
            InputEvent::SwitchToggle { event } => self.switch_changed::<B>(&event),
            other => self.follow_gesture(other),
        }
    }

    pub(super) fn key_changed(&mut self, code: Keycode, key_state: KeyState, time: InputTime) {
        let keyboard = self.keyboard.clone();
        let serial = SERIAL_COUNTER.next_serial();
        let is_pressed = key_state == KeyState::Pressed;
        let locked_before = keyboard.modifier_state();
        let key_use = keyboard.input(self, code, key_state, serial, time, |state, modifiers, key| {
            if state.is_key_taken(is_pressed, modifiers, &key, locked_before) {
                return FilterResult::Intercept(KeyUse::Ignore);
            }
            match key_state {
                KeyState::Pressed => state.key_pressed(code, modifiers, &key),
                KeyState::Released => state.key_released(code, &key),
            }
        });
        if !is_pressed {
            self.keep_locks(code);
        }
        if is_pressed || self.input.repeat.as_ref().is_some_and(|(held, _)| *held == code) {
            self.stop_repeat();
        }
        match key_use {
            Some(key_use) if is_pressed => self.use_held_key(code, key_use),
            Some(key_use) => self.use_key(key_use),
            None => {}
        }
    }

    /// Uses a key that was pressed, again and again while it is held.
    pub(super) fn use_held_key(&mut self, code: Keycode, key_use: KeyUse) {
        self.use_key(key_use);
        if key_use.repeats() {
            self.start_repeat(code, key_use);
        }
    }

    fn use_key(&mut self, key_use: KeyUse) {
        match key_use {
            KeyUse::Shortcut(shortcut) => self.run_shortcut(shortcut),
            KeyUse::Shell(press) => {
                self.with_shell(|shell, compositor| shell.key(compositor, press));
                self.queue_redraw();
            }
            KeyUse::Drag(key) => self.drag_with_key(key),
            KeyUse::Ignore => {}
        }
    }

    fn start_repeat(&mut self, code: Keycode, key_use: KeyUse) {
        let Some(repeat) = self.preferences.key_repeat else {
            return;
        };
        let timer = Timer::from_duration(repeat.delay);
        let started = self.handle.insert_source(timer, move |_, (), state| {
            if matches!(key_use, KeyUse::Shell(_)) && !state.shell_has_keyboard() {
                state.input.repeat = None;
                return TimeoutAction::Drop;
            }
            state.use_key(key_use);
            TimeoutAction::ToDuration(repeat.interval)
        });
        match started {
            Ok(token) => self.input.repeat = Some((code, token)),
            Err(error) => warn!(%error, "Held keys do not repeat"),
        }
    }

    pub(crate) fn stop_repeat(&mut self) {
        if let Some((_, token)) = self.input.repeat.take() {
            self.handle.remove(token);
        }
    }

    /// Offers a key to the screen reader and returns whether it keeps the key.
    fn is_key_taken(
        &mut self,
        is_pressed: bool,
        modifiers: &ModifiersState,
        key: &KeysymHandle<'_>,
        before: ModifiersState,
    ) -> bool {
        let report = KeyReport {
            key: key.modified_sym(),
            code: key.raw_code().raw(),
            is_pressed,
            modifiers: modifier_bits(modifiers),
        };
        let is_taken = self.with_shell(|shell, _| shell.watch_key(report)).unwrap_or(false);
        if is_taken && is_pressed {
            self.input.is_super_alone = false;
            if matches!(report.key, Keysym::Caps_Lock | Keysym::Num_Lock) {
                self.input.kept_locks = Some((key.raw_code(), before));
            }
        }
        is_taken
    }

    /// Gives Caps Lock and Num Lock back the state they had before the screen reader used one of them.
    fn keep_locks(&mut self, code: Keycode) {
        let Some((_, before)) = self.input.kept_locks.take_if(|(held, _)| *held == code) else {
            return;
        };
        let keyboard = self.keyboard.clone();
        let mut state = keyboard.modifier_state();
        (state.caps_lock, state.num_lock) = (before.caps_lock, before.num_lock);
        keyboard.set_modifier_state(state);
        keyboard.advertise_modifier_state(self);
    }

    fn key_pressed(
        &mut self,
        code: Keycode,
        modifiers: &ModifiersState,
        key: &KeysymHandle<'_>,
    ) -> FilterResult<KeyUse> {
        let typed = key.modified_sym();
        let has_given_shortcuts = self.has_given_shortcuts();
        self.input.is_super_alone = is_super(typed) && !has_given_shortcuts;
        self.input.is_super_down |= is_super(typed);
        let latin = key.raw_latin_sym_or_raw_current_sym().unwrap_or(typed);
        let shortcut = chosen_shortcut(&self.preferences.bindings, modifiers, typed, latin);
        let shortcut = shortcut.filter(|found| !self.is_locked || works_locked(*found));
        let shortcut = shortcut.filter(|found| !has_given_shortcuts || stays_with_desktop(*found));
        let has_switcher = self.has_switcher();
        let shortcut = shortcut.filter(|found| !has_switcher || works_in_switcher(*found));
        let drag_key = DragKey::from_keysym(latin, modifiers).filter(|_| self.drag.is_some());
        let key_use = if let Some(key) = drag_key {
            KeyUse::Drag(key)
        } else if let Some(shortcut) = shortcut {
            KeyUse::Shortcut(shortcut)
        } else if self.shell_has_keyboard() && !typed.is_modifier_key() {
            let is_text = !modifiers.ctrl && !modifiers.alt && !modifiers.logo;
            let character = typed.key_char().filter(|character| is_text && !character.is_control());
            let press = KeyPress { key: typed, character };
            if self.offer_key(code, press) {
                return FilterResult::Forward;
            }
            KeyUse::Shell(press)
        } else {
            return FilterResult::Forward;
        };
        self.input.used_keys.insert(code);
        FilterResult::Intercept(key_use)
    }

    fn key_released(&mut self, code: Keycode, key: &KeysymHandle<'_>) -> FilterResult<KeyUse> {
        let released = key.modified_sym();
        if is_super(released) {
            self.input.is_super_down = false;
            if std::mem::take(&mut self.input.is_super_alone) {
                self.queue_shell_action(ShellAction::ToggleOverview);
            }
        }
        if is_super(released)
            || matches!(
                released,
                Keysym::Alt_L | Keysym::Alt_R | Keysym::Meta_L | Keysym::Meta_R
            )
        {
            self.queue_shell_action(ShellAction::FinishSwitch);
        }
        if self.input.used_keys.remove(&code) {
            FilterResult::Intercept(KeyUse::Ignore)
        } else {
            FilterResult::Forward
        }
    }

    /// Runs a shell action after the current event, when the keyboard is free again.
    fn queue_shell_action(&self, action: ShellAction) {
        self.handle
            .insert_idle(move |state| state.run_shortcut(Shortcut::Shell(action)));
    }

    pub(super) fn run_shortcut(&mut self, shortcut: Shortcut) {
        if self.is_locked && !works_locked(shortcut) {
            return;
        }
        match (shortcut, self.focused) {
            (Shortcut::Shell(action), _) => {
                self.with_shell(|shell, compositor| shell.action(compositor, action));
                self.refresh_pointer();
            }
            (Shortcut::SwitchWorkspace(step), _) => self.step_workspace(step),
            (Shortcut::MoveToWorkspace(step), _) => self.step_window_workspace(step),
            (Shortcut::SwitchTerminal(number), _) => {
                self.with_native(|_, native| native.switch_terminal(number));
            }
            (Shortcut::TakeShortcutsBack, _) => self.take_shortcuts_back(),
            (Shortcut::ShowDesktop, _) => self.toggle_desktop(),
            (Shortcut::SwitchWithinApp { is_backward }, _) => self.switch_within_app(is_backward),
            (Shortcut::CycleWindows { is_backward }, _) => self.cycle_windows(is_backward),
            (Shortcut::Magnify(change), _) => self.magnify(change),
            (Shortcut::WindowMenu, _) => self.show_focused_menu(),
            (Shortcut::Close, Some(id)) => self.close_window(id),
            (Shortcut::MoveToScreen(direction), Some(id)) => self.move_to_screen(id, direction),
            (Shortcut::Minimize, Some(id)) => self.minimize_window(id),
            (Shortcut::MoveWindow, Some(id)) => self.move_with_keys(id),
            (Shortcut::ResizeWindow, Some(id)) => self.resize_with_keys(id),
            (Shortcut::ToggleMaximized, Some(id)) => self.toggle_maximized(id),
            (Shortcut::Place(placement), Some(id)) => self.place_window(id, placement),
            (Shortcut::Restore, Some(id)) => self.place_window(id, Placement::Floating),
            (_, None) => {}
        }
        self.queue_redraw();
    }

    /// Puts the pointer in the middle of the main screen.
    pub(crate) fn center_pointer(&mut self) {
        self.pointer_moved(middle(self.screen()), InputTime::now());
    }

    pub(crate) fn pointer_moved(&mut self, position: Point<f64, Logical>, time: InputTime) {
        self.queue_redraw();
        if self.drag.is_some() {
            self.drag_to(position);
            self.send_motion(position, None, time);
            return;
        }
        let is_on_shell = !self.pointer.is_grabbed() && self.is_shell_at(position);
        let hit = if is_on_shell { None } else { self.hit_at(position) };
        self.input.hovered_frame = match hit {
            Some(Hit::Frame(id, part)) if !self.pointer.is_grabbed() => Some((id, part)),
            _ => None,
        };
        let focus = match hit {
            Some(Hit::Surface(_, surface, origin) | Hit::Popup(surface, origin)) => Some((surface, origin)),
            Some(Hit::Frame(..)) | None => None,
        };
        if focus.is_none() {
            let icon = match self.input.hovered_frame {
                Some((_, part)) => part.cursor(),
                None if is_on_shell => self.with_shell(|shell, _| shell.pointer_shape()).unwrap_or_default(),
                None => CursorIcon::Default,
            };
            self.cursor = CursorImageStatus::Named(icon);
        }
        self.send_motion(position, focus, time);
        self.update_pointer_hold();
    }

    /// Closes the menu that a program has open, so that the pointer reaches the shell.
    pub fn close_program_menu(&mut self) {
        self.close_popups(InputTime::now());
    }

    fn close_popups(&mut self, time: InputTime) {
        if self.pointer.is_grabbed() {
            let pointer = self.pointer.clone();
            pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), time);
        }
    }

    /// Tells the shell where the pointer is and returns whether something of the shell is there.
    pub(super) fn is_shell_at(&mut self, position: Point<f64, Logical>) -> bool {
        self.with_shell(|shell, compositor| shell.pointer_moved(compositor, compositor.shell_point(position)))
            .unwrap_or(false)
            && self.suggestion_at(position).is_none()
    }

    pub(super) fn button_changed(&mut self, code: u32, state: ButtonState, time: InputTime) {
        self.input.is_super_alone = false;
        self.queue_redraw();
        let is_pressed = state == ButtonState::Pressed;
        let position = self.pointer.current_location();
        if is_pressed && self.drag.is_some() {
            // A menu started the drag, so a click ends it and means nothing else.
            self.finish_drag();
            self.input.used_buttons.insert(code);
            return;
        }
        if !is_pressed && self.drag.is_some() {
            self.finish_drag();
        } else if !is_pressed && self.input.pressed_frame.is_some() {
            self.frame_released();
            return;
        } else if self.button_for_shell(code, is_pressed, position) {
            // Popups of programs close when the user clicks something else.
            if is_pressed {
                self.close_popups(time);
            }
            return;
        } else if is_pressed && !self.pointer.is_grabbed() {
            self.window_pressed(code, position);
        }
        let event = ButtonEvent {
            button: code,
            state,
            serial: SERIAL_COUNTER.next_serial(),
            time,
        };
        let pointer = self.pointer.clone();
        pointer.button(self, &event);
        pointer.frame(self);
        if !is_pressed {
            self.refresh_pointer();
        }
    }

    /// Offers a button to the shell, which keeps a button from press to release.
    fn button_for_shell(&mut self, code: u32, is_pressed: bool, position: Point<f64, Logical>) -> bool {
        if !is_pressed && !self.input.used_buttons.remove(&code) {
            return false;
        }
        if is_pressed && self.suggestion_at(position).is_some() {
            return false;
        }
        let button = MouseButton::from_code(code);
        let is_used = self
            .with_shell(|shell, compositor| {
                shell.button(compositor, compositor.shell_point(position), button, is_pressed)
            })
            .unwrap_or(false);
        if is_pressed && is_used {
            self.input.used_buttons.insert(code);
        }
        is_used || !is_pressed
    }

    fn window_pressed(&mut self, code: u32, position: Point<f64, Logical>) {
        let (id, part) = match self.hit_at(position) {
            Some(Hit::Surface(id, ..)) => (id, None),
            Some(Hit::Frame(id, part)) => (id, Some(part)),
            Some(Hit::Popup(..)) => return,
            None => {
                if MouseButton::from_code(code) == MouseButton::Right {
                    self.show_menu(MenuPlace::Desktop, position);
                }
                return;
            }
        };
        self.activate_window(id);
        self.expect_answer(id);
        if !self.input.is_super_down {
            if part == Some(FramePart::Title) && MouseButton::from_code(code) == MouseButton::Right {
                self.show_menu(MenuPlace::Window(id), position);
                return;
            }
            if let (Some(part), MouseButton::Left) = (part, MouseButton::from_code(code)) {
                self.frame_pressed(id, part);
            }
            return;
        }
        match MouseButton::from_code(code) {
            MouseButton::Left => self.start_drag(id, DragKind::Move),
            MouseButton::Right => {
                let edges = self.nearest_edges(id, position);
                self.start_drag(id, DragKind::Resize(edges));
            }
            MouseButton::Middle | MouseButton::Other => {}
        }
    }

    pub(crate) fn show_menu(&mut self, place: MenuPlace, position: Point<f64, Logical>) {
        self.with_shell(|shell, compositor| {
            let position = compositor.shell_point(position);
            shell.show_menu(compositor, place, position);
        });
        self.queue_redraw();
    }

    /// Opens the menu of the window in use at its corner.
    fn show_focused_menu(&mut self) {
        let focused = self.focused.and_then(|id| self.window(id));
        if let Some((id, frame)) = focused.map(|managed| (managed.id, managed.frame())) {
            self.show_menu(MenuPlace::FocusedWindow(id), frame.loc.to_f64());
        }
    }

    /// Forgets drags and buttons that are held on windows.
    pub(crate) fn stop_window_input(&mut self) {
        self.drag = None;
        self.input.snap = None;
        self.input.pressed_frame = None;
        self.input.title_click = None;
    }

    fn frame_pressed(&mut self, id: WindowId, part: FramePart) {
        match part {
            FramePart::Title => {
                let now = Instant::now();
                let is_double_click = self
                    .input
                    .title_click
                    .take()
                    .is_some_and(|(last, time)| last == id && now.duration_since(time) <= DOUBLE_CLICK_TIME);
                if is_double_click {
                    self.toggle_maximized(id);
                } else {
                    self.input.title_click = Some((id, now));
                    self.start_drag(id, DragKind::Move);
                }
            }
            FramePart::Border(edges) => self.start_drag(id, DragKind::Resize(edges)),
            FramePart::Minimize | FramePart::Maximize | FramePart::Close => {
                self.input.pressed_frame = Some((id, part));
            }
        }
    }

    /// Uses a title bar button if the pointer is still on it.
    fn frame_released(&mut self) {
        let pressed = self.input.pressed_frame.take();
        if pressed != self.input.hovered_frame {
            return;
        }
        match pressed {
            Some((id, FramePart::Close)) => self.close_window(id),
            Some((id, FramePart::Minimize)) => self.minimize_window(id),
            Some((id, FramePart::Maximize)) => self.toggle_maximized(id),
            _ => {}
        }
    }

    fn toggle_maximized(&mut self, id: WindowId) {
        let Some(managed) = self.window(id).filter(|managed| managed.can_resize()) else {
            return;
        };
        let placement = if managed.placement == Placement::Maximized {
            Placement::Floating
        } else {
            Placement::Maximized
        };
        self.place_window(id, placement);
    }

    /// Picks the corner of a window that is closest to a position.
    pub(super) fn nearest_edges(&self, id: WindowId, position: Point<f64, Logical>) -> Edges {
        let frame = self
            .window(id)
            .map(|managed| managed.frame().to_f64())
            .unwrap_or_default();
        let is_left = position.x < frame.loc.x + frame.size.w / 2.0;
        let is_top = position.y < frame.loc.y + frame.size.h / 2.0;
        Edges {
            left: is_left,
            right: !is_left,
            top: is_top,
            bottom: !is_top,
        }
    }

    pub(crate) fn start_drag(&mut self, id: WindowId, kind: DragKind) {
        if self.is_locked {
            return;
        }
        let is_moving = self
            .drag
            .is_some_and(|drag| drag.window == id && matches!((drag.kind, kind), (DragKind::Move, DragKind::Move)));
        let Some(managed) = self.window_mut(id) else {
            return;
        };
        if is_moving {
            // A slow program can ask again for a drag that already began.
            return;
        }
        let frame_start = managed.frame();
        let was_tiled = managed.tile.is_beside_others();
        if let DragKind::Resize(edges) = kind {
            if managed.placement != Placement::Floating {
                return;
            }
            managed.anchor = Some(ResizeAnchor {
                edges,
                start: frame_start,
            });
        } else if managed.placement == Placement::Fullscreen {
            return;
        }
        let pointer = self.pointer.clone();
        let position = pointer.current_location();
        // A program can ask for a drag after the pointer has already moved away from where the button went down.
        let pointer_start = pointer.grab_start_data().map_or(position, |grab| grab.location);
        pointer.unset_grab(self, SERIAL_COUNTER.next_serial(), InputTime::now());
        self.drag = Some(Drag {
            window: id,
            kind,
            pointer_start,
            was_tiled,
            frame_start,
        });
        if pointer_start != position {
            self.drag_to(position);
        }
        self.send_motion(position, None, InputTime::now());
    }

    fn drag_to(&mut self, position: Point<f64, Logical>) {
        let Some(drag) = self.drag else {
            return;
        };
        let moved = position - drag.pointer_start;
        match drag.kind {
            DragKind::Move => self.move_dragged(drag, position, moved),
            DragKind::Resize(edges) => self.resize_dragged(drag, edges, moved),
        }
    }

    fn move_dragged(&mut self, drag: Drag, position: Point<f64, Logical>, moved: Point<f64, Logical>) {
        let work_area = self.work_area(self.screen_at(position));
        let Some(managed) = self.window(drag.window) else {
            return;
        };
        if managed.placement != Placement::Floating {
            if moved.x.hypot(moved.y) >= UNSNAP_DISTANCE_PX {
                self.loosen_dragged(drag, position);
            }
            return;
        }
        let mut location = drag.frame_start.loc + moved.to_i32_round();
        location.y = location.y.max(work_area.loc.y);
        if let Some(managed) = self.window_mut(drag.window) {
            managed.location = location;
            managed.anchor = None;
            managed.tell_x11_place();
        }
        let has_active_edges = self.preferences.has_active_edges;
        self.input.snap = snap_target(position, work_area).filter(|_| has_active_edges);
    }

    /// Gives a window its own size back and keeps it under the pointer.
    fn loosen_dragged(&mut self, drag: Drag, position: Point<f64, Logical>) {
        let Some(restore) = self.window(drag.window).and_then(|managed| managed.restore) else {
            return;
        };
        let share = (position.x - f64::from(drag.frame_start.loc.x)) / f64::from(drag.frame_start.size.w.max(1));
        let left = position.x - f64::from(restore.size.w) * share;
        let location = Point::from((left.round() as i32, drag.frame_start.loc.y));
        self.place_window_during_drag(drag, Rectangle::new(location, restore.size), position);
    }

    fn place_window_during_drag(&mut self, drag: Drag, frame: Rectangle<i32, Logical>, position: Point<f64, Logical>) {
        if let Some(managed) = self.window_mut(drag.window) {
            managed.restore = Some(frame);
        }
        self.drag = None;
        self.place_window(drag.window, Placement::Floating);
        self.drag = Some(Drag {
            pointer_start: position,
            frame_start: frame,
            ..drag
        });
    }

    fn resize_dragged(&mut self, drag: Drag, edges: Edges, moved: Point<f64, Logical>) {
        let Some(managed) = self.window(drag.window) else {
            return;
        };
        let size = resized(drag.frame_start.size, edges, moved, managed.size_limits());
        if let Some(toplevel) = managed.window.toplevel() {
            let content = managed.content_size(size);
            toplevel.with_pending_state(|state| {
                state.states.set(ToplevelFlag::Resizing);
                state.size = Some(content);
            });
            toplevel.send_pending_configure();
        }
        self.resize_x11(drag, edges, size);
    }

    fn resize_x11(&mut self, drag: Drag, edges: Edges, size: Size<i32, Logical>) {
        let Some(managed) = self.window_mut(drag.window) else {
            return;
        };
        let Some(surface) = managed.window.x11_surface().cloned() else {
            return;
        };
        managed.location = anchored_location(drag.frame_start, edges, size);
        let area = managed.x11_area(size);
        // The program may answer later, so the frame stays around what it has drawn.
        if let Some(area) = area
            && let Err(error) = surface.configure_with_sync(area, None)
        {
            warn!(%error, "Could not resize an X11 window");
        }
        managed.location = anchored_location(drag.frame_start, edges, managed.frame().size);
    }

    /// Lets the arrow keys move a window, with the pointer in the middle of its top.
    fn move_with_keys(&mut self, id: WindowId) {
        let Some(frame) = self.window(id).map(ManagedWindow::frame) else {
            return;
        };
        let top = Point::from((frame.loc.x + frame.size.w / 2, frame.loc.y + TITLE_BAR_HEIGHT / 2));
        self.pointer_moved(self.on_screen(top.to_f64()), InputTime::now());
        self.move_with_pointer(id);
    }

    /// Lets the arrow keys move the lower right corner of a window.
    fn resize_with_keys(&mut self, id: WindowId) {
        const LOWER_RIGHT: Edges = Edges {
            left: false,
            right: true,
            top: false,
            bottom: true,
        };
        let resizable = self.window(id).filter(|managed| managed.can_resize());
        let Some(frame) = resizable.map(ManagedWindow::frame) else {
            return;
        };
        self.pointer_moved(self.on_screen((frame.loc + frame.size).to_f64()), InputTime::now());
        self.start_drag(id, DragKind::Resize(LOWER_RIGHT));
    }

    fn drag_with_key(&mut self, key: DragKey) {
        match key {
            DragKey::Move(way) => {
                let place = self.on_screen(self.pointer.current_location() + way);
                self.pointer_moved(place, InputTime::now());
            }
            DragKey::Finish => self.finish_drag(),
            DragKey::Cancel => self.cancel_drag(),
        }
        self.queue_redraw();
    }

    /// Puts a dragged window back to where it was.
    fn cancel_drag(&mut self) {
        let Some(drag) = self.drag else {
            return;
        };
        self.input.snap = None;
        match drag.kind {
            DragKind::Move => {
                if let Some(managed) = self.window_mut(drag.window)
                    && managed.placement == Placement::Floating
                {
                    managed.location = drag.frame_start.loc;
                    managed.tell_x11_place();
                    if drag.was_tiled {
                        managed.tile.put_back();
                    }
                }
            }
            DragKind::Resize(edges) => self.resize_dragged(drag, edges, Point::default()),
        }
        self.finish_drag();
    }

    fn finish_drag(&mut self) {
        let Some(drag) = self.drag.take() else {
            return;
        };
        let snap = self.input.snap.take();
        if let (DragKind::Move, Some(placement)) = (drag.kind, snap) {
            // The window later goes back to where the drag began, not to the edge of the screen.
            if let Some(managed) = self.window_mut(drag.window) {
                managed.location = drag.frame_start.loc;
            }
            self.place_window_on(drag.window, placement, self.screen_with_pointer());
            if let (Placement::Tiled(side), true) = (placement, self.preferences.tiles_windows) {
                self.snap_window(drag.window, side);
            }
        }
        // The window may have come from another screen.
        self.tidy_workspaces();
        self.tile_windows();
        self.tell_windows_their_screens();
        if let Some(toplevel) = self.window(drag.window).and_then(|managed| managed.window.toplevel()) {
            toplevel.with_pending_state(|state| state.states.unset(ToplevelFlag::Resizing));
            toplevel.send_pending_configure();
        }
    }

    /// Returns where the shell sees a position on the desktop.
    pub(super) fn shell_point(&self, position: Point<f64, Logical>) -> rtk::Point {
        let position = position - self.screen().loc.to_f64();
        rtk::Point::new(position.x as f32, position.y as f32)
    }

    /// Returns the area a dragged window would fill if it were dropped now.
    pub fn snap_preview(&self) -> Option<Rectangle<i32, Logical>> {
        self.drag?;
        let screen = self.screen_with_pointer();
        placed_area(self.input.snap?, self.work_area(screen), screen).map(|area| self.seen_by_shell(area))
    }

    fn scrolled<B: InputBackend>(&mut self, event: &B::PointerAxisEvent) {
        self.queue_redraw();
        let notches = |axis: Axis| {
            event
                .amount_v120(axis)
                .map(|amount| amount / WHEEL_NOTCH)
                .or_else(|| event.amount(axis).map(|amount| amount / PIXELS_PER_NOTCH))
                .unwrap_or(0.0)
        };
        let amount = |axis: Axis| event.amount(axis).unwrap_or_default();
        let moved = Point::from((amount(Axis::Horizontal), amount(Axis::Vertical)));
        if event.source() == AxisSource::Finger && self.follow_two_fingers(moved, event.time()) {
            return;
        }
        let position = self.shell_point(self.pointer.current_location());
        let is_used =
            self.with_shell(|shell, compositor| shell.scrolled(compositor, position, notches(Axis::Vertical)));
        if is_used == Some(true) {
            return;
        }
        let mut frame = AxisFrame::new(event.time()).source(event.source());
        for axis in [Axis::Horizontal, Axis::Vertical] {
            let amount = event.amount(axis).unwrap_or_else(|| notches(axis) * PIXELS_PER_NOTCH);
            if amount != 0.0 {
                frame = frame.value(axis, amount);
                if let Some(steps) = event.amount_v120(axis) {
                    frame = frame.v120(axis, steps as i32);
                }
            } else if event.source() == AxisSource::Finger && event.amount(axis).is_some() {
                frame = frame.stop(axis);
            }
        }
        let pointer = self.pointer.clone();
        pointer.axis(self, frame);
        pointer.frame(self);
    }
}
