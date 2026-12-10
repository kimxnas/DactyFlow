# Roadmap

Planned work after v0.3.0:

- **Desktop GUI (`fusuma-gui`)**: Native Wayland frontend (`iced` or `slint`) wired directly into `fusuma_daemon::{gesture_board, service, kde, config}`, with toggle cards, sliders, and a live touchpad contact/vector preview from `TouchpadListener`.
- **In-process DBus (`zbus`)**: Optional `zbus` client to replace `dbus-send`, `gdbus`, and `busctl` subprocess forks.
- **Built-in `/dev/uinput` key emitter**: Emit `sendkey:` and `keypress:` events directly via `evdev::uinput` so `wtype`/`ydotool` are not needed.
- **Config hot-reload**: Watch `~/.config/fusuma/{config.yml,slider.conf}` with `inotify` so edits apply without restarting `fusuma.service`.
- **Per-app `context:` editor**: Switch between global and app-specific bindings inside `fusuma-manager`.
