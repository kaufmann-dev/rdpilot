//! Mouse and keyboard input to the remote desktop: the human's events from egui and the
//! helpers the agent uses.

use std::collections::BTreeSet;

use egui::{Event, Key};
use ironrdp_pdu::input::MousePdu;
use ironrdp_pdu::input::fast_path::FastPathInputEvent;
use ironrdp_pdu::input::mouse::PointerFlags;
use ironrdp_pdu::input::mouse_x::{MouseXPdu, PointerXFlags};

use crate::keymap::{Scancode, sc};

/// One notch of a mouse wheel in Windows wheel units.
pub const WHEEL_NOTCH: i32 = 120;
/// Touchpad scrolling: points of movement per wheel notch.
const POINTS_PER_NOTCH: f32 = 50.0;

/// The scancode of a physical key, named by its US position.
pub fn scancode(key: Key) -> Option<Scancode> {
    use Key::*;
    let code = match key {
        Escape => sc::ESCAPE,
        Tab => sc::TAB,
        Backspace => sc::BACKSPACE,
        Enter => sc::ENTER,
        Space => sc::SPACE,
        Insert => sc::INSERT,
        Delete => sc::DELETE,
        Home => sc::HOME,
        End => sc::END,
        PageUp => sc::PAGE_UP,
        PageDown => sc::PAGE_DOWN,
        ArrowUp => sc::UP,
        ArrowDown => sc::DOWN,
        ArrowLeft => sc::LEFT,
        ArrowRight => sc::RIGHT,
        Minus => sc::MINUS,
        Equals | Plus => sc::EQUAL,
        OpenBracket | OpenCurlyBracket => sc::BRACKET_LEFT,
        CloseBracket | CloseCurlyBracket => sc::BRACKET_RIGHT,
        Semicolon | Colon => sc::SEMICOLON,
        Quote => sc::QUOTE,
        Backtick => sc::BACKQUOTE,
        Backslash | Pipe => sc::BACKSLASH,
        Comma => sc::COMMA,
        Period => sc::PERIOD,
        Slash | Questionmark => sc::SLASH,
        Exclamationmark => sc::DIGITS[1],
        Num0 => sc::DIGITS[0],
        Num1 => sc::DIGITS[1],
        Num2 => sc::DIGITS[2],
        Num3 => sc::DIGITS[3],
        Num4 => sc::DIGITS[4],
        Num5 => sc::DIGITS[5],
        Num6 => sc::DIGITS[6],
        Num7 => sc::DIGITS[7],
        Num8 => sc::DIGITS[8],
        Num9 => sc::DIGITS[9],
        A => sc::LETTERS[0],
        B => sc::LETTERS[1],
        C => sc::LETTERS[2],
        D => sc::LETTERS[3],
        E => sc::LETTERS[4],
        F => sc::LETTERS[5],
        G => sc::LETTERS[6],
        H => sc::LETTERS[7],
        I => sc::LETTERS[8],
        J => sc::LETTERS[9],
        K => sc::LETTERS[10],
        L => sc::LETTERS[11],
        M => sc::LETTERS[12],
        N => sc::LETTERS[13],
        O => sc::LETTERS[14],
        P => sc::LETTERS[15],
        Q => sc::LETTERS[16],
        R => sc::LETTERS[17],
        S => sc::LETTERS[18],
        T => sc::LETTERS[19],
        U => sc::LETTERS[20],
        V => sc::LETTERS[21],
        W => sc::LETTERS[22],
        X => sc::LETTERS[23],
        Y => sc::LETTERS[24],
        Z => sc::LETTERS[25],
        F1 => return sc::function(1),
        F2 => return sc::function(2),
        F3 => return sc::function(3),
        F4 => return sc::function(4),
        F5 => return sc::function(5),
        F6 => return sc::function(6),
        F7 => return sc::function(7),
        F8 => return sc::function(8),
        F9 => return sc::function(9),
        F10 => return sc::function(10),
        F11 => return sc::function(11),
        F12 => return sc::function(12),
        F13 => return sc::function(13),
        F14 => return sc::function(14),
        F15 => return sc::function(15),
        F16 => return sc::function(16),
        F17 => return sc::function(17),
        F18 => return sc::function(18),
        F19 => return sc::function(19),
        F20 => return sc::function(20),
        F21 => return sc::function(21),
        F22 => return sc::function(22),
        F23 => return sc::function(23),
        F24 => return sc::function(24),
        ShiftLeft => sc::SHIFT_LEFT,
        ShiftRight => sc::SHIFT_RIGHT,
        ControlLeft => sc::CONTROL_LEFT,
        ControlRight => sc::CONTROL_RIGHT,
        AltLeft => sc::ALT_LEFT,
        AltRight => sc::ALT_RIGHT,
        SuperLeft => sc::SUPER_LEFT,
        SuperRight => sc::SUPER_RIGHT,
        IntlBackslash => sc::INTL_BACKSLASH,
        CapsLock => sc::CAPS_LOCK,
        NumLock => sc::NUM_LOCK,
        ScrollLock => sc::SCROLL_LOCK,
        PrintScreen => sc::PRINT_SCREEN,
        Pause => sc::PAUSE,
        Menu => sc::MENU,
        _ => return None,
    };
    Some(code)
}

