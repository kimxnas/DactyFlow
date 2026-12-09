//! Audio feedback (chime) via PipeWire, PulseAudio, or canberra.

use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use super::command::{available, spawn};

/// Play the "on_stop" confirmation chime after a delay, on a background thread
/// so it never blocks the gesture loop.
pub(super) fn schedule_settle_chime(delay: f64) {
    thread::spawn(move || {
        thread::sleep(Duration::from_secs_f64(delay));
        let _ = play_chime_once();
    });
}

/// Play the KDE volume-change chime once, returning what was executed.
///
/// Exposed for the daemon's `--test-chime` switch and the manager's test
/// trigger: feedback audio is otherwise only observable during a volume slide.
pub fn play_chime_once() -> Result<String> {
    let path = resolve_chime().context(
        "no audio-volume-change sound found (install a KDE sound theme, e.g. ocean or freedesktop)",
    )?;
    if available("pw-play") {
        spawn(
            "pw-play",
            &["--media-role=Notification".to_string(), path.clone()],
        )?;
        return Ok(format!("pw-play --media-role=Notification {path}"));
    }
    if available("paplay") {
        spawn("paplay", std::slice::from_ref(&path))?;
        return Ok(format!("paplay {path}"));
    }
    if available("canberra-gtk-play") {
        spawn(
            "canberra-gtk-play",
            &["-i".to_string(), "audio-volume-change".to_string()],
        )?;
        return Ok("canberra-gtk-play -i audio-volume-change".to_string());
    }
    bail!("no audio player found (install `pw-play` from pipewire or `paplay` from pulseaudio)")
}

/// Locate the first present KDE volume-change sound.
fn resolve_chime() -> Option<String> {
    let home = std::env::var("HOME").ok()?;
    let theme = kde_sound_theme(&home).unwrap_or_else(|| "ocean".to_owned());
    [
        format!("{home}/.local/share/sounds/{theme}/stereo/audio-volume-change.oga"),
        format!("/usr/share/sounds/{theme}/stereo/audio-volume-change.oga"),
        "/usr/share/sounds/ocean/stereo/audio-volume-change.oga".to_owned(),
        "/usr/share/sounds/freedesktop/stereo/audio-volume-change.oga".to_owned(),
    ]
    .into_iter()
    .find(|p| std::path::Path::new(p).exists())
}

/// Read the configured sound theme from `~/.config/kdeglobals`.
fn kde_sound_theme(home: &str) -> Option<String> {
    let text = std::fs::read_to_string(format!("{home}/.config/kdeglobals")).ok()?;
    let mut in_sounds = false;
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_sounds = line == "[Sounds]";
            continue;
        }
        if in_sounds {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "Theme" {
                    return Some(value.trim().to_owned());
                }
            }
        }
    }
    None
}
