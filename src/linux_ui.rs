//! Linux UI: a GTK4 settings window with the same rows as the Windows and
//! macOS windows, plus a StatusNotifier tray icon mirroring the Windows
//! tray menu. The evdev listener and audio engine run on their own
//! threads; this module owns the main thread's GTK loop.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc::Sender, Arc, Mutex};

use gtk4::prelude::*;
use ksni::blocking::TrayMethods;
use ksni::menu::{CheckmarkItem, MenuItem, StandardItem, SubMenu};

use crate::audio::{Msg, VOLUME};
use crate::{pack, persist};

const STIKI: &str = "https://stiki.dakshsharma.tech";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const RELEASES_API: &str = "https://api.github.com/repos/frypan05/clickity/releases/latest";
const VOLUMES: [u32; 9] = [10, 25, 40, 55, 70, 85, 100, 150, 200];
const UPD_IDLE: u8 = 0;
const UPD_CHECKING: u8 = 1;
const UPD_AVAILABLE: u8 = 3;
const UPD_FAILED: u8 = 4;

pub struct Shared {
    tx: Sender<Msg>,
    pub muted: Arc<AtomicBool>,
    pub auto_mute_fullscreen: Arc<AtomicBool>,
    keyboard: Mutex<Option<(PathBuf, String)>>,
    mouse: Mutex<Option<(PathBuf, String)>>,
    auto_update: Mutex<bool>,
    update: Mutex<UpdateData>,
    tray_available: AtomicBool,
}

/// GTK widgets are main-thread-only (not Send/Sync in glib 0.20), so they
/// live here and are only ever touched inside GTK callbacks.
struct Widgets {
    window: Option<gtk4::ApplicationWindow>,
    kb_name: Option<gtk4::Label>,
    kb_path: Option<gtk4::Label>,
    mouse_name: Option<gtk4::Label>,
    mouse_path: Option<gtk4::Label>,
    update_text: Option<gtk4::Label>,
    update_button: Option<gtk4::Button>,
    volume_value: Option<gtk4::Label>,
    volume_scale: Option<gtk4::Scale>,
    mute_switch: Option<gtk4::Switch>,
    hotkey_button: Option<gtk4::Button>,
    fullscreen_switch: Option<gtk4::Switch>,
    startup_switch: Option<gtk4::Switch>,
    auto_switch: Option<gtk4::Switch>,
}

impl Widgets {
    fn empty() -> Self {
        Widgets {
            window: None,
            kb_name: None,
            kb_path: None,
            mouse_name: None,
            mouse_path: None,
            update_text: None,
            update_button: None,
            volume_value: None,
            volume_scale: None,
            mute_switch: None,
            hotkey_button: None,
            fullscreen_switch: None,
            startup_switch: None,
            auto_switch: None,
        }
    }
}

thread_local! {
    static WIDGETS: std::cell::RefCell<Widgets> = std::cell::RefCell::new(Widgets::empty());
}

fn with_widgets<R>(f: impl FnOnce(&mut Widgets) -> R) -> R {
    WIDGETS.with(|w| f(&mut w.borrow_mut()))
}

fn main_window() -> Option<gtk4::ApplicationWindow> {
    with_widgets(|w| w.window.clone())
}

