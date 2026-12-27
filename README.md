# Clickity
It makes your regular keyboard triggers sound like you're working on a mechanical keyboard. whether you're plugged in with earphones or simply on speaker, if you press a key on your keyboard, it'll act as if you're pressing a key on a mechanical keyboard.

Keyboard sounds from sound pack `.zip` files.

## Idle Memory: <10 MB | Installer Size: <2MB | CPU Usage: <1% (on heavy typing)>
<img width="1858" height="1032" alt="image" src="https://github.com/user-attachments/assets/3d0df0de-2a2a-48e1-ae04-f8fa9e8eeda7" />
<img width="1117" height="823" alt="image" src="https://github.com/user-attachments/assets/3db01117-d204-4fbe-8ffd-a4bd0ae69d14" />
<img width="917" height="791" alt="image" src="https://github.com/user-attachments/assets/e6bf86fd-4a6e-4bdf-ac33-0699937ca782" />


## Download
Get the latest installer from the [Releases page](https://github.com/frypan05/clickity/releases/latest):

| System | File | Direct link |
| --- | --- | --- |
| Windows 10/11 | `Clickity-windows-x64.exe` | [download](https://github.com/frypan05/clickity/releases/latest/download/Clickity-windows-x64.exe) |
| macOS 11+ (Intel and Apple Silicon) | `Clickity-macos-universal.dmg` | [download](https://github.com/frypan05/clickity/releases/latest/download/Clickity-macos-universal.dmg) |
| Linux (Debian, Ubuntu, Mint) | `Clickity-linux-amd64.deb` | [download](https://github.com/frypan05/clickity/releases/latest/download/Clickity-linux-amd64.deb) |
| Linux (Arch, Zorin, Fedora, any distro with FUSE) | `Clickity-linux-x86_64.AppImage` | [download](https://github.com/frypan05/clickity/releases/latest/download/Clickity-linux-x86_64.AppImage) |
| Linux (Fedora) | `Clickity-linux-x86_64.rpm` | [download](https://github.com/frypan05/clickity/releases/latest/download/Clickity-linux-x86_64.rpm) |

## Download and load a sound pack

1. Visit [Clickity](https://frypan05.github.io/clickity) and download a keyboard sound pack from the given list.
2. Keep the pack as a `.zip` file. **Do not extract it.**
3. Load that ZIP in Clickity:
   - **Windows:** Open Clickity from the Start menu and choose **Choose ZIP**. Clickity remembers the pack location, so leave the ZIP where it is.
   - **Linux:** Run `clickity "/path/to/your-pack.zip"`.
   - **macOS:** Open Clickity and choose **Choose ZIP** in the window or the menu-bar menu.

Replace the example path with the location where you saved the downloaded pack. For example:

```sh
clickity "$HOME/Downloads/my-sound-pack.zip"
```

## Windows
1. Run `Clickity-windows-x64.exe` and follow the installer (no admin rights needed).
2. Open Clickity from the Start menu and choose your sound pack `.zip`.
3. The tray icon (near the clock) has: open another pack, mute, volume, start with Windows, quit.

The selected pack name and its location are shown in the app. The chosen keyboard and mouse packs are remembered, so quitting (window close keeps it in the tray; tray **Quit** exits) and relaunching reloads the same packs. Volume is remembered too; update settings reset on restart. Press **Ctrl+Shift+M** (rebindable in Settings) to toggle mute from anywhere, and optionally turn on **Mute in fullscreen** to stay silent while a fullscreen app is in front.
When an update is available, choose **Download**; Clickity closes for installation and should reopen automatically afterward.

- SmartScreen may warn because the exe is unsigned ("More info" then "Run anyway").
- Windows does not pass keys typed into "Run as administrator" windows to normal apps, so those are silent.

## macOS
1. Open the `.dmg` and drag **Clickity** onto **Applications**.
2. The first time, right-click Clickity in Applications and choose **Open** (the app is not notarized, so a plain double-click is blocked once).
3. Clickity opens its window and a **Clickity** item appears in the menu bar (no Dock icon). Choose your sound pack `.zip` with **Choose ZIP** in the window or **Open keyboard pack...** in the menu-bar menu.
4. Allow Clickity under **System Settings > Privacy & Security > Accessibility** so it can hear key presses. Monitoring retries automatically after permission is granted. If an update leaves the old entry switched on but Clickity still silent, choose **Allow Accessibility…** (or **Accessibility: allowed**) in the menu-bar menu and press **Repair permission**: it removes the stale entry and registers the current build again. Running Clickity from the DMG or Downloads instead of Applications also keeps the permission from sticking; drag it to Applications first.

The window has the same rows as on Windows: keyboard/mouse pack, volume, mute, a rebindable mute hotkey (Ctrl+Shift+M by default), optional **Mute in fullscreen**, **Start with macOS** (a LaunchAgent), automatic update checks and update status. The menu-bar menu mirrors the Windows tray menu, ending in **Quit Clickity**. Quitting never loses your selection: the chosen packs are remembered and reload on the next launch. The app does not record or send typed text.

## Linux
Debian/Ubuntu/Mint: `sudo apt install ./Clickity-linux-amd64.deb`
Fedora: `sudo dnf install ./Clickity-linux-x86_64.rpm`
Arch, Zorin and anything else: download `Clickity-linux-x86_64.AppImage`, then `chmod +x Clickity-linux-x86_64.AppImage` and run it. The AppImage needs FUSE and a GTK 4 runtime; on Arch: `sudo pacman -S fuse2 gtk4`. The window opens at launch, with the same mute hotkey and **Mute in fullscreen** rows (fullscreen detection is X11 only; on Wayland it never triggers). A tray icon also requires a StatusNotifier/AppIndicator host; GNOME may need an extension.

Then, for every Linux install:
1. Allow reading the keyboard once: `sudo usermod -aG input $USER`, then log out and in. Note that this lets any program of yours read all keystrokes.
2. Open **Clickity** from your app menu (or run the AppImage) and choose your sound pack `.zip`. The choice is remembered between runs.

Or from a terminal:

    clickity pack.zip [--volume 70]      # play while you type
    clickity pack.zip --check            # only check that the pack loads

## Why it is light
- Waits on the operating system for keys; nothing polls.
- The audio stream pauses about 1.5 s after the last sound and closes after 30 s.
- Only the audio that keys actually play is kept in memory (16-bit, mono when possible).
- Only listens to the keyboard and mouse buttons (Raw Input / evdev / event tap). Nothing is logged, saved or sent.

## Pack formats
Keyboard packs, plus mouse packs (load a mouse pack such as G-PRO Mouse or
Soft Click and clicks play its sounds instead; keys a keyboard pack does not define use the "A" sound).

## Contributing
Bug reports, fixes and new sound-pack formats are welcome. For anything bigger than a fix, open an issue first so the idea can be agreed on before you write code.

- [CONTRIBUTING.md](CONTRIBUTING.md) - how to build and test on Windows, macOS and Linux, and the commit and pull request rules.
- [MAINTAINING.md](MAINTAINING.md) - how pull requests, issues and releases are handled.

Clickity is released under the [MIT License](LICENSE).
