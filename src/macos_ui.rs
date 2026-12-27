//! macOS front end UI: a menu-bar item and a settings window with the same
//! rows as the Windows window (keyboard/mouse pack, volume, mute, start
//! with macOS, automatic update checks), drawn with native AppKit controls.
//! Like STIKI it is an LSUIElement app: no Dock icon, but the menu-bar item
//! is always there, and "Quit" there (or closing the window's app) leaves
//! the chosen sound packs remembered for the next launch.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc::Sender, Mutex, OnceLock};

use objc2::rc::{autoreleasepool, Retained};
use objc2::runtime::{AnyObject, ProtocolObject, Sel};
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{
    NSAlert, NSAppearance, NSAppearanceCustomization, NSAppearanceNameDarkAqua, NSApplication,
    NSApplicationActivationPolicy, NSApplicationDelegate, NSBackingStoreType, NSBox, NSBoxType,
    NSButton, NSColor, NSControlStateValueOff, NSControlStateValueOn, NSFont, NSFontWeight,
    NSFontWeightBlack, NSFontWeightMedium, NSFontWeightRegular, NSImage, NSMenu, NSMenuDelegate,
    NSMenuItem, NSOpenPanel, NSScreen, NSSlider, NSStatusBar, NSSwitch, NSTextAlignment,
    NSTextField, NSTitlePosition, NSVariableStatusItemLength, NSView, NSWindow, NSWindowStyleMask,
    NSWorkspace,
};
use objc2_foundation::{
    NSDictionary, NSNumber, NSObject, NSObjectProtocol, NSPoint, NSRect, NSSize, NSString, NSTimer,
    NSURL,
};

use crate::audio::{Msg, VOLUME};
use crate::{pack, persist};

pub static MUTED: AtomicBool = AtomicBool::new(false);

/// "Mute in fullscreen" (default off), read by the event tap on every
/// event, mirrored from the window switch.
pub static AUTO_MUTE_FULLSCREEN: AtomicBool = AtomicBool::new(false);

/// Set while the event tap cannot be created, cleared as soon as one key
/// event arrives. Lets the window tell "allowed but still silent" apart
/// from "not allowed yet".
pub static TAP_FAILED: AtomicBool = AtomicBool::new(false);

const STIKI: &str = "https://stiki.dakshsharma.tech";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API: &str = "https://api.github.com/repos/frypan05/clickity/releases/latest";
const LAUNCH_AGENT: &str = "tech.clickity.keyboard-sounds.plist";
const VOLUMES: [u32; 9] = [10, 25, 40, 55, 70, 85, 100, 150, 200];

// ---- Layout: the same geometry as the Windows settings window ----

const WIN_W: f64 = 920.0;
const WIN_H: f64 = 960.0;
const SIDEBAR: f64 = 184.0;
const INSET: f64 = 48.0;
const GROUP: f64 = 108.0;
const HEADER: f64 = 124.0;
const MAIN: f64 = SIDEBAR + INSET;
const CONTENT: f64 = MAIN + GROUP;
const RIGHT: f64 = WIN_W - INSET;
const NAV_TOP: f64 = 140.0;

/// The layout is written in points at full size; on a small screen every
/// coordinate and font shrinks together, like the Windows build scales by DPI.
static SCALE: AtomicU64 = AtomicU64::new(0);

fn scale() -> f64 {
    let bits = SCALE.load(Ordering::Relaxed);
    if bits == 0 {
        1.0
    } else {
        f64::from_bits(bits)
    }
}

fn set_scale(value: f64) {
    SCALE.store(value.to_bits(), Ordering::Relaxed);
}

fn s(value: f64) -> f64 {
    value * scale()
}

/// A rectangle in the top-left origin of the Windows layout, converted to
/// AppKit's bottom-left coordinates.
fn frame(x: f64, top: f64, width: f64, height: f64) -> NSRect {
    NSRect::new(
        NSPoint::new(s(x), s(WIN_H - top - height)),
        NSSize::new(s(width), s(height)),
    )
}

fn area(a: [f64; 4]) -> NSRect {
    frame(a[0], a[1], a[2] - a[0], a[3] - a[1])
}

// Update-check states, as in the Windows window.
const UPD_IDLE: u8 = 0;
const UPD_CHECKING: u8 = 1;
const UPD_AVAILABLE: u8 = 3;
const UPD_FAILED: u8 = 4;

struct UpdateState {
    state: u8,
    version: String,
    url: String,
    last_check: u64,
    auto: bool,
    checking: bool,
}

static UPDATE: OnceLock<Mutex<UpdateState>> = OnceLock::new();

fn update_state() -> &'static Mutex<UpdateState> {
    UPDATE.get_or_init(|| {
        Mutex::new(UpdateState {
            state: UPD_IDLE,
            version: String::new(),
            url: String::new(),
            last_check: 0,
            auto: true,
            checking: false,
        })
    })
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// "just now", "5 minutes ago", "7 hours ago", "3 days ago" (as on Windows).
fn checked_ago(last: u64, now: u64) -> String {
    let ago = now.saturating_sub(last);
    if ago < 60 {
        "just now".into()
    } else if ago < 3600 {
        let m = ago / 60;
        if m == 1 {
            "1 minute ago".into()
        } else {
            format!("{m} minutes ago")
        }
    } else if ago < 86_400 {
        let h = ago / 3600;
        if h == 1 {
            "1 hour ago".into()
        } else {
            format!("{h} hours ago")
        }
    } else {
        let d = ago / 86_400;
        if d == 1 {
            "1 day ago".into()
        } else {
            format!("{d} days ago")
        }
    }
}

fn update_hint() -> String {
    let s = update_state().lock().unwrap();
    match s.state {
        UPD_CHECKING => "Checking GitHub releases…".into(),
        UPD_AVAILABLE => format!("Clickity {} is available.", s.version),
        UPD_FAILED => "Couldn't check for updates.".into(),
        _ if s.last_check == 0 => "Not checked yet.".into(),
        _ => format!(
            "Up to date. Checked {}.",
            checked_ago(s.last_check, now_unix())
        ),
    }
}

fn is_newer(remote: &str, local: &str) -> bool {
    let num = |s: &str| {
        s.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse::<u64>()
            .unwrap_or(0)
    };
    let mut remote = remote.split('.').map(num);
    let mut local = local.split('.').map(num);
    loop {
        match (remote.next(), local.next()) {
            (Some(r), Some(l)) if r != l => return r > l,
            (Some(_), Some(_)) => {}
            (Some(r), None) => return r > 0,
            _ => return false,
        }
    }
}

