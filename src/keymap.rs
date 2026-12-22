//! Keyboard scancodes (set 1, as RDP sends them), remote keyboard layouts, and the key
//! combination syntax of the computer-use `key` tool (`ctrl+s`, `alt+Tab`, `Return`).

use ironrdp_pdu::input::fast_path::{FastPathInputEvent, KeyboardFlags};
use thiserror::Error;

/// Prefix byte of a set-1 scancode.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Prefix {
    None,
    /// `E0`: extended keys such as the arrows or the right Alt.
    E0,
    /// `E1`: only Pause/Break.
    E1,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Scancode {
    pub code: u8,
    pub prefix: Prefix,
}

impl Scancode {
    pub const fn new(code: u8) -> Self {
        Self {
            code,
            prefix: Prefix::None,
        }
    }

    pub const fn extended(code: u8) -> Self {
        Self {
            code,
            prefix: Prefix::E0,
        }
    }

    /// Fast-path events for pressing (`pressed`) or releasing this key.
    pub fn events(self, pressed: bool) -> Vec<FastPathInputEvent> {
        let release = if pressed {
            KeyboardFlags::empty()
        } else {
            KeyboardFlags::RELEASE
        };
        match self.prefix {
            Prefix::None => vec![FastPathInputEvent::KeyboardEvent(release, self.code)],
            Prefix::E0 => vec![FastPathInputEvent::KeyboardEvent(
                release | KeyboardFlags::EXTENDED,
                self.code,
            )],
            // Pause sends an E1-prefixed Ctrl followed by NumLock.
            Prefix::E1 => vec![
                FastPathInputEvent::KeyboardEvent(release | KeyboardFlags::EXTENDED1, 0x1D),
                FastPathInputEvent::KeyboardEvent(release, 0x45),
            ],
        }
    }

    /// Fast-path events for pressing and releasing this key.
    pub fn tap_events(self) -> Vec<FastPathInputEvent> {
        let mut events = self.events(true);
        events.extend(self.events(false));
        events
    }

    pub fn is_modifier(self) -> bool {
        sc::MODIFIERS.contains(&self)
    }
}

pub mod sc {
    //! Scancodes by key position (named after the US layout).
    use super::{Prefix, Scancode};

