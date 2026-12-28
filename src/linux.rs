//! Linux front end: reads keyboards and mice from /dev/input (works on X11 and Wayland).
//! Everything sleeps in poll() until a key is pressed or a device is plugged in.

use crate::audio::{self, Msg, VOLUME};
use crate::{keys, pack};
use std::fs::{File, OpenOptions};
use std::io::Read;
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc::Sender,
    Arc, Mutex, OnceLock,
};
use std::time::Duration;

const USAGE: &str = "usage: clickity [--version] PACK.zip [--mouse MOUSEPACK.zip] [--volume 0-200] [--demo | --check]";

/// Set by the UI: called (after the state change) when the mute hotkey is
/// pressed or a capture finishes, so the window and tray can refresh.
type HotkeyCallback = Arc<dyn Fn(crate::hotkey::Event) + Send + Sync>;
static HOTKEY_CALLBACK: OnceLock<Mutex<Option<HotkeyCallback>>> = OnceLock::new();

pub fn set_hotkey_callback(cb: HotkeyCallback) {
    *HOTKEY_CALLBACK
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap() = Some(cb);
}

fn notify_hotkey(event: crate::hotkey::Event) {
    if let Some(cb) = HOTKEY_CALLBACK
        .get()
        .and_then(|m| m.lock().unwrap().clone())
    {
        cb(event);
    }
}

/// evdev button codes (BTN_LEFT/RIGHT/MIDDLE) → mouse slots.
fn mouse_button(code: u16) -> Option<u8> {
    Some(match code {
        0x110 => keys::MOUSE_LEFT,
        0x111 => keys::MOUSE_RIGHT,
        0x112 => keys::MOUSE_MIDDLE,
        _ => return None,
    })
}

fn mouse_wheel(code: u16, value: i32) -> Option<u8> {
    const REL_WHEEL: u16 = 8;
    if code != REL_WHEEL || value == 0 {
        return None;
    }
    Some(if value > 0 {
        keys::MOUSE_WHEEL_UP
    } else {
        keys::MOUSE_WHEEL_DOWN
    })
}

fn scancode(code: u16) -> Option<u8> {
    const E: u8 = 128;
    Some(match code {
        1..=88 => code as u8,
        96 => E | 0x1C,
        97 => E | 0x1D,
        98 => E | 0x35,
        99 => E | 0x37,
        100 => E | 0x38,
        102 => E | 0x47,
        103 => E | 0x48,
        104 => E | 0x49,
        105 => E | 0x4B,
        106 => E | 0x4D,
        107 => E | 0x4F,
        108 => E | 0x50,
        109 => E | 0x51,
        110 => E | 0x52,
        111 => E | 0x53,
        119 => E | 0x45,
        125 => E | 0x5B,
        126 => E | 0x5C,
        127 => E | 0x5D,
        _ => return None,
    })
}

/// A device counts as a keyboard if it has an "A" key.
fn is_keyboard(file: &File) -> bool {
    let mut bits = [0u8; 96];
    // EVIOCGBIT(EV_KEY, 96)
    let request = (2u64 << 30) | (96 << 16) | ((b'E' as u64) << 8) | 0x21;
    let ok = unsafe { libc::ioctl(file.as_raw_fd(), request as _, bits.as_mut_ptr()) } >= 0;
    ok && bits[30 / 8] & (1 << (30 % 8)) != 0
}

/// A device counts as a mouse if it has a left button (BTN_LEFT, 0x110).
fn is_mouse(file: &File) -> bool {
    let mut bits = [0u8; 96];
    // EVIOCGBIT(EV_KEY, 96)
    let request = (2u64 << 30) | (96 << 16) | ((b'E' as u64) << 8) | 0x21;
    let ok = unsafe { libc::ioctl(file.as_raw_fd(), request as _, bits.as_mut_ptr()) } >= 0;
    ok && bits[0x110 / 8] & (1 << (0x110 % 8)) != 0
}

