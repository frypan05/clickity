//! macOS front end: a global keyboard event tap and the shared audio engine.

use crate::audio::{self, Msg, VOLUME};
use crate::{keys, pack};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

const USAGE: &str =
    "usage: clickity PACK.zip [--mouse MOUSEPACK.zip] [--volume 0-200] [--demo | --check]";

/// macOS virtual key codes (HIToolbox `Events.h`) mapped to the
/// browser-style key names sound packs use.
fn key_name(code: u16) -> Option<&'static str> {
    Some(match code {
        0x00 => "KeyA",
        0x01 => "KeyS",
        0x02 => "KeyD",
        0x03 => "KeyF",
        0x04 => "KeyH",
        0x05 => "KeyG",
        0x06 => "KeyZ",
        0x07 => "KeyX",
        0x08 => "KeyC",
        0x09 => "KeyV",
        0x0B => "KeyB",
        0x0C => "KeyQ",
        0x0D => "KeyW",
        0x0E => "KeyE",
        0x0F => "KeyR",
        0x10 => "KeyY",
        0x11 => "KeyT",
        0x12 => "Digit1",
        0x13 => "Digit2",
        0x14 => "Digit3",
        0x15 => "Digit4",
        0x16 => "Digit6",
        0x17 => "Digit5",
        0x18 => "Equal",
        0x19 => "Digit9",
        0x1A => "Digit7",
        0x1B => "Minus",
        0x1C => "Digit8",
        0x1D => "Digit0",
        0x1E => "BracketRight",
        0x1F => "KeyO",
        0x20 => "KeyU",
        0x21 => "BracketLeft",
        0x22 => "KeyI",
        0x23 => "KeyP",
        0x24 => "Enter",
        0x25 => "KeyL",
        0x26 => "KeyJ",
        0x27 => "Quote",
        0x28 => "KeyK",
        0x29 => "Semicolon",
        0x2A => "Backslash",
        0x2B => "Comma",
        0x2C => "Slash",
        0x2D => "KeyN",
        0x2E => "KeyM",
        0x2F => "Period",
        0x30 => "Tab",
        0x31 => "Space",
        0x32 => "Backquote",
        0x33 => "Backspace",
        0x34 => "Enter",
        0x35 => "Escape",
        0x36 => "MetaRight",
        0x37 => "MetaLeft",
        0x38 => "ShiftLeft",
        0x39 => "CapsLock",
        0x3A => "AltLeft",
        0x3B => "ControlLeft",
        0x3C => "ShiftRight",
        0x3D => "AltRight",
        0x3E => "ControlRight",
        0x41 => "NumpadDecimal",
        0x43 => "NumpadMultiply",
        0x45 => "NumpadAdd",
        0x47 => "NumLock",
        0x4B => "NumpadDivide",
        0x4C => "NumpadEnter",
        0x4E => "NumpadSubtract",
        0x52 => "Numpad0",
        0x53 => "Numpad1",
        0x54 => "Numpad2",
        0x55 => "Numpad3",
        0x56 => "Numpad4",
        0x57 => "Numpad5",
        0x58 => "Numpad6",
        0x59 => "Numpad7",
        0x5B => "Numpad8",
        0x5C => "Numpad9",
        0x60 => "F5",
        0x61 => "F6",
        0x62 => "F7",
        0x63 => "F3",
        0x64 => "F8",
        0x65 => "F9",
        0x67 => "F11",
        0x69 => "F13",
        0x6A => "F16",
        0x6B => "F14",
        0x6D => "F10",
        0x6E => "ContextMenu",
        0x6F => "F12",
        0x71 => "F15",
        0x76 => "F4",
        0x78 => "F2",
        0x7A => "F1",
        0x73 => "Home",
        0x74 => "PageUp",
        0x75 => "Delete",
        0x77 => "End",
        0x79 => "PageDown",
        0x7B => "ArrowLeft",
        0x7C => "ArrowRight",
        0x7D => "ArrowDown",
        0x7E => "ArrowUp",
        _ => return None,
    })
}

