//! Key injection (`sendkey:` / `keypress:`) for Wayland and X11 fallbacks.

use std::sync::Mutex;

use anyhow::Result;

use super::command::{available, spawn};

/// Cached result of the key-injection tool probe (`None` = nothing usable).
static INJECTOR: Mutex<Option<Option<&'static str>>> = Mutex::new(None);

/// Which key-injection tool a combo is being translated for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Injector {
    /// `wtype`: xkb keysym names, `logo` for the Super modifier.
    Wtype,
    /// `ydotool` / `xdotool`: lowercase names, `super` for Super.
    Xdotool,
}

/// Key injection for `sendkey`/`keypress` actions on Wayland.
///
/// `wtype` is preferred (native Wayland, no daemon); `ydotool` and
/// `xdotool` are fallbacks for X11/XWayland sessions.
pub(super) fn inject_keys(combo: &str) -> Result<()> {
    match injector() {
        Some("wtype") => {
            let keys = translate_combo(combo, Injector::Wtype);
            let mut args: Vec<String> = Vec::with_capacity(keys.len() * 2 + 1);
            match keys.split_last() {
                // Modifiers held around the final key: `-M ctrl -k Tab -m ctrl`.
                Some((last, modifiers)) if !modifiers.is_empty() => {
                    for modifier in modifiers {
                        args.push("-M".to_string());
                        args.push(modifier.clone());
                    }
                    args.push("-k".to_string());
                    args.push(last.clone());
                    for modifier in modifiers.iter().rev() {
                        args.push("-m".to_string());
                        args.push(modifier.clone());
                    }
                }
                Some((last, _)) => {
                    args.push("-k".to_string());
                    args.push(last.clone());
                }
                None => return Ok(()),
            }
            spawn("wtype", &args)
        }
        Some(bin) => {
            let keys = translate_combo(combo, Injector::Xdotool).join("+");
            spawn(bin, &["key".to_string(), keys])
        }
        None => {
            log::warn!(
                "key injection requested ('{combo}') but no injector found (wtype/ydotool/xdotool)"
            );
            Ok(())
        }
    }
}

/// Probe (once) for an available key-injection tool.
fn injector() -> Option<&'static str> {
    let mut cache = INJECTOR.lock().unwrap();
    if let Some(found) = *cache {
        return found;
    }
    let found = ["wtype", "ydotool", "xdotool"]
        .into_iter()
        .find(|bin| available(bin));
    *cache = Some(found);
    if let Some(bin) = found {
        log::debug!("key injection via `{bin}`");
    }
    found
}

/// Translate an evdev-style combo (`LEFTCTRL+PAGEUP`) to injector key names.
pub(super) fn translate_combo(combo: &str, injector: Injector) -> Vec<String> {
    combo
        .split('+')
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .map(|key| {
            let name = translate_key(key);
            if name == "super" && injector == Injector::Wtype {
                // wtype speaks xkb modifier names.
                "logo".to_string()
            } else {
                name
            }
        })
        .collect()
}

/// Map one evdev key name (or an already-injector-friendly name) to a name both
/// xkb and xdotool understand.
fn translate_key(key: &str) -> String {
    let upper = key.to_ascii_uppercase();
    match upper.as_str() {
        "LEFTCTRL" | "RIGHTCTRL" | "CTRL" | "CONTROL" => "ctrl",
        "LEFTSHIFT" | "RIGHTSHIFT" | "SHIFT" => "shift",
        "LEFTALT" | "RIGHTALT" | "ALT" => "alt",
        "LEFTMETA" | "RIGHTMETA" | "LEFTSUPER" | "RIGHTSUPER" | "SUPER" | "META" | "WIN" => "super",
        "PAGEUP" | "PGUP" | "PRIOR" => "Page_Up",
        "PAGEDOWN" | "PGDN" | "NEXT" => "Page_Down",
        "TAB" => "Tab",
        "ESC" | "ESCAPE" => "Escape",
        "ENTER" | "RETURN" => "Return",
        "SPACE" => "space",
        "BACKSPACE" | "BKSP" => "BackSpace",
        "DELETE" | "DEL" => "Delete",
        "INSERT" | "INS" => "Insert",
        "HOME" => "Home",
        "END" => "End",
        "UP" => "Up",
        "DOWN" => "Down",
        "LEFT" => "Left",
        "RIGHT" => "Right",
        "PRINT" | "SYSRQ" => "Print",
        "MENU" | "COMPOSE" => "Menu",
        other if is_function_key(other) => return other.to_string(),
        other => return other.to_ascii_lowercase(),
    }
    .to_string()
}

/// `F1`..`F24`.
fn is_function_key(upper: &str) -> bool {
    let Some(rest) = upper.strip_prefix('F') else {
        return false;
    };
    !rest.is_empty() && rest.len() <= 2 && rest.chars().all(|c| c.is_ascii_digit())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_evdev_combos_for_each_injector() {
        // wtype needs xkb modifier names and keysyms.
        assert_eq!(
            translate_combo("LEFTCTRL+PAGEUP", Injector::Wtype),
            vec!["ctrl".to_string(), "Page_Up".to_string()]
        );
        assert_eq!(
            translate_combo("LEFTMETA+TAB", Injector::Wtype),
            vec!["logo".to_string(), "Tab".to_string()]
        );
        // xdotool/ydotool use `super` and lowercase names.
        assert_eq!(
            translate_combo("LEFTSHIFT+RIGHT", Injector::Xdotool),
            vec!["shift".to_string(), "Right".to_string()]
        );
        assert_eq!(
            translate_combo("SUPER+F5", Injector::Xdotool),
            vec!["super".to_string(), "F5".to_string()]
        );
        // A lowercase, hand-written combo still works.
        assert_eq!(
            translate_combo("ctrl+alt+t", Injector::Xdotool),
            vec!["ctrl".to_string(), "alt".to_string(), "t".to_string()]
        );
        // Empty segments are dropped rather than injected as blank keys.
        assert_eq!(translate_combo("+CTRL++TAB", Injector::Xdotool).len(), 2);
    }
}
