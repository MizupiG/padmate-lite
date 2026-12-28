//! KeySpec chords: parsing padmate's text form, default tap/hold rules, and
//! the reverse mapping used by the shortcut recorder.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyMode {
    Tap,
    Hold,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ChordKey {
    Vk(u16),
    Wheel { delta: i32, horizontal: bool },
    Mouse(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Chord {
    pub keys: Vec<ChordKey>,
}

pub const VK_LBUTTON: u16 = 0x01;
pub const VK_RBUTTON: u16 = 0x02;
pub const VK_MBUTTON: u16 = 0x04;
pub const VK_BACK: u16 = 0x08;
pub const VK_TAB: u16 = 0x09;
pub const VK_RETURN: u16 = 0x0D;
pub const VK_SHIFT: u16 = 0x10;
pub const VK_CONTROL: u16 = 0x11;
pub const VK_MENU: u16 = 0x12;
pub const VK_PAUSE: u16 = 0x13;
pub const VK_CAPITAL: u16 = 0x14;
pub const VK_ESCAPE: u16 = 0x1B;
pub const VK_SPACE: u16 = 0x20;
pub const VK_PRIOR: u16 = 0x21;
pub const VK_NEXT: u16 = 0x22;
pub const VK_END: u16 = 0x23;
pub const VK_HOME: u16 = 0x24;
pub const VK_LEFT: u16 = 0x25;
pub const VK_UP: u16 = 0x26;
pub const VK_RIGHT: u16 = 0x27;
pub const VK_DOWN: u16 = 0x28;
pub const VK_INSERT: u16 = 0x2D;
pub const VK_DELETE: u16 = 0x2E;
pub const VK_LWIN: u16 = 0x5B;
pub const VK_RWIN: u16 = 0x5C;
pub const VK_APPS: u16 = 0x5D;
pub const VK_NUMPAD0: u16 = 0x60;
pub const VK_NUMPAD9: u16 = 0x69;
pub const VK_MULTIPLY: u16 = 0x6A;
pub const VK_ADD: u16 = 0x6B;
pub const VK_SEPARATOR: u16 = 0x6C;
pub const VK_SUBTRACT: u16 = 0x6D;
pub const VK_DECIMAL: u16 = 0x6E;
pub const VK_DIVIDE: u16 = 0x6F;
pub const VK_F1: u16 = 0x70;
pub const VK_F24: u16 = 0x87;
pub const VK_NUMLOCK: u16 = 0x90;
pub const VK_SCROLL: u16 = 0x91;
pub const VK_LSHIFT: u16 = 0xA0;
pub const VK_RSHIFT: u16 = 0xA1;
pub const VK_LCONTROL: u16 = 0xA2;
pub const VK_RCONTROL: u16 = 0xA3;
pub const VK_LMENU: u16 = 0xA4;
pub const VK_RMENU: u16 = 0xA5;
pub const VK_OEM_1: u16 = 0xBA;
pub const VK_OEM_PLUS: u16 = 0xBB;
pub const VK_OEM_COMMA: u16 = 0xBC;
pub const VK_OEM_MINUS: u16 = 0xBD;
pub const VK_OEM_PERIOD: u16 = 0xBE;
pub const VK_OEM_2: u16 = 0xBF;
pub const VK_OEM_3: u16 = 0xC0;
pub const VK_OEM_4: u16 = 0xDB;
pub const VK_OEM_5: u16 = 0xDC;
pub const VK_OEM_6: u16 = 0xDD;
pub const VK_OEM_7: u16 = 0xDE;
pub const VK_OEM_8: u16 = 0xDF;

pub fn is_modifier(vk: u16) -> bool {
    matches!(
        vk,
        0x10 | 0x11 | 0x12 | 0x5B | 0x5C | 0xA0..=0xA5
    )
}

pub fn token_to_key(token: &str) -> Result<ChordKey, String> {
    let t = token.trim();
    if t.is_empty() {
        return Err("empty key name".into());
    }
    let lower = t.to_ascii_lowercase();
    let named: Option<ChordKey> = match lower.as_str() {
        "space" | "spacebar" => Some(ChordKey::Vk(VK_SPACE)),
        "enter" | "return" => Some(ChordKey::Vk(VK_RETURN)),
        "tab" => Some(ChordKey::Vk(VK_TAB)),
        "esc" | "escape" => Some(ChordKey::Vk(VK_ESCAPE)),
        "backspace" | "bksp" => Some(ChordKey::Vk(VK_BACK)),
        "insert" | "ins" => Some(ChordKey::Vk(VK_INSERT)),
        "delete" | "del" => Some(ChordKey::Vk(VK_DELETE)),
        "home" => Some(ChordKey::Vk(VK_HOME)),
        "end" => Some(ChordKey::Vk(VK_END)),
        "pageup" | "pgup" => Some(ChordKey::Vk(VK_PRIOR)),
        "pagedown" | "pgdn" => Some(ChordKey::Vk(VK_NEXT)),
        "up" => Some(ChordKey::Vk(VK_UP)),
        "down" => Some(ChordKey::Vk(VK_DOWN)),
        "left" => Some(ChordKey::Vk(VK_LEFT)),
        "right" => Some(ChordKey::Vk(VK_RIGHT)),
        "pause" => Some(ChordKey::Vk(VK_PAUSE)),
        "capslock" | "caps" => Some(ChordKey::Vk(VK_CAPITAL)),
        "numlock" => Some(ChordKey::Vk(VK_NUMLOCK)),
        "scrolllock" => Some(ChordKey::Vk(VK_SCROLL)),
        "printscreen" | "prtsc" => Some(ChordKey::Vk(0x2C)),
        "menu" | "apps" => Some(ChordKey::Vk(VK_APPS)),
        "ctrl" | "control" | "lctrl" | "leftctrl" | "leftcontrol" => {
            Some(ChordKey::Vk(VK_LCONTROL))
        }
        "rctrl" | "rightctrl" | "rightcontrol" => Some(ChordKey::Vk(VK_RCONTROL)),
        "shift" | "lshift" | "leftshift" => Some(ChordKey::Vk(VK_LSHIFT)),
        "rshift" | "rightshift" => Some(ChordKey::Vk(VK_RSHIFT)),
        "alt" | "lalt" | "leftalt" => Some(ChordKey::Vk(VK_LMENU)),
        "ralt" | "rightalt" | "altgr" => Some(ChordKey::Vk(VK_RMENU)),
        "win" | "lwin" | "super" | "meta" => Some(ChordKey::Vk(VK_LWIN)),
        "rwin" => Some(ChordKey::Vk(VK_RWIN)),
        "minus" => Some(ChordKey::Vk(VK_OEM_MINUS)),
        "equal" | "equals" | "plus" => Some(ChordKey::Vk(VK_OEM_PLUS)),
        "comma" => Some(ChordKey::Vk(VK_OEM_COMMA)),
        "period" | "dot" => Some(ChordKey::Vk(VK_OEM_PERIOD)),
        "slash" => Some(ChordKey::Vk(VK_OEM_2)),
        "backslash" => Some(ChordKey::Vk(VK_OEM_5)),
        "semicolon" => Some(ChordKey::Vk(VK_OEM_1)),
        "quote" | "apostrophe" => Some(ChordKey::Vk(VK_OEM_7)),
        "grave" | "backtick" | "tilde" => Some(ChordKey::Vk(VK_OEM_3)),
        "leftbracket" | "lbracket" => Some(ChordKey::Vk(VK_OEM_4)),
        "rightbracket" | "rbracket" => Some(ChordKey::Vk(VK_OEM_6)),
        "nummultiply" | "nummul" | "num*" => Some(ChordKey::Vk(VK_MULTIPLY)),
        "numadd" | "num+" => Some(ChordKey::Vk(VK_ADD)),
        "numsubtract" | "numsub" | "num-" => Some(ChordKey::Vk(VK_SUBTRACT)),
        "numdecimal" | "numdec" | "numdot" => Some(ChordKey::Vk(VK_DECIMAL)),
        "numdivide" | "numdiv" | "num/" => Some(ChordKey::Vk(VK_DIVIDE)),
        "numseparator" => Some(ChordKey::Vk(VK_SEPARATOR)),
        "wheelup" | "mousewheelup" => Some(ChordKey::Wheel {
            delta: 120,
            horizontal: false,
        }),
        "wheeldown" | "mousewheeldown" => Some(ChordKey::Wheel {
            delta: -120,
            horizontal: false,
        }),
        "wheelleft" | "mousewheelleft" => Some(ChordKey::Wheel {
            delta: -120,
            horizontal: true,
        }),
        "wheelright" | "mousewheelright" => Some(ChordKey::Wheel {
            delta: 120,
            horizontal: true,
        }),
        "mouseleft" | "lmb" => Some(ChordKey::Mouse(0)),
        "mouseright" | "rmb" => Some(ChordKey::Mouse(1)),
        "mousemiddle" | "mmb" => Some(ChordKey::Mouse(2)),
        "mouse4" | "xbutton1" => Some(ChordKey::Mouse(3)),
        "mouse5" | "xbutton2" => Some(ChordKey::Mouse(4)),
        _ => None,
    };
    if let Some(k) = named {
        return Ok(k);
    }
    if lower.starts_with('f') {
        if let Ok(n) = lower[1..].parse::<u16>() {
            if (1..=24).contains(&n) {
                return Ok(ChordKey::Vk(VK_F1 + n - 1));
            }
        }
    }
    if let Some(rest) = lower.strip_prefix("num") {
        if let Ok(n) = rest.parse::<u16>() {
            if n <= 9 {
                return Ok(ChordKey::Vk(VK_NUMPAD0 + n));
            }
        }
    }
    let chars: Vec<char> = t.chars().collect();
    if chars.len() == 1 {
        let c = chars[0];
        let up = c.to_ascii_uppercase();
        if up.is_ascii_uppercase() {
            return Ok(ChordKey::Vk(up as u16));
        }
        if c.is_ascii_digit() {
            return Ok(ChordKey::Vk(c as u16));
        }
        let vk = match c {
            '-' => VK_OEM_MINUS,
            '=' => VK_OEM_PLUS,
            ',' => VK_OEM_COMMA,
            '.' => VK_OEM_PERIOD,
            '/' => VK_OEM_2,
            '\\' => VK_OEM_5,
            ';' => VK_OEM_1,
            '\'' => VK_OEM_7,
            '`' => VK_OEM_3,
            '[' => VK_OEM_4,
            ']' => VK_OEM_6,
            _ => 0,
        };
        if vk != 0 {
            return Ok(ChordKey::Vk(vk));
        }
    }
    Err(format!("unknown key name: {t}"))
}

/// Parse a padmate KeySpec chord such as `LCtrl+Z` or `Space`.
pub fn parse_chord(text: &str) -> Result<Chord, String> {
    let mut keys = Vec::new();
    for part in text.split('+') {
        let part = part.trim();
        if part.is_empty() {
            continue;
        }
        keys.push(token_to_key(part)?);
    }
    if keys.is_empty() {
        return Err("empty chord".into());
    }
    Ok(Chord { keys })
}

/// The task-manager independent rule padmate uses when a keys action has no
/// explicit mode: a chord that is modifiers only, a single Space, or a mouse
/// button/wheel holds while pressed; everything else is a tap.
pub fn default_mode(chord: &Chord) -> KeyMode {
    if chord.keys.is_empty() {
        return KeyMode::Tap;
    }
    if chord
        .keys
        .iter()
        .all(|k| matches!(k, ChordKey::Vk(v) if is_modifier(*v)))
    {
        return KeyMode::Hold;
    }
    if chord.keys.len() == 1 {
        match chord.keys[0] {
            ChordKey::Vk(v) if v == VK_SPACE => return KeyMode::Hold,
            ChordKey::Wheel { .. } | ChordKey::Mouse(_) => return KeyMode::Hold,
            _ => {}
        }
    }
    KeyMode::Tap
}

/// A token padmate uses to name a virtual key (used for shortcut recording).
pub fn vk_to_token(vk: u16) -> String {
    match vk {
        0x41..=0x5A => return ((vk as u8) as char).to_string(),
        0x30..=0x39 => return ((vk as u8) as char).to_string(),
        0xBA => return ";".into(),
        0xBB => return "=".into(),
        0xBC => return ",".into(),
        0xBD => return "-".into(),
        0xBE => return ".".into(),
        0xBF => return "/".into(),
        0xC0 => return "`".into(),
        0xDB => return "[".into(),
        0xDC => return "\\".into(),
        0xDD => return "]".into(),
        0xDE => return "'".into(),
        0xA0 => return "LShift".into(),
        0xA1 => return "RShift".into(),
        0xA2 => return "LCtrl".into(),
        0xA3 => return "RCtrl".into(),
        0xA4 => return "LAlt".into(),
        0xA5 => return "RAlt".into(),
        0x5B => return "LWin".into(),
        0x5C => return "RWin".into(),
        0x20 => return "Space".into(),
        0x09 => return "Tab".into(),
        0x0D => return "Enter".into(),
        0x08 => return "Backspace".into(),
        0x1B => return "Esc".into(),
        0x2E => return "Delete".into(),
        0x2D => return "Insert".into(),
        0x24 => return "Home".into(),
        0x23 => return "End".into(),
        0x21 => return "PageUp".into(),
        0x22 => return "PageDown".into(),
        0x26 => return "Up".into(),
        0x28 => return "Down".into(),
        0x25 => return "Left".into(),
        0x27 => return "Right".into(),
        0x14 => return "CapsLock".into(),
        0x90 => return "NumLock".into(),
        0x91 => return "ScrollLock".into(),
        0x2C => return "PrintScreen".into(),
        0x13 => return "Pause".into(),
        0x5D => return "Menu".into(),
        0x70..=0x87 => return format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => return format!("Num{}", vk - 0x60),
        0x6A => return "NumMultiply".into(),
        0x6B => return "NumAdd".into(),
        0x6D => return "NumSubtract".into(),
        0x6E => return "NumDecimal".into(),
        0x6F => return "NumDivide".into(),
        _ => return format!("VK{vk:02X}"),
    }
}

/// Turn a key event's virtual-key plus the left/right modifiers currently held
/// into the text a profile stores.
pub fn compose_chord(modifiers: &[u16], primary: u16) -> String {
    let mut parts: Vec<String> = Vec::new();
    for m in modifiers {
        if !parts.contains(&vk_to_token(*m)) {
            parts.push(vk_to_token(*m));
        }
    }
    parts.push(vk_to_token(primary));
    parts.join("+")
}

/// Modifier VK for a keyboard event, using the scancode/extended flag to tell
/// the left and right variants apart (wParam is the generic VK_SHIFT etc.).
pub fn modifier_from_event(vk: u16, lparam: isize) -> Option<u16> {
    let scan = ((lparam >> 16) & 0xFF) as u16;
    let extended = (lparam >> 24) & 1 != 0;
    match vk {
        0x10 | 0xA0 | 0xA1 => Some(if scan == 0x36 { VK_RSHIFT } else { VK_LSHIFT }),
        0x11 | 0xA2 | 0xA3 => Some(if extended || scan == 0x1D && extended {
            VK_RCONTROL
        } else {
            VK_LCONTROL
        }),
        0x12 | 0xA4 | 0xA5 => Some(if extended { VK_RMENU } else { VK_LMENU }),
        0x5B => Some(VK_LWIN),
        0x5C => Some(VK_RWIN),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_modifier_aliases() {
        let c = parse_chord("Ctrl+Shift+T").unwrap();
        assert_eq!(
            c.keys,
            vec![
                ChordKey::Vk(VK_LCONTROL),
                ChordKey::Vk(VK_LSHIFT),
                ChordKey::Vk(0x54)
            ]
        );
        assert_eq!(parse_chord("Alt+R").unwrap().keys[0], ChordKey::Vk(VK_LMENU));
    }

    #[test]
    fn default_modes() {
        assert_eq!(default_mode(&parse_chord("LCtrl+Z").unwrap()), KeyMode::Tap);
        assert_eq!(default_mode(&parse_chord("Space").unwrap()), KeyMode::Hold);
        assert_eq!(default_mode(&parse_chord("LShift").unwrap()), KeyMode::Hold);
        assert_eq!(default_mode(&parse_chord("H").unwrap()), KeyMode::Tap);
        assert_eq!(
            default_mode(&parse_chord("WheelUp").unwrap()),
            KeyMode::Hold
        );
    }

    #[test]
    fn punctuation_round_trips() {
        for t in ["]", "[", "'", "-", ",", ".", "/", ";", "="] {
            let vk = match token_to_key(t).unwrap() {
                ChordKey::Vk(v) => v,
                _ => panic!(),
            };
            assert_eq!(vk_to_token(vk), t);
        }
    }
}