fn sound_key(code: u16) -> Option<u8> {
    key_name(code).and_then(keys::from_name)
}

fn mouse_button(number: i64) -> Option<u8> {
    match number {
        0 => Some(keys::MOUSE_LEFT),
        1 => Some(keys::MOUSE_RIGHT),
        2 => Some(keys::MOUSE_MIDDLE),
        _ => None,
    }
}

/// The modifier bit a `flagsChanged` key code stands for.
fn modifier_mask(code: u16) -> Option<u64> {
    Some(match code {
        0x38 | 0x3C => 1 << 17, // Shift
        0x3B | 0x3E => 1 << 18, // Control
        0x3A | 0x3D => 1 << 19, // Option
        0x37 | 0x36 => 1 << 20, // Command
        _ => return None,
    })
}

/// The handful of CoreGraphics and CoreFoundation calls the tap needs.
/// Clickity only reads the key code; the character conversion is what made
/// rdev crash (see `run_tap`).
mod ffi {
    use std::ffi::c_void;

    pub type CGEventRef = *mut c_void;
    pub type CGEventTapProxy = *mut c_void;
    pub type CFMachPortRef = *mut c_void;
    pub type CFRunLoopSourceRef = *mut c_void;
    pub type CFRunLoopRef = *mut c_void;
    pub type CFRunLoopMode = *const c_void;
    pub type CFAllocatorRef = *const c_void;

    pub type CGEventTapCallBack = unsafe extern "C" fn(
        proxy: CGEventTapProxy,
        etype: u32,
        event: CGEventRef,
        user_info: *mut c_void,
    ) -> CGEventRef;

    pub const HID: u32 = 0;
    pub const HEAD_INSERT: u32 = 0;
    pub const OPTION_DEFAULT: u32 = 0;

    pub const LEFT_MOUSE_DOWN: u32 = 1;
    pub const LEFT_MOUSE_UP: u32 = 2;
    pub const RIGHT_MOUSE_DOWN: u32 = 3;
    pub const RIGHT_MOUSE_UP: u32 = 4;
    pub const KEY_DOWN: u32 = 10;
    pub const KEY_UP: u32 = 11;
    pub const FLAGS_CHANGED: u32 = 12;
    pub const OTHER_MOUSE_DOWN: u32 = 25;
    pub const OTHER_MOUSE_UP: u32 = 26;
    pub const TAP_DISABLED_BY_TIMEOUT: u32 = 0xFFFF_FFFE;
    pub const TAP_DISABLED_BY_USER_INPUT: u32 = 0xFFFF_FFFF;

    /// `kCGKeyboardEventKeycode`.
    pub const KEYBOARD_KEYCODE: u32 = 9;
    /// `kCGMouseEventButtonNumber`.
    pub const MOUSE_BUTTON_NUMBER: u32 = 3;

    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events_of_interest: u64,
            callback: CGEventTapCallBack,
            user_info: *mut c_void,
        ) -> CFMachPortRef;
        pub fn CGEventGetIntegerValueField(event: CGEventRef, field: u32) -> i64;
        pub fn CGEventGetFlags(event: CGEventRef) -> u64;
        pub fn CGEventTapEnable(tap: CFMachPortRef, enable: bool);
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub fn CFMachPortCreateRunLoopSource(
            allocator: CFAllocatorRef,
            port: CFMachPortRef,
            order: isize,
        ) -> CFRunLoopSourceRef;
        pub fn CFRunLoopAddSource(
            rl: CFRunLoopRef,
            source: CFRunLoopSourceRef,
            mode: CFRunLoopMode,
        );
        pub fn CFRunLoopGetCurrent() -> CFRunLoopRef;
        pub fn CFRunLoopRun();
        pub static kCFRunLoopCommonModes: CFRunLoopMode;
    }
}

/// A finished keybind capture waits here for the UI tick: 0 = none,
/// 1 = cancelled, otherwise the packed combination + 2.
pub static CAPTURE_PENDING: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

