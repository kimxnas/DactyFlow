//! Shared gesture-board model for interactive configurators (`fusuma-manager`
//! and a future `fusuma-gui`).
//!
//! Exposes a flat list of gesture slots across swipes, pinches, rotations, and
//! holds, supports non-destructive `[ON]`/`[OFF]` toggling via a sidecar stash
//! (`~/.config/fusuma/disabled.yml`), threshold nudging, kind-aware action
//! recommendations, and config backups on save.

use std::collections::BTreeMap;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};

use crate::backup;
use crate::config::{Config, Direction, Directions, HoldActions, SwipeAction};
use crate::kde;
use crate::presets::{ActionMode, ActionProp, CustomAction};

/// Which gesture family a slot belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GestureKind {
    Swipe,
    Pinch,
    Rotate,
    Hold,
}

impl GestureKind {
    pub fn as_str(self) -> &'static str {
        match self {
            GestureKind::Swipe => "swipe",
            GestureKind::Pinch => "pinch",
            GestureKind::Rotate => "rotate",
            GestureKind::Hold => "hold",
        }
    }

    /// Concise trackpad execution hint shown in the inspector pane.
    pub fn guide(self, fingers: u8) -> String {
        match self {
            GestureKind::Swipe => {
                format!("Move {fingers} fingers together along one axis past the travel threshold.")
            }
            GestureKind::Pinch => format!(
                "Spread (out) or pinch (in) {fingers} fingers; supports discrete shortcuts or continuous zoom."
            ),
            GestureKind::Rotate => {
                format!("Twist {fingers} fingers clockwise or counterclockwise (>= ~11 deg).")
            }
            GestureKind::Hold => {
                format!("Rest {fingers} fingers still (<5% travel) for 420 ms to fire once.")
            }
        }
    }
}

/// One configurable global gesture slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GestureSlot {
    pub kind: GestureKind,
    pub fingers: u8,
    pub direction: Direction,
}

impl GestureSlot {
    /// All global gesture slots exposed in the Custom board.
    pub const ALL: [GestureSlot; 14] = [
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 3,
            direction: Direction::Up,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 3,
            direction: Direction::Down,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 3,
            direction: Direction::Left,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 3,
            direction: Direction::Right,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 4,
            direction: Direction::Up,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 4,
            direction: Direction::Down,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 4,
            direction: Direction::Left,
        },
        GestureSlot {
            kind: GestureKind::Swipe,
            fingers: 4,
            direction: Direction::Right,
        },
        GestureSlot {
            kind: GestureKind::Pinch,
            fingers: 3,
            direction: Direction::In,
        },
        GestureSlot {
            kind: GestureKind::Pinch,
            fingers: 3,
            direction: Direction::Out,
        },
        GestureSlot {
            kind: GestureKind::Rotate,
            fingers: 2,
            direction: Direction::Clockwise,
        },
        GestureSlot {
            kind: GestureKind::Rotate,
            fingers: 2,
            direction: Direction::Counterclockwise,
        },
        GestureSlot {
            kind: GestureKind::Hold,
            fingers: 3,
            direction: Direction::Up,
        },
        GestureSlot {
            kind: GestureKind::Hold,
            fingers: 4,
            direction: Direction::Up,
        },
    ];

    /// Stable identifier used as the key in `~/.config/fusuma/disabled.yml`.
    pub fn key(self) -> String {
        if self.kind == GestureKind::Hold {
            format!("hold:{}", self.fingers)
        } else {
            format!(
                "{}:{}:{}",
                self.kind.as_str(),
                self.fingers,
                self.direction.as_str()
            )
        }
    }

    /// Human-readable label for list views.
    pub fn label(self) -> String {
        match (self.kind, self.direction) {
            (GestureKind::Hold, _) => format!("{}F Hold", self.fingers),
            (GestureKind::Swipe, Direction::Up) => format!("{}F Swipe Up", self.fingers),
            (GestureKind::Swipe, Direction::Down) => format!("{}F Swipe Down", self.fingers),
            (GestureKind::Swipe, Direction::Left) => format!("{}F Swipe Left", self.fingers),
            (GestureKind::Swipe, Direction::Right) => format!("{}F Swipe Right", self.fingers),
            (GestureKind::Pinch, Direction::In) => format!("{}F Pinch In", self.fingers),
            (GestureKind::Pinch, Direction::Out) => format!("{}F Pinch Out", self.fingers),
            (GestureKind::Rotate, Direction::Clockwise) => format!("{}F Rotate CW", self.fingers),
            (GestureKind::Rotate, Direction::Counterclockwise) => {
                format!("{}F Rotate CCW", self.fingers)
            }
            _ => format!(
                "{}F {} {}",
                self.fingers,
                self.kind.as_str(),
                self.direction.as_str()
            ),
        }
    }

    /// Built-in KWin behavior for this slot if KWin also binds it.
    pub fn kwin_overlap(self) -> Option<&'static str> {
        if self.kind == GestureKind::Swipe && (self.fingers == 3 || self.fingers == 4) {
            Some(kde::kwin_action(self.fingers, self.direction))
        } else {
            None
        }
    }
}

