//! v2 → v3 config normalisation.
//!
//! Fusuma v2 configs describe volume gestures as a *discrete* command:
//!
//! ```yaml
//! swipe:
//!   4:
//!     left:
//!       command: "slider_ctl.sh vol_down"
//! ```
//!
//! v3 semantics (and this daemon) treat the same intent as a *continuous*
//! `update:` binding, which is re-fired while the fingers move and therefore
//! reacts to velocity instead of firing once per swipe. [`normalize`] rewrites
//! such bindings in place, collapses direction-keyed `hold:` blocks to the bare
//! form Fusuma documents, and drops gesture blocks that bind nothing.
//!
//! Nothing is guessed: every rewrite is reported, and the caller decides whether
//! to write the result (`fusuma-manager --migrate [--dry-run]`).

use std::collections::BTreeMap;

use anyhow::{Context, Result};

use crate::backup;
use crate::config::{Config, Direction, Directions, HoldActions, SwipeAction, UpdateAction};

/// Slider tokens understood by the dispatcher (`dispatcher::slider_from_command`).
const SLIDER_TOKENS: [&str; 8] = [
    "vol_up",
    "vol_down",
    "bri_up",
    "bri_down",
    "brightness_up",
    "brightness_down",
    "kbd_up",
    "kbd_down",
];

/// Threshold/interval a migrated continuous slider starts with (~40 Hz).
const CONTINUOUS_THRESHOLD: f64 = 0.03;
const CONTINUOUS_INTERVAL: f64 = 0.025;

/// The outcome of a migration: the normalised config plus a human-readable log.
#[derive(Debug, Clone)]
pub struct Report {
    pub config: Config,
    pub changes: Vec<String>,
}

impl Report {
    /// `true` when the config was already in the v3 layout.
    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }
}

/// Normalise `config` into the v3 layout.
pub fn normalize(config: &Config) -> Report {
    let mut out = Config {
        context: BTreeMap::new(),
        swipe: config.swipe.clone(),
        pinch: config.pinch.clone(),
        rotate: config.rotate.clone(),
        hold: config.hold.clone(),
        interference: config.interference.clone(),
        extra: config.extra.clone(),
    };
    let mut changes = Vec::new();

    for (app, ctx) in &config.context {
        let mut migrated = ctx.clone();
        let before = changes.len();
        rewrite_map(
            &mut migrated.swipe,
            &format!("context[{app}].swipe"),
            &mut changes,
        );
        rewrite_map(
            &mut migrated.pinch,
            &format!("context[{app}].pinch"),
            &mut changes,
        );
        rewrite_map(
            &mut migrated.rotate,
            &format!("context[{app}].rotate"),
            &mut changes,
        );
        rewrite_hold(
            &mut migrated.hold,
            &format!("context[{app}].hold"),
            &mut changes,
        );
        let binds_nothing = migrated.swipe.is_empty()
            && migrated.pinch.is_empty()
            && migrated.rotate.is_empty()
            && migrated.hold.is_empty();
        if binds_nothing {
            if changes.len() == before {
                changes.push(format!("removed empty context block '{app}'"));
            }
            continue;
        }
        out.context.insert(app.clone(), migrated);
    }

    rewrite_map(&mut out.swipe, "swipe", &mut changes);
    rewrite_map(&mut out.pinch, "pinch", &mut changes);
    rewrite_map(&mut out.rotate, "rotate", &mut changes);
    rewrite_hold(&mut out.hold, "hold", &mut changes);

    Report {
        config: out,
        changes,
    }
}

/// Load `~/.config/fusuma/config.yml`, normalise it, back it up and rewrite it.
///
/// With `dry_run` the file is left untouched and only the report is returned.
pub fn migrate_default(dry_run: bool) -> Result<Vec<String>> {
    let path = Config::default_path();
    if !path.exists() {
        anyhow::bail!("no config.yml at {}", path.display());
    }
    let config =
        Config::load(&path).with_context(|| format!("failed to read {}", path.display()))?;
    let report = normalize(&config);
    if report.is_empty() || dry_run {
        return Ok(report.changes);
    }

    backup::backup_config(10).context("failed to back up config")?;
    report
        .config
        .save_default()
        .context("failed to write migrated config")?;

    let mut changes = report.changes;
    changes.push(format!("wrote {}", path.display()));
    Ok(changes)
}

fn rewrite_map(map: &mut BTreeMap<u8, Directions>, label: &str, changes: &mut Vec<String>) {
    for (fingers, dirs) in map.iter_mut() {
        if let Some(replacement) = promote_directions(dirs, *fingers, label, changes) {
            *dirs = replacement;
        }
    }
    map.retain(|_, dirs| !dirs.is_empty());
}

