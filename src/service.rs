//! Shared service lifecycle, autostart, permission, and diagnostics controller.
//!
//! Used by `fusuma-manager` (TUI) and designed for direct reuse by a future
//! desktop GUI (`fusuma-gui`).

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result};

use crate::backup;
use crate::config::{Config, Interference};
use crate::kde;
use crate::platform::{PackageManager, SystemInfo, command_exists};

fn home_dir() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
}

pub fn local_bin_dir() -> PathBuf {
    home_dir().join(".local").join("bin")
}

/// Resolve `bin` on `$PATH`.
pub fn find_on_path(bin: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(bin))
        .find(|candidate| candidate.is_file())
}

/// The `fusuma-daemon` engine binary paired with the manager/GUI.
///
/// Prefers the sibling of the running executable (`target/release` or
/// `~/.local/bin`), falling back to `$PATH`.
pub fn daemon_binary() -> Result<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let sibling = dir.join("fusuma-daemon");
            if sibling.is_file() {
                return Ok(sibling);
            }
        }
    }
    if let Some(found) = find_on_path("fusuma-daemon") {
        return Ok(found);
    }
    anyhow::bail!(
        "fusuma-daemon not found next to this binary or on $PATH — build with `cargo build --release` or install both binaries together"
    )
}

/// Quote a path for `ExecStart=` / `Exec=` when it contains spaces or quotes.
pub fn quote_exec(path: &Path) -> String {
    let raw = path.display().to_string();
    if raw.contains(char::is_whitespace) || raw.contains('"') {
        format!("\"{}\"", raw.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        raw
    }
}

pub fn systemd_user_dir() -> PathBuf {
    home_dir().join(".config").join("systemd").join("user")
}

pub fn autostart_dir() -> PathBuf {
    home_dir().join(".config").join("autostart")
}

pub fn autostart_path() -> PathBuf {
    autostart_dir().join("fusuma.desktop")
}

pub fn unit_exists() -> bool {
    systemd_user_dir().join("fusuma.service").exists()
}

pub fn autostart_exists() -> bool {
    autostart_path().exists()
}

pub fn daemon_running() -> bool {
    if let Ok(status) = Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "fusuma.service"])
        .status()
    {
        if status.success() {
            return true;
        }
    }
    Command::new("pgrep")
        .args(["-x", "fusuma-daemon"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn status_summary() -> String {
    let daemon = if daemon_running() {
        "RUNNING"
    } else {
        "STOPPED"
    };
    let config = if Config::default_path().exists() {
        "config:present"
    } else {
        "config:missing"
    };
    let injectors = ["wtype", "ydotool", "xdotool"]
        .iter()
        .map(|bin| format!("{bin}:{}", if command_exists(bin) { "Y" } else { "N" }))
        .collect::<Vec<_>>()
        .join(" ");
    let mode = Config::load(Config::default_path())
        .map(|cfg| {
            if cfg.interference.shield() {
                format!("shield({}F+)", cfg.interference.min_fingers())
            } else {
                let n = kde::conflicts(&cfg).len();
                format!("coexist({n} overlaps)")
            }
        })
        .unwrap_or_else(|_| "coexist".into());
    format!("daemon:{daemon} | {config} | {mode} | {injectors}")
}

fn sysctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl")
        .args(args)
        .status()
        .with_context(|| format!("failed to run systemctl {}", args.join(" ")))?;
    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("systemctl {} exited with {status}", args.join(" "))
    }
}

fn import_environment() {
    let _ = Command::new("systemctl")
        .args([
            "--user",
            "import-environment",
            "WAYLAND_DISPLAY",
            "XDG_RUNTIME_DIR",
            "DBUS_SESSION_BUS_ADDRESS",
            "XDG_CURRENT_DESKTOP",
        ])
        .status();
}

pub fn start_daemon() -> Result<()> {
    if unit_exists() {
        import_environment();
        return sysctl(&["--user", "start", "fusuma.service"]);
    }
    if daemon_running() {
        anyhow::bail!("daemon already running");
    }
    let daemon = daemon_binary()?;
    Command::new(&daemon)
        .spawn()
        .with_context(|| format!("failed to start {}", daemon.display()))?;
    Ok(())
}