/// Category filter for the Custom gesture board.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlotFilter {
    All,
    Swipe3,
    Swipe4,
    PinchRotate,
    Hold,
}

impl SlotFilter {
    pub const ALL: [SlotFilter; 5] = [
        SlotFilter::All,
        SlotFilter::Swipe3,
        SlotFilter::Swipe4,
        SlotFilter::PinchRotate,
        SlotFilter::Hold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            SlotFilter::All => "All",
            SlotFilter::Swipe3 => "3F Swipe",
            SlotFilter::Swipe4 => "4F Swipe",
            SlotFilter::PinchRotate => "Pinch & Rotate",
            SlotFilter::Hold => "Hold",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|f| *f == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn slots(self) -> Vec<GestureSlot> {
        GestureSlot::ALL
            .into_iter()
            .filter(|slot| match self {
                SlotFilter::All => true,
                SlotFilter::Swipe3 => slot.kind == GestureKind::Swipe && slot.fingers == 3,
                SlotFilter::Swipe4 => slot.kind == GestureKind::Swipe && slot.fingers == 4,
                SlotFilter::PinchRotate => {
                    matches!(slot.kind, GestureKind::Pinch | GestureKind::Rotate)
                }
                SlotFilter::Hold => slot.kind == GestureKind::Hold,
            })
            .collect()
    }
}

/// Outcome of toggling a gesture slot on or off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToggleOutcome {
    Enabled,
    Disabled,
    NeedsAction,
}

/// Editable gesture configuration plus stashed disabled bindings.
#[derive(Debug, Clone)]
pub struct GestureBoard {
    pub config: Config,
    pub stashed: BTreeMap<String, SwipeAction>,
    pub dirty: bool,
}

impl GestureBoard {
    pub fn new(config: Config, stashed: BTreeMap<String, SwipeAction>) -> Self {
        GestureBoard {
            config,
            stashed,
            dirty: false,
        }
    }

    pub fn disabled_stash_path() -> PathBuf {
        Config::default_config_dir().join("disabled.yml")
    }

    /// Load `~/.config/fusuma/config.yml` and `~/.config/fusuma/disabled.yml`,
    /// falling back to empty defaults when either file is missing or invalid.
    pub fn load_default() -> Self {
        let config_path = Config::default_path();
        let config = if config_path.exists() {
            Config::load(&config_path).unwrap_or_default()
        } else {
            Config::default()
        };
        let stash_path = Self::disabled_stash_path();
        let mut stashed: BTreeMap<String, SwipeAction> = if stash_path.exists() {
            std::fs::read_to_string(&stash_path)
                .ok()
                .and_then(|s| serde_yaml::from_str(&s).ok())
                .unwrap_or_default()
        } else {
            BTreeMap::new()
        };
        // Active config wins if the same slot exists in both files.
        for slot in GestureSlot::ALL {
            if get_slot(&config, slot).is_some() {
                stashed.remove(&slot.key());
            }
        }
        GestureBoard::new(config, stashed)
    }