// Only touched from the tap thread.
static mut HELD: [bool; keys::SLOTS] = [false; keys::SLOTS];
/// Keys whose press was the hotkey/capture: their release stays silent too.
static mut SUPPRESSED: [bool; keys::SLOTS] = [false; keys::SLOTS];

/// Modifier bits (ctrl | alt<<1 | shift<<2 | meta<<3) from CGEvent flags.
fn mods_bits(flags: u64) -> u32 {
    ((flags >> 18) & 1) as u32
        | (((flags >> 19) & 1) as u32) << 1
        | (((flags >> 17) & 1) as u32) << 2
        | (((flags >> 20) & 1) as u32) << 3
}
static mut TAP: ffi::CFMachPortRef = std::ptr::null_mut();

/// Accessibility + display calls for fullscreen detection. Clickity
/// already needs Accessibility trust for its event tap, so no new
/// permission is involved; the window list would need Screen Recording.
mod ax {
    use std::ffi::c_void;

    pub type Ref = *const c_void;

    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Point {
        pub x: f64,
        pub y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Size {
        pub width: f64,
        pub height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    pub struct Rect {
        pub origin: Point,
        pub size: Size,
    }

    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        pub fn AXUIElementCreateSystemWide() -> Ref;
        pub fn AXUIElementCopyAttributeValue(element: Ref, attribute: Ref, value: *mut Ref) -> i32;
        pub fn AXValueGetValue(value: Ref, type_: u32, ptr: *mut c_void) -> bool;
    }
    #[link(name = "CoreFoundation", kind = "framework")]
    extern "C" {
        pub fn CFStringCreateWithCString(
            allocator: Ref,
            string: *const std::ffi::c_char,
            encoding: u32,
        ) -> Ref;
        pub fn CFRelease(value: Ref);
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub fn CGGetActiveDisplayList(
            max_displays: u32,
            displays: *mut u32,
            display_count: *mut u32,
        ) -> i32;
        pub fn CGDisplayBounds(display: u32) -> Rect;
    }
}

/// Copies one Accessibility attribute (a +1 reference the caller releases),
/// or None when the attribute is unavailable.
unsafe fn ax_copy(element: ax::Ref, name: &std::ffi::CStr) -> Option<ax::Ref> {
    // kCFStringEncodingUTF8
    let attribute = ax::CFStringCreateWithCString(std::ptr::null(), name.as_ptr(), 0x0800_0100);
    if attribute.is_null() {
        return None;
    }
    let mut value: ax::Ref = std::ptr::null();
    let error = ax::AXUIElementCopyAttributeValue(element, attribute, &mut value);
    ax::CFRelease(attribute);
    if error == 0 && !value.is_null() {
        Some(value)
    } else {
        None
    }
}

/// True when the focused window of the frontmost app covers a whole
/// display (a fullscreen app; a merely maximized window leaves the menu
/// bar showing and does not count). Checked on each key/mouse event only
/// while the setting is on — no polling when it is off. Any failure
/// (no Accessibility trust, no focused window) is not fullscreen.
unsafe fn foreground_is_fullscreen() -> bool {
    let system = ax::AXUIElementCreateSystemWide();
    if system.is_null() {
        return false;
    }
    let Some(app) = ax_copy(system, c"AXFocusedApplication") else {
        ax::CFRelease(system);
        return false;
    };
    ax::CFRelease(system);
    let window = ax_copy(app, c"AXFocusedWindow").or_else(|| ax_copy(app, c"AXMainWindow"));
    ax::CFRelease(app);
    let Some(window) = window else {
        return false;
    };
    let position = ax_copy(window, c"AXPosition");
    let size = ax_copy(window, c"AXSize");
    ax::CFRelease(window);
    let (Some(position), Some(size)) = (position, size) else {
        if let Some(value) = position {
            ax::CFRelease(value);
        }
        if let Some(value) = size {
            ax::CFRelease(value);
        }
        return false;
    };
    let mut point = ax::Point::default();
    let mut dims = ax::Size::default();
    // kAXValueCGPointType, kAXValueCGSizeType
    let ok = ax::AXValueGetValue(
        position,
        1,
        &mut point as *mut ax::Point as *mut std::ffi::c_void,
    ) && ax::AXValueGetValue(size, 2, &mut dims as *mut ax::Size as *mut std::ffi::c_void);
    ax::CFRelease(position);
    ax::CFRelease(size);
    if !ok {
        return false;
    }
    let rounded = |v: f64| v.round() as i32;
    let (left, top) = (rounded(point.x), rounded(point.y));
    let (right, bottom) = (left + rounded(dims.width), top + rounded(dims.height));
    let mut count: u32 = 0;
    if ax::CGGetActiveDisplayList(0, std::ptr::null_mut(), &mut count) != 0 || count == 0 {
        return false;
    }
    let mut displays = vec![0u32; count as usize];
    if ax::CGGetActiveDisplayList(count, displays.as_mut_ptr(), &mut count) != 0 {
        return false;
    }
    displays.iter().any(|&display| {
        let bounds = ax::CGDisplayBounds(display);
        crate::hotkey::rect_covers_monitor(
            left,
            top,
            right,
            bottom,
            rounded(bounds.origin.x),
            rounded(bounds.origin.y),
            rounded(bounds.origin.x + bounds.size.width),
            rounded(bounds.origin.y + bounds.size.height),
        )
    })
}

fn send_key(tx: &std::sync::mpsc::Sender<Msg>, key: u8, pressed: bool) {
    // Manual mute is never flipped by fullscreen, and this check runs
    // only while the setting is on (the tap's hotkey/capture handling
    // above send_key is unaffected, so it still works in fullscreen).
    let silent = crate::macos_ui::MUTED.load(Ordering::Relaxed)
        || (crate::macos_ui::AUTO_MUTE_FULLSCREEN.load(Ordering::Relaxed)
            && unsafe { foreground_is_fullscreen() });
    if !silent {
        let _ = tx.send(Msg::Key { key, pressed });
    }
}

/// Records a press or release, ignoring auto-repeat. True when it changed.
unsafe fn track(key: u8, pressed: bool) -> bool {
    let held = &mut (*std::ptr::addr_of_mut!(HELD))[key as usize];
    if *held == pressed {
        return false;
    }
    *held = pressed;
    true
}

unsafe extern "C" fn tap_callback(
    _proxy: ffi::CGEventTapProxy,
    etype: u32,
    event: ffi::CGEventRef,
    info: *mut std::ffi::c_void,
) -> ffi::CGEventRef {
    if etype == ffi::TAP_DISABLED_BY_TIMEOUT || etype == ffi::TAP_DISABLED_BY_USER_INPUT {
        // The system switched the tap off (a slow callback or secure input).
        // Turn it back on, or keys stay silent until a restart.
        let tap = *std::ptr::addr_of!(TAP);
        if !tap.is_null() {
            ffi::CGEventTapEnable(tap, true);
        }
        return event;
    }
    crate::macos_ui::TAP_FAILED.store(false, Ordering::Relaxed);
    let tx = &*(info as *const std::sync::mpsc::Sender<Msg>);
    match etype {
        ffi::KEY_DOWN | ffi::KEY_UP => {
            let code = ffi::CGEventGetIntegerValueField(event, ffi::KEYBOARD_KEYCODE) as u16;
            if let Some(key) = sound_key(code) {
                let pressed = etype == ffi::KEY_DOWN;
                if track(key, pressed) {
                    let mut skip = false;
                    if key < keys::MOUSE_LEFT {
                        let suppressed = &mut (*std::ptr::addr_of_mut!(SUPPRESSED))[key as usize];
                        if pressed && !crate::hotkey::is_modifier(key) {
                            let bits = mods_bits(ffi::CGEventGetFlags(event));
                            if crate::hotkey::is_capturing() {
                                crate::hotkey::set_capturing(false);
                                *suppressed = true;
                                CAPTURE_PENDING.store(
                                    if key == crate::hotkey::ESCAPE && bits == 0 {
                                        1
                                    } else {
                                        crate::hotkey::Hotkey::from_bits(bits, key).pack() as u64
                                            + 2
                                    },
                                    Ordering::Relaxed,
                                );
                                skip = true;
                            } else if crate::hotkey::Hotkey::from_bits(bits, key)
                                == crate::hotkey::current()
                            {
                                crate::macos_ui::MUTED.fetch_xor(true, Ordering::Relaxed);
                                *suppressed = true;
                                skip = true;
                            }
                        }
                        if *suppressed {
                            if !pressed {
                                *suppressed = false;
                            }
                            skip = true;
                        }
                    }
                    if !skip {
                        send_key(tx, key, pressed);
                    }
                }
            }
        }
        ffi::FLAGS_CHANGED => {
            let code = ffi::CGEventGetIntegerValueField(event, ffi::KEYBOARD_KEYCODE) as u16;
            if let Some(key) = sound_key(code) {
                let flags = ffi::CGEventGetFlags(event);
                let held = &mut (*std::ptr::addr_of_mut!(HELD))[key as usize];
                let pressed = match modifier_mask(code) {
                    Some(mask) => flags & mask != 0,
                    // Caps lock has no flag of its own to read here: alternate.
                    None => !*held,
                };
                if *held != pressed {
                    *held = pressed;
                    send_key(tx, key, pressed);
                }
            }
        }
        ffi::LEFT_MOUSE_DOWN
        | ffi::LEFT_MOUSE_UP
        | ffi::RIGHT_MOUSE_DOWN
        | ffi::RIGHT_MOUSE_UP
        | ffi::OTHER_MOUSE_DOWN
        | ffi::OTHER_MOUSE_UP => {
            let number = ffi::CGEventGetIntegerValueField(event, ffi::MOUSE_BUTTON_NUMBER);
            if let Some(key) = mouse_button(number) {
                let pressed = matches!(
                    etype,
                    ffi::LEFT_MOUSE_DOWN | ffi::RIGHT_MOUSE_DOWN | ffi::OTHER_MOUSE_DOWN
                );
                if track(key, pressed) {
                    send_key(tx, key, pressed);
                }
            }
        }
        _ => {}
    }
    event
}

/// Installs the event tap on the calling thread and runs it forever.
///
/// rdev's macOS backend called HIToolbox's TSM text conversion from the tap
/// thread to fill `Event.name`. Since macOS 14 those APIs assert they run on
/// the main queue, so the first keypress killed the whole app (SIGTRAP).
/// Clickity never used the character, only the key, so the tap is created
/// here directly and the conversion never happens.
fn run_tap(tx: std::sync::mpsc::Sender<Msg>) {
    unsafe {
        let info = Box::into_raw(Box::new(tx)) as *mut std::ffi::c_void;
        let mask = (1u64 << ffi::KEY_DOWN)
            | (1u64 << ffi::KEY_UP)
            | (1u64 << ffi::FLAGS_CHANGED)
            | (1u64 << ffi::LEFT_MOUSE_DOWN)
            | (1u64 << ffi::LEFT_MOUSE_UP)
            | (1u64 << ffi::RIGHT_MOUSE_DOWN)
            | (1u64 << ffi::RIGHT_MOUSE_UP)
            | (1u64 << ffi::OTHER_MOUSE_DOWN)
            | (1u64 << ffi::OTHER_MOUSE_UP);
        loop {
            let tap = ffi::CGEventTapCreate(
                ffi::HID,
                ffi::HEAD_INSERT,
                ffi::OPTION_DEFAULT,
                mask,
                tap_callback,
                info,
            );
            if tap.is_null() {
                // No Accessibility permission yet. Keep retrying so granting
                // it starts the sounds without a relaunch.
                crate::macos_ui::TAP_FAILED.store(true, Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            let source = ffi::CFMachPortCreateRunLoopSource(std::ptr::null(), tap, 0);
            if source.is_null() {
                std::thread::sleep(Duration::from_secs(2));
                continue;
            }
            *std::ptr::addr_of_mut!(TAP) = tap;
            ffi::CFRunLoopAddSource(
                ffi::CFRunLoopGetCurrent(),
                source,
                ffi::kCFRunLoopCommonModes,
            );
            ffi::CGEventTapEnable(tap, true);
            ffi::CFRunLoopRun();
            // The tap was invalidated; install a new one.
            std::thread::sleep(Duration::from_secs(2));
        }
    }
}
/// The .app bundle containing this binary, when running from one.
fn bundle_path() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut cur: Option<&std::path::Path> = Some(&exe);
    while let Some(p) = cur {
        if p.extension().is_some_and(|e| e == "app") {
            return Some(p.to_path_buf());
        }
        cur = p.parent();
    }
    None
}

/// Another Clickity process already running (by bundle executable name)?
fn another_instance_running() -> bool {
    let Some(out) = std::process::Command::new("/usr/bin/pgrep")
        .arg("-x")
        .arg("Clickity")
        .output()
        .ok()
    else {
        return false;
    };
    out.status.success()
        && String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter_map(|l| l.trim().parse::<u32>().ok())
            .any(|pid| pid != std::process::id())
}

pub fn run() {
    // The last chosen volume; --volume below can still override it.
    audio::restore_volume();
    let mut args = std::env::args_os().skip(1);
    let (mut path, mut demo, mut check, mut mouse_path) =
        (None::<PathBuf>, false, false, None::<PathBuf>);
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--mouse") => mouse_path = args.next().map(PathBuf::from),
            Some("--volume") => {
                let volume = args.next().and_then(|v| v.to_str()?.parse::<u32>().ok());
                let Some(volume) = volume.filter(|v| *v <= 200) else {
                    eprintln!("volume must be between 0 and 200");
                    std::process::exit(2);
                };
                VOLUME.store(volume, Ordering::Relaxed);
            }
            Some("--demo") => demo = true,
            Some("--check") => check = true,
            Some("-h" | "--help") => return println!("{USAGE}"),
            _ => path = Some(PathBuf::from(arg)),
        }
    }

