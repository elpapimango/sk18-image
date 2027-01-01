//! Key combinations the controller can send over USB, and the commands that put them on a key.
//!
//! The controller runs QMK and keeps its keymap in RAM. It takes commands over the same serial line and in the same
//! frame layout as its key events (`docs/gd32-keyboard.md`). Writing a combination into the keymap makes the
//! controller itself press and release it with the key, instead of the letter of the factory keymap.
//!
//! Only the three keymap commands are built here. Other type bytes are not harmless: `0x19` restarts the controller
//! into its bootloader.

use std::fmt;

use crate::frame::{frame, FRAME_LEN};

const GET_KEYCODE: u8 = 0x04;
const SET_KEYCODE: u8 = 0x05;
const RESET_KEYMAP: u8 = 0x06;

const MODIFIERS: [(&str, u16); 4] = [
    ("ctrl", 0x0100),
    ("shift", 0x0200),
    ("alt", 0x0400),
    ("win", 0x0800),
];

/// Keys with a name of more than one character, by USB HID keyboard usage. The first name of a usage is the one shown.
const NAMED: [(&str, u8); 30] = [
    ("enter", 0x28),
    ("return", 0x28),
    ("esc", 0x29),
    ("escape", 0x29),
    ("backspace", 0x2a),
    ("tab", 0x2b),
    ("space", 0x2c),
    ("minus", 0x2d),
    ("equal", 0x2e),
    ("semicolon", 0x33),
    ("quote", 0x34),
    ("grave", 0x35),
    ("comma", 0x36),
    ("dot", 0x37),
    ("slash", 0x38),
    ("printscreen", 0x46),
    ("scrolllock", 0x47),
    ("pause", 0x48),
    ("insert", 0x49),
    ("home", 0x4a),
    ("pageup", 0x4b),
    ("delete", 0x4c),
    ("del", 0x4c),
    ("end", 0x4d),
    ("pagedown", 0x4e),
    ("right", 0x4f),
    ("left", 0x50),
    ("down", 0x51),
    ("up", 0x52),
    ("menu", 0x65),
];

/// Modifiers (left-hand ones) and one key, as the 16-bit QMK keycode the controller understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Combo(u16);

impl Combo {
    /// Parses text such as `ctrl+shift+win+b`, `alt+f4` or `f13`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let text = text.trim().to_ascii_lowercase();
        let mut parts: Vec<&str> = text.split('+').map(str::trim).collect();
        let key = parts.pop().filter(|k| !k.is_empty()).ok_or_else(|| {
            "a key combination looks like ctrl+shift+win+b: modifiers, then one key".to_owned()
        })?;
        let mut code = 0;
        for part in parts {
            let name = match part {
                "control" => "ctrl",
                "gui" | "super" | "windows" | "cmd" => "win",
                other => other,
            };
            let (_, bit) = MODIFIERS
                .iter()
                .find(|(n, _)| *n == name)
                .ok_or_else(|| format!("{part:?} is not a modifier (ctrl, shift, alt, win)"))?;
            if code & bit != 0 {
                return Err(format!("{name} is there twice"));
            }
            code |= bit;
        }
        let usage = usage(key).ok_or_else(|| format!("{key:?} is not a key this device can send"))?;
        Ok(Self(code | u16::from(usage)))
    }

    /// The QMK keycode.
    pub fn keycode(self) -> u16 {
        self.0
    }
}

impl fmt::Display for Combo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (name, bit) in MODIFIERS {
            if self.0 & bit != 0 {
                write!(f, "{name}+")?;
            }
        }
        f.write_str(&key_name((self.0 & 0xff) as u8))
    }
}

fn usage(key: &str) -> Option<u8> {
    if let [c] = key.as_bytes() {
        return match c {
            b'a'..=b'z' => Some(c - b'a' + 0x04),
            b'1'..=b'9' => Some(c - b'1' + 0x1e),
            b'0' => Some(0x27),
            _ => None,
        };
    }
    if let Some((_, usage)) = NAMED.iter().find(|(n, _)| *n == key) {
        return Some(*usage);
    }
    let digits = key.strip_prefix('f')?;
    if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match digits.parse().ok()? {
        n @ 1..=12u8 => Some(0x3a + n - 1),
        n @ 13..=24 => Some(0x68 + n - 13),
        _ => None,
    }
}