/// One GET of the latest-release JSON, via the curl every Mac ships.
fn fetch_latest() -> Option<(String, String)> {
    let out = std::process::Command::new("curl")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            "Accept: application/vnd.github+json",
            RELEASES_API,
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let value: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let tag = value.get("tag_name")?.as_str()?;
    // Prefer the direct .dmg asset so "Download" grabs the installer itself.
    let asset = value
        .get("assets")
        .and_then(|a| a.as_array())
        .and_then(|assets| {
            assets.iter().find(|a| {
                a.get("name").and_then(|n| n.as_str()) == Some("Clickity-macos-universal.dmg")
            })
        });
    let url = asset
        .and_then(|a| a.get("browser_download_url"))
        .and_then(|u| u.as_str())
        .or_else(|| value.get("html_url")?.as_str())?;
    Some((
        tag.strip_prefix('v').unwrap_or(tag).to_string(),
        url.to_string(),
    ))
}

fn run_one_check() {
    {
        let mut s = update_state().lock().unwrap();
        if s.checking {
            return;
        }
        s.checking = true;
        s.state = UPD_CHECKING;
    }
    let result = fetch_latest();
    let mut s = update_state().lock().unwrap();
    s.checking = false;
    s.last_check = now_unix();
    match result {
        Some((version, url)) if is_newer(&version, VERSION) => {
            s.state = UPD_AVAILABLE;
            s.version = version;
            s.url = url;
        }
        Some(_) => {
            s.state = UPD_IDLE;
            s.version.clear();
            s.url.clear();
        }
        None => {
            if s.state != UPD_AVAILABLE {
                s.state = UPD_FAILED;
            }
        }
    }
}

fn spawn_update_check() {
    std::thread::spawn(run_one_check);
}

// ---- Start with macOS (a per-user LaunchAgent, the macOS Run-key) ----

fn launch_agent_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|h| {
        PathBuf::from(h)
            .join("Library")
            .join("LaunchAgents")
            .join(LAUNCH_AGENT)
    })
}

fn launch_agent_on() -> bool {
    launch_agent_path().is_some_and(|p| p.is_file())
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// What launchd should run: the .app through `open` when inside one
/// (Clickity.app/Contents/MacOS/clickity-bin), else the binary itself with
/// the remembered pack.
fn launch_agent_args(keyboard_pack: Option<&Path>) -> Vec<String> {
    let exe = std::env::current_exe().unwrap_or_default();
    let mut bundle: Option<PathBuf> = None;
    let mut cur: Option<&Path> = Some(&exe);
    while let Some(p) = cur {
        if p.extension().is_some_and(|e| e == "app") {
            bundle = Some(p.to_path_buf());
            break;
        }
        cur = p.parent();
    }
    if let Some(app) = bundle {
        return vec![
            "/usr/bin/open".into(),
            "-a".into(),
            app.display().to_string(),
        ];
    }
    let mut args = vec![exe.display().to_string()];
    if let Some(p) = keyboard_pack {
        args.push(p.display().to_string());
    }
    args
}

fn set_launch_agent(on: bool, keyboard_pack: Option<&Path>) {
    let Some(plist) = launch_agent_path() else {
        return;
    };
    if on {
        let args: String = launch_agent_args(keyboard_pack)
            .iter()
            .map(|a| format!("\t\t<string>{}</string>", xml_escape(a)))
            .collect::<Vec<_>>()
            .join("\n");
        let body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n\t<key>Label</key><string>tech.clickity.keyboard-sounds</string>\n\t<key>ProgramArguments</key>\n\t<array>\n{args}\n\t</array>\n\t<key>RunAtLoad</key><true/>\n</dict>\n</plist>\n"
        );
        if let Some(dir) = plist.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if std::fs::write(&plist, body).is_err() {
            return;
        }
        let _ = std::process::Command::new("/bin/launchctl")
            .arg("load")
            .arg("-w")
            .arg(&plist)
            .status();
    } else {
        let _ = std::process::Command::new("/bin/launchctl")
            .arg("unload")
            .arg("-w")
            .arg(&plist)
            .status();
        let _ = std::fs::remove_file(&plist);
    }
}

// ---- The AppKit target: menu actions, window controls, shared state ----

struct Ivars {
    tx: Sender<Msg>,
    keyboard: RefCell<Option<(PathBuf, String)>>,
    keyboard_error: RefCell<Option<String>>,
    mouse: RefCell<Option<(PathBuf, String)>>,
    window: RefCell<Option<Retained<NSWindow>>>,
    page_general: RefCell<Option<Retained<NSView>>>,
    page_about: RefCell<Option<Retained<NSView>>>,
    nav: RefCell<Vec<Retained<NSButton>>>,
    keyboard_name: RefCell<Option<Retained<NSTextField>>>,
    keyboard_path: RefCell<Option<Retained<NSTextField>>>,
    mouse_name: RefCell<Option<Retained<NSTextField>>>,
    mouse_path: RefCell<Option<Retained<NSTextField>>>,
    update_text: RefCell<Option<Retained<NSTextField>>>,
    update_button: RefCell<Option<Retained<NSButton>>>,
    volume_value: RefCell<Option<Retained<NSTextField>>>,
    slider: RefCell<Option<Retained<NSSlider>>>,
    mute_box: RefCell<Option<Retained<NSSwitch>>>,
    hotkey_button: RefCell<Option<Retained<NSButton>>>,
    fullscreen_box: RefCell<Option<Retained<NSSwitch>>>,
    startup_box: RefCell<Option<Retained<NSSwitch>>>,
    auto_box: RefCell<Option<Retained<NSSwitch>>>,
    permission_text: RefCell<Option<Retained<NSTextField>>>,
}

type PackSlot = Option<(PathBuf, String)>;

fn pack_hint(slot: &PackSlot, error: &Option<String>, none: &str) -> String {
    if let Some(e) = error {
        return e.clone();
    }
    match slot {
        Some((_, name)) => name.clone(),
        None => none.into(),
    }
}

fn set_text(field: &RefCell<Option<Retained<NSTextField>>>, text: &str) {
    if let Some(f) = field.borrow().as_ref() {
        f.setStringValue(&NSString::from_str(text));
    }
}

fn set_switch(field: &RefCell<Option<Retained<NSSwitch>>>, on: bool) {
    if let Some(control) = field.borrow().as_ref() {
        control.setState(if on {
            NSControlStateValueOn
        } else {
            NSControlStateValueOff
        });
    }
}

fn switch_on(field: &RefCell<Option<Retained<NSSwitch>>>) -> bool {
    field
        .borrow()
        .as_ref()
        .is_some_and(|control| control.state() == NSControlStateValueOn)
}