    pub const ESCAPE: Scancode = Scancode::new(0x01);
    pub const DIGITS: [Scancode; 10] = [
        Scancode::new(0x0B), // 0
        Scancode::new(0x02),
        Scancode::new(0x03),
        Scancode::new(0x04),
        Scancode::new(0x05),
        Scancode::new(0x06),
        Scancode::new(0x07),
        Scancode::new(0x08),
        Scancode::new(0x09),
        Scancode::new(0x0A),
    ];
    pub const MINUS: Scancode = Scancode::new(0x0C);
    pub const EQUAL: Scancode = Scancode::new(0x0D);
    pub const BACKSPACE: Scancode = Scancode::new(0x0E);
    pub const TAB: Scancode = Scancode::new(0x0F);
    pub const BRACKET_LEFT: Scancode = Scancode::new(0x1A);
    pub const BRACKET_RIGHT: Scancode = Scancode::new(0x1B);
    pub const ENTER: Scancode = Scancode::new(0x1C);
    pub const CONTROL_LEFT: Scancode = Scancode::new(0x1D);
    pub const SEMICOLON: Scancode = Scancode::new(0x27);
    pub const QUOTE: Scancode = Scancode::new(0x28);
    pub const BACKQUOTE: Scancode = Scancode::new(0x29);
    pub const SHIFT_LEFT: Scancode = Scancode::new(0x2A);
    pub const BACKSLASH: Scancode = Scancode::new(0x2B);
    pub const COMMA: Scancode = Scancode::new(0x33);
    pub const PERIOD: Scancode = Scancode::new(0x34);
    pub const SLASH: Scancode = Scancode::new(0x35);
    pub const SHIFT_RIGHT: Scancode = Scancode::new(0x36);
    pub const NUMPAD_MULTIPLY: Scancode = Scancode::new(0x37);
    pub const ALT_LEFT: Scancode = Scancode::new(0x38);
    pub const SPACE: Scancode = Scancode::new(0x39);
    pub const CAPS_LOCK: Scancode = Scancode::new(0x3A);
    pub const NUM_LOCK: Scancode = Scancode::new(0x45);
    pub const SCROLL_LOCK: Scancode = Scancode::new(0x46);
    pub const NUMPAD: [Scancode; 10] = [
        Scancode::new(0x52), // 0
        Scancode::new(0x4F),
        Scancode::new(0x50),
        Scancode::new(0x51),
        Scancode::new(0x4B),
        Scancode::new(0x4C),
        Scancode::new(0x4D),
        Scancode::new(0x47),
        Scancode::new(0x48),
        Scancode::new(0x49),
    ];
    pub const NUMPAD_SUBTRACT: Scancode = Scancode::new(0x4A);
    pub const NUMPAD_ADD: Scancode = Scancode::new(0x4E);
    pub const NUMPAD_DECIMAL: Scancode = Scancode::new(0x53);
    pub const INTL_BACKSLASH: Scancode = Scancode::new(0x56);
    pub const NUMPAD_ENTER: Scancode = Scancode::extended(0x1C);
    pub const CONTROL_RIGHT: Scancode = Scancode::extended(0x1D);
    pub const NUMPAD_DIVIDE: Scancode = Scancode::extended(0x35);
    pub const PRINT_SCREEN: Scancode = Scancode::extended(0x37);
    pub const ALT_RIGHT: Scancode = Scancode::extended(0x38);
    pub const HOME: Scancode = Scancode::extended(0x47);
    pub const UP: Scancode = Scancode::extended(0x48);
    pub const PAGE_UP: Scancode = Scancode::extended(0x49);
    pub const LEFT: Scancode = Scancode::extended(0x4B);
    pub const RIGHT: Scancode = Scancode::extended(0x4D);
    pub const END: Scancode = Scancode::extended(0x4F);
    pub const DOWN: Scancode = Scancode::extended(0x50);
    pub const PAGE_DOWN: Scancode = Scancode::extended(0x51);
    pub const INSERT: Scancode = Scancode::extended(0x52);
    pub const DELETE: Scancode = Scancode::extended(0x53);
    pub const SUPER_LEFT: Scancode = Scancode::extended(0x5B);
    pub const SUPER_RIGHT: Scancode = Scancode::extended(0x5C);
    pub const MENU: Scancode = Scancode::extended(0x5D);
    pub const PAUSE: Scancode = Scancode {
        code: 0x45,
        prefix: Prefix::E1,
    };

    pub const MODIFIERS: [Scancode; 8] = [
        SHIFT_LEFT,
        SHIFT_RIGHT,
        CONTROL_LEFT,
        CONTROL_RIGHT,
        ALT_LEFT,
        ALT_RIGHT,
        SUPER_LEFT,
        SUPER_RIGHT,
    ];

    /// Letter keys by their US position, `a` to `z`.
    pub const LETTERS: [Scancode; 26] = [
        Scancode::new(0x1E), // a
        Scancode::new(0x30), // b
        Scancode::new(0x2E), // c
        Scancode::new(0x20), // d
        Scancode::new(0x12), // e
        Scancode::new(0x21), // f
        Scancode::new(0x22), // g
        Scancode::new(0x23), // h
        Scancode::new(0x17), // i
        Scancode::new(0x24), // j
        Scancode::new(0x25), // k
        Scancode::new(0x26), // l
        Scancode::new(0x32), // m
        Scancode::new(0x31), // n
        Scancode::new(0x18), // o
        Scancode::new(0x19), // p
        Scancode::new(0x10), // q
        Scancode::new(0x13), // r
        Scancode::new(0x1F), // s
        Scancode::new(0x14), // t
        Scancode::new(0x16), // u
        Scancode::new(0x2F), // v
        Scancode::new(0x11), // w
        Scancode::new(0x2D), // x
        Scancode::new(0x15), // y
        Scancode::new(0x2C), // z
    ];

