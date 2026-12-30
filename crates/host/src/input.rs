//! Pointer and keyboard input through Wayland's virtual device protocols, which need
//! no special permissions.

use std::{
    collections::{HashMap, HashSet},
    os::fd::{AsFd, OwnedFd},
    sync::mpsc,
    time::Instant,
};

use anyhow::{Context, Result};
use niri_pocket_proto::message::MouseButton;
use wayland_client::{
    Connection, Dispatch, EventQueue, QueueHandle, WEnum, delegate_noop,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat},
};
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::{
    zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1,
    zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1,
};
use wayland_protocols_wlr::virtual_pointer::v1::client::{
    zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1,
    zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1,
};
use xkbcommon::xkb;

const KEY_ENTER: u32 = 28;
const KEY_TAB: u32 = 15;
const KEY_LEFTSHIFT: u32 = 42;
/// xkb key codes are evdev codes plus this.
const XKB_OFFSET: u32 = 8;
/// Highest evdev code the app may press (`KEY_MAX` for keyboards in xkb's range).
const KEY_LIMIT: u16 = 247;
/// Longest text typed from one message, in characters.
const MAX_TEXT: usize = 4096;
/// First key of the throwaway keymap: letter keys, which no app treats as special.
const SPARE_KEY: u32 = 16;
const SPARE_KEYS: usize = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// Absolute positions refer to this output from now on.
    Output(String),
    Motion {
        dx: f32,
        dy: f32,
    },
    Position {
        x: f32,
        y: f32,
    },
    Button {
        button: MouseButton,
        pressed: bool,
    },
    /// Zero on both axes ends the scroll, letting apps start kinetic scrolling.
    Scroll {
        dx: f32,
        dy: f32,
    },
    Key {
        code: u16,
        pressed: bool,
    },
    Text(String),
}

/// Start the input thread. It releases everything it holds when the sender is dropped.
///
/// With `real_keyboard`, key presses go through the kernel where that is permitted, so
/// that they also trigger the compositor's own shortcuts. They then reach whichever
/// session is in the foreground, not necessarily the one in `WAYLAND_DISPLAY`.
pub fn start(real_keyboard: bool) -> Result<mpsc::Sender<Input>> {
    let (tx, rx) = mpsc::channel();
    let (opened, result) = mpsc::channel();
    std::thread::Builder::new().name("input".into()).spawn(move || {
        // Opened here because xkb state cannot move between threads.
        let mut devices = match Devices::open(real_keyboard) {
            Ok(devices) => devices,
            Err(e) => return drop(opened.send(Err(e))),
        };
        let _ = opened.send(Ok(()));
        while let Ok(first) = rx.recv() {
            devices.apply(first);
            // One flush for everything already waiting.
            while let Ok(next) = rx.try_recv() {
                devices.apply(next);
            }
            if let Err(e) = devices.sync() {
                return log::warn!("input stopped: {e:#}");
            }
        }
        devices.release_all();
        let _ = devices.queue.roundtrip(&mut devices.state);
    })?;
    result.recv().context("the input thread died")??;
    Ok(tx)
}

#[derive(Default)]
struct State {
    outputs: Vec<(wl_output::WlOutput, String)>,
    keymap: Option<(OwnedFd, u32)>,
}

struct Devices {
    queue: EventQueue<State>,
    state: State,
    seat: wl_seat::WlSeat,
    pointers: ZwlrVirtualPointerManagerV1,
    pointer: ZwlrVirtualPointerV1,
    /// Absolute pointer, tied to one output.
    screen: Option<ZwlrVirtualPointerV1>,
    keyboard: ZwpVirtualKeyboardV1,
    /// Used for key presses instead of `keyboard` when available.
    kernel: Option<evdev::uinput::VirtualDevice>,
    /// Types characters the user's layout lacks, using keymaps made on the spot.
    spare: ZwpVirtualKeyboardV1,
    layout: Layout,
    held_keys: HashSet<u32>,
    kernel_keys: HashSet<u16>,
    held_buttons: HashSet<u32>,
    started: Instant,
}