    /// Replace gesture maps and app contexts from a preset while preserving
    /// the user's KWin interference settings.
    pub fn apply_preset(&mut self, preset: Config) {
        self.config.swipe = preset.swipe;
        self.config.pinch = preset.pinch;
        self.config.rotate = preset.rotate;
        self.config.hold = preset.hold;
        self.config.context = preset.context;
        for slot in GestureSlot::ALL {
            if self.is_enabled(slot) {
                self.stashed.remove(&slot.key());
            }
        }
        self.dirty = true;
    }

    pub fn get(&self, slot: GestureSlot) -> Option<&SwipeAction> {
        get_slot(&self.config, slot)
    }

    pub fn stashed(&self, slot: GestureSlot) -> Option<&SwipeAction> {
        self.stashed.get(&slot.key())
    }

    pub fn is_enabled(&self, slot: GestureSlot) -> bool {
        self.get(slot).is_some()
    }

    /// Toggle a slot `[ON]` <-> `[OFF]`, keeping its binding in `stashed` when
    /// turned off so turning it back on restores the exact action & threshold.
    pub fn toggle(&mut self, slot: GestureSlot) -> ToggleOutcome {
        let key = slot.key();
        if let Some(active) = take_slot(&mut self.config, slot) {
            self.stashed.insert(key, active);
            self.dirty = true;
            return ToggleOutcome::Disabled;
        }
        if let Some(saved) = self.stashed.remove(&key) {
            set_slot(&mut self.config, slot, Some(saved));
            self.dirty = true;
            return ToggleOutcome::Enabled;
        }
        ToggleOutcome::NeedsAction
    }

    /// Assign or clear a binding for `slot`.
    pub fn set_action(&mut self, slot: GestureSlot, action: Option<SwipeAction>) {
        let key = slot.key();
        match action {
            Some(act) => {
                self.stashed.remove(&key);
                set_slot(&mut self.config, slot, Some(act));
            }
            None => {
                self.stashed.remove(&key);
                set_slot(&mut self.config, slot, None);
            }
        }
        self.dirty = true;
    }

    /// Effective threshold for `slot` (whether active or stashed).
    pub fn effective_threshold(&self, slot: GestureSlot) -> Option<f64> {
        self.get(slot)
            .or_else(|| self.stashed(slot))
            .map(SwipeAction::threshold)
    }

    /// Adjust the threshold of an active or stashed binding by `delta`, clamped
    /// to `0.01..=1.0`.
    pub fn adjust_threshold(&mut self, slot: GestureSlot, delta: f64) -> Option<f64> {
        let current = self.effective_threshold(slot)?;
        let next = ((current + delta).clamp(0.01, 1.0) * 100.0).round() / 100.0;
        self.apply_threshold(slot, next);
        Some(next)
    }

    /// Set an explicit threshold in `0.01..=1.0` on an active or stashed slot.
    pub fn set_threshold(&mut self, slot: GestureSlot, threshold: f64) -> Result<f64> {
        if !(0.01..=1.0).contains(&threshold) {
            bail!("threshold must be between 0.01 and 1.0");
        }
        let rounded = (threshold * 100.0).round() / 100.0;
        if self.effective_threshold(slot).is_none() {
            bail!("bind an action before setting a threshold");
        }
        self.apply_threshold(slot, rounded);
        Ok(rounded)
    }

    fn apply_threshold(&mut self, slot: GestureSlot, value: f64) {
        if let Some(action) = get_slot_mut(&mut self.config, slot) {
            set_action_threshold(action, value);
            self.dirty = true;
            return;
        }
        if let Some(action) = self.stashed.get_mut(&slot.key()) {
            set_action_threshold(action, value);
            self.dirty = true;
        }
    }