define_class!(
    #[unsafe(super(NSObject))]
    #[thread_kind = objc2::MainThreadOnly]
    #[ivars = Ivars]
    struct Target;

    impl Target {
        #[unsafe(method(openClickity:))]
        fn open_clickity(&self, _sender: Option<&AnyObject>) {
            self.show_window();
        }

        #[unsafe(method(chooseKeyboard:))]
        fn choose_keyboard(&self, _sender: Option<&AnyObject>) {
            self.choose(false);
        }

        #[unsafe(method(chooseMouse:))]
        fn choose_mouse(&self, _sender: Option<&AnyObject>) {
            self.choose(true);
        }

        #[unsafe(method(toggleMute:))]
        fn toggle_mute(&self, _sender: Option<&AnyObject>) {
            MUTED.fetch_xor(true, Ordering::Relaxed);
            set_switch(&self.ivars().mute_box, MUTED.load(Ordering::Relaxed));
        }

        #[unsafe(method(captureHotkey:))]
        fn capture_hotkey(&self, _sender: Option<&AnyObject>) {
            // The event tap captures the next combination and leaves it in
            // CAPTURE_PENDING; the tick applies it. Clicking again cancels.
            let capturing = !crate::hotkey::is_capturing();
            crate::hotkey::set_capturing(capturing);
            if let Some(b) = self.ivars().hotkey_button.borrow().as_ref() {
                b.setTitle(&NSString::from_str(if capturing {
                    "Press keys…"
                } else {
                    &crate::hotkey::current().display()
                }));
            }
        }

        #[unsafe(method(toggleAutoMuteFullscreen:))]
        fn toggle_auto_mute_fullscreen(&self, _sender: Option<&AnyObject>) {
            let on = switch_on(&self.ivars().fullscreen_box);
            AUTO_MUTE_FULLSCREEN.store(on, Ordering::Relaxed);
            persist::remember_mute_in_fullscreen(on);
        }

        #[unsafe(method(toggleStartup:))]
        fn toggle_startup(&self, _sender: Option<&AnyObject>) {
            // Both the window's switch and the menu-bar item send this, but
            // only the switch flips its own state before the call. Flip the
            // LaunchAgent itself, then make the switch show what is on disk.
            let on = !launch_agent_on();
            let kb = self.ivars().keyboard.borrow().as_ref().map(|(p, _)| p.clone());
            set_launch_agent(on, kb.as_deref());
            set_switch(&self.ivars().startup_box, launch_agent_on());
        }

        #[unsafe(method(toggleAutoUpdate:))]
        fn toggle_auto_update(&self, _sender: Option<&AnyObject>) {
            let on = switch_on(&self.ivars().auto_box);
            update_state().lock().unwrap().auto = on;
            if on {
                spawn_update_check();
            }
        }

        #[unsafe(method(volumeChanged:))]
        fn volume_changed(&self, _sender: Option<&AnyObject>) {
            let v = self.ivars().slider.borrow().as_ref().map(|s| s.doubleValue()).unwrap_or(70.0);
            let v = v.round().clamp(0.0, 200.0) as u32;
            crate::audio::set_volume(v);
            set_text(&self.ivars().volume_value, &v.to_string());
        }

        #[unsafe(method(setVolume:))]
        fn set_volume(&self, sender: Option<&AnyObject>) {
            if let Some(sender) = sender {
                let item = unsafe { &*(sender as *const AnyObject as *const NSMenuItem) };
                let v = item.tag().clamp(0, 200) as u32;
                crate::audio::set_volume(v);
                if let Some(s) = self.ivars().slider.borrow().as_ref() {
                    s.setDoubleValue(v as f64);
                }
                set_text(&self.ivars().volume_value, &v.to_string());
            }
        }

        #[unsafe(method(checkUpdate:))]
        fn check_update(&self, _sender: Option<&AnyObject>) {
            let (state, url) = {
                let s = update_state().lock().unwrap();
                (s.state, s.url.clone())
            };
            if state == UPD_AVAILABLE {
                if let Some(u) = NSURL::URLWithString(&NSString::from_str(&url)) {
                    let _ = NSWorkspace::sharedWorkspace().openURL(&u);
                }
                return;
            }
            // The network check runs off the main thread; the tick timer
            // picks its result up, so the window never freezes.
            spawn_update_check();
            self.refresh_status();
        }

        #[unsafe(method(tick:))]
        fn tick(&self, _timer: Option<&AnyObject>) {
            self.refresh_status();
        }

        #[unsafe(method(openStiki:))]
        fn open_stiki(&self, _sender: Option<&AnyObject>) {
            if let Some(u) = NSURL::URLWithString(&NSString::from_str(STIKI)) {
                let _ = NSWorkspace::sharedWorkspace().openURL(&u);
            }
        }

        #[unsafe(method(quitApp:))]
        fn quit_app(&self, _sender: Option<&AnyObject>) {
            // The chosen packs are already on disk; quitting loses nothing.
            std::process::exit(0);
        }

        #[unsafe(method(fixPermission:))]
        fn fix_permission(&self, _sender: Option<&AnyObject>) {
            show_accessibility_alert(self.mtm());
        }

        #[unsafe(method(switchPage:))]
        fn switch_page(&self, sender: Option<&AnyObject>) {
            if let Some(sender) = sender {
                let button = unsafe { &*(sender as *const AnyObject as *const NSButton) };
                self.show_page(button.tag().max(0) as usize);
            }
        }
    }

    unsafe impl NSObjectProtocol for Target {}

    unsafe impl NSMenuDelegate for Target {
        #[unsafe(method(menuNeedsUpdate:))]
        fn menu_needs_update(&self, menu: &NSMenu) {
            fill_menu(self, menu);
        }
    }

    unsafe impl NSApplicationDelegate for Target {
        // Clicking the app icon while we are already running (window closed
        // to the menu bar) sends a reopen event, not a new launch. Without
        // this the window could never come back.
        #[unsafe(method(applicationShouldHandleReopen:hasVisibleWindows:))]
        #[allow(non_snake_case)]
        fn applicationShouldHandleReopen_hasVisibleWindows(
            &self,
            _sender: &NSApplication,
            _has_visible_windows: bool,
        ) -> bool {
            self.show_window();
            true
        }
    }
);