fn devices() -> (Vec<File>, bool) {
    let mut found = Vec::new();
    let mut denied = false;
    for entry in std::fs::read_dir("/dev/input")
        .into_iter()
        .flatten()
        .flatten()
    {
        if !entry.file_name().to_string_lossy().starts_with("event") {
            continue;
        }
        match OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(entry.path())
        {
            Ok(f) if is_keyboard(&f) || is_mouse(&f) => found.push(f),
            Ok(_) => {}
            Err(e) => denied |= e.kind() == std::io::ErrorKind::PermissionDenied,
        }
    }
    (found, denied)
}

/// X11 fullscreen detection over a bare xcb connection (no new dependency:
/// libxcb is part of every X11/Wayland desktop's stack). The connection
/// and atom ids are opened once, lazily, on the listener thread. On
/// Wayland there is no X11 root window to ask, so this simply never
/// reports fullscreen there.
#[allow(dead_code)] // FFI layouts: fields exist for C struct layout, not all are read
mod xcb_ffi {
    use std::ffi::c_void;

    #[derive(Clone, Copy)]
    #[repr(C)]
    pub struct Cookie {
        pub sequence: u32,
    }
    #[repr(C)]
    pub struct RootsIter {
        pub current: *mut Screen,
        pub remain: i32,
        pub index: i32,
    }
    #[repr(C)]
    pub struct Screen {
        pub root: u32,
        pub default_colormap: u32,
        pub white_pixel: u32,
        pub black_pixel: u32,
        pub current_input_masks: u32,
        pub width_in_pixels: u16,
        pub height_in_pixels: u16,
    }
    #[repr(C)]
    pub struct InternAtomReply {
        pub response_type: u8,
        pub only_if_exists: u8,
        pub sequence: u16,
        pub length: u32,
        pub atom: u32,
    }
    #[repr(C)]
    pub struct GetPropertyReply {
        pub response_type: u8,
        pub format: u8,
        pub sequence: u16,
        pub value_len: u32,
        pub type_: u32,
        pub bytes_after: u32,
    }
    #[repr(C)]
    pub struct GetGeometryReply {
        pub response_type: u8,
        pub depth: u8,
        pub sequence: u16,
        pub length: u32,
        pub root: u32,
        pub x: i16,
        pub y: i16,
        pub width: u16,
        pub height: u16,
        pub border_width: u16,
    }
    #[repr(C)]
    pub struct TranslateReply {
        pub response_type: u8,
        pub same_screen: u8,
        pub sequence: u16,
        pub length: u32,
        pub child: u32,
        pub dst_x: i16,
        pub dst_y: i16,
    }

    #[link(name = "xcb")]
    extern "C" {
        pub fn xcb_connect(name: *const std::ffi::c_char, screen: *mut i32) -> *mut c_void;
        pub fn xcb_disconnect(conn: *mut c_void);
        pub fn xcb_connection_has_error(conn: *mut c_void) -> i32;
        pub fn xcb_get_setup(conn: *mut c_void) -> *const c_void;
        pub fn xcb_setup_roots_iterator(setup: *const c_void) -> RootsIter;
        pub fn xcb_intern_atom(
            conn: *mut c_void,
            only_if_exists: u8,
            name_len: u16,
            name: *const std::ffi::c_char,
        ) -> Cookie;
        pub fn xcb_intern_atom_reply(
            conn: *mut c_void,
            cookie: Cookie,
            error: *mut *mut c_void,
        ) -> *mut InternAtomReply;
        pub fn xcb_get_property(
            conn: *mut c_void,
            delete_: u8,
            window: u32,
            property: u32,
            type_: u32,
            long_offset: u32,
            long_length: u32,
        ) -> Cookie;
        pub fn xcb_get_property_reply(
            conn: *mut c_void,
            cookie: Cookie,
            error: *mut *mut c_void,
        ) -> *mut GetPropertyReply;
        pub fn xcb_get_geometry(conn: *mut c_void, drawable: u32) -> Cookie;
        pub fn xcb_get_geometry_reply(
            conn: *mut c_void,
            cookie: Cookie,
            error: *mut *mut c_void,
        ) -> *mut GetGeometryReply;
        pub fn xcb_translate_coordinates(
            conn: *mut c_void,
            src_window: u32,
            dst_window: u32,
            src_x: i16,
            src_y: i16,
        ) -> Cookie;
        pub fn xcb_translate_coordinates_reply(
            conn: *mut c_void,
            cookie: Cookie,
            error: *mut *mut c_void,
        ) -> *mut TranslateReply;
    }
}