pub fn stop_daemon() -> Result<()> {
    if unit_exists() {
        let _ = sysctl(&["--user", "stop", "fusuma.service"]);
    }
    let _ = Command::new("pkill").args(["-x", "fusuma-daemon"]).status();
    Ok(())
}

pub fn restart_daemon() -> Result<()> {
    if unit_exists() {
        import_environment();
        return sysctl(&["--user", "restart", "fusuma.service"]);
    }
    stop_daemon()?;
    start_daemon()
}

/// Restart the daemon only if it is already running. Returns `true` when
/// restarted, `false` when it was stopped.
pub fn reload_if_running() -> Result<bool> {
    if !daemon_running() {
        return Ok(false);
    }
    restart_daemon()?;
    Ok(true)
}

pub fn live_debug() -> Result<()> {
    let daemon = daemon_binary()?;
    Command::new(&daemon)
        .env("FUSUMA_LOG", "trace")
        .spawn()
        .with_context(|| format!("failed to spawn {}", daemon.display()))?;
    Ok(())
}

pub fn restore_latest_backup() -> Result<()> {
    let backups = backup::list_backups();
    if backups.is_empty() {
        anyhow::bail!("no config backups found");
    }
    backup::restore(&backups[0]).with_context(|| "failed to restore backup")
}

pub fn set_interference(mode: &str, min_fingers: u8) -> Result<String> {
    let path = Config::default_path();
    let mut cfg = if path.exists() {
        Config::load(&path)?
    } else {
        Config::default()
    };
    cfg.interference = Interference {
        mode: mode.to_owned(),
        min_fingers: min_fingers.clamp(2, 5),
    };
    if path.exists() {
        backup::backup_config(10).context("failed to back up config")?;
    }
    cfg.save_default()?;
    let reloaded = reload_if_running().unwrap_or(false);
    let suffix = if reloaded {
        " (daemon reloaded)"
    } else {
        " (restart daemon to apply)"
    };
    if cfg.interference.shield() {
        Ok(format!(
            "Saved: shield at {}+ fingers{suffix}.",
            cfg.interference.min_fingers()
        ))
    } else {
        Ok(format!("Saved: coexist mode{suffix}."))
    }
}

pub fn kwin_conflicts_summary() -> String {
    let path = Config::default_path();
    let Ok(cfg) = Config::load(&path) else {
        return format!("{}: no config.yml found", kde::environment_summary());
    };
    let conflicts = kde::conflicts(&cfg);
    if conflicts.is_empty() {
        format!("{}: no KWin gesture conflicts", kde::environment_summary())
    } else {
        format!(
            "{} | {} conflict(s): {}",
            kde::environment_summary(),
            conflicts.len(),
            conflicts.join("; ")
        )
    }
}

pub fn deploy_systemd_unit() -> Result<()> {
    let daemon = daemon_binary()?;
    let exec = quote_exec(&daemon);
    let unit_dir = systemd_user_dir();
    std::fs::create_dir_all(&unit_dir).context("failed to create systemd user dir")?;
    let unit = unit_dir.join("fusuma.service");
    let content = format!(
        "[Unit]\nDescription=Fusuma Multi-Touch Trackpad Gestures Daemon (KDE Wayland)\nAfter=graphical-session.target plasma-workspace.target\nPartOf=graphical-session.target\n\n[Service]\nType=simple\nEnvironment=\"PATH=/usr/local/bin:/usr/bin:/bin\"\nPassEnvironment=DISPLAY WAYLAND_DISPLAY XDG_RUNTIME_DIR DBUS_SESSION_BUS_ADDRESS XDG_CURRENT_DESKTOP\nExecStart={exec}\nRestart=on-failure\nRestartSec=2\n\n[Install]\nWantedBy=graphical-session.target default.target\n"
    );
    std::fs::write(&unit, content).context("failed to write systemd unit")?;

    let _ = std::fs::remove_file(autostart_path());
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status();
    import_environment();
    let _ = Command::new("systemctl")
        .args(["--user", "enable", "fusuma.service"])
        .status();
    let _ = Command::new("systemctl")
        .args(["--user", "restart", "fusuma.service"])
        .status();
    Ok(())
}

