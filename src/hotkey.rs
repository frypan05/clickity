//! The global mute hotkey: one combination, in the canonical scan-code
//! space every platform already translates its keys into (see `keys`), so
//! Windows (scan codes), Linux (evdev) and macOS (virtual key codes) all
//! detect and capture it the same way. Defaults to Ctrl+Shift+M; the
//! settings window can rebind it, and the choice is remembered.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};

/// Canonical scan code of Escape (its own press cancels a capture).
#[allow(dead_code)] // used by the Linux/macOS capture paths, not Windows
pub const ESCAPE: u8 = 1;

const SHIFT_LEFT: u8 = 42;
const SHIFT_RIGHT: u8 = 54;
const CONTROL_LEFT: u8 = 29;
const CONTROL_RIGHT: u8 = 0x1D | 128;
const ALT_LEFT: u8 = 56;
const ALT_RIGHT: u8 = 0x38 | 128;
const META_LEFT: u8 = 0x5B | 128;
const META_RIGHT: u8 = 0x5C | 128;

/// Whether a window rect covers a monitor rect, allowing 2px of slack for
/// borders and rounding. Shared by every platform's fullscreen check.
#[allow(clippy::too_many_arguments)]
pub fn rect_covers_monitor(
    win_left: i32,
    win_top: i32,
    win_right: i32,
    win_bottom: i32,
    mon_left: i32,
    mon_top: i32,
    mon_right: i32,
    mon_bottom: i32,
) -> bool {
    const TOLERANCE: i32 = 2;
    win_left <= mon_left + TOLERANCE
        && win_top <= mon_top + TOLERANCE
        && win_right >= mon_right - TOLERANCE
        && win_bottom >= mon_bottom - TOLERANCE
}

pub fn is_modifier(key: u8) -> bool {
    matches!(
        key,
        SHIFT_LEFT
            | SHIFT_RIGHT
            | CONTROL_LEFT
            | CONTROL_RIGHT
            | ALT_LEFT
            | ALT_RIGHT
            | META_LEFT
            | META_RIGHT
    )
}

/// A key combination: modifier flags plus the (non-modifier) trigger key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hotkey {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub meta: bool,
    pub key: u8,
}

impl Hotkey {
    pub const DEFAULT: Hotkey = Hotkey {
        ctrl: true,
        alt: false,
        shift: true,
        meta: false,
        key: 50, // KeyM
    };

    /// Modifier bits, for packing into a message / atomic.
    pub fn mods_bits(&self) -> u32 {
        self.ctrl as u32
            | (self.alt as u32) << 1
            | (self.shift as u32) << 2
            | (self.meta as u32) << 3
    }

    // Packing a combination into a message/atomic is only used by the
    // Windows and macOS front ends; Linux passes the struct itself.
    #[cfg(any(windows, target_os = "macos"))]
    pub fn from_bits(bits: u32, key: u8) -> Hotkey {
        Hotkey {
            ctrl: bits & 1 != 0,
            alt: bits & 2 != 0,
            shift: bits & 4 != 0,
            meta: bits & 8 != 0,
            key,
        }
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn pack(&self) -> u32 {
        self.mods_bits() | (self.key as u32) << 8
    }

    #[cfg(any(windows, target_os = "macos"))]
    pub fn unpack(packed: u32) -> Hotkey {
        Hotkey::from_bits(packed & 0xff, (packed >> 8) as u8)
    }

    /// The modifiers currently held, as a combination on `key`.
    pub fn with_held(key: u8, held: impl Fn(u8) -> bool) -> Hotkey {
        Hotkey {
            ctrl: held(CONTROL_LEFT) || held(CONTROL_RIGHT),
            alt: held(ALT_LEFT) || held(ALT_RIGHT),
            shift: held(SHIFT_LEFT) || held(SHIFT_RIGHT),
            meta: held(META_LEFT) || held(META_RIGHT),
            key,
        }
    }

    /// True when `key` was just pressed with exactly this combination held.
    pub fn matches(&self, key: u8, held: impl Fn(u8) -> bool) -> bool {
        !is_modifier(key) && Hotkey::with_held(key, held) == *self
    }

    /// Human-readable form for the settings row: "Ctrl+Shift+M".
    pub fn display(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("Ctrl".into());
        }
        if self.alt {
            parts.push("Alt".into());
        }
        if self.shift {
            parts.push("Shift".into());
        }
        if self.meta {
            parts.push(
                if cfg!(target_os = "macos") {
                    "Cmd"
                } else {
                    "Meta"
                }
                .into(),
            );
        }
        parts.push(display_key(self.key));
        parts.join("+")
    }