    // `--check` only proves a pack loads (the old launcher used it); it
    // never opens the UI and never overwrites the remembered pack.
    if check {
        let Some(path) = path.or_else(crate::persist::keyboard_pack) else {
            eprintln!("{USAGE}");
            std::process::exit(2);
        };
        match pack::load(&path) {
            Ok(pack) => println!(
                "{}: {} keys, {} sounds, {} KB of audio in memory",
                pack.name,
                pack.defined_keys(),
                pack.clips.len(),
                pack.pcm_bytes() / 1024
            ),
            Err(error) => {
                eprintln!("error: {error}");
                std::process::exit(1);
            }
        }
        return;
    }

    // `--demo` keeps the old headless behaviour: play the demo, then listen.
    if demo {
        let Some(path) = path else {
            eprintln!("{USAGE}");
            std::process::exit(2);
        };
        let pack = match pack::load(&path) {
            Ok(pack) => Arc::new(pack),
            Err(error) => {
                eprintln!("error: {error}");
                std::process::exit(1);
            }
        };
        crate::persist::remember_keyboard(&path);
        let tx = audio::start();
        if pack.defines_mouse() && !pack.defines_keyboard() {
            let _ = tx.send(Msg::LoadMouse(pack));
        } else {
            let _ = tx.send(Msg::LoadKb(pack));
        }
        for name in ["KeyH", "KeyE", "KeyL", "KeyL", "KeyO", "Space", "Enter"] {
            let key = keys::from_name(name).unwrap();
            for pressed in [true, false] {
                let _ = tx.send(Msg::Key { key, pressed });
                std::thread::sleep(Duration::from_millis(90));
            }
        }
        run_tap(tx);
        return;
    }