    /// Persist `config.yml` (with automatic backup) and `disabled.yml`.
    pub fn save_default(&mut self) -> Result<()> {
        let path = Config::default_path();
        if path.exists() {
            backup::backup_config(10).context("failed to back up config")?;
        }
        self.config.save_default()?;

        let stash_path = Self::disabled_stash_path();
        if self.stashed.is_empty() {
            if stash_path.exists() {
                let _ = std::fs::remove_file(&stash_path);
            }
        } else {
            if let Some(parent) = stash_path.parent() {
                std::fs::create_dir_all(parent)
                    .with_context(|| format!("failed to create {}", parent.display()))?;
            }
            let yaml =
                serde_yaml::to_string(&self.stashed).context("failed to serialize disabled.yml")?;
            std::fs::write(&stash_path, yaml)
                .with_context(|| format!("failed to write {}", stash_path.display()))?;
        }
        self.dirty = false;
        Ok(())
    }
}

/// Produce a short, human-readable label for a `SwipeAction`.
pub fn describe_action(action: &SwipeAction, catalog: &[CustomAction]) -> String {
    let is_cont = action.is_continuous();
    for entry in catalog {
        let mode_matches = (entry.mode == ActionMode::Continuous) == is_cont;
        if !mode_matches {
            continue;
        }
        let payload_matches = match entry.prop {
            ActionProp::Command => action.command() == Some(entry.payload.as_str()),
            ActionProp::SendKey => action.sendkey() == Some(entry.payload.as_str()),
            ActionProp::KeyPress => action.keypress() == Some(entry.payload.as_str()),
            ActionProp::ViewToggle => {
                !is_cont && action.view_toggle() == Some(entry.payload.as_str())
            }
        };
        if payload_matches {
            return entry.label.clone();
        }
    }
    if let Some(dir) = action.view_toggle() {
        return format!("View toggle ({dir})");
    }
    if let Some(keys) = action.sendkey().or_else(|| action.keypress()) {
        return format!("Keys: {keys}");
    }
    if let Some(cmd) = action.command() {
        let trimmed = cmd.trim();
        if let Some(idx) = trimmed.find("string:\"") {
            let rest = &trimmed[idx + 8..];
            if let Some(end) = rest.find('"') {
                return format!("KDE: {}", &rest[..end]);
            }
        }
        if matches!(
            trimmed,
            "vol_up" | "vol_down" | "bri_up" | "bri_down" | "kbd_up" | "kbd_down"
        ) {
            return format!("Slider: {trimmed}");
        }
        if trimmed.chars().count() > 42 {
            let short: String = trimmed.chars().take(39).collect();
            return format!("Cmd: {short}...");
        }
        return format!("Cmd: {trimmed}");
    }
    "Unbound".to_owned()
}

/// Order catalog entries so actions suited to `slot.kind` come first.
pub fn ordered_catalog(slot: GestureSlot, catalog: &[CustomAction]) -> Vec<(usize, bool)> {
    let mut recommended = Vec::new();
    let mut rest = Vec::new();
    for (idx, entry) in catalog.iter().enumerate() {
        let rec = is_recommended(slot.kind, entry);
        if rec {
            recommended.push((idx, true));
        } else {
            rest.push((idx, false));
        }
    }
    recommended.extend(rest);
    recommended
}

fn is_recommended(kind: GestureKind, entry: &CustomAction) -> bool {
    let l = entry.label.as_str();
    match kind {
        GestureKind::Pinch => {
            l.contains("Zoom")
                || l.contains("Overview")
                || l.contains("Grid")
                || l.contains("Show Desktop")
        }
        GestureKind::Rotate => l.contains("Desktop") || l.contains("Tab") || l.contains("Window"),
        GestureKind::Hold => {
            entry.mode == ActionMode::OneShot
                && (l.contains("Overview")
                    || l.contains("Show Desktop")
                    || l.contains("Grid")
                    || l.contains("Mute")
                    || l.contains("Play/Pause")
                    || l.contains("Maximize")
                    || l.contains("Actual Size"))
        }
        GestureKind::Swipe => {
            l.contains("Smart")
                || l.contains("Slider")
                || l.contains("Walk")
                || l.contains("Desktop")
                || l.contains("Tab")
        }
    }
}

