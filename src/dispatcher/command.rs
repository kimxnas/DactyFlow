//! Command classification, POSIX shell tokenising, and process execution helpers.

use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

/// Cached result of the volume-backend probe (`None` = nothing usable).
static VOLUME_BACKEND: Mutex<Option<Option<&'static str>>> = Mutex::new(None);

#[derive(Clone, Copy)]
pub(super) enum SliderKind {
    Volume,
    Brightness,
    Keyboard,
}

#[derive(Clone, Copy)]
pub(super) enum SliderDir {
    Up,
    Down,
}

/// What a discrete `command` string actually means.
pub(super) enum ParsedCommand {
    KGlobal { component: String, shortcut: String },
    Slider { kind: SliderKind, dir: SliderDir },
    Smart { dir: SliderDir },
    Raw(Vec<String>),
}

/// True when `bin` is on PATH (probed with `--help` to avoid blocking).
pub(super) fn available(bin: &str) -> bool {
    Command::new(bin)
        .arg("--help")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok()
}

/// Probe (once) for a volume backend: `wpctl` (PipeWire) or `pactl` (Pulse).
pub(super) fn volume_backend() -> Option<&'static str> {
    let mut cache = VOLUME_BACKEND.lock().unwrap();
    if let Some(found) = *cache {
        return found;
    }
    let found = ["wpctl", "pactl"].into_iter().find(|bin| available(bin));
    *cache = Some(found);
    found
}

/// Classify a legacy Fusuma command string.
pub(super) fn classify_command(cmd: &str) -> ParsedCommand {
    if cmd.contains("slider_ctl.sh") {
        if let Some((kind, dir)) = slider_from_command(Some(cmd)) {
            return ParsedCommand::Slider { kind, dir };
        }
    }
    if cmd.contains("smart_up.sh") {
        return ParsedCommand::Smart { dir: SliderDir::Up };
    }
    if cmd.contains("smart_down.sh") {
        return ParsedCommand::Smart {
            dir: SliderDir::Down,
        };
    }
    if cmd.contains("invokeShortcut") {
        if let Some((component, shortcut)) = parse_kglobal(cmd) {
            return ParsedCommand::KGlobal {
                component,
                shortcut,
            };
        }
    }
    // A bare slider token (hand-written configs).
    let trimmed = cmd.trim();
    if !trimmed.contains(|c: char| c.is_whitespace()) {
        if let Some((kind, dir)) = slider_from_command(Some(trimmed)) {
            return ParsedCommand::Slider { kind, dir };
        }
    }
    ParsedCommand::Raw(shlex_split(cmd))
}

/// Extract `(component, shortcut)` from a `dbus-send ... invokeShortcut` string.
fn parse_kglobal(cmd: &str) -> Option<(String, String)> {
    let component = cmd
        .split_whitespace()
        .find_map(|t| t.strip_prefix("/component/").map(str::to_string))?;
    let marker = "string:";
    let i = cmd.find(marker)?;
    let rest = &cmd[i + marker.len()..];
    let rest = rest.strip_prefix('"').or_else(|| rest.strip_prefix('\''))?;
    let end = rest.find(['"', '\''])?;
    Some((component, rest[..end].to_string()))
}

/// A minimal POSIX-style shell tokeniser (single/double quotes, backslash).
fn shlex_split(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = cmd.chars().peekable();
    let mut in_token = false;

    while let Some(c) = chars.next() {
        match c {
            '\'' => {
                while let Some(&n) = chars.peek() {
                    chars.next();
                    if n == '\'' {
                        break;
                    }
                    cur.push(n);
                }
                in_token = true;
            }
            '"' => {
                while let Some(&n) = chars.peek() {
                    chars.next();
                    match n {
                        '"' => break,
                        '\\' => {
                            if let Some(&e) = chars.peek() {
                                chars.next();
                                cur.push(e);
                            }
                        }
                        _ => cur.push(n),
                    }
                }
                in_token = true;
            }
            '\\' => {
                if let Some(&n) = chars.peek() {
                    chars.next();
                    cur.push(n);
                    in_token = true;
                }
            }
            c if c.is_whitespace() => {
                if in_token {
                    out.push(std::mem::take(&mut cur));
                    in_token = false;
                }
            }
            c => {
                cur.push(c);
                in_token = true;
            }
        }
    }
    if in_token {
        out.push(cur);
    }
    out
}

