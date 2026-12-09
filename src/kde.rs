//! Plasma/KWin gesture ownership.
//!
//! KWin's built-in touchpad gestures are *hardcoded*, verified against the
//! KWin source (`src/virtualdesktops.cpp::initShortcuts` and
//! `src/plugins/overview/overvieweffect.cpp`): no `kwinrc`, `kcminputrc` or
//! `kglobalshortcutsrc` key disables them, and Plasma 6.x ships no settings
//! page for them. The daemon therefore either coexists (both react) or takes
//! the device away from KWin for the duration of a multi-finger gesture via
//! the `EVIOCGRAB` shield (see [`crate::config::Interference`] and the
//! listener's shield integration).
//!
//! This module reports the *conflicts*: bindings in the user's config that
//! KWin will also react to, plus a small environment probe for diagnostics.

use std::process::Command;

use crate::config::{Config, Direction};

/// KWin's built-in touchpad gestures (finger count, direction), source-verified
/// against KWin 6.x. 3F up/down switch desktops vertically, 3F/4F left/right
/// switch desktops horizontally, 4F up opens the Overview and 4F down the Grid.
pub const KWIN_GESTURES: &[(&str, u8, Direction)] = &[
    ("swipe", 3, Direction::Left),
    ("swipe", 3, Direction::Right),
    ("swipe", 4, Direction::Left),
    ("swipe", 4, Direction::Right),
    ("swipe", 3, Direction::Up),
    ("swipe", 3, Direction::Down),
    ("swipe", 4, Direction::Up),
    ("swipe", 4, Direction::Down),
];

/// Human-readable description of what KWin does for a given gesture.
pub fn kwin_action(fingers: u8, direction: Direction) -> &'static str {
    match (fingers, direction) {
        (3, Direction::Left) | (4, Direction::Left) => "switch one desktop to the left",
        (3, Direction::Right) | (4, Direction::Right) => "switch one desktop to the right",
        (3, Direction::Up) => "switch one desktop up",
        (3, Direction::Down) => "switch one desktop down",
        (4, Direction::Up) => "open the Overview",
        (4, Direction::Down) => "open the Desktop Grid",
        _ => "react",
    }
}

/// Every configured binding (global or per-app) that KWin will also react to.
///
/// With the default `coexist` interference mode both actions fire; in `shield`
/// mode the daemon grabs the touchpad first and KWin never sees the gesture.
pub fn conflicts(config: &Config) -> Vec<String> {
    let mut found = Vec::new();
    for &(kind, fingers, direction) in KWIN_GESTURES {
        let mut scope = String::new();
        let bound = if config.resolve(kind, fingers, direction).is_some() {
            scope.push_str("global ");
            true
        } else if config
            .context
            .values()
            .any(|ctx| ctx.resolve(kind, fingers, direction).is_some())
        {
            scope.push_str("app-context ");
            true
        } else {
            false
        };
        if bound {
            found.push(format!(
                "{scope}{fingers}-finger {kind} {direction} (KWin will {})",
                kwin_action(fingers, direction)
            ));
        }
    }
    found
}

/// The running KWin version string (e.g. `kwin 6.8.2`), if available.
pub fn kwin_version() -> Option<String> {
    let out = Command::new("kwin_wayland")
        .arg("--version")
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let version = String::from_utf8_lossy(&out.stdout).trim().to_owned();
    (!version.is_empty()).then_some(version)
}

/// The `XDG_SESSION_TYPE` value (`wayland`, `x11`, ...), if set.
pub fn session_type() -> Option<String> {
    std::env::var("XDG_SESSION_TYPE")
        .ok()
        .filter(|s| !s.is_empty())
}

/// A compact diagnostics summary for the manager / startup logs.
pub fn environment_summary() -> String {
    let kwin = kwin_version().unwrap_or_else(|| "kwin (unknown version)".to_owned());
    let session = session_type().unwrap_or_else(|| "unknown session".to_owned());
    format!("{kwin}, {session} session")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Directions, SwipeAction};

    fn set_dir(dirs: &mut Directions, direction: Direction, action: SwipeAction) {
        match direction {
            Direction::Up => dirs.up = Some(action),
            Direction::Down => dirs.down = Some(action),
            Direction::Left => dirs.left = Some(action),
            Direction::Right => dirs.right = Some(action),
            Direction::In => dirs.in_dir = Some(action),
            Direction::Out => dirs.out = Some(action),
            Direction::Clockwise => dirs.clockwise = Some(action),
            Direction::Counterclockwise => dirs.counterclockwise = Some(action),
        }
    }

    fn swipe_config_with(fingers: u8, direction: Direction) -> Config {
        let mut config = Config::default();
        let mut directions = Directions::default();
        set_dir(
            &mut directions,
            direction,
            SwipeAction {
                command: Some("true".to_owned()),
                ..SwipeAction::default()
            },
        );
        config.swipe.insert(fingers, directions);
        config
    }

    #[test]
    fn empty_config_has_no_conflicts() {
        assert!(conflicts(&Config::default()).is_empty());
    }

    #[test]
    fn kwin_overlapping_bindings_are_reported() {
        // 3F left is KWin's "switch desktop left".
        let config = swipe_config_with(3, Direction::Left);
        let report = conflicts(&config);
        assert_eq!(report.len(), 1);
        assert!(report[0].contains("3-finger swipe left"));
        assert!(report[0].contains("switch one desktop to the left"));
    }

    #[test]
    fn free_gestures_are_not_conflicts() {
        // 3F pinch is not a KWin gesture.
        let mut config = Config::default();
        let mut pinch_dirs = Directions::default();
        set_dir(
            &mut pinch_dirs,
            Direction::In,
            SwipeAction {
                command: Some("true".to_owned()),
                ..SwipeAction::default()
            },
        );
        config.pinch.insert(3, pinch_dirs);
        // A 2F swipe is pointer movement for KWin, not a gesture.
        let mut config2 = swipe_config_with(2, Direction::Left);
        config2.pinch = config.pinch;
        assert!(conflicts(&config2).is_empty());
    }

    #[test]
    fn all_four_swipe_directions_overlap_at_3f() {
        let mut config = Config::default();
        for direction in [
            Direction::Up,
            Direction::Down,
            Direction::Left,
            Direction::Right,
        ] {
            set_dir(
                config.swipe.entry(3).or_default(),
                direction,
                SwipeAction {
                    command: Some("true".to_owned()),
                    ..SwipeAction::default()
                },
            );
        }
        assert_eq!(conflicts(&config).len(), 4);
    }
}