fn set_action_threshold(action: &mut SwipeAction, value: f64) {
    if let Some(update) = &mut action.update {
        update.threshold = Some(value);
    } else {
        action.threshold = Some(value);
    }
}

fn get_slot(config: &Config, slot: GestureSlot) -> Option<&SwipeAction> {
    if slot.kind == GestureKind::Hold {
        return config
            .hold
            .get(&slot.fingers)
            .and_then(|h| h.get(slot.direction));
    }
    let map = match slot.kind {
        GestureKind::Pinch => &config.pinch,
        GestureKind::Rotate => &config.rotate,
        _ => &config.swipe,
    };
    map.get(&slot.fingers)?.get(slot.direction)
}

fn get_slot_mut(config: &mut Config, slot: GestureSlot) -> Option<&mut SwipeAction> {
    if slot.kind == GestureKind::Hold {
        let entry = config.hold.get_mut(&slot.fingers)?;
        return entry
            .directions
            .get_mut(slot.direction)
            .or(entry.action.as_mut());
    }
    let map = match slot.kind {
        GestureKind::Pinch => &mut config.pinch,
        GestureKind::Rotate => &mut config.rotate,
        _ => &mut config.swipe,
    };
    map.get_mut(&slot.fingers)?.get_mut(slot.direction)
}

fn set_slot(config: &mut Config, slot: GestureSlot, action: Option<SwipeAction>) {
    if slot.kind == GestureKind::Hold {
        match action {
            Some(act) => {
                config.hold.insert(slot.fingers, HoldActions::any(act));
            }
            None => {
                config.hold.remove(&slot.fingers);
            }
        }
        return;
    }
    let map = match slot.kind {
        GestureKind::Pinch => &mut config.pinch,
        GestureKind::Rotate => &mut config.rotate,
        _ => &mut config.swipe,
    };
    if action.is_none() && !map.contains_key(&slot.fingers) {
        return;
    }
    let dirs = map.entry(slot.fingers).or_default();
    set_dir(dirs, slot.direction, action);
    if dirs.is_empty() {
        map.remove(&slot.fingers);
    }
}

fn take_slot(config: &mut Config, slot: GestureSlot) -> Option<SwipeAction> {
    if slot.kind == GestureKind::Hold {
        let hold = config.hold.remove(&slot.fingers)?;
        return hold.get(slot.direction).cloned();
    }
    let map = match slot.kind {
        GestureKind::Pinch => &mut config.pinch,
        GestureKind::Rotate => &mut config.rotate,
        _ => &mut config.swipe,
    };
    let dirs = map.get_mut(&slot.fingers)?;
    let taken = take_dir(dirs, slot.direction);
    if dirs.is_empty() {
        map.remove(&slot.fingers);
    }
    taken
}

fn set_dir(dirs: &mut Directions, dir: Direction, action: Option<SwipeAction>) {
    match dir {
        Direction::Up => dirs.up = action,
        Direction::Down => dirs.down = action,
        Direction::Left => dirs.left = action,
        Direction::Right => dirs.right = action,
        Direction::In => dirs.in_dir = action,
        Direction::Out => dirs.out = action,
        Direction::Clockwise => dirs.clockwise = action,
        Direction::Counterclockwise => dirs.counterclockwise = action,
    }
}

