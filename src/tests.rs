use crate::{keys, pack};
use std::path::PathBuf;

/// Loads every zip in $PACKS (real Mechvibes packs) and checks common keys.
#[test]
fn real_packs_load() {
    let Some(dir) = std::env::var_os("PACKS") else {
        return;
    };
    let mut count = 0;
    for e in std::fs::read_dir(PathBuf::from(dir)).unwrap().flatten() {
        let p = pack::load(&e.path()).unwrap_or_else(|x| panic!("{:?}: {x}", e.path()));
        for n in ["KeyA", "Space", "Enter", "Backspace", "ArrowUp"] {
            let c = p
                .pick(keys::from_name(n).unwrap(), true, 1)
                .unwrap_or_else(|| panic!("{:?} {n}", e.path()));
            assert!(
                p.clips[c as usize].data.iter().any(|s| *s != 0),
                "{:?} {n} is silent",
                e.path()
            );
        }
        println!(
            "{:<28} keys {:3} clips {:3} pcm {:5} KB",
            e.file_name().to_string_lossy(),
            p.defined_keys(),
            p.clips.len(),
            p.pcm_bytes() / 1024
        );
        count += 1;
    }
    assert!(count > 0);
}

#[test]
fn key_codes_agree() {
    for (code, name) in [
        (30, "KeyA"),
        (57, "Space"),
        (3612, "NumpadEnter"),
        (57416, "ArrowUp"),
        (61000, "ArrowUp"),
        (3675, "MetaLeft"),
        (87, "F11"),
    ] {
        assert_eq!(keys::from_iohook(code), keys::from_name(name), "{name}");
    }
}

#[cfg(windows)]
#[test]
fn release_versions_compare() {
    use crate::win::{is_newer, parse_release_json};
    assert!(is_newer("1.0.1", "1.0.0"));
    assert!(is_newer("2", "1.9.9"));
    assert!(is_newer("1.10.0", "1.9.0"));
    assert!(!is_newer("1.0.0", "1.0.0"));
    assert!(!is_newer("0.9.9", "1.0.0"));
    let body = r#"{"tag_name":"v1.2.3","html_url":"https://example.com/r"}"#;
    assert_eq!(
        parse_release_json(body),
        Some(("1.2.3".into(), "https://example.com/r".into()))
    );
    assert_eq!(parse_release_json("{}"), None);
}

#[cfg(windows)]
#[test]
fn fullscreen_rect_covers_monitor() {
    use crate::win::rect_covers_monitor;
    // Exact cover of the monitor.
    assert!(rect_covers_monitor(0, 0, 1920, 1080, 0, 0, 1920, 1080));
    // A maximized window that leaves the taskbar showing is not fullscreen.
    assert!(!rect_covers_monitor(0, 0, 1920, 1040, 0, 0, 1920, 1080));
    assert!(!rect_covers_monitor(0, 0, 1900, 1080, 0, 0, 1920, 1080));
    // Within the 2px tolerance on every edge.
    assert!(rect_covers_monitor(1, 1, 1919, 1079, 0, 0, 1920, 1080));
    assert!(rect_covers_monitor(2, 0, 1918, 1080, 0, 0, 1920, 1080));
    // Just outside the tolerance.
    assert!(!rect_covers_monitor(3, 0, 1920, 1080, 0, 0, 1920, 1080));
    assert!(!rect_covers_monitor(0, 0, 1917, 1080, 0, 0, 1920, 1080));
    // Larger than the monitor (borderless with a shadow border).
    assert!(rect_covers_monitor(-8, -8, 1928, 1088, 0, 0, 1920, 1080));
    // A secondary monitor at a positive offset.
    assert!(rect_covers_monitor(
        1920, 0, 3840, 1080, 1920, 0, 3840, 1080
    ));
    assert!(!rect_covers_monitor(0, 0, 1920, 1080, 1920, 0, 3840, 1080));
}

#[cfg(windows)]
#[test]
fn checked_ago_reads() {
    use crate::ui::checked_ago;
    assert_eq!(checked_ago(100, 130), "just now");
    assert_eq!(checked_ago(100, 160), "1 minute ago");
    assert_eq!(checked_ago(100, 100 + 5 * 60), "5 minutes ago");
    assert_eq!(checked_ago(100, 100 + 7 * 3600), "7 hours ago");
    assert_eq!(checked_ago(100, 100 + 3 * 86_400), "3 days ago");
}

#[test]
fn mouse_packs_load_and_pick() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets");
    let gpro = pack::load(&dir.join("G-PRO-Mouse.zip")).unwrap();
    assert!(gpro.pick(crate::keys::MOUSE_LEFT, true, 0).is_some());
    assert!(gpro.pick(crate::keys::MOUSE_RIGHT, true, 0).is_some());
    assert!(gpro.pick(crate::keys::MOUSE_MIDDLE, true, 0).is_some());
    assert!(gpro.pick(crate::keys::MOUSE_WHEEL_UP, true, 0).is_some());
    assert!(gpro.pick(crate::keys::MOUSE_WHEEL_DOWN, true, 0).is_some());
    assert!(
        gpro.pick(crate::keys::MOUSE_LEFT, false, 0).is_none(),
        "no release sound in this pack"
    );
    assert!(
        gpro.pick(30, true, 0).is_none(),
        "mouse pack: keyboard stays silent"
    );
    let soft = pack::load(&dir.join("soft-click.zip")).unwrap();
    assert!(soft.pick(crate::keys::MOUSE_MIDDLE, true, 0).is_some());
    assert!(gpro.defines_mouse() && !gpro.defines_keyboard());
    assert_eq!(keys::from_name("MouseWheelUp"), Some(keys::MOUSE_WHEEL_UP));
    assert_eq!(
        keys::from_name("MouseWheelDown"),
        Some(keys::MOUSE_WHEEL_DOWN)
    );
    let kb = pack::load(&dir.join("Creamy-Thock.zip")).unwrap();
    assert!(kb.defines_keyboard() && !kb.defines_mouse());
    assert!(
        kb.pick(crate::keys::MOUSE_LEFT, true, 0).is_none(),
        "keyboard pack: clicks stay silent"
    );
    assert!(kb.pick(30, true, 0).is_some(), "KeyA still sounds");
}

#[test]
fn bad_input_is_an_error() {
    let f = std::env::temp_dir().join("keythock-bad.zip");
    std::fs::write(&f, b"not a zip").unwrap();
    assert!(pack::load(&f).is_err());
}