/// Map a slider command's trailing token to `(kind, direction)`.
pub(super) fn slider_from_command(cmd: Option<&str>) -> Option<(SliderKind, SliderDir)> {
    let cmd = cmd?;
    let last = cmd.split_whitespace().last()?;
    match last {
        "vol_up" => Some((SliderKind::Volume, SliderDir::Up)),
        "vol_down" => Some((SliderKind::Volume, SliderDir::Down)),
        "bri_up" | "brightness_up" => Some((SliderKind::Brightness, SliderDir::Up)),
        "bri_down" | "brightness_down" => Some((SliderKind::Brightness, SliderDir::Down)),
        "kbd_up" => Some((SliderKind::Keyboard, SliderDir::Up)),
        "kbd_down" => Some((SliderKind::Keyboard, SliderDir::Down)),
        _ => None,
    }
}

pub(super) fn parse_wpctl_volume(s: &str) -> Option<(i64, bool)> {
    let i = s.find("Volume:")?;
    let after = &s[i + "Volume:".len()..];
    let num: f64 = after.split_whitespace().next()?.parse().ok()?;
    Some(((num * 100.0).round() as i64, s.contains("MUTED")))
}

pub(super) fn parse_pactl_volume(s: &str) -> Option<i64> {
    s.split_whitespace()
        .find_map(|t| t.strip_suffix('%')?.parse::<i64>().ok())
}

pub(super) fn unix_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Spawn a command without waiting (fire-and-forget), no shell involved.
pub(super) fn spawn(bin: &str, args: &[String]) -> Result<()> {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|_| ())
        .with_context(|| format!("failed to spawn `{bin}`"))
}

/// Run a command to completion, returning `true` only on a zero exit status.
pub(super) fn run_ok(bin: &str, args: &[String]) -> bool {
    Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Run a command and capture its stdout, failing on a non-zero exit status.
pub(super) fn output(bin: &str, args: &[String]) -> Result<String> {
    let out = Command::new(bin)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .with_context(|| format!("failed to run `{bin}`"))?;
    if !out.status.success() {
        bail!("`{bin}` exited with {}", out.status);
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_volume_tooling_output() {
        assert_eq!(parse_wpctl_volume("Volume: 0.65 [MUTED]"), Some((65, true)));
        assert_eq!(parse_wpctl_volume("Volume: 0.40"), Some((40, false)));
        assert_eq!(parse_wpctl_volume("garbage"), None);
        assert_eq!(
            parse_pactl_volume("Volume: front-left: 32768 / 50% / -18.06 dB, front-right: 50%"),
            Some(50)
        );
    }

    fn kwin_shortcut(shortcut: &str) -> String {
        format!(
            "dbus-send --session --dest=org.kde.kglobalaccel --type=method_call \
             /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:\"{shortcut}\""
        )
    }

    #[test]
    fn classifies_legacy_commands() {
        match classify_command(&kwin_shortcut("Switch to Next Desktop")) {
            ParsedCommand::KGlobal {
                component,
                shortcut,
            } => {
                assert_eq!(component, "kwin");
                assert_eq!(shortcut, "Switch to Next Desktop");
            }
            _ => panic!("expected a KDE global shortcut"),
        }

        match classify_command("/home/u/.config/fusuma/slider_ctl.sh vol_up") {
            ParsedCommand::Slider { kind, dir } => {
                assert!(matches!(kind, SliderKind::Volume));
                assert!(matches!(dir, SliderDir::Up));
            }
            _ => panic!("expected a slider command"),
        }

        // A bare slider token is accepted too.
        assert!(matches!(
            classify_command("bri_down"),
            ParsedCommand::Slider {
                kind: SliderKind::Brightness,
                dir: SliderDir::Down
            }
        ));

        match classify_command("/home/u/.config/fusuma/smart_down.sh") {
            ParsedCommand::Smart { dir } => assert!(matches!(dir, SliderDir::Down)),
            _ => panic!("expected the smart toggle"),
        }

        // Anything else is split into argv for a direct exec (no shell).
        match classify_command("kdotool search --name Konsole windowactivate") {
            ParsedCommand::Raw(tokens) => {
                assert_eq!(tokens.len(), 5);
                assert_eq!(tokens[0], "kdotool");
                assert_eq!(tokens[4], "windowactivate");
            }
            _ => panic!("expected a raw command"),
        }
    }

    #[test]
    fn shell_tokeniser_honours_quotes() {
        assert_eq!(
            shlex_split("dbus-send --type=method_call string:\"Walk Through Windows\""),
            vec![
                "dbus-send".to_string(),
                "--type=method_call".to_string(),
                "string:Walk Through Windows".to_string(),
            ]
        );
        assert_eq!(
            shlex_split("sh -c 'echo hi'"),
            vec!["sh".to_string(), "-c".to_string(), "echo hi".to_string()]
        );
        assert_eq!(shlex_split("  "), Vec::<String>::new());
    }
}
