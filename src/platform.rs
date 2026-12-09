//! Cross-distro detection: distro, package manager, session & hardware state.

use std::collections::BTreeMap;

/// A recognised package manager, used only for optional dependency installs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackageManager {
    Pacman,
    Dnf,
    Zypper,
    Apt,
    Apk,
    Unknown,
}

impl PackageManager {
    pub fn as_str(self) -> &'static str {
        match self {
            PackageManager::Pacman => "pacman",
            PackageManager::Dnf => "dnf",
            PackageManager::Zypper => "zypper",
            PackageManager::Apt => "apt",
            PackageManager::Apk => "apk",
            PackageManager::Unknown => "unknown",
        }
    }

    /// A human-readable install command for a list of package names.
    pub fn install_command(self, packages: &[&str]) -> String {
        let list = packages.join(" ");
        match self {
            PackageManager::Pacman => format!("sudo pacman -S --needed --noconfirm {list}"),
            PackageManager::Dnf => format!("sudo dnf install -y {list}"),
            PackageManager::Zypper => format!("sudo zypper install -y {list}"),
            PackageManager::Apt => format!("sudo apt install -y {list}"),
            PackageManager::Apk => format!("sudo apk add {list}"),
            PackageManager::Unknown => list,
        }
    }
}

/// Environment facts the manager uses for cross-distro behaviour.
#[derive(Debug, Clone)]
pub struct SystemInfo {
    pub distro: String,
    pub distro_like: String,
    pub variant: String,
    pub package_manager: PackageManager,
    /// True on read-only / image-based systems (Kinoite, Silverblue, MicroOS, ...).
    pub immutable: bool,
    pub session_type: String,
    pub desktop: String,
}

impl SystemInfo {
    pub fn detect() -> Self {
        let os = parse_os_release();
        SystemInfo {
            distro: os.get("NAME").cloned().unwrap_or_else(|| "unknown".into()),
            distro_like: os.get("ID_LIKE").cloned().unwrap_or_default(),
            variant: os.get("VARIANT_ID").cloned().unwrap_or_default(),
            immutable: is_immutable_os(&os),
            package_manager: detect_package_manager(),
            session_type: std::env::var("XDG_SESSION_TYPE").unwrap_or_default(),
            desktop: std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default(),
        }
    }

    /// Whether the current user already belongs to the `input` group.
    pub fn input_group_active(&self) -> bool {
        group_member("input")
    }

    /// Whether `/dev/uinput` can be opened for writing (needed only for key injection).
    pub fn uinput_writable(&self) -> bool {
        std::fs::OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .is_ok()
    }

    /// Whether `/dev/uinput` exists at all.
    pub fn uinput_present(&self) -> bool {
        std::path::Path::new("/dev/uinput").exists()
    }
}

/// Test whether `bin` is reachable on `$PATH`.
pub fn command_exists(bin: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else {
        return false;
    };
    std::env::split_paths(&path).any(|mut dir| {
        dir.push(bin);
        dir.is_file()
    })
}

/// Build the coloured status string the dashboard shows for a dependency.
pub fn presence_badge(present: bool) -> &'static str {
    if present { "installed" } else { "missing" }
}

fn parse_os_release() -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    if let Ok(text) = std::fs::read_to_string("/etc/os-release") {
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            if let Some((k, v)) = line.split_once('=') {
                let v = v.trim().trim_matches('"').trim_matches('\'');
                map.insert(k.to_owned(), v.to_owned());
            }
        }
    }
    map
}

fn is_immutable_os(os: &BTreeMap<String, String>) -> bool {
    let variant = os
        .get("VARIANT_ID")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let id = os
        .get("ID")
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();

    const IMMUTABLE_VARIANTS: &[&str] = &[
        "silverblue",
        "kinoite",
        "sericea",
        "onyx",
        "aurora",
        "bluefin",
        "bazzite",
        "uviolite",
        "vauxite",
        "wayblue",
        "secureblue",
        "endless",
    ];
    IMMUTABLE_VARIANTS.iter().any(|v| variant.contains(v))
        || id == "microos"
        || id == "endlessos"
        || id == "steamos"
}

fn detect_package_manager() -> PackageManager {
    const CANDIDATES: [(PackageManager, &str); 5] = [
        (PackageManager::Pacman, "pacman"),
        (PackageManager::Dnf, "dnf"),
        (PackageManager::Zypper, "zypper"),
        (PackageManager::Apt, "apt"),
        (PackageManager::Apk, "apk"),
    ];
    for (pm, bin) in CANDIDATES {
        if command_exists(bin) {
            return pm;
        }
    }
    PackageManager::Unknown
}

fn group_member(group: &str) -> bool {
    let Some(user) = std::env::var("USER").ok() else {
        return false;
    };
    let Some(text) = std::fs::read_to_string("/etc/group").ok() else {
        return false;
    };
    text.lines().any(|line| {
        let parts: Vec<&str> = line.split(':').collect();
        parts.len() >= 4 && parts[0] == group && parts[3].split(',').any(|m| m == user)
    })
}
