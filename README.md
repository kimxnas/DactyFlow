# fusuma-daemon

Wayland touchpad gesture daemon and TUI configurator for KDE Plasma, written in Rust.

Reads standard Fusuma `config.yml` and `slider.conf` files, reads multitouch events directly from `/dev/input/event*` via `evdev`, and runs KWin DBus shortcuts, 1:1 volume/brightness sliders, key combos, or commands without Ruby, Python, or wrapper shell scripts. Includes an optional `EVIOCGRAB` shield so KWin 6's hardcoded 3- and 4-finger swipes do not fire alongside custom bindings.

## Build and install

Requires Rust 1.85+ (edition 2024):

```bash
cd fusuma-daemon
cargo build --release
install -Dm755 target/release/fusuma-daemon  ~/.local/bin/fusuma-daemon
install -Dm755 target/release/fusuma-manager ~/.local/bin/fusuma-manager
```

Runtime access and optional tools:

- Add your user to the `input` group (`sudo usermod -aG input "$USER"`, then re-login) to read `/dev/input/event*`.
- Volume sliders and chimes use PipeWire (`wpctl`, `pw-play`) or PulseAudio (`pactl`, `paplay`).
- `sendkey:` / `keypress:` bindings use `wtype` (or `ydotool` + `packaging/70-fusuma-uinput.rules`).
- Per-app `context:` rules query the active window class with `kdotool`.

On `rpm-ostree` systems such as Bazzite or Kinoite, `~/.local/bin`, `~/.config/systemd/user`, and `/etc/udev/rules.d` are writable. Build inside a `distrobox` if `cargo` is not installed on the host, or grab the release tarball from GitHub Releases; install `wtype` and `kdotool` with `rpm-ostree install wtype kdotool` only if you use those features.

## fusuma-manager

Run `fusuma-manager` in a terminal. Switch tabs with `1`–`5` or `Tab`, navigate with `↑`/`↓` (`j`/`k`), and exit with `q` or `Esc`.

- **1 Presets**: Preview and apply layouts (`Windows Classic`, `Windows Slider`, `macOS Natural`, `macOS Direct`, `Zoom & Present`), or press `e` to load a preset into the Custom tab for editing.
- **2 Custom**: Filter by gesture type (`All`, `3F Swipe`, `4F Swipe`, `Pinch & Rotate`, `Hold`), toggle any binding `[ON]`/`[OFF]` with `Space` (disabled bindings are stashed in `~/.config/fusuma/disabled.yml` so toggling back on restores the original action and threshold), bind actions with `Enter`, adjust thresholds with `-`/`+` or `t`, and press `s` to save and reload the daemon.
- **3 Sliders & Sound**: Toggle inertial momentum coasting and auto-unmute, adjust flick threshold (`500`–`5000`) and max volume (`50%`–`150%`), cycle sound modes (`Pop on Stop`, `Silent`, `Soft Tick`, `Every Step`), test the chime (`c`), and save (`s`).
- **4 Service & KWin**: Start/stop/restart the daemon, install a `systemd --user` unit or KDE autostart `.desktop` entry, switch KWin mode (`coexist`, `shield` at 3+ fingers, `shield` at 4+ fingers), check KWin gesture overlaps, restore backups, or migrate v2 configs.
- **5 Setup**: Add user to `input`, install `/etc/udev/rules.d/70-fusuma-uinput.rules`, copy binaries to `~/.local/bin`, view distro package hints, or uninstall.

## Configuration

Config lives in `~/.config/fusuma/config.yml` (plus `~/.config/fusuma/slider.conf` for slider physics and sound):

```yaml
swipe:
  3:
    up:
      view_toggle: up
      threshold: 0.1
    down:
      view_toggle: down
      threshold: 0.1
    left:
      command: 'dbus-send --session --dest=org.kde.kglobalaccel --type=method_call /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:"Walk Through Windows (Reverse)"'
      threshold: 0.3
  4:
    up:
      update:
        command: vol_up
        threshold: 0.03
        interval: 0.025
pinch:
  3:
    in:
      command: 'dbus-send --session --dest=org.kde.kglobalaccel --type=method_call /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:"Show Desktop"'
      threshold: 0.08
    out:
      command: 'dbus-send --session --dest=org.kde.kglobalaccel --type=method_call /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:"Overview"'
      threshold: 0.08
rotate:
  2:
    clockwise:
      command: 'dbus-send --session --dest=org.kde.kglobalaccel --type=method_call /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:"Switch to Next Desktop"'
      threshold: 0.35
hold:
  4:
    command: 'dbus-send --session --dest=org.kde.kglobalaccel --type=method_call /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:"Actual Size"'
context:
  firefox:
    swipe:
      3:
        left:
          sendkey: LEFTCTRL+PAGEUP
interference:
  mode: shield      # coexist (default) | shield
  min_fingers: 3    # EVIOCGRAB threshold (2..=5)
```

- `command:` executes argv directly (`execvp`, no shell). Wrap pipelines or redirection in `sh -c '...'`.
- `update:` re-triggers while fingers move (`vol_up`, `vol_down`, `bri_up`, `bri_down`, `kbd_up`, `kbd_down`, `sendkey`, or `command`).
- `view_toggle: up | down` cycles Desktop, Windows, and Overview via KWin DBus state.
- `interference: { mode: shield, min_fingers: 3 }` grabs the touchpad via `EVIOCGRAB` while multi-finger gestures are active and injects synthetic slot-lift events on release.

## CLI

```text
fusuma-daemon [-c <path>] [--once] [--test-chime] [--completions <bash|zsh|fish>]
fusuma-manager [--migrate [--dry-run]] [--completions <bash|zsh|fish>]
```

Smoke-test against the included safe config (`FUSUMA_LOG=debug` prints matched events):

```bash
fusuma-daemon --once -c examples/test-gestures.yml
FUSUMA_LOG=debug fusuma-daemon -c examples/test-gestures.yml
```

Install shell completions:

```bash
fusuma-daemon --completions bash | sudo tee /usr/share/bash-completion/completions/fusuma-daemon
fusuma-daemon --completions zsh  > "${fpath[1]}/_fusuma-daemon"
fusuma-daemon --completions fish > ~/.config/fish/completions/fusuma-daemon.fish
```

See [ROADMAP.md](ROADMAP.md) for planned work.

## License

MIT.