/// Rewrite every direction of `dirs`; `None` when nothing had to change.
fn promote_directions(
    dirs: &Directions,
    fingers: u8,
    label: &str,
    changes: &mut Vec<String>,
) -> Option<Directions> {
    let mut out = dirs.clone();
    let mut touched = false;

    for direction in Direction::ALL {
        let Some(action) = dirs.get(direction) else {
            continue;
        };
        let path = format!("{label} {fingers}F {direction}");
        let Some(replacement) = promote_action(action, &path, changes) else {
            continue;
        };
        touched = true;
        match direction {
            Direction::Up => out.up = replacement,
            Direction::Down => out.down = replacement,
            Direction::Left => out.left = replacement,
            Direction::Right => out.right = replacement,
            Direction::In => out.in_dir = replacement,
            Direction::Out => out.out = replacement,
            Direction::Clockwise => out.clockwise = replacement,
            Direction::Counterclockwise => out.counterclockwise = replacement,
        }
    }

    touched.then_some(out)
}

/// Promote a discrete slider command into a continuous `update:` block.
///
/// Returns `Some(replacement)` when the action was rewritten.
fn promote_action(
    action: &SwipeAction,
    path: &str,
    changes: &mut Vec<String>,
) -> Option<Option<SwipeAction>> {
    if action.update.is_none() {
        let token = slider_token(action.command())?;
        changes.push(format!(
            "{path}: discrete '{token}' -> continuous update: block"
        ));
        return Some(Some(SwipeAction {
            update: Some(UpdateAction {
                command: Some(token.to_owned()),
                threshold: action.threshold.or(Some(CONTINUOUS_THRESHOLD)),
                interval: action.interval.or(Some(CONTINUOUS_INTERVAL)),
                ..UpdateAction::default()
            }),
            ..SwipeAction::default()
        }));
    }

    // `update:` wins at runtime, so a discrete payload next to it is dead weight.
    if action.command.is_some()
        || action.sendkey.is_some()
        || action.keypress.is_some()
        || action.view_toggle.is_some()
    {
        changes.push(format!(
            "{path}: dropped discrete payload shadowed by update:"
        ));
        return Some(Some(SwipeAction {
            update: action.update.clone(),
            ..SwipeAction::default()
        }));
    }
    None
}

/// Collapse a direction-keyed `hold:` block to the bare Fusuma form.
fn rewrite_hold(map: &mut BTreeMap<u8, HoldActions>, label: &str, changes: &mut Vec<String>) {
    for (fingers, hold) in map.iter_mut() {
        if hold.action.is_some() {
            if !hold.directions.is_empty() {
                changes.push(format!(
                    "{label} {fingers}F: dropped direction keys shadowed by the bare action"
                ));
                hold.directions = Directions::default();
            }
            continue;
        }
        // Every direction binds the same action -> the bare form is equivalent.
        let mut iter = Direction::ALL
            .into_iter()
            .filter_map(|d| hold.directions.get(d).map(|a| (d, a)));
        let Some((_, first)) = iter.next() else {
            continue;
        };
        if iter.all(|(_, action)| actions_equal(action, first)) {
            changes.push(format!(
                "{label} {fingers}F: direction-keyed block -> bare action"
            ));
            hold.action = Some(first.clone());
            hold.directions = Directions::default();
        }
    }
    map.retain(|_, hold| !hold.is_empty());
}

fn actions_equal(a: &SwipeAction, b: &SwipeAction) -> bool {
    let same_update = match (&a.update, &b.update) {
        (None, None) => true,
        (Some(x), Some(y)) => {
            x.command == y.command
                && x.sendkey == y.sendkey
                && x.keypress == y.keypress
                && x.threshold == y.threshold
                && x.interval == y.interval
        }
        _ => false,
    };
    a.command == b.command
        && a.sendkey == b.sendkey
        && a.keypress == b.keypress
        && a.view_toggle == b.view_toggle
        && a.threshold == b.threshold
        && a.interval == b.interval
        && same_update
}