struct FullscreenChecker {
    tried: bool,
    conn: *mut std::ffi::c_void,
    root: u32,
    width: i32,
    height: i32,
    active_atom: u32,
    state_atom: u32,
    fullscreen_atom: u32,
}

impl Default for FullscreenChecker {
    fn default() -> Self {
        FullscreenChecker {
            tried: false,
            conn: std::ptr::null_mut(),
            root: 0,
            width: 0,
            height: 0,
            active_atom: 0,
            state_atom: 0,
            fullscreen_atom: 0,
        }
    }
}

impl FullscreenChecker {
    fn ensure(&mut self) -> bool {
        if self.tried {
            return !self.conn.is_null();
        }
        self.tried = true;
        if std::env::var_os("DISPLAY").is_none() {
            return false; // Wayland-only session: nothing to ask over X11.
        }
        unsafe {
            let mut screen: i32 = 0;
            let conn = xcb_ffi::xcb_connect(std::ptr::null(), &mut screen);
            if conn.is_null() || xcb_ffi::xcb_connection_has_error(conn) != 0 {
                if !conn.is_null() {
                    xcb_ffi::xcb_disconnect(conn);
                }
                return false;
            }
            let setup = xcb_ffi::xcb_get_setup(conn);
            let roots = xcb_ffi::xcb_setup_roots_iterator(setup);
            if roots.current.is_null() {
                xcb_ffi::xcb_disconnect(conn);
                return false;
            }
            self.root = (*roots.current).root;
            self.width = (*roots.current).width_in_pixels as i32;
            self.height = (*roots.current).height_in_pixels as i32;
            self.conn = conn;
            self.active_atom = self.intern(b"_NET_ACTIVE_WINDOW\0");
            self.state_atom = self.intern(b"_NET_WM_STATE\0");
            self.fullscreen_atom = self.intern(b"_NET_WM_STATE_FULLSCREEN\0");
            self.active_atom != 0
        }
    }

    unsafe fn intern(&self, name: &[u8]) -> u32 {
        let cookie = xcb_ffi::xcb_intern_atom(
            self.conn,
            0,
            name.len().saturating_sub(1) as u16,
            name.as_ptr().cast(),
        );
        let reply = xcb_ffi::xcb_intern_atom_reply(self.conn, cookie, std::ptr::null_mut());
        if reply.is_null() {
            return 0;
        }
        let atom = (*reply).atom;
        libc::free(reply.cast());
        atom
    }

    /// 32-bit values of a window property, if the server has one.
    unsafe fn property(&self, window: u32, atom: u32, long_len: u32) -> Option<Vec<u32>> {
        let cookie = xcb_ffi::xcb_get_property(self.conn, 0, window, atom, 0, 0, long_len);
        let reply = xcb_ffi::xcb_get_property_reply(self.conn, cookie, std::ptr::null_mut());
        if reply.is_null() {
            return None;
        }
        let out = if (*reply).format == 32 {
            let base = reply
                .cast::<u8>()
                .add(std::mem::size_of::<xcb_ffi::GetPropertyReply>());
            let count = ((*reply).value_len).min(long_len) as usize;
            Some(
                (0..count)
                    .map(|i| std::ptr::read_unaligned(base.add(i * 4).cast::<u32>()))
                    .collect(),
            )
        } else {
            None
        };
        libc::free(reply.cast());
        out
    }