impl Target {
    fn new(mtm: MainThreadMarker, ivars: Ivars) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ivars);
        unsafe { msg_send![super(this), init] }
    }

    fn choose(&self, mouse: bool) {
        let panel = NSOpenPanel::openPanel(self.mtm());
        panel.setCanChooseDirectories(false);
        panel.setCanChooseFiles(true);
        panel.setMessage(Some(&NSString::from_str(
            "Choose a Mechvibes sound pack (.zip). Do not unzip it.",
        )));
        if panel.runModal() != 1 {
            return;
        }
        let Some(url) = panel.URLs().firstObject() else {
            return;
        };
        let Some(path_str) = url.path() else { return };
        let path =
            autoreleasepool(|pool| PathBuf::from(unsafe { path_str.to_str(pool) }.to_string()));
        match pack::load(&path) {
            Ok(p) => {
                let name = p.name.clone();
                let is_mouse = mouse || (p.defines_mouse() && !p.defines_keyboard());
                if is_mouse {
                    let _ = self.ivars().tx.send(Msg::LoadMouse(std::sync::Arc::new(p)));
                    *self.ivars().mouse.borrow_mut() = Some((path.clone(), name));
                    persist::remember_mouse(&path);
                } else {
                    let _ = self.ivars().tx.send(Msg::LoadKb(std::sync::Arc::new(p)));
                    *self.ivars().keyboard.borrow_mut() = Some((path.clone(), name));
                    *self.ivars().keyboard_error.borrow_mut() = None;
                    persist::remember_keyboard(&path);
                }
                self.refresh_labels();
            }
            Err(e) => {
                let alert = NSAlert::new(self.mtm());
                alert.setMessageText(&NSString::from_str(
                    "Clickity could not load that sound pack",
                ));
                alert.setInformativeText(&NSString::from_str(&format!(
                    "Could not load {}\n\n{e}",
                    path.display()
                )));
                let _ = alert.runModal();
            }
        }
    }

    fn refresh_labels(&self) {
        let iv = self.ivars();
        let kb_hint = pack_hint(
            &iv.keyboard.borrow(),
            &iv.keyboard_error.borrow(),
            "No keyboard pack loaded.",
        );
        set_text(&iv.keyboard_name, &kb_hint);
        set_text(
            &iv.keyboard_path,
            &iv.keyboard
                .borrow()
                .as_ref()
                .map(|(p, _)| p.display().to_string())
                .unwrap_or_default(),
        );
        let none = "No mouse pack loaded.".to_string();
        set_text(
            &iv.mouse_name,
            &iv.mouse
                .borrow()
                .as_ref()
                .map(|(_, n)| n.clone())
                .unwrap_or(none),
        );
        set_text(
            &iv.mouse_path,
            &iv.mouse
                .borrow()
                .as_ref()
                .map(|(p, _)| p.display().to_string())
                .unwrap_or_default(),
        );
        set_switch(&iv.mute_box, MUTED.load(Ordering::Relaxed));
        set_switch(
            &iv.fullscreen_box,
            AUTO_MUTE_FULLSCREEN.load(Ordering::Relaxed),
        );
        set_switch(&iv.startup_box, launch_agent_on());
        set_switch(&iv.auto_box, update_state().lock().unwrap().auto);
        let v = VOLUME.load(Ordering::Relaxed);
        if let Some(s) = iv.slider.borrow().as_ref() {
            s.setDoubleValue(v as f64);
        }
        set_text(&iv.volume_value, &v.to_string());
        self.refresh_status();
    }

    /// The parts that change on their own: update check and permission.
    fn refresh_status(&self) {
        let iv = self.ivars();
        // A capture finished on the tap thread; the mute switch follows
        // hotkey toggles from there too.
        let pending = crate::macos::CAPTURE_PENDING.swap(0, Ordering::Relaxed);
        if pending == 1 {
            crate::hotkey::set_capturing(false);
        } else if pending > 1 {
            crate::hotkey::set_capturing(false);
            crate::hotkey::set(crate::hotkey::Hotkey::unpack((pending - 2) as u32));
        }
        set_switch(&iv.mute_box, MUTED.load(Ordering::Relaxed));
        if let Some(b) = iv.hotkey_button.borrow().as_ref() {
            b.setTitle(&NSString::from_str(if crate::hotkey::is_capturing() {
                "Press keys…"
            } else {
                &crate::hotkey::current().display()
            }));
        }
        set_text(&iv.update_text, &update_hint());
        {
            let state = update_state().lock().unwrap().state;
            let title = match state {
                UPD_AVAILABLE => "Download",
                UPD_CHECKING => "Checking…",
                _ => "Check again",
            };
            if let Some(b) = iv.update_button.borrow().as_ref() {
                b.setTitle(&NSString::from_str(title));
            }
        }
        set_text(&iv.permission_text, permission_hint());
        if let Some(f) = iv.permission_text.borrow().as_ref() {
            f.setTextColor(Some(&permission_tint()));
        }
    }

    /// Switches between the general and about pages and tints the nav.
    fn show_page(&self, index: usize) {
        let iv = self.ivars();
        if let Some(page) = iv.page_general.borrow().as_ref() {
            page.setHidden(index != 0);
        }
        if let Some(page) = iv.page_about.borrow().as_ref() {
            page.setHidden(index != 1);
        }
        for (i, button) in iv.nav.borrow().iter().enumerate() {
            let tint = if i == index { ink() } else { placeholder() };
            button.setContentTintColor(Some(&tint));
        }
    }

    fn show_window(&self) {
        let mtm = self.mtm();
        if let Some(w) = self.ivars().window.borrow().as_ref() {
            w.makeKeyAndOrderFront(None);
            NSApplication::sharedApplication(mtm).activate();
            return;
        }
        let window = build_window(self, mtm);
        *self.ivars().window.borrow_mut() = Some(window.clone());
        self.refresh_labels();
        window.center();
        window.makeKeyAndOrderFront(None);
        NSApplication::sharedApplication(mtm).activate();
    }
}

fn menu_item(
    mtm: MainThreadMarker,
    target: &Target,
    title: &str,
    action: Sel,
) -> Retained<NSMenuItem> {
    let item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str(title),
            Some(action),
            &NSString::from_str(""),
        )
    };
    unsafe { item.setTarget(Some(target)) };
    item
}

fn set_item_checked(item: &NSMenuItem, on: bool) {
    item.setState(if on {
        NSControlStateValueOn
    } else {
        NSControlStateValueOff
    });
}

/// Rebuilt every time the menu-bar menu opens, so it shows current state —
/// the same items as the Windows tray menu.
fn fill_menu(target: &Target, menu: &NSMenu) {
    let mtm = target.mtm();
    menu.removeAllItems();
    menu.addItem(&menu_item(
        mtm,
        target,
        "Open Clickity",
        sel!(openClickity:),
    ));
    menu.addItem(&menu_item(
        mtm,
        target,
        "Open keyboard pack (.zip)...",
        sel!(chooseKeyboard:),
    ));
    menu.addItem(&menu_item(
        mtm,
        target,
        "Open mouse pack (.zip)...",
        sel!(chooseMouse:),
    ));
    let mute = menu_item(mtm, target, "Mute", sel!(toggleMute:));
    set_item_checked(&mute, MUTED.load(Ordering::Relaxed));
    menu.addItem(&mute);

    let volumes = NSMenu::new(mtm);
    volumes.setAutoenablesItems(false);
    let current = VOLUME.load(Ordering::Relaxed);
    for v in VOLUMES {
        let item = menu_item(mtm, target, &format!("{v}%"), sel!(setVolume:));
        item.setTag(v as isize);
        set_item_checked(&item, current == v);
        volumes.addItem(&item);
    }
    let volume_item = NSMenuItem::new(mtm);
    volume_item.setTitle(&NSString::from_str("Volume"));
    volume_item.setSubmenu(Some(&volumes));
    menu.addItem(&volume_item);

    let startup = menu_item(mtm, target, "Start with macOS", sel!(toggleStartup:));
    set_item_checked(&startup, launch_agent_on());
    menu.addItem(&startup);
    let access_title = if accessibility_trusted() {
        "Accessibility: allowed"
    } else {
        "Allow Accessibility…"
    };
    menu.addItem(&menu_item(mtm, target, access_title, sel!(fixPermission:)));
    menu.addItem(&NSMenuItem::separatorItem(mtm));
    menu.addItem(&menu_item(mtm, target, "Quit Clickity", sel!(quitApp:)));
}

