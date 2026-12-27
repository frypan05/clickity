//! Physical keys, and how sound packs name them.
//!
//! A key is identified by its PC scan code, plus 128 for "extended" (E0) keys.

pub const SLOTS: usize = 256;
const E: u8 = 128;

/// Mouse controls live above every scan code a pack can name, so they never
/// collide with a key.
pub const MOUSE_LEFT: u8 = 250;
pub const MOUSE_RIGHT: u8 = 251;
pub const MOUSE_MIDDLE: u8 = 252;
pub const MOUSE_WHEEL_UP: u8 = 253;
pub const MOUSE_WHEEL_DOWN: u8 = 254;

/// Mechvibes 2 / V1 packs use iohook key codes.
pub fn from_iohook(code: u32) -> Option<u8> {
    let low = (code & 0xff) as u8;
    match code {
        1..=127 => Some(low),
        // Extended keys, written as 0x0Exx or 0xE0xx depending on the pack.
        0x0E00..=0x0E7F | 0xE000..=0xE07F => Some(low | E),
        // Navigation keys as reported with Num Lock off.
        0xEE00..=0xEE7F => Some(low | E),
        _ => None,
    }
}

/// Mechvibes 3 packs use browser `KeyboardEvent.code` names.
pub fn from_name(name: &str) -> Option<u8> {
    match name {
        "MouseLeft" => return Some(MOUSE_LEFT),
        "MouseRight" => return Some(MOUSE_RIGHT),
        "MouseMiddle" => return Some(MOUSE_MIDDLE),
        "MouseWheelUp" => return Some(MOUSE_WHEEL_UP),
        "MouseWheelDown" => return Some(MOUSE_WHEEL_DOWN),
        _ => {}
    }
    const ROWS: &[(u8, &[&str])] = &[
        (
            1,
            &[
                "Escape",
                "Digit1",
                "Digit2",
                "Digit3",
                "Digit4",
                "Digit5",
                "Digit6",
                "Digit7",
                "Digit8",
                "Digit9",
                "Digit0",
                "Minus",
                "Equal",
                "Backspace",
                "Tab",
            ],
        ),
        (
            16,
            &[
                "KeyQ",
                "KeyW",
                "KeyE",
                "KeyR",
                "KeyT",
                "KeyY",
                "KeyU",
                "KeyI",
                "KeyO",
                "KeyP",
                "BracketLeft",
                "BracketRight",
                "Enter",
                "ControlLeft",
            ],
        ),
        (
            30,
            &[
                "KeyA",
                "KeyS",
                "KeyD",
                "KeyF",
                "KeyG",
                "KeyH",
                "KeyJ",
                "KeyK",
                "KeyL",
                "Semicolon",
                "Quote",
                "Backquote",
                "ShiftLeft",
                "Backslash",
            ],
        ),
        (
            44,
            &[
                "KeyZ",
                "KeyX",
                "KeyC",
                "KeyV",
                "KeyB",
                "KeyN",
                "KeyM",
                "Comma",
                "Period",
                "Slash",
                "ShiftRight",
                "NumpadMultiply",
                "AltLeft",
                "Space",
                "CapsLock",
            ],
        ),
        (
            59,
            &[
                "F1",
                "F2",
                "F3",
                "F4",
                "F5",
                "F6",
                "F7",
                "F8",
                "F9",
                "F10",
                "NumLock",
                "ScrollLock",
            ],
        ),
        (
            71,
            &[
                "Numpad7",
                "Numpad8",
                "Numpad9",
                "NumpadSubtract",
                "Numpad4",
                "Numpad5",
                "Numpad6",
                "NumpadAdd",
                "Numpad1",
                "Numpad2",
                "Numpad3",
                "Numpad0",
                "NumpadDecimal",
            ],
        ),
        (86, &["IntlBackslash", "F11", "F12"]),
    ];
    for (start, names) in ROWS {
        if let Some(i) = names.iter().position(|n| *n == name) {
            return Some(start + i as u8);
        }
    }
    let ext: u8 = match name {
        "NumpadEnter" => 0x1C,
        "ControlRight" => 0x1D,
        "NumpadDivide" => 0x35,
        "PrintScreen" => 0x37,
        "AltRight" => 0x38,
        "Pause" => 0x45,
        "Home" => 0x47,
        "ArrowUp" => 0x48,
        "PageUp" => 0x49,
        "ArrowLeft" => 0x4B,
        "ArrowRight" => 0x4D,
        "End" => 0x4F,
        "ArrowDown" => 0x50,
        "PageDown" => 0x51,
        "Insert" => 0x52,
        "Delete" => 0x53,
        "MetaLeft" => 0x5B,
        "MetaRight" => 0x5C,
        "ContextMenu" => 0x5D,
        _ => return None,
    };
    Some(ext | E)
}

/// The browser name for a canonical key, if `from_name` has one. Used to
/// show and store captured hotkey combinations.
pub fn name_for_key(key: u8) -> Option<&'static str> {
    const NAMES: &[&str] = &[
        "Escape",
        "Digit1",
        "Digit2",
        "Digit3",
        "Digit4",
        "Digit5",
        "Digit6",
        "Digit7",
        "Digit8",
        "Digit9",
        "Digit0",
        "Minus",
        "Equal",
        "Backspace",
        "Tab",
        "KeyQ",
        "KeyW",
        "KeyE",
        "KeyR",
        "KeyT",
        "KeyY",
        "KeyU",
        "KeyI",
        "KeyO",
        "KeyP",
        "BracketLeft",
        "BracketRight",
        "Enter",
        "ControlLeft",
        "KeyA",
        "KeyS",
        "KeyD",
        "KeyF",
        "KeyG",
        "KeyH",
        "KeyJ",
        "KeyK",
        "KeyL",
        "Semicolon",
        "Quote",
        "Backquote",
        "ShiftLeft",
        "Backslash",
        "KeyZ",
        "KeyX",
        "KeyC",
        "KeyV",
        "KeyB",
        "KeyN",
        "KeyM",
        "Comma",
        "Period",
        "Slash",
        "ShiftRight",
        "NumpadMultiply",
        "AltLeft",
        "Space",
        "CapsLock",
        "F1",
        "F2",
        "F3",
        "F4",
        "F5",
        "F6",
        "F7",
        "F8",
        "F9",
        "F10",
        "NumLock",
        "ScrollLock",
        "Numpad7",
        "Numpad8",
        "Numpad9",
        "NumpadSubtract",
        "Numpad4",
        "Numpad5",
        "Numpad6",
        "NumpadAdd",
        "Numpad1",
        "Numpad2",
        "Numpad3",
        "Numpad0",
        "NumpadDecimal",
        "IntlBackslash",
        "F11",
        "F12",
        "NumpadEnter",
        "ControlRight",
        "NumpadDivide",
        "PrintScreen",
        "AltRight",
        "Pause",
        "Home",
        "ArrowUp",
        "PageUp",
        "ArrowLeft",
        "ArrowRight",
        "End",
        "ArrowDown",
        "PageDown",
        "Insert",
        "Delete",
        "MetaLeft",
        "MetaRight",
        "ContextMenu",
    ];
    NAMES.iter().find(|n| from_name(n) == Some(key)).copied()
}
