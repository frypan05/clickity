# Changelog

All notable changes to Clickity are written here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and Clickity uses
[semantic versioning](https://semver.org).

This file starts with the changes made after 1.0.14; notes for every
published version before it are on the
[Releases page](https://github.com/frypan05/clickity/releases).

## [1.0.20] - 2026-12-28

### Added

- CI: a Check workflow runs `cargo fmt --all --check`,
  `cargo clippy --all-targets -- -D warnings` and `cargo test` on pull
  requests and pushes to `main`.
- Site: a floating "click me!" hint on the hero keycap + better hero, and a Sound
  library link in the top navigation.
- Window: a rebindable mute hotkey (Ctrl+Shift+M by default) and an
  optional "Mute in fullscreen" setting (off by default) on Windows and
  macOS, and on Linux under X11 (it never triggers on Wayland) (#14).

### Changed

- Linux: `--volume` and `--mouse` work again. GTK no longer re-parses
  arguments that Clickity already handled (#5).
- The tree is formatted with `cargo fmt` and passes clippy with warnings
  denied.
- CONTRIBUTING and README updates.

### Fixed

- The volume setting is remembered between runs instead of resetting to
  70%.
- Windows: a startup entry left pointing at an old `clickity.exe` is
  repaired on launch, so "Start with Windows" actually starts the app.
- macOS: "Start with macOS" in the menu-bar menu now turns the setting on
  and off instead of doing nothing (#7).

## [1.0.17] - 2026-12-20

### Added

- `CONTRIBUTING.md`, `MAINTAINING.md` and an MIT `LICENSE`.
- Refreshed issue templates.

### Changed

- macOS: the key listener is Clickity's own event tap instead of rdev, so
  key events no longer go through a text conversion on the listener thread.

### Fixed

- macOS: the app no longer crashes on the first keypress. rdev's character
  conversion calls TSM APIs that macOS 14+ only allows on the main thread.
- macOS: key lag while typing.
- macOS: the update check no longer blocks the window; a timer refreshes
  the update and permission status.

## [1.0.16] - 2026-12-20

### Changed

- macOS: the settings window follows the Windows layout - a sidebar with
  `general` and `about`, large page headings, and sectioned rows with
  native switches, buttons and a volume slider.

## [1.0.15] - 2026-12-20

### Added

- macOS: the menu-bar item shows a keyboard symbol instead of the
  "Clickity" text.

### Changed

- The site footer credits "made with ♥ by daksh sharma".

### Fixed

- macOS: an Accessibility grant left behind by an older build is repaired
  (`Allow Accessibility…` → `Repair permission`), and a copy running from
  the DMG or Downloads is explained instead of prompting forever.

## Earlier versions

See the [Releases page](https://github.com/frypan05/clickity/releases).