fn font(size: f64, weight: NSFontWeight) -> Retained<NSFont> {
    NSFont::systemFontOfSize_weight(s(size), weight)
}

fn weight_regular() -> NSFontWeight {
    unsafe { NSFontWeightRegular }
}

fn weight_medium() -> NSFontWeight {
    unsafe { NSFontWeightMedium }
}

fn weight_black() -> NSFontWeight {
    unsafe { NSFontWeightBlack }
}

fn color(r: u8, g: u8, b: u8) -> Retained<NSColor> {
    NSColor::colorWithSRGBRed_green_blue_alpha(
        r as f64 / 255.0,
        g as f64 / 255.0,
        b as f64 / 255.0,
        1.0,
    )
}

fn paper() -> Retained<NSColor> {
    color(0x15, 0x15, 0x14)
}
fn ink() -> Retained<NSColor> {
    color(0xEF, 0xEE, 0xEA)
}
fn subtext() -> Retained<NSColor> {
    color(0xA3, 0xA2, 0x9D)
}
fn placeholder() -> Retained<NSColor> {
    color(0x5F, 0x5E, 0x5A)
}
fn hairline() -> Retained<NSColor> {
    color(0x28, 0x28, 0x26)
}
fn warning() -> Retained<NSColor> {
    color(0xE5, 0x48, 0x4D)
}

fn label(
    parent: &NSView,
    text: &str,
    a: [f64; 4],
    size: f64,
    weight: NSFontWeight,
    tint: &NSColor,
    mtm: MainThreadMarker,
) -> Retained<NSTextField> {
    let field = NSTextField::labelWithString(&NSString::from_str(text), mtm);
    field.setFrame(area(a));
    field.setFont(Some(&font(size, weight)));
    field.setTextColor(Some(tint));
    parent.addSubview(&field);
    field
}

fn button(
    parent: &NSView,
    target: &Target,
    title: &str,
    action: Sel,
    a: [f64; 4],
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(title),
            Some(target),
            Some(action),
            mtm,
        )
    };
    button.setFrame(area(a));
    parent.addSubview(&button);
    button
}

fn toggle_switch(
    parent: &NSView,
    target: &Target,
    action: Sel,
    a: [f64; 4],
    mtm: MainThreadMarker,
) -> Retained<NSSwitch> {
    let control = NSSwitch::initWithFrame(mtm.alloc(), area(a));
    unsafe {
        control.setTarget(Some(target));
        control.setAction(Some(action));
    }
    parent.addSubview(&control);
    control
}

/// A one-pixel rule, horizontal or vertical depending on its frame.
fn line(parent: &NSView, a: [f64; 4], mtm: MainThreadMarker) {
    let rule = NSBox::initWithFrame(mtm.alloc(), area(a));
    rule.setBoxType(NSBoxType::Custom);
    rule.setTitlePosition(NSTitlePosition::NoTitle);
    rule.setBorderWidth(0.0);
    rule.setCornerRadius(0.0);
    rule.setTransparent(false);
    rule.setFillColor(&hairline());
    parent.addSubview(&rule);
}

/// One settings row: optional section label, divider, title, hint, path and
/// a control placed on the right at the row's vertical middle.
#[allow(clippy::too_many_arguments)]
fn place_row<F>(
    parent: &NSView,
    mtm: MainThreadMarker,
    y: &mut f64,
    section: Option<&str>,
    divider: bool,
    height: f64,
    title: &str,
    hint: &str,
    subhint: &str,
    text_right: f64,
    control: F,
) where
    F: FnOnce(&NSView, f64),
{
    if let Some(section) = section {
        if *y > HEADER + 12.0 {
            *y += 32.0;
        }
        label(
            parent,
            section,
            [MAIN, *y + 4.0, CONTENT - 8.0, *y + 34.0],
            12.0,
            weight_regular(),
            &placeholder(),
            mtm,
        );
    }
    let top = *y;
    *y += height;
    let bottom = *y;
    let mid = (top + bottom) / 2.0;
    if divider {
        line(parent, [CONTENT, top, RIGHT, top + 1.0], mtm);
    }
    let label_top = if !subhint.is_empty() {
        top + 12.0
    } else if hint.is_empty() {
        mid - 10.0
    } else {
        mid - 22.0
    };
    label(
        parent,
        title,
        [CONTENT, label_top, text_right, label_top + 20.0],
        15.0,
        weight_medium(),
        &ink(),
        mtm,
    );
    if !hint.is_empty() {
        label(
            parent,
            hint,
            [CONTENT, label_top + 20.0, text_right, label_top + 38.0],
            13.0,
            weight_regular(),
            &subtext(),
            mtm,
        );
    }
    if !subhint.is_empty() {
        label(
            parent,
            subhint,
            [CONTENT, bottom - 24.0, RIGHT, bottom - 4.0],
            13.0,
            weight_regular(),
            &subtext(),
            mtm,
        );
    }
    control(parent, mid);
}

fn permission_hint() -> &'static str {
    if accessibility_trusted() {
        if TAP_FAILED.load(Ordering::Relaxed) {
            "Allowed, but macOS isn't delivering key events. Quit and reopen Clickity."
        } else {
            "Granted. Clickity can hear your keys."
        }
    } else if is_translocated() {
        "Move Clickity to Applications - a temporary folder can't keep a permission."
    } else {
        "Needed for key sounds. Press Fix, then allow Clickity in System Settings."
    }
}

fn permission_tint() -> Retained<NSColor> {
    if accessibility_trusted() {
        subtext()
    } else {
        warning()
    }
}

fn nav_button(
    parent: &NSView,
    target: &Target,
    name: &str,
    index: usize,
    mtm: MainThreadMarker,
) -> Retained<NSButton> {
    let title = format!("–  {name}");
    let button = unsafe {
        NSButton::buttonWithTitle_target_action(
            &NSString::from_str(&title),
            Some(target),
            Some(sel!(switchPage:)),
            mtm,
        )
    };
    let top = NAV_TOP + index as f64 * 36.0;
    button.setFrame(frame(16.0, top, SIDEBAR - 24.0, 32.0));
    button.setBordered(false);
    button.setFont(Some(&font(15.0, weight_medium())));
    button.setAlignment(NSTextAlignment::Left);
    button.setTag(index as isize);
    let tint = if index == 0 { ink() } else { placeholder() };
    button.setContentTintColor(Some(&tint));
    parent.addSubview(&button);
    button
}