fn take_dir(dirs: &mut Directions, dir: Direction) -> Option<SwipeAction> {
    match dir {
        Direction::Up => dirs.up.take(),
        Direction::Down => dirs.down.take(),
        Direction::Left => dirs.left.take(),
        Direction::Right => dirs.right.take(),
        Direction::In => dirs.in_dir.take(),
        Direction::Out => dirs.out.take(),
        Direction::Clockwise => dirs.clockwise.take(),
        Direction::Counterclockwise => dirs.counterclockwise.take(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets;

    #[test]
    fn toggle_off_and_on_preserves_action_and_prunes_empty_blocks() {
        let mut board = GestureBoard::new(presets::windows_classic(), BTreeMap::new());
        let slot = GestureSlot::ALL
            .into_iter()
            .find(|s| s.kind == GestureKind::Pinch && s.direction == Direction::Out)
            .unwrap();

        assert!(board.is_enabled(slot));
        let original_cmd = board
            .get(slot)
            .and_then(|a| a.command())
            .unwrap()
            .to_owned();

        assert_eq!(board.toggle(slot), ToggleOutcome::Disabled);
        assert!(!board.is_enabled(slot));
        assert!(board.stashed(slot).is_some());
        assert!(board.dirty);

        // Toggle the other 3F pinch off too -> `pinch:` map becomes empty.
        let pinch_in = GestureSlot::ALL
            .into_iter()
            .find(|s| s.kind == GestureKind::Pinch && s.direction == Direction::In)
            .unwrap();
        assert_eq!(board.toggle(pinch_in), ToggleOutcome::Disabled);
        assert!(board.config.pinch.is_empty());

        // Toggling back ON restores the exact command and removes the stash entry.
        assert_eq!(board.toggle(slot), ToggleOutcome::Enabled);
        assert!(board.is_enabled(slot));
        assert!(board.stashed(slot).is_none());
        assert_eq!(
            board.get(slot).and_then(|a| a.command()),
            Some(original_cmd.as_str())
        );
    }

    #[test]
    fn toggling_unbound_slot_requests_action() {
        let mut board = GestureBoard::new(Config::default(), BTreeMap::new());
        let hold_3f = GestureSlot::ALL
            .into_iter()
            .find(|s| s.kind == GestureKind::Hold && s.fingers == 3)
            .unwrap();
        assert_eq!(board.toggle(hold_3f), ToggleOutcome::NeedsAction);
    }

    #[test]
    fn hold_slot_serializes_as_bare_fusuma_yaml() {
        let mut board = GestureBoard::new(Config::default(), BTreeMap::new());
        let hold_3f = GestureSlot::ALL
            .into_iter()
            .find(|s| s.kind == GestureKind::Hold && s.fingers == 3)
            .unwrap();
        board.set_action(
            hold_3f,
            Some(SwipeAction {
                command: Some("echo hold".into()),
                threshold: Some(0.25),
                ..SwipeAction::default()
            }),
        );
        let yaml = board.config.to_yaml().expect("serialize");
        let reparsed: Config = serde_yaml::from_str(&yaml).expect("parse");
        assert_eq!(
            reparsed
                .resolve_action(None, "hold", 3, Direction::Down)
                .and_then(|a| a.command()),
            Some("echo hold")
        );
    }

    #[test]
    fn threshold_adjustment_clamps_and_validates() {
        let mut board = GestureBoard::new(presets::windows_classic(), BTreeMap::new());
        let slot = GestureSlot::ALL[0];
        assert_eq!(board.adjust_threshold(slot, -0.50), Some(0.01));
        assert_eq!(board.adjust_threshold(slot, 2.00), Some(1.00));
        assert!(board.set_threshold(slot, 0.0).is_err());
        assert!(board.set_threshold(slot, 1.5).is_err());
        assert_eq!(board.set_threshold(slot, 0.24).unwrap(), 0.24);
    }

    #[test]
    fn slot_filters_cover_all_fourteen_slots() {
        let sum = SlotFilter::Swipe3.slots().len()
            + SlotFilter::Swipe4.slots().len()
            + SlotFilter::PinchRotate.slots().len()
            + SlotFilter::Hold.slots().len();
        assert_eq!(SlotFilter::All.slots().len(), 14);
        assert_eq!(sum, 14);
    }

    #[test]
    fn describe_action_resolves_catalog_labels() {
        let catalog = presets::custom_catalog();
        let overview = SwipeAction {
            command: Some(presets::kwin_command("Overview")),
            ..SwipeAction::default()
        };
        assert_eq!(
            describe_action(&overview, &catalog),
            "KDE Overview (Mission Control)"
        );
    }
}