    fn foreground_is_fullscreen(&mut self) -> bool {
        if !self.ensure() {
            return false;
        }
        unsafe {
            let Some(active) = self
                .property(self.root, self.active_atom, 1)
                .and_then(|values| values.into_iter().next())
                .filter(|window| *window != 0)
            else {
                return false;
            };
            if self.state_atom != 0
                && self
                    .property(active, self.state_atom, 8)
                    .is_some_and(|values| values.contains(&self.fullscreen_atom))
            {
                return true;
            }
            let cookie = xcb_ffi::xcb_get_geometry(self.conn, active);
            let geom = xcb_ffi::xcb_get_geometry_reply(self.conn, cookie, std::ptr::null_mut());
            if geom.is_null() {
                return false;
            }
            let (w, h) = ((*geom).width as i32, (*geom).height as i32);
            libc::free(geom.cast());
            let cookie = xcb_ffi::xcb_translate_coordinates(self.conn, active, self.root, 0, 0);
            let moved =
                xcb_ffi::xcb_translate_coordinates_reply(self.conn, cookie, std::ptr::null_mut());
            if moved.is_null() {
                return false;
            }
            let (left, top) = ((*moved).dst_x as i32, (*moved).dst_y as i32);
            libc::free(moved.cast());
            crate::hotkey::rect_covers_monitor(
                left,
                top,
                left + w,
                top + h,
                0,
                0,
                self.width,
                self.height,
            )
        }
    }
}

fn listen(tx: Sender<Msg>, muted: Arc<AtomicBool>, auto_mute_fullscreen: Arc<AtomicBool>) {
    let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    unsafe {
        libc::inotify_add_watch(
            watch,
            c"/dev/input".as_ptr(),
            libc::IN_CREATE | libc::IN_ATTRIB,
        )
    };
    // Held keys (for the mute hotkey) and keys whose release stays silent
    // because their press was the hotkey or a capture.
    let mut held = [false; 256];
    let mut suppressed = [false; 256];
    let mut fullscreen = FullscreenChecker::default();
    loop {
        held.fill(false); // a rescan may have missed releases
        let (mut devices, denied) = devices();
        if devices.is_empty() {
            if denied {
                // The window stays open and shows the fix; only the
                // listener thread ends.
                eprintln!("No permission to read the keyboard. Run:  sudo usermod -aG input $USER  then log out and in.");
                return;
            }
            eprintln!("waiting for a keyboard or mouse...");
        }
        let mut fds: Vec<libc::pollfd> = devices
            .iter()
            .map(|d| d.as_raw_fd())
            .chain([watch])
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        'poll: loop {
            if unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, -1) } < 0 {
                continue;
            }
            if fds[devices.len()].revents != 0 {
                std::thread::sleep(Duration::from_millis(500)); // let udev set permissions
                let mut drain = [0u8; 4096];
                while unsafe { libc::read(watch, drain.as_mut_ptr().cast(), drain.len()) } > 0 {}
                break 'poll; // rescan
            }
            for (i, device) in devices.iter_mut().enumerate() {
                if fds[i].revents & (libc::POLLERR | libc::POLLHUP) != 0 {
                    break 'poll; // unplugged
                }
                if fds[i].revents & libc::POLLIN == 0 {
                    continue;
                }
                const SIZE: usize = std::mem::size_of::<libc::input_event>();
                let mut buf = [0u8; SIZE * 32];
                let Ok(n) = device.read(&mut buf) else {
                    continue;
                };
                for chunk in buf[..n].as_chunks::<SIZE>().0 {
                    let ev: libc::input_event =
                        unsafe { std::ptr::read_unaligned(chunk.as_ptr().cast()) };
                    // EV_KEY: 1=press, 0=release, 2=auto-repeat (ignored).
                    // EV_REL/REL_WHEEL uses positive values for up and negative for down.
                    let input = match ev.type_ {
                        1 if ev.value < 2 => mouse_button(ev.code)
                            .or_else(|| scancode(ev.code))
                            .map(|key| (key, ev.value == 1)),
                        2 => mouse_wheel(ev.code, ev.value).map(|key| (key, true)),
                        _ => None,
                    };
                    if let Some((key, pressed)) = input {
                        let mut skip = false;
                        if key < keys::MOUSE_LEFT {
                            let was_held = held[key as usize];
                            held[key as usize] = pressed;
                            if pressed && !was_held {
                                let held_fn = |m: u8| held[m as usize];
                                if crate::hotkey::is_capturing() && !crate::hotkey::is_modifier(key)
                                {
                                    crate::hotkey::set_capturing(false);
                                    suppressed[key as usize] = true;
                                    let combo = crate::hotkey::Hotkey::with_held(key, held_fn);
                                    if key == crate::hotkey::ESCAPE && combo.mods_bits() == 0 {
                                        notify_hotkey(crate::hotkey::Event::CaptureCancelled);
                                    } else {
                                        notify_hotkey(crate::hotkey::Event::Captured(combo));
                                    }
                                    skip = true;
                                } else if !crate::hotkey::is_capturing()
                                    && crate::hotkey::current().matches(key, held_fn)
                                {
                                    muted.fetch_xor(true, Ordering::Relaxed);
                                    suppressed[key as usize] = true;
                                    notify_hotkey(crate::hotkey::Event::Toggled);
                                    skip = true;
                                }
                            }
                            if suppressed[key as usize] {
                                if !pressed {
                                    suppressed[key as usize] = false;
                                }
                                skip = true;
                            }
                        }
                        // Manual mute is never flipped by fullscreen; the
                        // X11 check runs only while the setting is on.
                        let silent = muted.load(Ordering::Relaxed)
                            || (auto_mute_fullscreen.load(Ordering::Relaxed)
                                && fullscreen.foreground_is_fullscreen());
                        if !skip && !silent {
                            let _ = tx.send(Msg::Key { key, pressed });
                        }
                    }
                }
            }
        }
    }
}