impl Devices {
    fn open(real_keyboard: bool) -> Result<Self> {
        let connection = Connection::connect_to_env().context("connecting to Wayland")?;
        let (globals, mut queue) = registry_queue_init::<State>(&connection)?;
        let qh = queue.handle();
        let seat: wl_seat::WlSeat = globals.bind(&qh, 1..=7, ())?;
        let pointers: ZwlrVirtualPointerManagerV1 =
            globals.bind(&qh, 1..=2, ()).context("no virtual pointer support")?;
        let keyboards: ZwpVirtualKeyboardManagerV1 =
            globals.bind(&qh, 1..=1, ()).context("no virtual keyboard support")?;
        let mut state = State::default();
        globals.contents().with_list(|list| {
            for g in list.iter().filter(|g| g.interface == "wl_output" && g.version >= 4) {
                let bound = globals.registry().bind(g.name, 4, &qh, ());
                state.outputs.push((bound, String::new()));
            }
        });
        let pointer = pointers.create_virtual_pointer(Some(&seat), &qh, ());
        let keyboard = keyboards.create_virtual_keyboard(&seat, &qh, ());
        let spare = keyboards.create_virtual_keyboard(&seat, &qh, ());
        // Learn the layout in use from the real keyboard, if there is one.
        queue.roundtrip(&mut state)?;
        queue.roundtrip(&mut state)?;
        let layout = Layout::new(state.keymap.take())?;
        upload(&keyboard, &layout.text)?;
        let kernel = real_keyboard.then(kernel_keyboard).and_then(|made| {
            made.inspect_err(|e| log::info!("niri shortcuts will not work: /dev/uinput: {e}")).ok()
        });
        Ok(Self {
            kernel,
            queue,
            state,
            seat,
            pointers,
            pointer,
            screen: None,
            keyboard,
            spare,
            layout,
            held_keys: HashSet::new(),
            kernel_keys: HashSet::new(),
            held_buttons: HashSet::new(),
            started: Instant::now(),
        })
    }

    fn sync(&mut self) -> Result<()> {
        self.queue.dispatch_pending(&mut self.state)?;
        self.queue.flush()?;
        Ok(())
    }