struct UpdateData {
    state: u8,
    version: String,
    url: String,
    last_check: u64,
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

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

fn update_hint(shared: &Shared) -> String {
    let s = shared.update.lock().unwrap();
    match s.state {
        UPD_CHECKING => "Checking GitHub releasesâ€¦".into(),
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
    let url = value.get("html_url")?.as_str()?;
    Some((
        tag.strip_prefix('v').unwrap_or(tag).to_string(),
        url.to_string(),
    ))
}

fn spawn_update_check(shared: Arc<Shared>) {
    {
        let mut s = shared.update.lock().unwrap();
        if s.state == UPD_CHECKING {
            return;
        }
        s.state = UPD_CHECKING;
    }
    refresh_labels(&shared);
    std::thread::spawn(move || {
        let result = fetch_latest();
        {
            let mut s = shared.update.lock().unwrap();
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
        invoke_main(shared.clone(), refresh_labels);
    });
}

fn invoke_main<F: FnOnce(&Arc<Shared>) + Send + 'static>(shared: Arc<Shared>, f: F) {
    gtk4::glib::MainContext::default().invoke(move || f(&shared));
}

// ---- Start with Linux (an autostart .desktop entry) ----

fn autostart_path() -> Option<PathBuf> {
    std::env::var_os("XDG_CONFIG_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .map(|d| d.join("autostart").join("clickity.desktop"))
}

fn autostart_on() -> bool {
    autostart_path().is_some_and(|p| p.is_file())
}

fn autostart_exe() -> String {
    // Inside an AppImage $APPIMAGE is the file the user actually launches.
    if let Ok(appimage) = std::env::var("APPIMAGE") {
        if !appimage.is_empty() {
            return appimage;
        }
    }
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "clickity".into())
}

fn set_autostart(shared: &Arc<Shared>, on: bool) {
    let Some(path) = autostart_path() else { return };
    if on {
        let kb = shared
            .keyboard
            .lock()
            .unwrap()
            .as_ref()
            .map(|(p, _)| p.clone());
        let mut exec = autostart_exe();
        if let Some(p) = kb {
            exec = format!(
                "\"{exec}\" \"{}\"",
                p.display().to_string().replace('"', "\\\"")
            );
        } else {
            exec = format!("\"{exec}\"");
        }
        let body = format!("[Desktop Entry]\nType=Application\nName=Clickity\nComment=Keyboard sounds from Mechvibes sound packs\nExec={exec}\nHidden=false\nNoDisplay=false\nX-GNOME-Autostart-enabled=true\n");
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(&path, body);
    } else {
        let _ = std::fs::remove_file(&path);
    }
}

// ---- Tray ----

struct ClickityTray {
    shared: Arc<Shared>,
}

fn refresh_tray(_shared: &Arc<Shared>) {
    // ksni re-reads menu()/title() when the menu opens, so state changes
    // (mute, volume, pack name) show on next open without a Handle update.
}

fn show_window(shared: &Arc<Shared>) {
    let shared = shared.clone();
    invoke_main(shared, |_shared| {
        if let Some(w) = main_window() {
            w.set_visible(true);
            w.present();
        }
    });
}

fn set_volume(shared: &Arc<Shared>, v: u32) {
    crate::audio::set_volume(v);
    let shared = shared.clone();
    invoke_main(shared.clone(), refresh_labels);
    refresh_tray(&shared);
}

impl ksni::Tray for ClickityTray {
    fn id(&self) -> String {
        "clickity".into()
    }

    fn title(&self) -> String {
        let name = self
            .shared
            .keyboard
            .lock()
            .unwrap()
            .as_ref()
            .map(|(_, n)| n.clone())
            .unwrap_or_else(|| "no sound pack".into());
        format!(
            "Clickity - {name}{}",
            if self.shared.muted.load(Ordering::Relaxed) {
                " (muted)"
            } else {
                ""
            }
        )
    }

    fn icon_name(&self) -> String {
        "clickity".into()
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        show_window(&self.shared);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let shared = self.shared.clone();
        let volumes: Vec<MenuItem<Self>> = VOLUMES
            .iter()
            .map(|v| {
                let shared = shared.clone();
                let v = *v;
                CheckmarkItem {
                    label: format!("{v}%"),
                    checked: VOLUME.load(Ordering::Relaxed) == v,
                    activate: Box::new(move |_tray: &mut Self| set_volume(&shared, v)),
                    ..Default::default()
                }
                .into()
            })
            .collect();
        let s_open = shared.clone();
        let s_kb = shared.clone();
        let s_mouse = shared.clone();
        let s_mute = shared.clone();
        let s_startup = shared.clone();
        vec![
            StandardItem {
                label: "Open Clickity".into(),
                activate: Box::new(move |_tray: &mut Self| show_window(&s_open)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open keyboard pack (.zip)...".into(),
                activate: Box::new(move |_tray: &mut Self| choose_pack(&s_kb, false)),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Open mouse pack (.zip)...".into(),
                activate: Box::new(move |_tray: &mut Self| choose_pack(&s_mouse, true)),
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Mute".into(),
                checked: self.shared.muted.load(Ordering::Relaxed),
                activate: Box::new(move |_tray: &mut Self| {
                    s_mute.muted.fetch_xor(true, Ordering::Relaxed);
                    let s = s_mute.clone();
                    invoke_main(s.clone(), refresh_labels);
                    refresh_tray(&s);
                }),
                ..Default::default()
            }
            .into(),
            SubMenu {
                label: "Volume".into(),
                submenu: volumes,
                ..Default::default()
            }
            .into(),
            CheckmarkItem {
                label: "Start with Linux".into(),
                checked: autostart_on(),
                activate: Box::new(move |_tray: &mut Self| {
                    set_autostart(&s_startup, !autostart_on());
                    let s = s_startup.clone();
                    invoke_main(s.clone(), refresh_labels);
                    refresh_tray(&s);
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Quit Clickity".into(),
                activate: Box::new(|_tray: &mut Self| std::process::exit(0)),
                ..Default::default()
            }
            .into(),
        ]
    }
}

// ---- Pack loading (shared by window and tray) ----

fn load_pack(shared: &Arc<Shared>, path: PathBuf, mouse: bool) -> Result<(), String> {
    let pack = pack::load(&path)?;
    let name = pack.name.clone();
    let is_mouse = mouse || (pack.defines_mouse() && !pack.defines_keyboard());
    if is_mouse {
        let _ = shared.tx.send(Msg::LoadMouse(Arc::new(pack)));
        *shared.mouse.lock().unwrap() = Some((path.clone(), name));
        persist::remember_mouse(&path);
    } else {
        let _ = shared.tx.send(Msg::LoadKb(Arc::new(pack)));
        *shared.keyboard.lock().unwrap() = Some((path.clone(), name));
        persist::remember_keyboard(&path);
    }
    Ok(())
}

fn choose_pack(shared: &Arc<Shared>, mouse: bool) {
    let shared = shared.clone();
    invoke_main(shared, move |shared| {
        let Some(window) = main_window() else { return };
        let dialog = gtk4::FileChooserNative::new(
            Some(if mouse {
                "Choose a mouse sound pack (.zip)"
            } else {
                "Choose a Mechvibes sound pack (.zip)"
            }),
            Some(&window),
            gtk4::FileChooserAction::Open,
            Some("_Open"),
            Some("_Cancel"),
        );
        let filter = gtk4::FileFilter::new();
        filter.set_name(Some("Sound packs"));
        filter.add_pattern("*.zip");
        dialog.set_filter(&filter);
        let shared = shared.clone();
        dialog.connect_response(move |chooser, response| {
            chooser.hide();
            if response == gtk4::ResponseType::Accept {
                if let Some(file) = chooser.file() {
                    if let Some(path) = file.path() {
                        if let Err(e) = load_pack(&shared, path.clone(), mouse) {
                            error_dialog(
                                &shared,
                                &format!("Could not load {}\n\n{e}", path.display()),
                            );
                        } else {
                            refresh_labels(&shared);
                            refresh_tray(&shared);
                        }
                    }
                }
            }
        });
        dialog.show();
    });
}

fn error_dialog(_shared: &Arc<Shared>, text: &str) {
    let window = main_window();
    let dialog = gtk4::MessageDialog::new(
        window.as_ref(),
        gtk4::DialogFlags::MODAL,
        gtk4::MessageType::Error,
        gtk4::ButtonsType::Ok,
        text,
    );
    dialog.show();
}

// ---- Window ----

fn refresh_labels(shared: &Arc<Shared>) {
    with_widgets(|w| {
        let text = |slot: &Option<gtk4::Label>, value: &str| {
            if let Some(label) = slot.as_ref() {
                label.set_text(value);
            }
        };
        {
            let kb = shared.keyboard.lock().unwrap();
            text(
                &w.kb_name,
                &kb.as_ref()
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "No keyboard pack loaded.".into()),
            );
            text(
                &w.kb_path,
                &kb.as_ref()
                    .map(|(p, _)| p.display().to_string())
                    .unwrap_or_default(),
            );
        }
        {
            let mouse = shared.mouse.lock().unwrap();
            text(
                &w.mouse_name,
                &mouse
                    .as_ref()
                    .map(|(_, n)| n.clone())
                    .unwrap_or_else(|| "No mouse pack loaded.".into()),
            );
            text(
                &w.mouse_path,
                &mouse
                    .as_ref()
                    .map(|(p, _)| p.display().to_string())
                    .unwrap_or_default(),
            );
        }
        text(&w.update_text, &update_hint(shared));
        {
            let state = shared.update.lock().unwrap().state;
            if let Some(button) = w.update_button.as_ref() {
                button.set_label(match state {
                    UPD_AVAILABLE => "Download",
                    UPD_CHECKING => "Checking…",
                    _ => "Check again",
                });
            }
        }
        if let Some(sw) = w.mute_switch.as_ref() {
            sw.set_active(shared.muted.load(Ordering::Relaxed));
        }
        if let Some(button) = w.hotkey_button.as_ref() {
            button.set_label(if crate::hotkey::is_capturing() {
                "Press keys…"
            } else {
                &crate::hotkey::current().display()
            });
        }
        if let Some(sw) = w.fullscreen_switch.as_ref() {
            sw.set_active(shared.auto_mute_fullscreen.load(Ordering::Relaxed));
        }
        if let Some(sw) = w.startup_switch.as_ref() {
            sw.set_active(autostart_on());
        }
        if let Some(sw) = w.auto_switch.as_ref() {
            sw.set_active(*shared.auto_update.lock().unwrap());
        }
        let v = VOLUME.load(Ordering::Relaxed);
        if let Some(scale) = w.volume_scale.as_ref() {
            scale.set_value(v as f64);
        }
        text(&w.volume_value, &v.to_string());
    });
}

fn label(text: &str, dim: bool) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    if dim {
        label.add_css_class("dim-label");
    }
    label
}

fn heading(text: &str) -> gtk4::Label {
    let label = gtk4::Label::new(None);
    label.set_xalign(0.0);
    label.set_markup(&format!("<b>{}</b>", gtk4::glib::markup_escape_text(text)));
    label.add_css_class("dim-label");
    label
}

/// One settings row: label + hint on the left, control on the right.
fn row(left_label: &str, hint: &str, control: &impl IsA<gtk4::Widget>) -> gtk4::Box {
    let left = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    left.append(&label(left_label, false));
    if !hint.is_empty() {
        left.append(&label(hint, true));
    }
    left.set_hexpand(true);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    row.append(&left);
    row.append(control);
    row
}

fn pack_row(shared: &Arc<Shared>, title: &str, mouse: bool) -> gtk4::Box {
    let button = gtk4::Button::with_label("Choose ZIP");
    let shared_btn = shared.clone();
    button.connect_clicked(move |_| choose_pack(&shared_btn, mouse));
    let name_label = label("", false);
    let path_label = label("", true);
    with_widgets(|w| {
        if mouse {
            w.mouse_name = Some(name_label.clone());
            w.mouse_path = Some(path_label.clone());
        } else {
            w.kb_name = Some(name_label.clone());
            w.kb_path = Some(path_label.clone());
        }
    });
    let left = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    left.append(&label(title, false));
    left.append(&name_label);
    left.append(&path_label);
    left.set_hexpand(true);
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    row.append(&left);
    row.append(&button);
    row
}

fn build_window(app: &gtk4::Application, shared: &Arc<Shared>) -> gtk4::ApplicationWindow {
    let window = gtk4::ApplicationWindow::builder()
        .application(app)
        .title("Clickity")
        .default_width(640)
        .default_height(760)
        .build();
    window.set_icon_name(Some("clickity"));
    app.set_accels_for_action("app.quit", &["<Control>q"]);

    let root = gtk4::Box::new(gtk4::Orientation::Vertical, 14);
    root.set_margin_top(24);
    root.set_margin_bottom(24);
    root.set_margin_start(24);
    root.set_margin_end(24);

    let wordmark = gtk4::Label::new(None);
    wordmark.set_xalign(0.0);
    wordmark.set_markup("<big><b>clickity.</b></big>");
    root.append(&wordmark);
    let title = gtk4::Label::new(None);
    title.set_xalign(0.0);
    title.set_markup("<big><b>general.</b></big>");
    root.append(&title);

    root.append(&heading("sound"));
    root.append(&pack_row(shared, "Keyboard pack", false));
    root.append(&pack_row(shared, "Mouse pack", true));

    // Volume
    let scale = gtk4::Scale::with_range(gtk4::Orientation::Horizontal, 0.0, 200.0, 1.0);
    scale.set_digits(0);
    scale.set_hexpand(true);
    scale.set_value(VOLUME.load(Ordering::Relaxed) as f64);
    let volume_value = label(&VOLUME.load(Ordering::Relaxed).to_string(), true);
    let vol_box = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    vol_box.append(&scale);
    vol_box.append(&volume_value);
    with_widgets(|w| w.volume_scale = Some(scale.clone()));
    with_widgets(|w| w.volume_value = Some(volume_value));
    let s_vol = shared.clone();
    scale.connect_value_changed(move |s| {
        let v = s.value().round().clamp(0.0, 200.0) as u32;
        crate::audio::set_volume(v);
        with_widgets(|w| {
            if let Some(label) = w.volume_value.as_ref() {
                label.set_text(&v.to_string());
            }
        });
        refresh_tray(&s_vol);
    });
    root.append(&row("Volume", "How loud key presses play.", &vol_box));

    // Mute
    let mute_switch = gtk4::Switch::new();
    mute_switch.set_active(shared.muted.load(Ordering::Relaxed));
    let s_mute = shared.clone();
    mute_switch.connect_active_notify(move |sw| {
        s_mute.muted.store(sw.is_active(), Ordering::Relaxed);
        refresh_tray(&s_mute);
    });
    with_widgets(|w| w.mute_switch = Some(mute_switch.clone()));
    root.append(&heading("playback"));
    root.append(&row(
        "Mute",
        "Silence key sounds without unloading the pack.",
        &mute_switch,
    ));

    // Mute hotkey: click, then press the new combination (captured by the
    // evdev listener, which sees every key); Escape alone cancels.
    let hotkey_button = gtk4::Button::with_label(&crate::hotkey::current().display());
    hotkey_button.connect_clicked(move |b| {
        let capturing = !crate::hotkey::is_capturing();
        crate::hotkey::set_capturing(capturing);
        b.set_label(if capturing {
            "Press keys…"
        } else {
            &crate::hotkey::current().display()
        });
    });
    with_widgets(|w| w.hotkey_button = Some(hotkey_button.clone()));
    root.append(&row(
        "Mute hotkey",
        "Toggle mute from anywhere. Click, then press a new combination.",
        &hotkey_button,
    ));

    // Mute in fullscreen (X11; on Wayland there is no window to ask, so
    // the listener simply never reports fullscreen there).
    let fullscreen_switch = gtk4::Switch::new();
    fullscreen_switch.set_active(shared.auto_mute_fullscreen.load(Ordering::Relaxed));
    let s_fullscreen = shared.clone();
    fullscreen_switch.connect_active_notify(move |sw| {
        s_fullscreen
            .auto_mute_fullscreen
            .store(sw.is_active(), Ordering::Relaxed);
        persist::remember_mute_in_fullscreen(sw.is_active());
    });
    with_widgets(|w| w.fullscreen_switch = Some(fullscreen_switch.clone()));
    root.append(&row(
        "Mute in fullscreen",
        "Stay silent while a fullscreen app is in front.",
        &fullscreen_switch,
    ));

    // Startup
    let startup_switch = gtk4::Switch::new();
    startup_switch.set_active(autostart_on());
    let s_startup = shared.clone();
    startup_switch.connect_active_notify(move |sw| {
        set_autostart(&s_startup, sw.is_active());
        refresh_tray(&s_startup);
    });
    with_widgets(|w| w.startup_switch = Some(startup_switch.clone()));
    root.append(&heading("startup"));
    root.append(&row(
        "Start with Linux",
        "Open Clickity when you sign in.",
        &startup_switch,
    ));

    // Updates
    let auto_switch = gtk4::Switch::new();
    auto_switch.set_active(*shared.auto_update.lock().unwrap());
    let s_auto = shared.clone();
    auto_switch.connect_active_notify(move |sw| {
        *s_auto.auto_update.lock().unwrap() = sw.is_active();
        if sw.is_active() {
            spawn_update_check(s_auto.clone());
        }
    });
    with_widgets(|w| w.auto_switch = Some(auto_switch.clone()));
    root.append(&heading("updates"));
    root.append(&row(
        "Check automatically",
        "Daily, except on metered connections.",
        &auto_switch,
    ));

    let update_button = gtk4::Button::with_label("Check again");
    let s_upd = shared.clone();
    update_button.connect_clicked(move |_| {
        let (state, url) = {
            let s = s_upd.update.lock().unwrap();
            (s.state, s.url.clone())
        };
        if state == UPD_AVAILABLE {
            let _ = gtk4::gio::AppInfo::launch_default_for_uri(
                &url,
                None::<&gtk4::gio::AppLaunchContext>,
            );
        } else {
            spawn_update_check(s_upd.clone());
        }
    });
    with_widgets(|w| w.update_button = Some(update_button.clone()));
    let update_text = label("", true);
    with_widgets(|w| w.update_text = Some(update_text.clone()));
    let upd_left = gtk4::Box::new(gtk4::Orientation::Vertical, 2);
    upd_left.append(&label("Update status", false));
    upd_left.append(&update_text);
    upd_left.set_hexpand(true);
    let upd_row = gtk4::Box::new(gtk4::Orientation::Horizontal, 12);
    upd_row.append(&upd_left);
    upd_row.append(&update_button);
    root.append(&upd_row);

    // About
    root.append(&heading("about"));
    let version_label = label(VERSION, true);
    version_label.set_xalign(1.0);
    root.append(&row(
        "Clickity",
        "Mechanical Keyboard sounds from any sound packs.",
        &version_label,
    ));
    let stiki_button = gtk4::Button::with_label("Open");
    stiki_button.connect_clicked(|_| {
        let _ =
            gtk4::gio::AppInfo::launch_default_for_uri(STIKI, None::<&gtk4::gio::AppLaunchContext>);
    });
    root.append(&row(
        "STIKI",
        "Sticky notes that stay at the edge of your screen.",
        &stiki_button,
    ));

    let hint = label(
        "Keyboard access: sudo usermod -aG input $USER, then log out and in.",
        true,
    );
    root.append(&hint);

    window.set_child(Some(&root));

    // Closing the window hides it to the tray (like Windows); without a
    // tray host there would be no way back, so quit instead.
    let shared_close = shared.clone();
    let app_close = app.clone();
    window.connect_close_request(move |w| {
        if shared_close.tray_available.load(Ordering::Relaxed) {
            w.set_visible(false);
            gtk4::glib::Propagation::Stop
        } else {
            app_close.quit();
            gtk4::glib::Propagation::Proceed
        }
    });

    with_widgets(|w| w.window = Some(window.clone()));
    refresh_labels(shared);
    window
}

/// Runs the GTK main loop (main thread). Never returns until quit.
pub fn run(
    tx: Sender<Msg>,
    keyboard: Option<(PathBuf, String)>,
    mouse: Option<(PathBuf, String)>,
    muted: Arc<AtomicBool>,
    auto_mute_fullscreen: Arc<AtomicBool>,
) {
    let shared = Arc::new(Shared {
        tx,
        muted,
        auto_mute_fullscreen,
        keyboard: Mutex::new(keyboard),
        mouse: Mutex::new(mouse),
        auto_update: Mutex::new(true),
        update: Mutex::new(UpdateData {
            state: UPD_IDLE,
            version: String::new(),
            url: String::new(),
            last_check: 0,
        }),
        tray_available: AtomicBool::new(false),
    });

    // The evdev listener reports hotkey presses and captures here; apply
    // them on the GTK thread so the switch and button stay in step.
    {
        let shared_cb = shared.clone();
        crate::linux::set_hotkey_callback(Arc::new(move |event| {
            let shared = shared_cb.clone();
            invoke_main(shared, move |shared| {
                if let crate::hotkey::Event::Captured(hotkey) = event {
                    crate::hotkey::set(hotkey);
                }
                refresh_labels(shared);
                refresh_tray(shared);
            });
        }));
    }

    // Tray (background service; absent on desktops with no SNI host).
    // The handle must stay alive for the app's lifetime.
    let tray = ClickityTray {
        shared: shared.clone(),
    };
    let _tray_handle = match tray.spawn() {
        Ok(handle) => {
            shared.tray_available.store(true, Ordering::Relaxed);
            Some(handle)
        }
        Err(e) => {
            eprintln!("no system tray available: {e}");
            None
        }
    };

    if *shared.auto_update.lock().unwrap() {
        spawn_update_check(shared.clone());
    }

    let app = gtk4::Application::builder()
        .application_id("tech.clickity.keyboard-sounds")
        // Without HANDLES_OPEN, GApplication bails out before the main
        // loop when a pack path is passed on the command line.
        .flags(gtk4::gio::ApplicationFlags::HANDLES_OPEN | gtk4::gio::ApplicationFlags::NON_UNIQUE)
        .build();
    // Build the window synchronously in both paths: going through
    // activate() from the open handler is deferred until after
    // GApplication's initial no-windows check, which quits the app first.
    let ensure_window = |app: &gtk4::Application, shared: &Arc<Shared>| {
        if let Some(window) = main_window() {
            window.set_visible(true);
            window.present();
            return;
        }
        let window = build_window(app, shared);
        window.present();
    };
    let shared_app = shared.clone();
    app.connect_activate(move |app| ensure_window(app, &shared_app));
    // GtkApplication would otherwise treat a pack path argument as a file
    // to open, warn, and exit before the window ever shows.
    let shared_open = shared.clone();
    app.connect_open(move |app, _files, _hint| ensure_window(app, &shared_open));
    // pkill (SIGTERM) is how the launcher restarts us; quit cleanly on it
    // (and Ctrl+C in a terminal) instead of lingering windowless.
    let app_term = app.clone();
    gtk4::glib::source::unix_signal_add_local_once(libc::SIGTERM, move || app_term.quit());
    let app_int = app.clone();
    gtk4::glib::source::unix_signal_add_local_once(libc::SIGINT, move || app_int.quit());
    // linux::run already parsed argv; don't let GTK choke on --volume / --mouse.
    let _ = app.run_with_args::<&str>(&[]);
}