/// The key to send for a key event: its position, but with Num Lock off what the numpad's digit
/// keys do instead.
pub fn pressed_key(key: Key, physical: Option<Key>) -> Key {
    use Key::*;
    match physical {
        Some(Num0 | Num1 | Num2 | Num3 | Num4 | Num5 | Num6 | Num7 | Num8 | Num9)
            if matches!(
                key,
                Insert
                    | Home
                    | End
                    | PageUp
                    | PageDown
                    | ArrowUp
                    | ArrowDown
                    | ArrowLeft
                    | ArrowRight
            ) =>
        {
            key
        }
        Some(physical) => physical,
        None => key,
    }
}

/// The numpad operator that the event at `index` presses. egui reports these keys as the main
/// keys that type the same character on a US keyboard, or for `*` as text only. Other layouts
/// have something else in these positions, so there the typed text tells them apart. With
/// `us_layout`, the remote keyboard is a US one and the main keys are right.
pub fn numpad_operator(events: &[Event], index: usize, us_layout: bool) -> Option<Scancode> {
    match &events[index] {
        Event::Key {
            physical_key: Some(Key::Plus),
            ..
        } => Some(sc::NUMPAD_ADD),
        Event::Key {
            physical_key: Some(physical),
            pressed: true,
            ..
        } if !us_layout => match (physical, events.get(index + 1)) {
            (Key::Slash, Some(Event::Text(text))) if text == "/" => Some(sc::NUMPAD_DIVIDE),
            (Key::Minus, Some(Event::Text(text))) if text == "-" => Some(sc::NUMPAD_SUBTRACT),
            _ => None,
        },
        Event::Text(text) if text == "*" => {
            let after_key = index
                .checked_sub(1)
                .is_some_and(|before| matches!(events[before], Event::Key { pressed: true, .. }));
            (!after_key).then_some(sc::NUMPAD_MULTIPLY)
        }
        _ => None,
    }
}

/// Keys currently held on the remote side, so they can all be released at once.
#[derive(Debug, Default)]
pub struct HeldKeys {
    held: BTreeSet<(u8, u8)>,
}

fn key_id(key: Scancode) -> (u8, u8) {
    let prefix = match key.prefix {
        crate::keymap::Prefix::None => 0,
        crate::keymap::Prefix::E0 => 1,
        crate::keymap::Prefix::E1 => 2,
    };
    (prefix, key.code)
}

fn from_id((prefix, code): (u8, u8)) -> Scancode {
    let prefix = match prefix {
        0 => crate::keymap::Prefix::None,
        1 => crate::keymap::Prefix::E0,
        _ => crate::keymap::Prefix::E1,
    };
    Scancode { code, prefix }
}

impl HeldKeys {
    /// Events for a key press or release, remembering what is held.
    pub fn key(&mut self, key: Scancode, pressed: bool) -> Vec<FastPathInputEvent> {
        if pressed {
            self.held.insert(key_id(key));
        } else if !self.held.remove(&key_id(key)) {
            // Releasing a key that was never sent as pressed would confuse the remote.
            return Vec::new();
        }
        key.events(pressed)
    }

    /// Releases every held key.
    pub fn release_all(&mut self) -> Vec<FastPathInputEvent> {
        std::mem::take(&mut self.held)
            .into_iter()
            .rev()
            .flat_map(|id| from_id(id).events(false))
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.held.is_empty()
    }
}

/// Mouse buttons RDP knows.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