pub fn deploy_autostart() -> Result<()> {
    let daemon = daemon_binary()?;
    let exec = quote_exec(&daemon);
    let dir = autostart_dir();
    std::fs::create_dir_all(&dir).context("failed to create autostart dir")?;
    let content = format!(
        "[Desktop Entry]\nType=Application\nExec={exec}\nHidden=false\nNoDisplay=false\nX-GNOME-Autostart-enabled=true\nX-KDE-autostart-phase=2\nName=Fusuma Trackpad Gestures\nComment=Enable multi-touch trackpad gestures on KDE Wayland\n"
    );
    std::fs::write(autostart_path(), content).context("failed to write autostart entry")?;

    let _ = std::fs::remove_file(systemd_user_dir().join("fusuma.service"));
    let _ = Command::new("systemctl")
        .args(["--user", "disable", "--now", "fusuma.service"])
        .status();
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status();
    stop_daemon()
}

/// Remove the service, autostart entry, and config directory.
///
/// With `keep_backups`, the `backups/` directory is preserved.
pub fn uninstall(keep_backups: bool) -> Result<()> {
    stop_daemon()?;
    let _ = Command::new("systemctl")
        .args(["--user", "disable", "--now", "fusuma.service"])
        .status();
    let _ = std::fs::remove_file(systemd_user_dir().join("fusuma.service"));
    let _ = std::fs::remove_file(autostart_path());
    let _ = Command::new("systemctl")
        .args(["--user", "daemon-reload"])
        .status();

    let dir = Config::default_config_dir();
    if !dir.exists() {
        return Ok(());
    }
    if !keep_backups {
        return std::fs::remove_dir_all(&dir).context("failed to remove config dir");
    }
    for entry in std::fs::read_dir(&dir).context("failed to read config dir")? {
        let entry = entry.context("failed to read config dir entry")?;
        if entry.file_name() == "backups" {
            continue;
        }
        let path = entry.path();
        let removed = if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.with_context(|| format!("failed to remove {}", path.display()))?;
    }
    Ok(())
}

/// Run a command as root, preferring a graphical polkit prompt so the TUI keeps
/// the terminal. Falls back to non-interactive `sudo -n`.
fn run_privileged(bin: &str, args: &[&str]) -> Result<()> {
    let manual = format!("sudo {bin} {}", args.join(" "));
    let mut command = if command_exists("pkexec") {
        let mut c = Command::new("pkexec");
        c.arg(bin);
        c
    } else if command_exists("sudo") {
        let mut c = Command::new("sudo");
        c.arg("-n").arg(bin);
        c
    } else {
        anyhow::bail!("neither pkexec nor sudo is available — run manually: {manual}");
    };
    let status = command
        .args(args)
        .status()
        .with_context(|| format!("failed to run `{manual}`"))?;
    if status.success() {
        Ok(())
    } else {
        anyhow::bail!("`{manual}` failed ({status}) — run in a terminal to see details")
    }
}

/// Add the current user to the `input` group so the engine can read the touchpad.
pub fn grant_input_group() -> Result<String> {
    let user = std::env::var("USER").context("$USER is not set")?;
    if SystemInfo::detect().input_group_active() {
        return Ok(format!("{user} is already in the 'input' group."));
    }
    run_privileged("usermod", &["-aG", "input", &user])?;
    Ok(format!(
        "Added {user} to 'input' — log out and back in (or reboot) to apply."
    ))
}

const UINPUT_RULE: &str = r#"# /etc/udev/rules.d/70-fusuma-uinput.rules
# Allow the 'input' group to create virtual keyboards for gesture key injection.
KERNEL=="uinput", SUBSYSTEM=="misc", GROUP="input", MODE="0660", OPTIONS+="static_node=uinput"
"#;

pub fn install_uinput_rule() -> Result<String> {
    const TARGET: &str = "/etc/udev/rules.d/70-fusuma-uinput.rules";
    if SystemInfo::detect().uinput_writable() {
        return Ok("/dev/uinput is already writable — no rule needed.".to_owned());
    }
    let staging = std::env::temp_dir().join("fusuma-uinput.rules");
    std::fs::write(&staging, UINPUT_RULE)
        .with_context(|| format!("failed to write {}", staging.display()))?;

    let staged = staging.display().to_string();
    let result = run_privileged("install", &["-m", "0644", &staged, TARGET]);
    let _ = std::fs::remove_file(&staging);
    result?;

    let _ = Command::new("pkexec")
        .args(["udevadm", "control", "--reload-rules"])
        .status();
    let _ = Command::new("pkexec")
        .args(["udevadm", "trigger", "--name-match=uinput"])
        .status();

    Ok(format!(
        "Installed {TARGET} — key injection works after a replug/reboot (input group required)."
    ))
}

