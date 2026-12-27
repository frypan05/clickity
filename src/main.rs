//! Clickity: keyboard sounds from Mechvibes sound pack zips.
#![cfg_attr(all(windows, not(test)), windows_subsystem = "windows")]

mod audio;
mod hotkey;
mod keys;
mod pack;
mod persist;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod linux_ui;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
mod macos_ui;
#[cfg(windows)]
mod ui;
#[cfg(windows)]
mod win;

#[cfg(test)]
mod tests;

fn main() {
    hotkey::init();
    #[cfg(windows)]
    win::run();
    #[cfg(target_os = "linux")]
    linux::run();
    #[cfg(target_os = "macos")]
    macos::run();
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    eprintln!("Clickity does not support this platform");
}