impl MouseButton {
    pub fn from_egui(button: egui::PointerButton) -> Self {
        match button {
            egui::PointerButton::Primary => Self::Left,
            egui::PointerButton::Secondary => Self::Right,
            egui::PointerButton::Middle => Self::Middle,
            egui::PointerButton::Extra1 => Self::Back,
            egui::PointerButton::Extra2 => Self::Forward,
        }
    }
}

pub fn mouse_move(x: u16, y: u16) -> FastPathInputEvent {
    FastPathInputEvent::MouseEvent(MousePdu {
        flags: PointerFlags::MOVE,
        number_of_wheel_rotation_units: 0,
        x_position: x,
        y_position: y,
    })
}

pub fn mouse_button(button: MouseButton, pressed: bool, x: u16, y: u16) -> FastPathInputEvent {
    let down = if pressed {
        PointerFlags::DOWN
    } else {
        PointerFlags::empty()
    };
    let basic = |flag: PointerFlags| {
        FastPathInputEvent::MouseEvent(MousePdu {
            flags: flag | down,
            number_of_wheel_rotation_units: 0,
            x_position: x,
            y_position: y,
        })
    };
    let extended = |flag: PointerXFlags| {
        let down = if pressed {
            PointerXFlags::DOWN
        } else {
            PointerXFlags::empty()
        };
        FastPathInputEvent::MouseEventEx(MouseXPdu {
            flags: flag | down,
            x_position: x,
            y_position: y,
        })
    };
    match button {
        MouseButton::Left => basic(PointerFlags::LEFT_BUTTON),
        MouseButton::Right => basic(PointerFlags::RIGHT_BUTTON),
        MouseButton::Middle => basic(PointerFlags::MIDDLE_BUTTON_OR_WHEEL),
        MouseButton::Back => extended(PointerXFlags::BUTTON1),
        MouseButton::Forward => extended(PointerXFlags::BUTTON2),
    }
}

/// Wheel events for `units` (120 per notch, positive is up or right), split into the range
/// one event can carry.
pub fn wheel(units: i32, horizontal: bool, x: u16, y: u16) -> Vec<FastPathInputEvent> {
    let axis = if horizontal {
        PointerFlags::HORIZONTAL_WHEEL
    } else {
        PointerFlags::VERTICAL_WHEEL
    };
    let mut events = Vec::new();
    let mut remaining = units;
    while remaining != 0 {
        let step = remaining.clamp(-WHEEL_NOTCH, WHEEL_NOTCH);
        remaining -= step;
        events.push(FastPathInputEvent::MouseEvent(MousePdu {
            flags: axis,
            number_of_wheel_rotation_units: step as i16,
            x_position: x,
            y_position: y,
        }));
    }
    events
}

/// Accumulates fractional wheel movement (touchpads) into whole wheel units.
#[derive(Debug, Default)]
pub struct WheelAccumulator {
    vertical: f32,
    horizontal: f32,
}