    // Interactive run: the menu-bar item and the Clickity window. A pack
    // passed on the command line wins; otherwise the pack chosen in an
    // earlier run is reloaded, so quitting never loses the selection.
    // A second launch from Finder normally becomes a reopen event, but if
    // a stale instance is somehow bypassed, wake the running one instead
    // of starting a duplicate event tap.
    if let Some(bundle) = bundle_path() {
        if another_instance_running() {
            let _ = std::process::Command::new("/usr/bin/open")
                .arg("-a")
                .arg(&bundle)
                .status();
            return;
        }
    }
    let tx = audio::start();
    let mut keyboard: Option<(PathBuf, String)> = None;
    let mut mouse: Option<(PathBuf, String)> = None;
    let mut keyboard_error: Option<String> = None;

    let initial = path.or_else(crate::persist::keyboard_pack);
    if let Some(p) = initial {
        match pack::load(&p) {
            Ok(pack) => {
                let name = pack.name.clone();
                if pack.defines_mouse() && !pack.defines_keyboard() {
                    crate::persist::remember_mouse(&p);
                    mouse = Some((p, name));
                    let _ = tx.send(Msg::LoadMouse(Arc::new(pack)));
                } else {
                    crate::persist::remember_keyboard(&p);
                    keyboard = Some((p, name));
                    let _ = tx.send(Msg::LoadKb(Arc::new(pack)));
                }
            }
            Err(e) => keyboard_error = Some(format!("Could not load {}: {e}", p.display())),
        }
    }
    if let Some(p) = mouse_path.or_else(crate::persist::mouse_pack) {
        if mouse.is_none() {
            match pack::load(&p) {
                Ok(pack) => {
                    let name = pack.name.clone();
                    crate::persist::remember_mouse(&p);
                    mouse = Some((p, name));
                    let _ = tx.send(Msg::LoadMouse(Arc::new(pack)));
                }
                Err(e) => eprintln!("error loading mouse pack {}: {e}", p.display()),
            }
        }
    }