    /// Persisted form: "ctrl+shift+KeyM" (canonical names, parseable back).
    pub fn encode(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("ctrl".into());
        }
        if self.alt {
            parts.push("alt".into());
        }
        if self.shift {
            parts.push("shift".into());
        }
        if self.meta {
            parts.push("meta".into());
        }
        parts.push(crate::keys::name_for_key(self.key).unwrap_or("KeyM").into());
        parts.join("+")
    }

    pub fn parse(text: &str) -> Option<Hotkey> {
        let mut hotkey = Hotkey {
            ctrl: false,
            alt: false,
            shift: false,
            meta: false,
            key: 0,
        };
        for part in text.split('+') {
            let part = part.trim().to_lowercase();
            match part.as_str() {
                "ctrl" | "control" => hotkey.ctrl = true,
                "alt" | "option" => hotkey.alt = true,
                "shift" => hotkey.shift = true,
                "meta" | "super" | "cmd" | "command" | "win" | "windows" => hotkey.meta = true,
                _ => hotkey.key = key_named(&part)?,
            }
        }
        (!is_modifier(hotkey.key) && hotkey.key != 0).then_some(hotkey)
    }
}

/// What a hook thread reports after a hotkey event (used directly by the
/// Linux listener; other platforms wire the same outcomes their own way).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    /// The combination matched: mute was toggled by the caller.
    Toggled,
    /// A capture finished with this combination.
    Captured(Hotkey),
    /// A capture was cancelled (Escape alone).
    CaptureCancelled,
}

fn key_named(part: &str) -> Option<u8> {
    // Case-insensitive canonical names ("arrowup", "keym", "digit1", ...).
    for key in 0..=255u8 {
        if crate::keys::name_for_key(key).is_some_and(|n| n.eq_ignore_ascii_case(part)) {
            return Some(key);
        }
    }
    for (prefix, label) in [("key", "Key"), ("digit", "Digit")] {
        if let Some(rest) = part.strip_prefix(prefix) {
            if let Some(key) = crate::keys::from_name(&format!("{label}{}", rest.to_uppercase())) {
                return Some(key);
            }
        }
    }
    // Canonical browser names first ("arrowup", ...).
    let mut candidate = String::from(part);
    if !candidate.is_empty() {
        candidate.replace_range(..1, &candidate[..1].to_uppercase());
    }
    if let Some(key) = crate::keys::from_name(&candidate) {
        return Some(key);
    }
    // One-letter / one-digit aliases ("m", "1") and a few words.
    let alias = match part {
        "esc" => "Escape".to_string(),
        "space" | " " => "Space".to_string(),
        "enter" | "return" => "Enter".to_string(),
        "backspace" => "Backspace".to_string(),
        "tab" => "Tab".to_string(),
        _ if part.len() == 1 && part.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", part.to_uppercase())
        }
        _ if part.len() == 1 && part.chars().next().is_some_and(|c| c.is_ascii_digit()) => {
            format!("Digit{part}")
        }
        _ => String::new(),
    };
    if alias.is_empty() {
        None
    } else {
        crate::keys::from_name(&alias)
    }
}

fn display_key(key: u8) -> String {
    let Some(name) = crate::keys::name_for_key(key) else {
        return format!("Key{key}");
    };
    match name {
        "Escape" => "Esc".into(),
        "Space" => "Space".into(),
        "BracketLeft" => "[".into(),
        "BracketRight" => "]".into(),
        "Semicolon" => ";".into(),
        "Quote" => "'".into(),
        "Backquote" => "`".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Backslash" => "\\".into(),
        "Minus" => "-".into(),
        "Equal" => "=".into(),
        n => n
            .strip_prefix("Key")
            .or_else(|| n.strip_prefix("Digit"))
            .unwrap_or(n)
            .to_string(),
    }
}

static CURRENT: OnceLock<Mutex<Hotkey>> = OnceLock::new();
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn slot() -> &'static Mutex<Hotkey> {
    CURRENT.get_or_init(|| Mutex::new(Hotkey::DEFAULT))
}

/// Loads the remembered combination (or the default) once at startup.
pub fn init() {
    if let Some(text) = crate::persist::hotkey() {
        if let Some(hotkey) = Hotkey::parse(&text) {
            *slot().lock().unwrap() = hotkey;
            return;
        }
    }
    *slot().lock().unwrap() = Hotkey::DEFAULT;
}