/// Copy both binaries into `~/.local/bin` so services survive `cargo clean`.
pub fn install_local_bin() -> Result<String> {
    let dir = local_bin_dir();
    std::fs::create_dir_all(&dir).context("failed to create ~/.local/bin")?;

    let daemon = daemon_binary()?;
    let manager = std::env::current_exe().context("no current executable")?;
    let mut installed = Vec::new();
    for src in [&daemon, &manager] {
        let name = src
            .file_name()
            .with_context(|| format!("{} has no file name", src.display()))?;
        let dest = dir.join(name);
        std::fs::copy(src, &dest)
            .with_context(|| format!("failed to copy {} -> {}", src.display(), dest.display()))?;
        installed.push(dest.display().to_string());
    }

    let bin_dir = local_bin_dir();
    let on_path = std::env::var_os("PATH")
        .map(|path| std::env::split_paths(&path).any(|dir| dir == bin_dir))
        .unwrap_or(false);
    let mut message = format!("Installed {}", installed.join(" and "));
    if !on_path {
        message.push_str(" — add ~/.local/bin to $PATH to launch them by name");
    }
    Ok(message)
}

/// Distro-appropriate install commands for optional runtime pieces.
pub fn package_hints(sys: &SystemInfo) -> Vec<String> {
    let pm = sys.package_manager;
    let build = match pm {
        PackageManager::Apt => pm.install_command(&["rustc", "cargo"]),
        PackageManager::Pacman => pm.install_command(&["rust"]),
        PackageManager::Unknown => "install the Rust toolchain (rustup.rs)".to_owned(),
        _ => pm.install_command(&["rust", "cargo"]),
    };
    let mut hints = vec![
        format!(
            "audio: {}",
            pm.install_command(&["pipewire", "wireplumber"])
        ),
        format!(
            "key injection (sendkey:/keypress:): {}",
            pm.install_command(&["wtype"])
        ),
        format!(
            "active window class (context:): {}",
            pm.install_command(&["kdotool"])
        ),
        format!("build from source: {build}"),
    ];
    if sys.immutable {
        hints.push(
            "image-based OS detected — layer packages with `rpm-ostree install <pkg>` or use a toolbox/distrobox".into(),
        );
    }
    if matches!(pm, PackageManager::Unknown) {
        hints.push(format!(
            "unknown package manager on {} — install pipewire, wtype and kdotool manually",
            sys.distro
        ));
    }
    if !sys.uinput_present() {
        hints.push(
            "/dev/uinput is missing — the kernel module is `uinput` (modprobe uinput)".into(),
        );
    }
    hints
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exec_paths_are_quoted_when_they_contain_spaces() {
        assert_eq!(
            quote_exec(Path::new("/usr/bin/fusuma-daemon")),
            "/usr/bin/fusuma-daemon"
        );
        assert_eq!(
            quote_exec(Path::new("/home/u/Windows Gestures/fusuma-daemon")),
            "\"/home/u/Windows Gestures/fusuma-daemon\""
        );
        assert_eq!(
            quote_exec(Path::new("/tmp/a\"b/fusuma-daemon")),
            "\"/tmp/a\\\"b/fusuma-daemon\""
        );
    }

    #[test]
    fn package_hints_name_the_detected_package_manager() {
        let sys = SystemInfo::detect();
        let hints = package_hints(&sys);
        assert!(hints.len() >= 4, "{hints:?}");
        assert!(hints.iter().all(|h| !h.trim().is_empty()));
        assert!(hints[0].starts_with("audio:"));
        if sys.package_manager != PackageManager::Unknown {
            assert!(hints[0].contains(sys.package_manager.as_str()));
        }
        assert_eq!(
            hints.iter().any(|h| h.contains("modprobe uinput")),
            !sys.uinput_present()
        );
    }
}