    // The tap runs on its own thread; the main thread runs AppKit.
    let tap_tx = tx.clone();
    crate::macos_ui::AUTO_MUTE_FULLSCREEN
        .store(crate::persist::mute_in_fullscreen(), Ordering::Relaxed);
    std::thread::spawn(move || run_tap(tap_tx));
    crate::macos_ui::run_ui(tx, keyboard, keyboard_error, mouse);
}

#[cfg(test)]
mod tests {
    use super::{key_name, mouse_button, sound_key};

    #[test]
    fn maps_letter_number_function_and_navigation_keys() {
        assert_eq!(sound_key(0x00), crate::keys::from_name("KeyA"));
        assert_eq!(sound_key(0x07), crate::keys::from_name("KeyX"));
        assert_eq!(sound_key(0x12), crate::keys::from_name("Digit1"));
        assert_eq!(sound_key(0x24), crate::keys::from_name("Enter"));
        assert_eq!(sound_key(0x31), crate::keys::from_name("Space"));
        assert_eq!(sound_key(0x7A), crate::keys::from_name("F1"));
        assert_eq!(sound_key(0x4C), crate::keys::from_name("NumpadEnter"));
        assert_eq!(sound_key(0x7E), crate::keys::from_name("ArrowUp"));
    }

    #[test]
    fn ignores_keys_packs_cannot_name() {
        assert_eq!(key_name(0x3F), None); // Fn
    }

    #[test]
    fn maps_mouse_buttons() {
        assert_eq!(mouse_button(0), Some(crate::keys::MOUSE_LEFT));
        assert_eq!(mouse_button(1), Some(crate::keys::MOUSE_RIGHT));
        assert_eq!(mouse_button(2), Some(crate::keys::MOUSE_MIDDLE));
        assert_eq!(mouse_button(8), None);
    }
}