fn pack_summary(role: &str, soundpack: &pack::Pack) -> String {
    format!(
        "{role} pack: {}: {} keys, {} sounds, {} KB of audio in memory",
        soundpack.name,
        soundpack.defined_keys(),
        soundpack.clips.len(),
        soundpack.pcm_bytes() / 1024
    )
}

fn checked_pack_reports(
    keyboard: Option<&Path>,
    mouse: Option<&Path>,
) -> Result<Vec<String>, String> {
    let mut reports = Vec::new();
    if let Some(path) = keyboard {
        let soundpack = pack::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let role = if soundpack.defines_mouse() && !soundpack.defines_keyboard() {
            "Mouse"
        } else {
            "Keyboard"
        };
        reports.push(pack_summary(role, &soundpack));
    }
    if let Some(path) = mouse {
        let soundpack = pack::load(path).map_err(|e| format!("{}: {e}", path.display()))?;
        reports.push(pack_summary("Mouse", &soundpack));
    }
    Ok(reports)
}

pub fn run() {
    // The last chosen volume; --volume below can still override it.
    audio::restore_volume();
    let mut args = std::env::args_os().skip(1);
    let (mut path, mut demo, mut check, mut mouse_path) = (None, false, false, None);
    while let Some(a) = args.next() {
        match a.to_str() {
            Some("--mouse") => mouse_path = args.next(),
            Some("--volume") => {
                let v = args.next().and_then(|v| v.to_str()?.parse::<u32>().ok());
                VOLUME.store(v.unwrap_or(70).min(200), Ordering::Relaxed);
            }
            Some("--demo") => demo = true,
            Some("--check") => check = true,
            Some("--version" | "-V") => return println!("clickity {}", env!("CARGO_PKG_VERSION")),
            Some("-h" | "--help") => return println!("{USAGE}"),
            _ => path = Some(a),
        }
    }
    // No pack on the command line: reuse the one chosen in an earlier run.
    let path = path.or_else(|| crate::persist::keyboard_pack().map(|p| p.into_os_string()));
    let mouse_path =
        mouse_path.or_else(|| crate::persist::mouse_pack().map(|p| p.into_os_string()));
    // `--check` and `--demo` stay headless and need a pack argument (or a
    // remembered one); the interactive UI opens even without one so the
    // user can choose a pack in the window.
    if check {
        let keyboard_path = path.as_ref().map(PathBuf::from);
        let mouse_path = mouse_path.as_ref().map(PathBuf::from);
        let reports = match checked_pack_reports(keyboard_path.as_deref(), mouse_path.as_deref()) {
            Ok(reports) => reports,
            Err(e) => {
                eprintln!("error: {e}");
                std::process::exit(1);
            }
        };
        if reports.is_empty() {
            return eprintln!("{USAGE}");
        }
        for report in reports {
            println!("{report}");
        }
        return;
    }
    if demo && path.is_none() {
        return eprintln!("{USAGE}");
    }

    // Keep glibc from reserving a separate heap for every thread.
    #[cfg(target_env = "gnu")]
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 1);
        libc::malloc_trim(0);
    }
    let tx = audio::start();
    let mut keyboard: Option<(PathBuf, String)> = None;
    let mut mouse: Option<(PathBuf, String)> = None;
    if let Some(path) = path.as_ref().map(PathBuf::from) {
        match pack::load(&path) {
            Ok(pack) => {
                let role = if pack.defines_mouse() && !pack.defines_keyboard() {
                    "Mouse"
                } else {
                    "Keyboard"
                };
                println!("{}", pack_summary(role, &pack));
                let name = pack.name.clone();
                let pack = Arc::new(pack);
                if pack.defines_mouse() && !pack.defines_keyboard() {
                    crate::persist::remember_mouse(&path);
                    mouse = Some((path, name));
                    let _ = tx.send(Msg::LoadMouse(pack));
                } else {
                    crate::persist::remember_keyboard(&path);
                    keyboard = Some((path, name));
                    let _ = tx.send(Msg::LoadKb(pack));
                }
            }
            Err(e) => {
                if demo {
                    eprintln!("error: {e}");
                    std::process::exit(1);
                }
                eprintln!("error: {e}");
            }
        }
    }
    if let Some(mpath) = &mouse_path {
        let mpath = PathBuf::from(mpath);
        match pack::load(&mpath) {
            Ok(mp) => {
                println!("{}", pack_summary("Mouse", &mp));
                crate::persist::remember_mouse(&mpath);
                if mouse.is_none() {
                    mouse = Some((mpath, mp.name.clone()));
                }
                let _ = tx.send(Msg::LoadMouse(Arc::new(mp)));
            }
            Err(e) => eprintln!("error: {e}"),
        }
    }
    if demo {
        for name in ["KeyH", "KeyE", "KeyL", "KeyL", "KeyO", "Space", "Enter"] {
            let key = keys::from_name(name).unwrap();
            for pressed in [true, false] {
                let _ = tx.send(Msg::Key { key, pressed });
                std::thread::sleep(Duration::from_millis(90));
            }
        }
        // Stay running (idle) so memory and CPU use can be inspected.
        loop {
            std::thread::park();
        }
    }

    // Interactive: evdev on its own thread, GTK window + tray on the main
    // thread. Closing the window hides to the tray; the tray menu (or
    // Ctrl+Q in the window) quits.
    let muted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let auto_mute_fullscreen = Arc::new(std::sync::atomic::AtomicBool::new(
        crate::persist::mute_in_fullscreen(),
    ));
    let listen_tx = tx.clone();
    let listen_muted = muted.clone();
    let listen_auto = auto_mute_fullscreen.clone();
    std::thread::spawn(move || listen(listen_tx, listen_muted, listen_auto));
    crate::linux_ui::run(tx, keyboard, mouse, muted, auto_mute_fullscreen);
}

#[cfg(test)]
mod tests {
    use super::{checked_pack_reports, mouse_wheel};
    use crate::keys;
    use std::path::PathBuf;

    #[test]
    fn check_reports_keyboard_and_mouse_packs() {
        let assets = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
        let keyboard = assets.join("Creamy-Thock.zip");
        let mouse = assets.join("G-PRO-Mouse.zip");
        let reports =
            checked_pack_reports(Some(keyboard.as_path()), Some(mouse.as_path())).unwrap();
        assert_eq!(reports.len(), 2);
        assert!(reports[0].starts_with("Keyboard pack:"));
        assert!(reports[1].starts_with("Mouse pack:"));
    }

    #[test]
    fn vertical_wheel_events_map_to_mouse_slots() {
        assert_eq!(mouse_wheel(8, 1), Some(keys::MOUSE_WHEEL_UP));
        assert_eq!(mouse_wheel(8, -1), Some(keys::MOUSE_WHEEL_DOWN));
        assert_eq!(mouse_wheel(8, 0), None);
        assert_eq!(mouse_wheel(6, 1), None);
    }
}