/// The slider token a legacy command resolves to, if any.
///
/// Accepts both `slider_ctl.sh vol_up` (the Bash helper) and a bare `vol_up`.
fn slider_token(command: Option<&str>) -> Option<&str> {
    let command = command?;
    let last = command.split_whitespace().next_back()?;
    let mentions_slider_helper =
        command.contains("slider_ctl.sh") || !command.contains(char::is_whitespace);
    if !mentions_slider_helper {
        return None;
    }
    SLIDER_TOKENS.iter().find(|token| **token == last).copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaml(text: &str) -> Config {
        serde_yaml::from_str(text).expect("parse config")
    }

    #[test]
    fn discrete_slider_becomes_continuous() {
        let cfg = yaml(
            "swipe:\n  4:\n    left:\n      command: \"/home/u/.config/fusuma/slider_ctl.sh vol_down\"\n      threshold: 0.3\n",
        );
        let report = normalize(&cfg);
        let action = report.config.swipe[&4].left.as_ref().expect("binding");
        assert!(action.is_continuous(), "expected an update: block");
        assert_eq!(action.command(), Some("vol_down"));
        assert_eq!(action.interval(), 0.025);
        assert_eq!(report.changes.len(), 1);
        assert!(report.changes[0].contains("continuous"));
    }

    #[test]
    fn bare_slider_token_is_also_promoted() {
        let cfg = yaml("swipe:\n  3:\n    right:\n      command: vol_up\n");
        let report = normalize(&cfg);
        let action = report.config.swipe[&3].right.as_ref().expect("binding");
        assert!(action.is_continuous());
        assert_eq!(action.threshold(), 0.03);
    }

    #[test]
    fn non_slider_commands_are_left_alone() {
        let cfg = yaml("swipe:\n  3:\n    up:\n      command: \"wtype -k Left\"\n");
        let report = normalize(&cfg);
        assert!(report.is_empty(), "{:?}", report.changes);
        assert!(
            !report.config.swipe[&3]
                .up
                .as_ref()
                .expect("binding")
                .is_continuous()
        );
    }

    #[test]
    fn direction_keyed_hold_collapses_to_bare() {
        let cfg = yaml(
            "hold:\n  4:\n    up:\n      command: \"notify-send hi\"\n    down:\n      command: \"notify-send hi\"\n",
        );
        let report = normalize(&cfg);
        let hold = report.config.hold.get(&4).expect("hold");
        assert_eq!(
            hold.action.as_ref().and_then(|a| a.command()),
            Some("notify-send hi")
        );
        assert!(hold.directions.is_empty());
        assert_eq!(report.changes.len(), 1);
    }

    #[test]
    fn distinct_hold_directions_are_preserved() {
        let cfg = yaml(
            "hold:\n  4:\n    up:\n      command: \"notify-send one\"\n    down:\n      command: \"notify-send two\"\n",
        );
        let report = normalize(&cfg);
        let hold = report.config.hold.get(&4).expect("hold");
        assert!(
            hold.action.is_none(),
            "conflicting actions must not collapse"
        );
        assert!(hold.directions.up.is_some() && hold.directions.down.is_some());
        assert!(report.is_empty(), "{:?}", report.changes);
    }

    #[test]
    fn empty_gesture_blocks_are_dropped() {
        let cfg = yaml("swipe:\n  3:\n    up:\n      command: \"notify-send hi\"\n  4: {}\n");
        let report = normalize(&cfg);
        assert!(!report.config.swipe.contains_key(&4));
        assert!(report.config.swipe.contains_key(&3));
    }

    #[test]
    fn redundant_discrete_payload_under_update_is_dropped() {
        let cfg = yaml(
            "swipe:\n  4:\n    left:\n      command: \"echo shadowed\"\n      update:\n        command: vol_down\n        interval: 0.05\n",
        );
        let report = normalize(&cfg);
        let action = report.config.swipe[&4].left.as_ref().expect("binding");
        assert!(action.command.is_none());
        assert_eq!(action.command(), Some("vol_down"));
        assert_eq!(action.interval(), 0.05);
        assert_eq!(report.changes.len(), 1);
    }

    #[test]
    fn migration_is_idempotent_and_keeps_resolution() {
        let cfg = yaml(
            "swipe:\n  4:\n    left:\n      command: \"slider_ctl.sh vol_down\"\nhold:\n  4:\n    command: \"notify-send hi\"\n",
        );
        let once = normalize(&cfg);
        let twice = normalize(&once.config);
        assert!(twice.is_empty(), "{:?}", twice.changes);
        assert_eq!(
            once.config.to_yaml().expect("yaml"),
            twice.config.to_yaml().expect("yaml")
        );
        assert!(
            once.config
                .resolve_action(None, "swipe", 4, Direction::Left)
                .is_some()
        );
    }

    #[test]
    fn per_app_blocks_are_normalised_too() {
        let cfg = yaml(
            "context:\n  firefox:\n    swipe:\n      3:\n        left:\n          command: bri_up\n",
        );
        let report = normalize(&cfg);
        let ctx = report.config.context.get("firefox").expect("context");
        assert!(
            ctx.swipe[&3]
                .left
                .as_ref()
                .expect("binding")
                .is_continuous()
        );
        assert_eq!(report.changes.len(), 1);
        assert!(report.changes[0].contains("context[firefox]"));
    }
}
