//! DBus and KWin window/property queries.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use super::command::{output, run_ok};

/// How long a resolved active-window class is reused before querying again.
const ACTIVE_APP_TTL: Duration = Duration::from_millis(500);

/// Cached `(queried_at, window_class)` of the active Wayland window.
static ACTIVE_APP: Mutex<Option<(Instant, Option<String>)>> = Mutex::new(None);

/// Build the `dbus-send` argument vector for a KDE global shortcut invocation.
///
/// The shortcut value is passed verbatim (no shell quoting): `dbus-send` is
/// spawned directly, so embedding `"` characters would make them part of the
/// shortcut name and silently break the invocation.
pub(super) fn kglobal_args(component: &str, shortcut: &str) -> Vec<String> {
    vec![
        "--session".to_string(),
        "--dest=org.kde.kglobalaccel".to_string(),
        "--type=method_call".to_string(),
        format!("/component/{component}"),
        "org.kde.kglobalaccel.Component.invokeShortcut".to_string(),
        format!("string:{shortcut}"),
    ]
}

/// Extract the first single- or double-quoted string from DBus tooling output.
///
/// `busctl` quotes with `"`, `gdbus` with `'`.
pub(super) fn extract_first_string(s: &str) -> Option<String> {
    let (start, quote) = s.char_indices().find(|(_, c)| *c == '"' || *c == '\'')?;
    let rest = &s[start + 1..];
    let end = rest.find(quote)?;
    Some(rest[..end].to_string())
}

/// Extract the last integer literal from DBus tooling output.
///
/// Handles both `busctl` (`u 100`) and `gdbus` (`(uint32 100,)`) renderings.
pub(super) fn extract_last_int(s: &str) -> Option<i64> {
    let mut last = None;
    let mut current = String::new();
    for ch in s.chars() {
        // A leading `-` belongs to the number that follows it.
        if ch.is_ascii_digit() || (ch == '-' && current.is_empty()) {
            current.push(ch);
        } else {
            if let Ok(value) = current.parse::<i64>() {
                last = Some(value);
            }
            current.clear();
        }
    }
    if let Ok(value) = current.parse::<i64>() {
        last = Some(value);
    }
    last
}

/// Read a DBus property.
///
/// `gdbus` (glib) is preferred because it only needs a session bus, not systemd;
/// `busctl` is the fallback for systems without glib tooling.
pub(super) fn dbus_get_property(dest: &str, path: &str, iface: &str, prop: &str) -> Option<String> {
    let gdbus_args = [
        "call",
        "--session",
        "--dest",
        dest,
        "--object-path",
        path,
        "--method",
        "org.freedesktop.DBus.Properties.Get",
        iface,
        prop,
    ]
    .map(str::to_string);
    if let Ok(out) = output("gdbus", &gdbus_args) {
        return Some(out);
    }
    output(
        "busctl",
        &[
            "--user".to_string(),
            "get-property".to_string(),
            dest.to_string(),
            path.to_string(),
            iface.to_string(),
            prop.to_string(),
        ],
    )
    .ok()
}

/// Write a screen brightness value, `gdbus` first with a `busctl` fallback.
pub(super) fn dbus_set_brightness(display: &str, value: i64) -> bool {
    let path = format!("/org/kde/ScreenBrightness/{display}");
    let gdbus_args = [
        "call".to_string(),
        "--session".to_string(),
        "--dest".to_string(),
        "org.kde.ScreenBrightness".to_string(),
        "--object-path".to_string(),
        path.clone(),
        "--method".to_string(),
        "org.kde.ScreenBrightness.Display.SetBrightness".to_string(),
        format!("int32 {value}"),
        "uint32 0".to_string(),
    ];
    if run_ok("gdbus", &gdbus_args) {
        return true;
    }
    run_ok(
        "busctl",
        &[
            "--user".to_string(),
            "call".to_string(),
            "org.kde.ScreenBrightness".to_string(),
            path,
            "org.kde.ScreenBrightness.Display".to_string(),
            "SetBrightness".to_string(),
            "iu".to_string(),
            value.to_string(),
            "0".to_string(),
        ],
    )
}

pub(super) fn kwin_prop(path: &str, iface: &str, prop: &str) -> Option<bool> {
    dbus_get_property("org.kde.KWin", path, iface, prop).map(|s| s.contains("true"))
}

pub(super) fn kwin_overview() -> bool {
    dbus_get_property(
        "org.kde.KWin",
        "/Effects",
        "org.kde.kwin.Effects",
        "activeEffects",
    )
    .is_some_and(|s| {
        ["overview", "windowview", "gridview"]
            .iter()
            .any(|w| s.contains(w))
    })
}

/// Attempts to fetch the active Wayland window class.
///
/// Plasma Wayland isolates window access, so this relies on `kdotool` (the Wayland
/// equivalent of xdotool for KWin) as the standard unprivileged workaround.
/// Returns `None` when the tool is missing or the active window cannot be queried,
/// in which case the dispatcher falls back to the global gesture bindings.
///
/// Results are cached briefly because continuous (slider) gestures dispatch at
/// ~40 Hz and every query forks `kdotool`.
pub(super) fn active_window_class() -> Option<String> {
    if let Ok(guard) = ACTIVE_APP.lock() {
        if let Some((at, class)) = guard.as_ref() {
            if at.elapsed() < ACTIVE_APP_TTL {
                return class.clone();
            }
        }
    }
    let class = query_active_window_class();
    if let Ok(mut guard) = ACTIVE_APP.lock() {
        *guard = Some((Instant::now(), class.clone()));
    }
    class
}

/// Uncached `kdotool` lookup of the current window class.
fn query_active_window_class() -> Option<String> {
    let args = [
        "getactivewindow".to_string(),
        "getwindowclassname".to_string(),
    ];
    if let Ok(out) = output("kdotool", &args) {
        let class = out.trim();
        if !class.is_empty() {
            return Some(class.to_string());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_dbus_tooling_output() {
        // busctl styles
        assert_eq!(
            extract_first_string("as 1 \"Display1\""),
            Some("Display1".into())
        );
        assert_eq!(extract_last_int("u 100"), Some(100));
        // gdbus styles
        assert_eq!(
            extract_first_string("(['Display1'],)"),
            Some("Display1".into())
        );
        assert_eq!(extract_last_int("(uint32 100,)"), Some(100));
        assert_eq!(extract_last_int("(true,)"), None);
        assert_eq!(extract_last_int("(-7,)"), Some(-7));
    }

    #[test]
    fn kglobal_args_pass_shortcut_without_quotes() {
        let args = kglobal_args("kwin", "Show Desktop");
        assert_eq!(args.len(), 6);
        assert_eq!(args[0], "--session");
        assert_eq!(args[1], "--dest=org.kde.kglobalaccel");
        assert_eq!(args[2], "--type=method_call");
        assert_eq!(args[3], "/component/kwin");
        assert_eq!(args[4], "org.kde.kglobalaccel.Component.invokeShortcut");
        assert_eq!(args[5], "string:Show Desktop");
        // No literal quotes may leak into the shortcut token (regression guard).
        assert!(!args[5].contains('"'));
        assert_eq!(
            kglobal_args("org_kde_powerdevil", "Increase Screen Brightness")[5],
            "string:Increase Screen Brightness"
        );
    }
}