    /// F1 to F24.
    pub fn function(number: u8) -> Option<Scancode> {
        let code = match number {
            1..=10 => 0x3A + number,
            11 => 0x57,
            12 => 0x58,
            13..=23 => 0x64 + (number - 13),
            24 => 0x76,
            _ => return None,
        };
        Some(Scancode::new(code))
    }

    pub fn letter(ch: char) -> Option<Scancode> {
        let index = (ch.to_ascii_lowercase() as u32).checked_sub('a' as u32)?;
        LETTERS.get(index as usize).copied()
    }
}

/// Keyboard layouts of the remote session that the agent's key names are resolved against.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Layout {
    UsEnglish,
    German,
    SwissGerman,
}

impl Layout {
    /// The layout for a Windows keyboard layout identifier, and whether it is known.
    pub fn from_lcid(lcid: u32) -> (Self, bool) {
        match lcid & 0xFFFF {
            0x0409 => (Self::UsEnglish, true),
            0x0407 | 0x0C07 | 0x1007 | 0x1407 => (Self::German, true),
            0x0807 => (Self::SwissGerman, true),
            _ => (Self::UsEnglish, false),
        }
    }

    /// The key producing `ch`, with the Shift and AltGr it needs.
    pub fn char_key(self, ch: char) -> Option<CharKey> {
        if ch.is_ascii_alphabetic() {
            let lower = ch.to_ascii_lowercase();
            let position = match (self, lower) {
                (Self::German | Self::SwissGerman, 'y') => 'z',
                (Self::German | Self::SwissGerman, 'z') => 'y',
                (_, other) => other,
            };
            return Some(CharKey::plain(sc::letter(position)?).shift(ch.is_ascii_uppercase()));
        }
        if let Some(digit) = ch.to_digit(10) {
            return Some(CharKey::plain(sc::DIGITS[digit as usize]));
        }
        if ch == ' ' {
            return Some(CharKey::plain(sc::SPACE));
        }
        match self {
            Self::UsEnglish => us_symbol(ch),
            Self::German => german_symbol(ch),
            Self::SwissGerman => swiss_symbol(ch),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CharKey {
    pub scancode: Scancode,
    pub shift: bool,
    pub altgr: bool,
}

impl CharKey {
    const fn plain(scancode: Scancode) -> Self {
        Self {
            scancode,
            shift: false,
            altgr: false,
        }
    }

    const fn shift(mut self, shift: bool) -> Self {
        self.shift = shift;
        self
    }

    const fn altgr(mut self) -> Self {
        self.altgr = true;
        self
    }
}

fn digit(n: usize) -> Scancode {
    sc::DIGITS[n]
}

fn us_symbol(ch: char) -> Option<CharKey> {
    let plain = CharKey::plain;
    Some(match ch {
        '-' => plain(sc::MINUS),
        '=' => plain(sc::EQUAL),
        '[' => plain(sc::BRACKET_LEFT),
        ']' => plain(sc::BRACKET_RIGHT),
        ';' => plain(sc::SEMICOLON),
        '\'' => plain(sc::QUOTE),
        '`' => plain(sc::BACKQUOTE),
        '\\' => plain(sc::BACKSLASH),
        ',' => plain(sc::COMMA),
        '.' => plain(sc::PERIOD),
        '/' => plain(sc::SLASH),
        '!' => plain(digit(1)).shift(true),
        '@' => plain(digit(2)).shift(true),
        '#' => plain(digit(3)).shift(true),
        '$' => plain(digit(4)).shift(true),
        '%' => plain(digit(5)).shift(true),
        '^' => plain(digit(6)).shift(true),
        '&' => plain(digit(7)).shift(true),
        '*' => plain(digit(8)).shift(true),
        '(' => plain(digit(9)).shift(true),
        ')' => plain(digit(0)).shift(true),
        '_' => plain(sc::MINUS).shift(true),
        '+' => plain(sc::EQUAL).shift(true),
        '{' => plain(sc::BRACKET_LEFT).shift(true),
        '}' => plain(sc::BRACKET_RIGHT).shift(true),
        ':' => plain(sc::SEMICOLON).shift(true),
        '"' => plain(sc::QUOTE).shift(true),
        '~' => plain(sc::BACKQUOTE).shift(true),
        '|' => plain(sc::BACKSLASH).shift(true),
        '<' => plain(sc::COMMA).shift(true),
        '>' => plain(sc::PERIOD).shift(true),
        '?' => plain(sc::SLASH).shift(true),
        _ => return None,
    })
}

fn german_symbol(ch: char) -> Option<CharKey> {
    let plain = CharKey::plain;
    Some(match ch {
        'ß' => plain(sc::MINUS),
        'ü' => plain(sc::BRACKET_LEFT),
        'Ü' => plain(sc::BRACKET_LEFT).shift(true),
        '+' => plain(sc::BRACKET_RIGHT),
        '*' => plain(sc::BRACKET_RIGHT).shift(true),
        '~' => plain(sc::BRACKET_RIGHT).altgr(),
        'ö' => plain(sc::SEMICOLON),
        'Ö' => plain(sc::SEMICOLON).shift(true),
        'ä' => plain(sc::QUOTE),
        'Ä' => plain(sc::QUOTE).shift(true),
        '#' => plain(sc::BACKSLASH),
        '\'' => plain(sc::BACKSLASH).shift(true),
        ',' => plain(sc::COMMA),
        ';' => plain(sc::COMMA).shift(true),
        '.' => plain(sc::PERIOD),
        ':' => plain(sc::PERIOD).shift(true),
        '-' => plain(sc::SLASH),
        '_' => plain(sc::SLASH).shift(true),
        '<' => plain(sc::INTL_BACKSLASH),
        '>' => plain(sc::INTL_BACKSLASH).shift(true),
        '|' => plain(sc::INTL_BACKSLASH).altgr(),
        '!' => plain(digit(1)).shift(true),
        '"' => plain(digit(2)).shift(true),
        '§' => plain(digit(3)).shift(true),
        '$' => plain(digit(4)).shift(true),
        '%' => plain(digit(5)).shift(true),
        '&' => plain(digit(6)).shift(true),
        '/' => plain(digit(7)).shift(true),
        '(' => plain(digit(8)).shift(true),
        ')' => plain(digit(9)).shift(true),
        '=' => plain(digit(0)).shift(true),
        '?' => plain(sc::MINUS).shift(true),
        '²' => plain(digit(2)).altgr(),
        '³' => plain(digit(3)).altgr(),
        '{' => plain(digit(7)).altgr(),
        '[' => plain(digit(8)).altgr(),
        ']' => plain(digit(9)).altgr(),
        '}' => plain(digit(0)).altgr(),
        '\\' => plain(sc::MINUS).altgr(),
        '@' => plain(sc::letter('q')?).altgr(),
        '€' => plain(sc::letter('e')?).altgr(),
        '°' => plain(sc::BACKQUOTE).shift(true),
        _ => return None,
    })
}

fn swiss_symbol(ch: char) -> Option<CharKey> {
    let plain = CharKey::plain;
    Some(match ch {
        '\'' => plain(sc::MINUS),
        '?' => plain(sc::MINUS).shift(true),
        'ü' => plain(sc::BRACKET_LEFT),
        'ö' => plain(sc::SEMICOLON),
        'ä' => plain(sc::QUOTE),
        '!' => plain(sc::BRACKET_RIGHT).shift(true),
        '$' => plain(sc::BACKSLASH),
        '£' => plain(sc::BACKSLASH).shift(true),
        '§' => plain(sc::BACKQUOTE),
        ',' => plain(sc::COMMA),
        ';' => plain(sc::COMMA).shift(true),
        '.' => plain(sc::PERIOD),
        ':' => plain(sc::PERIOD).shift(true),
        '-' => plain(sc::SLASH),
        '_' => plain(sc::SLASH).shift(true),
        '<' => plain(sc::INTL_BACKSLASH),
        '>' => plain(sc::INTL_BACKSLASH).shift(true),
        '+' => plain(digit(1)).shift(true),
        '"' => plain(digit(2)).shift(true),
        '*' => plain(digit(3)).shift(true),
        '%' => plain(digit(5)).shift(true),
        '&' => plain(digit(6)).shift(true),
        '/' => plain(digit(7)).shift(true),
        '(' => plain(digit(8)).shift(true),
        ')' => plain(digit(9)).shift(true),
        '=' => plain(digit(0)).shift(true),
        '@' => plain(digit(2)).altgr(),
        '#' => plain(digit(3)).altgr(),
        '|' => plain(digit(7)).altgr(),
        '[' => plain(sc::BRACKET_LEFT).altgr(),
        ']' => plain(sc::BRACKET_RIGHT).altgr(),
        '{' => plain(sc::QUOTE).altgr(),
        '}' => plain(sc::BACKSLASH).altgr(),
        '\\' => plain(sc::INTL_BACKSLASH).altgr(),
        '€' => plain(sc::letter('e')?).altgr(),
        _ => return None,
    })
}

/// Modifier keys of a combination.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub altgr: bool,
    pub win: bool,
}

impl Modifiers {
    fn set(&mut self, name: &str) -> bool {
        match name {
            "ctrl" | "control" | "control_l" | "control_r" | "ctl" => self.ctrl = true,
            "shift" | "shift_l" | "shift_r" => self.shift = true,
            "alt" | "alt_l" | "meta_l" | "option" => self.alt = true,
            "altgr" | "alt_r" | "iso_level3_shift" => self.altgr = true,
            "super" | "super_l" | "super_r" | "win" | "windows" | "cmd" | "command" | "meta" => {
                self.win = true
            }
            _ => return false,
        }
        true
    }

    /// Parses `+`-joined modifier names such as `ctrl+shift`.
    pub fn parse(text: &str) -> Result<Self, KeyError> {
        let mut modifiers = Self::default();
        for name in text
            .split('+')
            .map(str::trim)
            .filter(|name| !name.is_empty())
        {
            if !modifiers.set(&name.to_ascii_lowercase()) {
                return Err(KeyError::NotAModifier(name.to_owned()));
            }
        }
        Ok(modifiers)
    }

    fn scancodes(self) -> Vec<Scancode> {
        let mut keys = Vec::new();
        if self.ctrl {
            keys.push(sc::CONTROL_LEFT);
        }
        if self.shift {
            keys.push(sc::SHIFT_LEFT);
        }
        if self.alt {
            keys.push(sc::ALT_LEFT);
        }
        if self.altgr {
            keys.push(sc::ALT_RIGHT);
        }
        if self.win {
            keys.push(sc::SUPER_LEFT);
        }
        keys
    }

    /// Key presses for holding these modifiers (release them in reverse).
    pub fn press_order(self) -> Vec<Scancode> {
        self.scancodes()
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum KeyError {
    #[error("empty key")]
    Empty,
    #[error("unknown key `{0}`")]
    Unknown(String),
    #[error("`{0}` is not a modifier (use shift, ctrl, alt or super)")]
    NotAModifier(String),
}

/// Named keys of the computer-use tool (X11 keysym spelling plus common aliases).
fn named_key(name: &str) -> Option<Scancode> {
    let lower = name.to_ascii_lowercase();
    let key = match lower.as_str() {
        "return" | "enter" => sc::ENTER,
        "kp_enter" => sc::NUMPAD_ENTER,
        "escape" | "esc" => sc::ESCAPE,
        "tab" | "iso_left_tab" => sc::TAB,
        "backspace" | "back_space" => sc::BACKSPACE,
        "delete" | "del" => sc::DELETE,
        "insert" | "ins" => sc::INSERT,
        "home" => sc::HOME,
        "end" => sc::END,
        "page_up" | "pageup" | "prior" | "pgup" => sc::PAGE_UP,
        "page_down" | "pagedown" | "next" | "pgdn" => sc::PAGE_DOWN,
        "up" | "arrowup" => sc::UP,
        "down" | "arrowdown" => sc::DOWN,
        "left" | "arrowleft" => sc::LEFT,
        "right" | "arrowright" => sc::RIGHT,
        "space" => sc::SPACE,
        "print" | "printscreen" | "prtsc" | "sys_req" => sc::PRINT_SCREEN,
        "menu" | "apps" | "contextmenu" => sc::MENU,
        "pause" | "break" => sc::PAUSE,
        "caps_lock" | "capslock" => sc::CAPS_LOCK,
        "num_lock" | "numlock" => sc::NUM_LOCK,
        "scroll_lock" | "scrolllock" => sc::SCROLL_LOCK,
        "kp_add" => sc::NUMPAD_ADD,
        "kp_subtract" => sc::NUMPAD_SUBTRACT,
        "kp_multiply" => sc::NUMPAD_MULTIPLY,
        "kp_divide" => sc::NUMPAD_DIVIDE,
        "kp_decimal" => sc::NUMPAD_DECIMAL,
        "ctrl" | "control" | "control_l" | "ctl" => sc::CONTROL_LEFT,
        "control_r" => sc::CONTROL_RIGHT,
        "shift" | "shift_l" => sc::SHIFT_LEFT,
        "shift_r" => sc::SHIFT_RIGHT,
        "alt" | "alt_l" | "option" => sc::ALT_LEFT,
        "alt_r" | "altgr" | "iso_level3_shift" => sc::ALT_RIGHT,
        "super" | "super_l" | "win" | "windows" | "cmd" | "command" | "meta" => sc::SUPER_LEFT,
        "super_r" => sc::SUPER_RIGHT,
        other => {
            if let Some(number) = other
                .strip_prefix("kp_")
                .and_then(|n| n.parse::<usize>().ok())
            {
                return sc::NUMPAD.get(number).copied();
            }
            if let Some(number) = other.strip_prefix('f').and_then(|n| n.parse::<u8>().ok()) {
                return sc::function(number);
            }
            return None;
        }
    };
    Some(key)
}

/// X11 keysym names of printable characters.
fn named_char(name: &str) -> Option<char> {
    Some(match name.to_ascii_lowercase().as_str() {
        "minus" => '-',
        "plus" => '+',
        "equal" => '=',
        "comma" => ',',
        "period" => '.',
        "slash" => '/',
        "backslash" => '\\',
        "semicolon" => ';',
        "colon" => ':',
        "apostrophe" => '\'',
        "quotedbl" => '"',
        "grave" => '`',
        "bracketleft" => '[',
        "bracketright" => ']',
        "braceleft" => '{',
        "braceright" => '}',
        "less" => '<',
        "greater" => '>',
        "question" => '?',
        "exclam" => '!',
        "at" => '@',
        "numbersign" => '#',
        "dollar" => '$',
        "percent" => '%',
        "asciicircum" => '^',
        "ampersand" => '&',
        "asterisk" => '*',
        "parenleft" => '(',
        "parenright" => ')',
        "underscore" => '_',
        "bar" => '|',
        "asciitilde" => '~',
        _ => return None,
    })
}

/// A parsed key combination: the scancodes to press in order and release in reverse.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Combination {
    pub keys: Vec<Scancode>,
}

impl Combination {
    /// Parses `ctrl+shift+Escape`, `alt+Tab`, `Return`, `a` or `ctrl++` for the given layout.
    pub fn parse(text: &str, layout: Layout) -> Result<Self, KeyError> {
        let text = text.trim();
        if text.is_empty() {
            return Err(KeyError::Empty);
        }
        let (prefix, main) = if text == "+" {
            ("", "+")
        } else if let Some(prefix) = text.strip_suffix("++") {
            (prefix, "+")
        } else {
            match text.rsplit_once('+') {
                Some((prefix, main)) => (prefix, main.trim()),
                None => ("", text),
            }
        };
        let mut modifiers = Modifiers::parse(prefix)?;
        let main_key = if let Some(key) = named_key(main) {
            key
        } else {
            let mut chars = main.chars();
            let ch = match (chars.next(), chars.next()) {
                (Some(ch), None) => ch,
                _ => named_char(main).ok_or_else(|| KeyError::Unknown(main.to_owned()))?,
            };
            // `ctrl+S` means Ctrl+S, not Ctrl+Shift+S.
            let ch = if modifiers.ctrl || modifiers.alt || modifiers.win {
                ch.to_ascii_lowercase()
            } else {
                ch
            };
            let char_key = layout
                .char_key(ch)
                .ok_or_else(|| KeyError::Unknown(main.to_owned()))?;
            modifiers.shift |= char_key.shift;
            modifiers.altgr |= char_key.altgr;
            char_key.scancode
        };
        let mut keys = modifiers.scancodes();
        if !keys.contains(&main_key) {
            keys.push(main_key);
        }
        Ok(Self { keys })
    }

    /// The key itself and the keys to hold around it.
    pub fn split(&self) -> (Scancode, &[Scancode]) {
        let (main, held) = self
            .keys
            .split_last()
            .expect("a combination has at least one key");
        (*main, held)
    }

    /// Fast-path events pressing all keys in order, then releasing them in reverse.
    pub fn tap_events(&self) -> Vec<FastPathInputEvent> {
        let mut events: Vec<_> = self.keys.iter().flat_map(|key| key.events(true)).collect();
        events.extend(self.keys.iter().rev().flat_map(|key| key.events(false)));
        events
    }
}

/// The keystrokes typing `text`, one per character, with Unicode keyboard events, which work
/// with any remote layout. Line breaks and tabs are the Enter and Tab keys.
pub fn keystrokes(text: &str) -> Vec<Vec<FastPathInputEvent>> {
    let mut keystrokes = Vec::new();
    let mut previous_cr = false;
    for ch in text.chars() {
        let keystroke = match ch {
            '\n' if previous_cr => None,
            '\r' | '\n' => Some(sc::ENTER.tap_events()),
            '\t' => Some(sc::TAB.tap_events()),
            // Both halves of a surrogate pair belong to one keystroke.
            _ => Some(
                ch.encode_utf16(&mut [0; 2])
                    .iter()
                    .flat_map(|unit| {
                        [
                            FastPathInputEvent::UnicodeKeyboardEvent(KeyboardFlags::empty(), *unit),
                            FastPathInputEvent::UnicodeKeyboardEvent(KeyboardFlags::RELEASE, *unit),
                        ]
                    })
                    .collect(),
            ),
        };
        keystrokes.extend(keystroke);
        previous_cr = ch == '\r';
    }
    keystrokes
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keys(text: &str, layout: Layout) -> Vec<Scancode> {
        Combination::parse(text, layout).unwrap().keys
    }

    #[test]
    fn named_keys_and_combinations() {
        assert_eq!(keys("Return", Layout::UsEnglish), vec![sc::ENTER]);
        assert_eq!(
            keys("ctrl+s", Layout::UsEnglish),
            vec![sc::CONTROL_LEFT, sc::letter('s').unwrap()]
        );
        assert_eq!(
            keys("alt+Tab", Layout::UsEnglish),
            vec![sc::ALT_LEFT, sc::TAB]
        );
        assert_eq!(
            keys("ctrl+shift+Escape", Layout::UsEnglish),
            vec![sc::CONTROL_LEFT, sc::SHIFT_LEFT, sc::ESCAPE]
        );
        assert_eq!(keys("super", Layout::UsEnglish), vec![sc::SUPER_LEFT]);
        assert_eq!(
            keys("win+r", Layout::German),
            vec![sc::SUPER_LEFT, sc::letter('r').unwrap()]
        );
        assert_eq!(keys("F5", Layout::UsEnglish), vec![Scancode::new(0x3F)]);
        assert_eq!(keys("F12", Layout::UsEnglish), vec![Scancode::new(0x58)]);
        assert_eq!(keys("Page_Down", Layout::UsEnglish), vec![sc::PAGE_DOWN]);
    }

    #[test]
    fn letters_follow_the_remote_layout() {
        // Ctrl+Z is undo on a German keyboard too: the Z key sits where US has Y (0x15).
        assert_eq!(
            keys("ctrl+z", Layout::German),
            vec![sc::CONTROL_LEFT, Scancode::new(0x15)]
        );
        assert_eq!(
            keys("ctrl+z", Layout::UsEnglish),
            vec![sc::CONTROL_LEFT, Scancode::new(0x2C)]
        );
        assert_eq!(
            keys("ctrl+Z", Layout::German),
            vec![sc::CONTROL_LEFT, Scancode::new(0x15)]
        );
        assert_eq!(
            keys("A", Layout::UsEnglish),
            vec![sc::SHIFT_LEFT, sc::letter('a').unwrap()]
        );
    }

    #[test]
    fn symbols_add_shift_or_altgr() {
        assert_eq!(
            keys("ctrl++", Layout::UsEnglish),
            vec![sc::CONTROL_LEFT, sc::SHIFT_LEFT, sc::EQUAL]
        );
        assert_eq!(
            keys("ctrl++", Layout::German),
            vec![sc::CONTROL_LEFT, sc::BRACKET_RIGHT]
        );
        assert_eq!(
            keys("ctrl+minus", Layout::German),
            vec![sc::CONTROL_LEFT, sc::SLASH]
        );
        assert_eq!(
            keys("@", Layout::German),
            vec![sc::ALT_RIGHT, sc::letter('q').unwrap()]
        );
        assert_eq!(
            keys("+", Layout::UsEnglish),
            vec![sc::SHIFT_LEFT, sc::EQUAL]
        );
        assert_eq!(
            keys("!", Layout::SwissGerman),
            vec![sc::SHIFT_LEFT, sc::BRACKET_RIGHT]
        );
    }

    #[test]
    fn errors_are_reported() {
        assert_eq!(
            Combination::parse("", Layout::UsEnglish),
            Err(KeyError::Empty)
        );
        assert_eq!(
            Combination::parse("ctrl+banana", Layout::UsEnglish),
            Err(KeyError::Unknown("banana".into()))
        );
        assert_eq!(
            Combination::parse("foo+a", Layout::UsEnglish),
            Err(KeyError::NotAModifier("foo".into()))
        );
    }

    #[test]
    fn tap_releases_in_reverse() {
        let events = Combination::parse("ctrl+c", Layout::UsEnglish)
            .unwrap()
            .tap_events();
        assert_eq!(
            events,
            vec![
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x1D),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x2E),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x2E),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x1D),
            ]
        );
        let pause = sc::PAUSE.events(true);
        assert_eq!(pause.len(), 2);
    }

    #[test]
    fn typing_uses_unicode_and_real_enter() {
        let keystrokes = keystrokes("aä\r\n😀");
        let unicode = |flags, ch: char| FastPathInputEvent::UnicodeKeyboardEvent(flags, ch as u16);
        assert_eq!(
            keystrokes[1],
            vec![
                unicode(KeyboardFlags::empty(), 'ä'),
                unicode(KeyboardFlags::RELEASE, 'ä')
            ]
        );
        // One Enter for \r\n.
        assert_eq!(
            keystrokes[2],
            vec![
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::empty(), 0x1C),
                FastPathInputEvent::KeyboardEvent(KeyboardFlags::RELEASE, 0x1C)
            ]
        );
        // The surrogate pair is one keystroke of two press/release pairs.
        assert_eq!(keystrokes[3].len(), 4);
        assert_eq!(keystrokes.len(), 4);
    }

    #[test]
    fn layouts_from_lcid() {
        assert_eq!(Layout::from_lcid(0x0407), (Layout::German, true));
        assert_eq!(Layout::from_lcid(0x0C07), (Layout::German, true));
        assert_eq!(Layout::from_lcid(0x0807), (Layout::SwissGerman, true));
        assert_eq!(Layout::from_lcid(0x040C), (Layout::UsEnglish, false));
    }
}
