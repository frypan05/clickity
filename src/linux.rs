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
    Arc,
};
use std::time::Duration;

const USAGE: &str = "usage: clickity [--version] PACK.zip [--mouse MOUSEPACK.zip] [--volume 0-200] [--demo | --check]";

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

fn listen(tx: Sender<Msg>, muted: Arc<AtomicBool>) {
    let watch = unsafe { libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC) };
    unsafe {
        libc::inotify_add_watch(
            watch,
            c"/dev/input".as_ptr(),
            libc::IN_CREATE | libc::IN_ATTRIB,
        )
    };
    loop {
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
                        if !muted.load(Ordering::Relaxed) {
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
    let listen_tx = tx.clone();
    let listen_muted = muted.clone();
    std::thread::spawn(move || listen(listen_tx, listen_muted));
    crate::linux_ui::run(tx, keyboard, mouse, muted);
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