pub fn current() -> Hotkey {
    *slot().lock().unwrap()
}

/// Sets the live combination and remembers it for the next run.
pub fn set(hotkey: Hotkey) {
    *slot().lock().unwrap() = hotkey;
    crate::persist::remember_hotkey(&hotkey.encode());
}

/// Text for the keybind button/chip in every front end: the current
/// combination, or the capture prompt while rebinding. Always returns an
/// owned `String` computed in one place — callers must not borrow a
/// `display()` temporary inside a conditional expression (E0716).
pub fn button_label() -> String {
    if is_capturing() {
        "Press keys…".into()
    } else {
        current().display()
    }
}

pub fn is_capturing() -> bool {
    CAPTURING.load(Ordering::Relaxed)
}

pub fn set_capturing(on: bool) {
    CAPTURING.store(on, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held(keys: &[u8]) -> impl Fn(u8) -> bool {
        let keys: Vec<u8> = keys.to_vec();
        move |k| keys.contains(&k)
    }

    #[test]
    fn default_is_ctrl_shift_m() {
        assert_eq!(Hotkey::DEFAULT.display(), "Ctrl+Shift+M");
        assert_eq!(Hotkey::DEFAULT.encode(), "ctrl+shift+KeyM");
    }

    #[test]
    fn modifier_constants_match_canonical_names() {
        for (key, name) in [
            (SHIFT_LEFT, "ShiftLeft"),
            (SHIFT_RIGHT, "ShiftRight"),
            (CONTROL_LEFT, "ControlLeft"),
            (CONTROL_RIGHT, "ControlRight"),
            (ALT_LEFT, "AltLeft"),
            (ALT_RIGHT, "AltRight"),
            (META_LEFT, "MetaLeft"),
            (META_RIGHT, "MetaRight"),
            (ESCAPE, "Escape"),
        ] {
            assert_eq!(crate::keys::from_name(name), Some(key), "{name}");
        }
    }

    #[test]
    fn matches_requires_exact_modifiers() {
        let combo = Hotkey::DEFAULT;
        assert!(combo.matches(50, held(&[CONTROL_LEFT, SHIFT_RIGHT])));
        assert!(combo.matches(50, held(&[CONTROL_RIGHT, SHIFT_LEFT])));
        assert!(!combo.matches(50, held(&[CONTROL_LEFT]))); // no Shift
        assert!(!combo.matches(50, held(&[CONTROL_LEFT, SHIFT_LEFT, ALT_LEFT])));
        assert!(!combo.matches(51, held(&[CONTROL_LEFT, SHIFT_LEFT]))); // Comma
        assert!(!combo.matches(CONTROL_LEFT, held(&[CONTROL_LEFT, SHIFT_LEFT])));
    }

    #[test]
    fn button_label_shows_capture_prompt_while_capturing() {
        set_capturing(false);
        assert_eq!(button_label(), current().display());
        set_capturing(true);
        assert_eq!(button_label(), "Press keys…");
        set_capturing(false);
    }

    #[test]
    fn encode_parse_round_trips() {
        for hotkey in [
            Hotkey::DEFAULT,
            Hotkey {
                ctrl: false,
                alt: true,
                shift: false,
                meta: true,
                key: crate::keys::from_name("F9").unwrap(),
            },
            Hotkey {
                ctrl: true,
                alt: false,
                shift: false,
                meta: false,
                key: crate::keys::from_name("ArrowUp").unwrap(),
            },
            Hotkey {
                ctrl: false,
                alt: false,
                shift: false,
                meta: false,
                key: 57,
            },
        ] {
            assert_eq!(Hotkey::parse(&hotkey.encode()), Some(hotkey));
        }
        assert_eq!(Hotkey::parse("ctrl+shift+m"), Some(Hotkey::DEFAULT));
        assert_eq!(Hotkey::parse("bogus"), None);
        assert_eq!(Hotkey::parse("ctrl+shift"), None); // no trigger key
    }

    #[cfg(any(windows, target_os = "macos"))]
    #[test]
    fn pack_unpack_round_trips() {
        for hotkey in [Hotkey::DEFAULT, Hotkey::from_bits(0b1010, 57)] {
            assert_eq!(Hotkey::unpack(hotkey.pack()), hotkey);
        }
    }
}