/// The .app containing this binary, when running from one.
fn app_bundle() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut current: Option<&Path> = Some(&exe);
    while let Some(path) = current {
        if path.extension().is_some_and(|e| e == "app") {
            return Some(path.to_path_buf());
        }
        current = path.parent();
    }
    None
}

fn build_general_page(target: &Target, parent: &NSView, mtm: MainThreadMarker) {
    let iv = target.ivars();
    let mut y = HEADER + 12.0;

    let kb_hint = pack_hint(
        &iv.keyboard.borrow(),
        &iv.keyboard_error.borrow(),
        "No keyboard pack loaded.",
    );
    let kb_path = iv
        .keyboard
        .borrow()
        .as_ref()
        .map(|(p, _)| p.display().to_string())
        .unwrap_or_default();
    let mp_hint = iv
        .mouse
        .borrow()
        .as_ref()
        .map(|(_, n)| n.clone())
        .unwrap_or_else(|| "No mouse pack loaded.".into());
    let mp_path = iv
        .mouse
        .borrow()
        .as_ref()
        .map(|(p, _)| p.display().to_string())
        .unwrap_or_default();
    let update_hint_text = update_hint();
    let update_title = {
        let state = update_state().lock().unwrap().state;
        match state {
            UPD_AVAILABLE => "Download",
            UPD_CHECKING => "Checking…",
            _ => "Check again",
        }
    };

    place_row(
        parent,
        mtm,
        &mut y,
        Some("sound"),
        false,
        96.0,
        "Keyboard pack",
        &kb_hint,
        &kb_path,
        RIGHT - 124.0,
        |p, mid| {
            button(
                p,
                target,
                "Choose ZIP",
                sel!(chooseKeyboard:),
                [RIGHT - 112.0, mid - 14.0, RIGHT, mid + 14.0],
                mtm,
            );
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        None,
        true,
        96.0,
        "Mouse pack",
        &mp_hint,
        &mp_path,
        RIGHT - 124.0,
        |p, mid| {
            button(
                p,
                target,
                "Choose ZIP",
                sel!(chooseMouse:),
                [RIGHT - 112.0, mid - 14.0, RIGHT, mid + 14.0],
                mtm,
            );
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        None,
        true,
        72.0,
        "Volume",
        "How loud key presses play.",
        "",
        RIGHT - 260.0,
        |p, mid| {
            let slider = NSSlider::initWithFrame(
                mtm.alloc(),
                area([RIGHT - 240.0, mid - 12.0, RIGHT - 52.0, mid + 12.0]),
            );
            slider.setMinValue(0.0);
            slider.setMaxValue(200.0);
            slider.setContinuous(true);
            unsafe {
                slider.setTarget(Some(target));
                slider.setAction(Some(sel!(volumeChanged:)));
            }
            p.addSubview(&slider);
            *iv.slider.borrow_mut() = Some(slider);
            *iv.volume_value.borrow_mut() = Some(label(
                p,
                &VOLUME.load(Ordering::Relaxed).to_string(),
                [RIGHT - 44.0, mid - 10.0, RIGHT, mid + 10.0],
                13.0,
                weight_regular(),
                &subtext(),
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        Some("playback"),
        false,
        72.0,
        "Mute",
        "Silence key sounds without unloading the pack.",
        "",
        RIGHT - 60.0,
        |p, mid| {
            *iv.mute_box.borrow_mut() = Some(toggle_switch(
                p,
                target,
                sel!(toggleMute:),
                [RIGHT - 44.0, mid - 11.0, RIGHT, mid + 11.0],
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        None,
        true,
        72.0,
        "Mute hotkey",
        "Toggle mute from anywhere. Click, then press a new combination.",
        "",
        RIGHT - 180.0,
        |p, mid| {
            *iv.hotkey_button.borrow_mut() = Some(button(
                p,
                target,
                &crate::hotkey::current().display(),
                sel!(captureHotkey:),
                [RIGHT - 168.0, mid - 14.0, RIGHT, mid + 14.0],
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        None,
        true,
        72.0,
        "Mute in fullscreen",
        "Stay silent while a fullscreen app is in front.",
        "",
        RIGHT - 60.0,
        |p, mid| {
            *iv.fullscreen_box.borrow_mut() = Some(toggle_switch(
                p,
                target,
                sel!(toggleAutoMuteFullscreen:),
                [RIGHT - 44.0, mid - 11.0, RIGHT, mid + 11.0],
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        Some("startup"),
        false,
        72.0,
        "Start with macOS",
        "Open Clickity when you sign in.",
        "",
        RIGHT - 60.0,
        |p, mid| {
            *iv.startup_box.borrow_mut() = Some(toggle_switch(
                p,
                target,
                sel!(toggleStartup:),
                [RIGHT - 44.0, mid - 11.0, RIGHT, mid + 11.0],
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        Some("updates"),
        false,
        72.0,
        "Check automatically",
        "Daily, except on metered connections.",
        "",
        RIGHT - 60.0,
        |p, mid| {
            *iv.auto_box.borrow_mut() = Some(toggle_switch(
                p,
                target,
                sel!(toggleAutoUpdate:),
                [RIGHT - 44.0, mid - 11.0, RIGHT, mid + 11.0],
                mtm,
            ));
        },
    );
    place_row(
        parent,
        mtm,
        &mut y,
        None,
        true,
        72.0,
        "Update status",
        &update_hint_text,
        "",
        RIGHT - 124.0,
        |p, mid| {
            *iv.update_button.borrow_mut() = Some(button(
                p,
                target,
                update_title,
                sel!(checkUpdate:),
                [RIGHT - 112.0, mid - 14.0, RIGHT, mid + 14.0],
                mtm,
            ));
        },
    );
}

fn build_about_page(target: &Target, parent: &NSView, mtm: MainThreadMarker) {
    let iv = target.ivars();
    let mut y = HEADER + 12.0;

    place_row(
        parent,
        mtm,
        &mut y,
        Some("app"),
        false,
        72.0,
        "Clickity",
        "Mechanical Keyboard sounds from any sound packs.",
        "",
        RIGHT - 124.0,
        |p, mid| {
            let version = label(
                p,
                VERSION,
                [RIGHT - 120.0, mid - 10.0, RIGHT, mid + 10.0],
                13.0,
                weight_regular(),
                &subtext(),
                mtm,
            );
            version.setAlignment(NSTextAlignment::Right);
        },
    );

    let top = y;
    let height = 72.0;
    y += height;
    let mid = top + height / 2.0;
    line(parent, [CONTENT, top, RIGHT, top + 1.0], mtm);
    label(
        parent,
        "Accessibility",
        [CONTENT, mid - 22.0, RIGHT - 90.0, mid - 2.0],
        15.0,
        weight_medium(),
        &ink(),
        mtm,
    );
    *iv.permission_text.borrow_mut() = Some(label(
        parent,
        permission_hint(),
        [CONTENT, mid + 2.0, RIGHT - 90.0, mid + 20.0],
        13.0,
        weight_regular(),
        &permission_tint(),
        mtm,
    ));
    button(
        parent,
        target,
        "Fix",
        sel!(fixPermission:),
        [RIGHT - 56.0, mid - 14.0, RIGHT, mid + 14.0],
        mtm,
    );

    place_row(
        parent,
        mtm,
        &mut y,
        Some("maker"),
        false,
        72.0,
        "STIKI",
        "Sticky notes that stay at the edge of your screen.",
        "",
        RIGHT - 124.0,
        |p, mid| {
            button(
                p,
                target,
                "Open",
                sel!(openStiki:),
                [RIGHT - 112.0, mid - 14.0, RIGHT, mid + 14.0],
                mtm,
            );
        },
    );
}

/// The Clickity window, laid out like the Windows settings window: a
/// sidebar with the wordmark, navigation and version, and a page with a
/// huge heading and sectioned rows of native AppKit controls.
fn build_window(target: &Target, mtm: MainThreadMarker) -> Retained<NSWindow> {
    let iv = target.ivars();
    let (avail_w, avail_h) = match NSScreen::mainScreen(mtm) {
        Some(screen) => {
            let visible = screen.visibleFrame();
            (visible.size.width, visible.size.height)
        }
        None => (1440.0, 860.0),
    };
    let fit = ((avail_h - 32.0) / WIN_H).min((avail_w - 32.0) / WIN_W);
    set_scale(fit.clamp(0.62, 1.0));

    let window = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            mtm.alloc(),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(s(WIN_W), s(WIN_H))),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    window.setTitle(&NSString::from_str("Clickity"));
    window.setBackgroundColor(Some(&paper()));
    if let Some(appearance) = NSAppearance::appearanceNamed(unsafe { NSAppearanceNameDarkAqua }) {
        window.setAppearance(Some(&appearance));
    }
    // The title bar carries the Clickity icon, like the Windows caption.
    if let Some(bundle) = app_bundle() {
        let path = NSString::from_str(&bundle.display().to_string());
        window.setRepresentedURL(Some(&NSURL::fileURLWithPath_isDirectory(&path, true)));
    }
    let content = window.contentView().expect("window has a content view");
    let view: &NSView = &content;

    let general = NSView::initWithFrame(mtm.alloc(), frame(0.0, 0.0, WIN_W, WIN_H));
    view.addSubview(&general);
    let about = NSView::initWithFrame(mtm.alloc(), frame(0.0, 0.0, WIN_W, WIN_H));
    about.setHidden(true);
    view.addSubview(&about);
    *iv.page_general.borrow_mut() = Some(general.clone());
    *iv.page_about.borrow_mut() = Some(about.clone());

    label(
        &general,
        "general.",
        [MAIN, 30.0, RIGHT, 118.0],
        58.0,
        weight_black(),
        &ink(),
        mtm,
    );
    build_general_page(target, &general, mtm);
    label(
        &about,
        "about.",
        [MAIN, 30.0, RIGHT, 118.0],
        58.0,
        weight_black(),
        &ink(),
        mtm,
    );
    build_about_page(target, &about, mtm);

    // Sidebar, added last so its navigation sits above the pages.
    label(
        view,
        "clickity.",
        [24.0, 26.0, SIDEBAR - 16.0, 60.0],
        24.0,
        weight_black(),
        &ink(),
        mtm,
    );
    line(view, [SIDEBAR, 0.0, SIDEBAR + 1.0, WIN_H], mtm);
    let mut nav = Vec::new();
    for (i, name) in ["general", "about"].iter().enumerate() {
        nav.push(nav_button(view, target, name, i, mtm));
    }
    *iv.nav.borrow_mut() = nav;
    label(
        view,
        VERSION,
        [24.0, WIN_H - 52.0, SIDEBAR - 32.0, 34.0],
        13.0,
        weight_regular(),
        &placeholder(),
        mtm,
    );

    window
}

#[link(name = "ApplicationServices", kind = "framework")]
extern "C" {
    fn AXIsProcessTrusted() -> bool;
    fn AXIsProcessTrustedWithOptions(options: *const std::ffi::c_void) -> bool;
}

/// Without Accessibility trust the event tap gets nothing and every pack
/// stays silent — in a bundled app that failure is invisible, so say so.
fn accessibility_trusted() -> bool {
    unsafe { AXIsProcessTrusted() }
}

/// The system prompt path: shows the standard "Clickity would like to
/// control this computer" dialog and (re)registers this binary's identity
/// in the Accessibility list. Toggling an existing entry in System
/// Settings does not re-stamp an ad-hoc-signed binary after an update, so
/// a grant can look enabled while the trust check still fails; this is
/// the only API that refreshes it. True once the user allows.
fn accessibility_trusted_with_prompt() -> bool {
    let key = NSString::from_str("AXTrustedCheckOptionPrompt");
    let options = unsafe {
        NSDictionary::<NSString, NSNumber>::dictionaryWithObject_forKey(
            &NSNumber::new_bool(true),
            ProtocolObject::from_ref(&*key),
        )
    };
    unsafe {
        AXIsProcessTrustedWithOptions(
            options.as_ref() as *const NSDictionary<NSString, NSNumber> as *const std::ffi::c_void
        )
    }
}

const BUNDLE_ID: &str = "tech.clickity.keyboard-sounds";

/// macOS runs a quarantined app opened straight from the DMG or Downloads in
/// a random read-only "AppTranslocation" folder. Privacy grants are tied to
/// that path, so they never stick and the app asks again every launch.
fn is_translocated() -> bool {
    std::env::current_exe().is_ok_and(|p| p.to_string_lossy().contains("/AppTranslocation/"))
}

/// The Accessibility entry is tied to the code signature. Ad-hoc signed
/// builds get a fresh signature on every release, so after an update the old
/// entry stays toggled on while the new build counts as untrusted. Removing
/// the stale entry lets the prompt below register this build cleanly.
fn reset_accessibility_entry() {
    let _ = std::process::Command::new("/usr/bin/tccutil")
        .args(["reset", "Accessibility", BUNDLE_ID])
        .status();
}

fn open_accessibility_settings() {
    if let Some(url) = NSURL::URLWithString(&NSString::from_str(
        "x-apple.systempreferences:com.apple.preference.security?Privacy_Accessibility",
    )) {
        let _ = NSWorkspace::sharedWorkspace().openURL(&url);
    }
}

fn show_accessibility_alert(mtm: MainThreadMarker) {
    let alert = NSAlert::new(mtm);
    if accessibility_trusted() {
        alert.setMessageText(&NSString::from_str("Accessibility is already allowed"));
        alert.setInformativeText(&NSString::from_str(
            "Clickity can hear your keys. If key sounds still don't play, quit Clickity and open it again. If that doesn't help, Repair permission re-registers this build with macOS.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        alert.addButtonWithTitle(&NSString::from_str("Repair permission"));
        // NSAlertSecondButtonReturn
        if alert.runModal() == 1001 {
            reset_accessibility_entry();
            let _ = accessibility_trusted_with_prompt();
        }
        return;
    }
    if is_translocated() {
        alert.setMessageText(&NSString::from_str("Move Clickity to Applications first"));
        alert.setInformativeText(&NSString::from_str(
            "macOS is running Clickity from a temporary read-only folder, so an Accessibility grant can never stick. Drag Clickity.app into Applications, open it from there, then allow it in System Settings > Privacy & Security > Accessibility.",
        ));
        alert.addButtonWithTitle(&NSString::from_str("OK"));
        let _ = alert.runModal();
        return;
    }
    alert.setMessageText(&NSString::from_str("Allow Clickity to hear your keys"));
    alert.setInformativeText(&NSString::from_str(
        "Keyboard sounds need Accessibility permission. If Clickity is already listed and switched on but the sounds stay silent, its entry is stale after an update: Repair permission removes it and registers this build again.",
    ));
    alert.addButtonWithTitle(&NSString::from_str("Open Accessibility Settings"));
    alert.addButtonWithTitle(&NSString::from_str("Repair permission"));
    alert.addButtonWithTitle(&NSString::from_str("Later"));
    match alert.runModal() {
        // NSAlertFirstButtonReturn, NSAlertSecondButtonReturn
        1000 => open_accessibility_settings(),
        1001 => {
            reset_accessibility_entry();
            let _ = accessibility_trusted_with_prompt();
        }
        _ => {}
    }
}

/// Sets up the menu-bar item and window, then runs the AppKit event loop.
/// Must be called on the main thread; never returns.
pub fn run_ui(
    tx: Sender<Msg>,
    keyboard: PackSlot,
    keyboard_error: Option<String>,
    mouse: PackSlot,
) -> ! {
    let mtm = MainThreadMarker::new().expect("the macOS UI must run on the main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    let target = Target::new(
        mtm,
        Ivars {
            tx,
            keyboard: RefCell::new(keyboard),
            keyboard_error: RefCell::new(keyboard_error),
            mouse: RefCell::new(mouse),
            window: RefCell::new(None),
            keyboard_name: RefCell::new(None),
            keyboard_path: RefCell::new(None),
            mouse_name: RefCell::new(None),
            mouse_path: RefCell::new(None),
            update_text: RefCell::new(None),
            update_button: RefCell::new(None),
            volume_value: RefCell::new(None),
            slider: RefCell::new(None),
            mute_box: RefCell::new(None),
            hotkey_button: RefCell::new(None),
            fullscreen_box: RefCell::new(None),
            startup_box: RefCell::new(None),
            auto_box: RefCell::new(None),
            page_general: RefCell::new(None),
            page_about: RefCell::new(None),
            nav: RefCell::new(Vec::new()),
            permission_text: RefCell::new(None),
        },
    );

    app.setDelegate(Some(ProtocolObject::from_ref(&*target)));

    // Main menu: without it the key equivalents (Cmd+Q, Cmd+W) go nowhere.
    let main_menu = NSMenu::new(mtm);
    let app_menu_item = NSMenuItem::new(mtm);
    let app_menu = NSMenu::new(mtm);
    app_menu.setAutoenablesItems(false);
    let quit_item = menu_item(mtm, &target, "Quit Clickity", sel!(quitApp:));
    quit_item.setKeyEquivalent(&NSString::from_str("q"));
    app_menu.addItem(&quit_item);
    app_menu_item.setSubmenu(Some(&app_menu));
    main_menu.addItem(&app_menu_item);
    let window_menu_item = NSMenuItem::new(mtm);
    window_menu_item.setTitle(&NSString::from_str("Window"));
    let window_menu = NSMenu::new(mtm);
    window_menu.setAutoenablesItems(false);
    let close_item = unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(
            mtm.alloc(),
            &NSString::from_str("Close Window"),
            Some(sel!(performClose:)),
            &NSString::from_str("w"),
        )
    };
    window_menu.addItem(&close_item);
    window_menu_item.setSubmenu(Some(&window_menu));
    main_menu.addItem(&window_menu_item);
    app.setMainMenu(Some(&main_menu));

    let menu = NSMenu::new(mtm);
    menu.setAutoenablesItems(false);
    menu.setDelegate(Some(ProtocolObject::from_ref(&*target)));
    fill_menu(&target, &menu);

    let item = NSStatusBar::systemStatusBar().statusItemWithLength(NSVariableStatusItemLength);
    if let Some(button) = item.button(mtm) {
        // A template symbol follows the menu bar's light/dark appearance.
        match NSImage::imageWithSystemSymbolName_accessibilityDescription(
            &NSString::from_str("keyboard"),
            Some(&NSString::from_str("Clickity")),
        ) {
            Some(icon) => {
                icon.setTemplate(true);
                button.setImage(Some(&icon));
            }
            None => button.setTitle(&NSString::from_str("Clickity")),
        }
        button.setToolTip(Some(&NSString::from_str("Clickity")));
    }
    item.setMenu(Some(&menu));

    target.show_window();
    if update_state().lock().unwrap().auto {
        spawn_update_check();
    }
    // Keep the update and permission labels live (the update check runs on a
    // worker thread and the tap may start working after a grant).
    let timer = unsafe {
        NSTimer::scheduledTimerWithTimeInterval_target_selector_userInfo_repeats(
            1.0,
            &target,
            sel!(tick:),
            None,
            true,
        )
    };
    // A grant from an older build never matches this one: ad-hoc signatures
    // change with every release, so the Accessibility toggle can look on
    // while this process is untrusted. Clear the stale entry, then let
    // macOS's own prompt register this build. A translocated app can never
    // keep a grant, so explain that instead of prompting in a loop.
    if !accessibility_trusted() {
        if is_translocated() {
            show_accessibility_alert(mtm);
        } else {
            reset_accessibility_entry();
            let _ = accessibility_trusted_with_prompt();
        }
    }

    // Kept alive for as long as the app runs: dropping the status item or
    // its menu/target would take the menu-bar icon with it.
    let _keep = (&target, &menu, &item, &main_menu, &timer);
    app.run();
    std::process::exit(0)
}