    fn now(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    fn apply(&mut self, input: Input) {
        let now = self.now();
        match input {
            Input::Output(name) => {
                let output = self.state.outputs.iter().find(|(_, n)| *n == name);
                if let Some(old) = self.screen.take() {
                    old.destroy();
                }
                self.screen = output.map(|(o, _)| {
                    let qh = self.queue.handle();
                    if self.pointers.version_at_least_2() {
                        let (seat, o) = (Some(&self.seat), Some(o));
                        self.pointers.create_virtual_pointer_with_output(seat, o, &qh, ())
                    } else {
                        self.pointers.create_virtual_pointer(Some(&self.seat), &qh, ())
                    }
                });
            }
            Input::Motion { dx, dy } if dx.is_finite() && dy.is_finite() => {
                self.pointer.motion(now, dx.into(), dy.into());
                self.pointer.frame();
            }
            Input::Position { x, y } if x.is_finite() && y.is_finite() => {
                const EXTENT: f32 = 65535.0;
                let at = |v: f32| (v.clamp(0.0, 1.0) * EXTENT) as u32;
                let screen = self.screen.as_ref().unwrap_or(&self.pointer);
                screen.motion_absolute(now, at(x), at(y), EXTENT as u32, EXTENT as u32);
                screen.frame();
            }
            Input::Button { button, pressed } => {
                let code = match button {
                    MouseButton::Left => 0x110,
                    MouseButton::Right => 0x111,
                    MouseButton::Middle => 0x112,
                };
                self.button(code, pressed);
            }
            Input::Scroll { dx, dy } if dx.is_finite() && dy.is_finite() => {
                use wl_pointer::Axis::{HorizontalScroll, VerticalScroll};
                if dx == 0.0 && dy == 0.0 {
                    self.pointer.axis_stop(now, VerticalScroll);
                    self.pointer.axis_stop(now, HorizontalScroll);
                }
                if dy != 0.0 {
                    self.pointer.axis(now, VerticalScroll, dy.into());
                }
                if dx != 0.0 {
                    self.pointer.axis(now, HorizontalScroll, dx.into());
                }
                // niri ignores a source that arrives before the first axis event.
                self.pointer.axis_source(wl_pointer::AxisSource::Finger);
                self.pointer.frame();
            }
            Input::Key { code, pressed } if (1..=KEY_LIMIT).contains(&code) => {
                self.press(code, pressed);
            }
            Input::Text(text) => self.type_text(&text),
            Input::Motion { .. }
            | Input::Position { .. }
            | Input::Scroll { .. }
            | Input::Key { .. } => log::debug!("ignoring out-of-range input"),
        }
    }

    fn button(&mut self, code: u32, pressed: bool) {
        let changed =
            if pressed { self.held_buttons.insert(code) } else { self.held_buttons.remove(&code) };
        if changed {
            let state = if pressed {
                wl_pointer::ButtonState::Pressed
            } else {
                wl_pointer::ButtonState::Released
            };
            self.pointer.button(self.now(), code, state);
            self.pointer.frame();
        }
    }

    /// A key the person pressed, as opposed to one that types part of a text.
    fn press(&mut self, code: u16, pressed: bool) {
        let Some(kernel) = &mut self.kernel else { return self.key(code.into(), pressed) };
        let changed =
            if pressed { self.kernel_keys.insert(code) } else { self.kernel_keys.remove(&code) };
        if changed {
            let event = evdev::InputEvent::new(evdev::EventType::KEY.0, code, pressed.into());
            if let Err(e) = kernel.emit(&[event]) {
                log::warn!("could not press a key: {e}");
            }
        }
    }

    fn key(&mut self, code: u32, pressed: bool) {
        let changed =
            if pressed { self.held_keys.insert(code) } else { self.held_keys.remove(&code) };
        if !changed {
            return;
        }
        self.keyboard.key(self.now(), code, pressed as u32);
        if let Some([depressed, latched, locked, group]) = self.layout.press(code, pressed) {
            self.keyboard.modifiers(depressed, latched, locked, group);
        }
    }

    fn tap(&mut self, code: u32, shift: bool) {
        // Shift the person already holds in the app stays theirs.
        let shift = shift && !self.held_keys.contains(&KEY_LEFTSHIFT);
        if shift {
            self.key(KEY_LEFTSHIFT, true);
        }
        self.key(code, true);
        self.key(code, false);
        if shift {
            self.key(KEY_LEFTSHIFT, false);
        }
    }

    fn type_text(&mut self, text: &str) {
        let text: Vec<char> = text.chars().filter(|c| *c != '\r').take(MAX_TEXT).collect();
        let known = |layout: &Layout, c: &char| match c {
            '\n' => Some((KEY_ENTER, false)),
            '\t' => Some((KEY_TAB, false)),
            c => layout.keys.get(c).copied(),
        };
        let mut rest = &text[..];
        while let Some(c) = rest.first() {
            if let Some((code, shift)) = known(&self.layout, c) {
                self.tap(code, shift);
                rest = &rest[1..];
                continue;
            }
            let foreign = rest.iter().take_while(|c| known(&self.layout, c).is_none()).count();
            for run in rest[..foreign].chunks(SPARE_KEYS) {
                self.type_foreign(run);
            }
            rest = &rest[foreign..];
        }
    }

    fn type_foreign(&mut self, run: &[char]) {
        let mut distinct: Vec<char> = Vec::new();
        for c in run.iter().filter(|c| !c.is_control()) {
            if !distinct.contains(c) {
                distinct.push(*c);
            }
        }
        if let Err(e) = upload(&self.spare, &spare_keymap(&distinct)) {
            return log::warn!("could not type {} characters: {e:#}", run.len());
        }
        for c in run {
            if let Some(i) = distinct.iter().position(|d| d == c) {
                let code = SPARE_KEY + i as u32;
                self.spare.key(self.now(), code, 1);
                self.spare.key(self.now(), code, 0);
            }
        }
    }

    fn release_all(&mut self) {
        for code in self.kernel_keys.clone() {
            self.press(code, false);
        }
        for code in self.held_keys.clone() {
            self.key(code, false);
        }
        for code in self.held_buttons.clone() {
            self.button(code, false);
        }
    }
}

fn kernel_keyboard() -> std::io::Result<evdev::uinput::VirtualDevice> {
    use evdev::KeyCode;
    // With these, logind would treat the device as a power button.
    const POWER: [KeyCode; 4] =
        [KeyCode::KEY_POWER, KeyCode::KEY_SLEEP, KeyCode::KEY_WAKEUP, KeyCode::KEY_SUSPEND];
    let keys: evdev::AttributeSet<KeyCode> =
        (1..=KEY_LIMIT).map(KeyCode).filter(|k| !POWER.contains(k)).collect();
    evdev::uinput::VirtualDevice::builder()?.name("niri-pocket keyboard").with_keys(&keys)?.build()
}

trait Version2 {
    fn version_at_least_2(&self) -> bool;
}

impl Version2 for ZwlrVirtualPointerManagerV1 {
    fn version_at_least_2(&self) -> bool {
        wayland_client::Proxy::version(self) >= 2
    }
}

/// The keyboard layout in use, and which key types which character.
struct Layout {
    text: String,
    keys: HashMap<char, (u32, bool)>,
    state: xkb::State,
}

impl Layout {
    fn new(from_seat: Option<(OwnedFd, u32)>) -> Result<Self> {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let parse = |text: String| {
            let format = xkb::KEYMAP_FORMAT_TEXT_V1;
            xkb::Keymap::new_from_string(&context, text, format, xkb::KEYMAP_COMPILE_NO_FLAGS)
        };
        let keymap = from_seat
            .and_then(|(fd, size)| read_keymap(fd, size))
            .and_then(parse)
            .or_else(|| {
                let flags = xkb::KEYMAP_COMPILE_NO_FLAGS;
                xkb::Keymap::new_from_names(&context, "", "", "", "", None, flags)
            })
            .context("no usable keyboard layout")?;
        let mut keys = HashMap::new();
        for shift in [false, true] {
            for code in 2..=KEY_LIMIT as u32 {
                let syms =
                    keymap.key_get_syms_by_level((code + XKB_OFFSET).into(), 0, shift as u32);
                if let [sym] = syms
                    && let Some(c) = char::from_u32(xkb::keysym_to_utf32(*sym))
                    && !c.is_control()
                {
                    // Unshifted keys come first and win.
                    keys.entry(c).or_insert((code, shift));
                }
            }
        }
        Ok(Self {
            text: keymap.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1),
            keys,
            state: xkb::State::new(&keymap),
        })
    }