impl WheelAccumulator {
    /// Takes an egui wheel delta (positive moves content down/right) and returns Windows wheel
    /// units for the vertical and horizontal axes.
    pub fn feed(&mut self, unit: egui::MouseWheelUnit, delta: egui::Vec2) -> (i32, i32) {
        let per_unit = match unit {
            egui::MouseWheelUnit::Line => WHEEL_NOTCH as f32,
            egui::MouseWheelUnit::Page => WHEEL_NOTCH as f32 * 3.0,
            egui::MouseWheelUnit::Point => WHEEL_NOTCH as f32 / POINTS_PER_NOTCH,
        };
        // Content moving down means scrolling up, which Windows counts as positive.
        self.vertical += delta.y * per_unit;
        // Content moving right means scrolling left, which Windows counts as negative.
        self.horizontal -= delta.x * per_unit;
        let vertical = self.vertical.trunc();
        let horizontal = self.horizontal.trunc();
        self.vertical -= vertical;
        self.horizontal -= horizontal;
        (vertical as i32, horizontal as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ironrdp_pdu::input::fast_path::KeyboardFlags;

    #[test]
    fn physical_keys_map_to_positions() {
        assert_eq!(scancode(Key::Z), Some(Scancode::new(0x2C)));
        assert_eq!(scancode(Key::AltRight), Some(sc::ALT_RIGHT));
        assert_eq!(scancode(Key::IntlBackslash), Some(Scancode::new(0x56)));
        assert_eq!(scancode(Key::SuperLeft), Some(Scancode::extended(0x5B)));
        assert_eq!(scancode(Key::ArrowLeft), Some(Scancode::extended(0x4B)));
        assert_eq!(scancode(Key::F12), Some(Scancode::new(0x58)));
        assert_eq!(scancode(Key::Copy), None);
    }

    #[test]
    fn numpad_operators_are_told_from_the_main_keys() {
        let press = |key, physical| Event::Key {
            key,
            physical_key: Some(physical),
            pressed: true,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        };
        let text = |text: &str| Event::Text(text.to_owned());
        let operator = |events: &[Event], us| numpad_operator(events, 0, us);

        let minus = [press(Key::Minus, Key::Minus), text("-")];
        assert_eq!(operator(&minus, false), Some(sc::NUMPAD_SUBTRACT));
        assert_eq!(operator(&minus, true), None);
        let divide = [press(Key::Slash, Key::Slash), text("/")];
        assert_eq!(operator(&divide, false), Some(sc::NUMPAD_DIVIDE));
        assert_eq!(operator(&divide, true), None);
        let add = [press(Key::Plus, Key::Plus), text("+")];
        assert_eq!(operator(&add, true), Some(sc::NUMPAD_ADD));
        assert_eq!(operator(&[text("*")], true), Some(sc::NUMPAD_MULTIPLY));

        // The main keys of a German keyboard: ß, - and Shift+- (_), and Shift++ (*).
        for (key, physical, typed) in [
            (Key::Minus, Key::Minus, "ß"),
            (Key::Minus, Key::Slash, "-"),
            (Key::Slash, Key::Slash, "_"),
            (Key::CloseBracket, Key::CloseBracket, "*"),
        ] {
            let events = [press(key, physical), text(typed)];
            assert_eq!(numpad_operator(&events, 0, false), None, "{typed}");
            assert_eq!(numpad_operator(&events, 1, false), None, "{typed}");
        }
    }

    #[test]
    fn numpad_digits_navigate_without_num_lock() {
        assert_eq!(pressed_key(Key::ArrowUp, Some(Key::Num8)), Key::ArrowUp);
        assert_eq!(pressed_key(Key::Num8, Some(Key::Num8)), Key::Num8);
        // The main row of a French keyboard.
        assert_eq!(
            pressed_key(Key::Exclamationmark, Some(Key::Num8)),
            Key::Num8
        );
        assert_eq!(pressed_key(Key::Z, Some(Key::Y)), Key::Y);
    }

    #[test]
    fn held_keys_are_released_together() {
        let mut held = HeldKeys::default();
        held.key(sc::SHIFT_LEFT, true);
        held.key(sc::CONTROL_RIGHT, true);
        assert!(held.key(sc::LETTERS[0], false).is_empty());
        let released = held.release_all();
        assert_eq!(
            released,
            vec![
                FastPathInputEvent::KeyboardEvent(
                    KeyboardFlags::RELEASE | KeyboardFlags::EXTENDED,
                    0x1D
                ),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x2A),
            ]
        );
        assert!(held.is_empty());
    }

    #[test]
    fn wheel_is_split_into_notches() {
        let events = wheel(-300, false, 1, 2);
        assert_eq!(events.len(), 3);
        let FastPathInputEvent::MouseEvent(last) = &events[2] else {
            panic!("expected a mouse event");
        };
        assert_eq!(last.number_of_wheel_rotation_units, -60);
        assert!(last.flags.contains(PointerFlags::VERTICAL_WHEEL));
    }

    #[test]
    fn touchpad_deltas_accumulate() {
        let mut accumulator = WheelAccumulator::default();
        assert_eq!(
            accumulator.feed(egui::MouseWheelUnit::Point, egui::vec2(0.0, 10.0)),
            (24, 0)
        );
        assert_eq!(
            accumulator.feed(egui::MouseWheelUnit::Line, egui::vec2(1.0, -1.0)),
            (-120, -120)
        );
    }

    #[test]
    fn extra_buttons_use_extended_events() {
        assert!(matches!(
            mouse_button(MouseButton::Back, true, 0, 0),
            FastPathInputEvent::MouseEventEx(_)
        ));
        assert!(matches!(
            mouse_button(MouseButton::Left, true, 0, 0),
            FastPathInputEvent::MouseEvent(MousePdu { flags, .. }) if flags.contains(PointerFlags::DOWN | PointerFlags::LEFT_BUTTON)
        ));
    }
}