fn key_name(usage: u8) -> String {
    match usage {
        0x04..=0x1d => char::from(usage - 0x04 + b'a').to_string(),
        0x1e..=0x26 => char::from(usage - 0x1e + b'1').to_string(),
        0x27 => "0".to_owned(),
        0x3a..=0x45 => format!("f{}", usage - 0x3a + 1),
        0x68..=0x73 => format!("f{}", usage - 0x68 + 13),
        _ => NAMED
            .iter()
            .find(|(_, u)| *u == usage)
            .map_or_else(|| format!("0x{usage:02x}"), |(n, _)| (*n).to_owned()),
    }
}

/// The command that puts every key back to the factory keymap.
pub fn reset_keymap() -> [u8; FRAME_LEN] {
    frame([RESET_KEYMAP, 0, 0, 0, 0, 0])
}

/// The command that makes the key at the firmware's `(row, col)` send `combo`.
pub fn set_key(row: u8, col: u8, combo: Combo) -> [u8; FRAME_LEN] {
    let [high, low] = combo.0.to_be_bytes();
    frame([SET_KEYCODE, 0, row, col, high, low])
}

/// The command that asks what the key at `(row, col)` sends; the answer is read with [`key_reply`].
pub fn get_key(row: u8, col: u8) -> [u8; FRAME_LEN] {
    frame([GET_KEYCODE, 0, row, col, 0, 0])
}

/// Reads the answer to [`get_key`] out of an unknown frame's payload: `(row, col, keycode)`.
pub fn key_reply(payload: &[u8; 6]) -> Option<(u8, u8, u16)> {
    let [kind, layer, row, col, high, low] = *payload;
    (kind == GET_KEYCODE && layer == 0).then(|| (row, col, u16::from_be_bytes([high, low])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_graphics_reset_combination_is_the_keycode_from_the_notes() {
        let c = Combo::parse("Shift + Ctrl+Win+B").unwrap();
        assert_eq!(c.keycode(), 0x0b05);
        assert_eq!(c.to_string(), "ctrl+shift+win+b");
    }

    #[test]
    fn every_key_has_a_name_that_parses_back() {
        let mut names: Vec<String> = ('a'..='z').chain('0'..='9').map(String::from).collect();
        names.extend((1..=24).map(|n| format!("f{n}")));
        names.extend(NAMED.iter().map(|(n, _)| (*n).to_owned()));
        for name in names {
            let c = Combo::parse(&name).unwrap();
            assert_eq!(Combo::parse(&c.to_string()), Ok(c), "{name}");
        }
        assert_eq!(Combo::parse("f12").unwrap().keycode(), 0x45);
        assert_eq!(Combo::parse("f13").unwrap().keycode(), 0x68);
    }

    #[test]
    fn nonsense_is_refused() {
        for bad in [
            "",
            "+",
            "ctrl+",
            "ctrl",
            "ctrl+ctrl+a",
            "hyper+a",
            "a+b",
            "f0",
            "f01",
            "f25",
            "f+1",
            "ä",
            "ctrl+!",
        ] {
            assert!(Combo::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn commands_have_the_controllers_frame_layout() {
        assert_eq!(
            set_key(5, 0, Combo::parse("ctrl+shift+win+b").unwrap()),
            [0xaa, 0x55, 0x1a, 0x06, 0xf9, 0x05, 0x00, 0x05, 0x00, 0x0b, 0x05, 0xf5, 0x5f]
        );
        assert_eq!(reset_keymap()[5], 0x06);
        assert_eq!(get_key(5, 0)[5..11], [4, 0, 5, 0, 0, 0]);
    }

    #[test]
    fn the_answer_to_a_read_is_understood() {
        assert_eq!(key_reply(&[4, 0, 5, 0, 0x0b, 0x05]), Some((5, 0, 0x0b05)));
        assert_eq!(key_reply(&[5, 0, 5, 0, 0x0b, 0x05]), None);
    }
}