    /// Track a key; returns the modifier state when it changed.
    fn press(&mut self, code: u32, pressed: bool) -> Option<[u32; 4]> {
        let direction = if pressed { xkb::KeyDirection::Down } else { xkb::KeyDirection::Up };
        let changed = self.state.update_key((code + XKB_OFFSET).into(), direction);
        (changed != 0).then(|| {
            [
                self.state.serialize_mods(xkb::STATE_MODS_DEPRESSED),
                self.state.serialize_mods(xkb::STATE_MODS_LATCHED),
                self.state.serialize_mods(xkb::STATE_MODS_LOCKED),
                self.state.serialize_layout(xkb::STATE_LAYOUT_EFFECTIVE),
            ]
        })
    }
}

fn read_keymap(fd: OwnedFd, size: u32) -> Option<String> {
    use std::os::unix::fs::FileExt;
    if size > 1 << 20 {
        return None;
    }
    let mut bytes = vec![0; size as usize];
    std::fs::File::from(fd).read_exact_at(&mut bytes, 0).ok()?;
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    bytes.truncate(end);
    String::from_utf8(bytes).ok()
}

fn upload(keyboard: &ZwpVirtualKeyboardV1, keymap: &str) -> Result<()> {
    let fd = rustix::fs::memfd_create("keymap", rustix::fs::MemfdFlags::CLOEXEC)?;
    let mut bytes = keymap.as_bytes().to_vec();
    bytes.push(0);
    std::io::Write::write_all(&mut std::fs::File::from(fd.try_clone()?), &bytes)?;
    keyboard.keymap(wl_keyboard::KeymapFormat::XkbV1 as u32, fd.as_fd(), bytes.len() as u32);
    Ok(())
}

