//! The chosen sound-pack locations, remembered between runs.
//!
//! Quitting Clickity (window closed, tray/menu "Quit") never clears them:
//! the next launch reloads the same packs. Only choosing a new pack
//! overwrites a file, and only after that pack loaded successfully.
//! The file names match what the macOS/Linux launchers already used.

use std::path::{Path, PathBuf};

const PACK_FILE: &str = "pack-path";
const MOUSE_PACK_FILE: &str = "mouse-pack-path";
const VOLUME_FILE: &str = "volume";
const HOTKEY_FILE: &str = "mute-hotkey";
const MUTE_IN_FULLSCREEN_FILE: &str = "mute-in-fullscreen";

/// Per-user config directory for Clickity on this platform.
pub fn config_dir() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("APPDATA").map(PathBuf::from))
            .map(|d| d.join("Clickity"))
    }
    #[cfg(target_os = "macos")]
    {
        std::env::var_os("HOME").map(PathBuf::from).map(|d| {
            d.join("Library")
                .join("Application Support")
                .join("Clickity")
        })
    }
    #[cfg(target_os = "linux")]
    {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
            .map(|d| d.join("clickity"))
    }
    #[cfg(not(any(windows, target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

fn read_path(file: &str) -> Option<PathBuf> {
    let text = std::fs::read_to_string(config_dir()?.join(file)).ok()?;
    let path = PathBuf::from(text.trim());
    (!path.as_os_str().is_empty() && path.is_file()).then_some(path)
}

fn write_path(file: &str, path: &Path) {
    let Some(dir) = config_dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(file), path.as_os_str().as_encoded_bytes());
    }
}

/// The keyboard (or mouse-only) pack chosen in an earlier run, if the file
/// it points at is still there.
pub fn keyboard_pack() -> Option<PathBuf> {
    read_path(PACK_FILE)
}

pub fn mouse_pack() -> Option<PathBuf> {
    read_path(MOUSE_PACK_FILE)
}

/// Remember a pack that just loaded. Call only on success, so a bad zip can
/// never replace the pack that worked.
pub fn remember_keyboard(path: &Path) {
    write_path(PACK_FILE, path);
}

pub fn remember_mouse(path: &Path) {
    write_path(MOUSE_PACK_FILE, path);
}

/// The mute hotkey combination chosen in an earlier run, encoded
/// (e.g. "ctrl+shift+KeyM"); parsed by `hotkey`.
pub fn hotkey() -> Option<String> {
    let text = std::fs::read_to_string(config_dir()?.join(HOTKEY_FILE)).ok()?;
    let text = text.trim().to_string();
    (!text.is_empty()).then_some(text)
}

pub fn remember_hotkey(encoded: &str) {
    let Some(dir) = config_dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(dir.join(HOTKEY_FILE), encoded);
    }
}

/// Whether "Mute in fullscreen" was on in an earlier run (default off).
pub fn mute_in_fullscreen() -> bool {
    let Some(path) = config_dir().map(|d| d.join(MUTE_IN_FULLSCREEN_FILE)) else {
        return false;
    };
    std::fs::read_to_string(path).is_ok_and(|text| matches!(text.trim(), "1" | "true"))
}

pub fn remember_mute_in_fullscreen(on: bool) {
    let Some(dir) = config_dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok() {
        let _ = std::fs::write(
            dir.join(MUTE_IN_FULLSCREEN_FILE),
            if on { "1" } else { "0" },
        );
    }
}

/// The volume chosen in an earlier run, if any.
pub fn volume() -> Option<u32> {
    let text = std::fs::read_to_string(config_dir()?.join(VOLUME_FILE)).ok()?;
    text.trim().parse::<u32>().ok().filter(|v| *v <= 200)
}

/// Remember the volume. Sliders call this on every step, so a value equal to
/// the last one written is skipped.
pub fn remember_volume(volume: u32) {
    use std::sync::atomic::{AtomicU32, Ordering};
    static LAST: AtomicU32 = AtomicU32::new(u32::MAX);
    let volume = volume.min(200);
    if LAST.load(Ordering::Relaxed) == volume {
        return;
    }
    let Some(dir) = config_dir() else { return };
    if std::fs::create_dir_all(&dir).is_ok()
        && std::fs::write(dir.join(VOLUME_FILE), volume.to_string()).is_ok()
    {
        LAST.store(volume, Ordering::Relaxed);
    }
}