/// A keymap whose keys, from [`SPARE_KEY`] on, type exactly `chars`.
fn spare_keymap(chars: &[char]) -> String {
    let (mut codes, mut symbols) = (String::new(), String::new());
    for (i, c) in chars.iter().enumerate() {
        codes += &format!("<S{i}> = {};\n", SPARE_KEY + XKB_OFFSET + i as u32);
        symbols += &format!("key <S{i}> {{ [ U{:04X} ] }};\n", *c as u32);
    }
    format!(
        "xkb_keymap {{\n\
         xkb_keycodes \"spare\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
         xkb_types \"spare\" {{ include \"complete\" }};\n\
         xkb_compatibility \"spare\" {{ include \"complete\" }};\n\
         xkb_symbols \"spare\" {{\n{symbols}}};\n}};\n"
    )
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities: WEnum::Value(has) } = event
            && has.contains(wl_seat::Capability::Keyboard)
        {
            seat.get_keyboard(qh, ());
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for State {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // Only the first keymap is the user's; later ones may be our own.
        if let wl_keyboard::Event::Keymap { fd, size, .. } = event
            && state.keymap.is_none()
        {
            state.keymap = Some((fd, size));
        }
    }
}

impl Dispatch<wl_output::WlOutput, ()> for State {
    fn event(
        state: &mut Self,
        output: &wl_output::WlOutput,
        event: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_output::Event::Name { name } = event
            && let Some(known) = state.outputs.iter_mut().find(|(o, _)| o == output)
        {
            known.1 = name;
        }
    }
}

delegate_noop!(State: ZwlrVirtualPointerManagerV1);
delegate_noop!(State: ZwlrVirtualPointerV1);
delegate_noop!(State: ZwpVirtualKeyboardManagerV1);
delegate_noop!(State: ZwpVirtualKeyboardV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_layout_knows_ascii() {
        let layout = Layout::new(None).unwrap();
        for c in ' '..='~' {
            assert!(layout.keys.contains_key(&c), "{c:?}");
        }
        assert!(!layout.keys[&'a'].1);
        assert!(layout.keys[&'A'].1);
    }

    #[test]
    fn modifiers_follow_shift() {
        let mut layout = Layout::new(None).unwrap();
        assert_eq!(layout.press(KEY_LEFTSHIFT, true), Some([1, 0, 0, 0]));
        assert_eq!(layout.press(30, true), None);
        assert_eq!(layout.press(KEY_LEFTSHIFT, false), Some([0, 0, 0, 0]));
    }

    #[test]
    fn spare_keymaps_type_what_was_asked() {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        let chars = ['é', '✓', '語', '🦀'];
        let keymap = xkb::Keymap::new_from_string(
            &context,
            spare_keymap(&chars),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("valid keymap");
        let state = xkb::State::new(&keymap);
        for (i, c) in chars.iter().enumerate() {
            let code = (SPARE_KEY + XKB_OFFSET + i as u32).into();
            assert_eq!(state.key_get_utf8(code), c.to_string());
        }
    }
}
