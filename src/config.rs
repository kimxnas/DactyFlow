//! Configuration types for `config.yml` and `slider.conf`.
//!
//! Loads the standard Fusuma gesture layout from `~/.config/fusuma/config.yml`
//! and the optional kinetic-scrolling physics from `~/.config/fusuma/slider.conf`
//! (a legacy Bash `KEY="value"` file shared with the original tooling).
//!
//! The Fusuma YAML schema maps a gesture kind (`swipe`, `pinch`, `rotate`) to a
//! finger count (`3`, `4`, ...) to a direction (`up`, `down`, `left`, `right`).
//! Each direction may carry a *discrete* action (top-level `command`, `sendkey`
//! or `keypress`) or a *continuous* action (an `update:` block re-triggered at
//! `interval` seconds while the fingers move).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

/// A swipe direction, matching Fusuma's lowercase YAML keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
    In,
    Out,
    Clockwise,
    Counterclockwise,
}

impl Direction {
    pub const ALL: [Direction; 8] = [
        Direction::Up,
        Direction::Down,
        Direction::Left,
        Direction::Right,
        Direction::In,
        Direction::Out,
        Direction::Clockwise,
        Direction::Counterclockwise,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Direction::Up => "up",
            Direction::Down => "down",
            Direction::Left => "left",
            Direction::Right => "right",
            Direction::In => "in",
            Direction::Out => "out",
            Direction::Clockwise => "clockwise",
            Direction::Counterclockwise => "counterclockwise",
        }
    }
}

impl std::fmt::Display for Direction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The nested payload of a continuous (`update:`) gesture.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UpdateAction {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sendkey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keypress: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<f64>,
}

/// A single gesture binding for one direction.
///
/// Discrete actions carry `command` / `sendkey` / `keypress` / `view_toggle`
/// at the top level; continuous actions carry them inside `update`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SwipeAction {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sendkey: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keypress: Option<String>,
    /// Native state-aware view toggle (`up` | `down`), replacing the legacy
    /// `smart_up.sh` / `smart_down.sh` helpers. No shell, no script lookup.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub view_toggle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub threshold: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub interval: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub update: Option<UpdateAction>,
}

impl SwipeAction {
    /// `true` when this is a continuous `update:` gesture.
    pub fn is_continuous(&self) -> bool {
        self.update.is_some()
    }

    /// The effective command string, preferring the `update` block.
    pub fn command(&self) -> Option<&str> {
        self.update
            .as_ref()
            .and_then(|u| u.command.as_deref())
            .or(self.command.as_deref())
    }

    /// The effective `sendkey` string, preferring the `update` block.
    pub fn sendkey(&self) -> Option<&str> {
        self.update
            .as_ref()
            .and_then(|u| u.sendkey.as_deref())
            .or(self.sendkey.as_deref())
    }

    /// The effective `keypress` string, preferring the `update` block.
    pub fn keypress(&self) -> Option<&str> {
        self.update
            .as_ref()
            .and_then(|u| u.keypress.as_deref())
            .or(self.keypress.as_deref())
    }

    /// The `view_toggle:` direction (`"up"` | `"down"`), if bound.
    pub fn view_toggle(&self) -> Option<&str> {
        self.view_toggle.as_deref()
    }

    /// The effective trigger threshold (normalised distance).
    ///
    /// Continuous gestures default to `0.03`, discrete gestures to `0.3`.
    pub fn threshold(&self) -> f64 {
        let fallback = if self.is_continuous() { 0.03 } else { 0.3 };
        self.update
            .as_ref()
            .and_then(|u| u.threshold)
            .or(self.threshold)
            .unwrap_or(fallback)
    }

    /// The effective sampling interval in seconds (defaults to `0.025` ≈ 40 Hz).
    ///
    /// The dispatcher re-triggers a continuous action at most once per interval;
    /// values below the listener tick (~24 ms) cannot be honoured.
    pub fn interval(&self) -> f64 {
        self.update
            .as_ref()
            .and_then(|u| u.interval)
            .or(self.interval)
            .unwrap_or(0.025)
    }

    /// The effective sampling interval as a `Duration`, clamped to a sane range.
    pub fn interval_duration(&self) -> std::time::Duration {
        std::time::Duration::from_secs_f64(self.interval().clamp(0.005, 2.0))
    }
}

/// The eight direction bindings under a finger count.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Directions {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub up: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub left: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub right: Option<SwipeAction>,
    #[serde(rename = "in", skip_serializing_if = "Option::is_none")]
    pub in_dir: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub out: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub clockwise: Option<SwipeAction>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counterclockwise: Option<SwipeAction>,
}

impl Directions {
    pub fn get(&self, direction: Direction) -> Option<&SwipeAction> {
        match direction {
            Direction::Up => self.up.as_ref(),
            Direction::Down => self.down.as_ref(),
            Direction::Left => self.left.as_ref(),
            Direction::Right => self.right.as_ref(),
            Direction::In => self.in_dir.as_ref(),
            Direction::Out => self.out.as_ref(),
            Direction::Clockwise => self.clockwise.as_ref(),
            Direction::Counterclockwise => self.counterclockwise.as_ref(),
        }
    }

    /// Mutable access to the action bound to `direction`.
    pub fn get_mut(&mut self, direction: Direction) -> Option<&mut SwipeAction> {
        match direction {
            Direction::Up => self.up.as_mut(),
            Direction::Down => self.down.as_mut(),
            Direction::Left => self.left.as_mut(),
            Direction::Right => self.right.as_mut(),
            Direction::In => self.in_dir.as_mut(),
            Direction::Out => self.out.as_mut(),
            Direction::Clockwise => self.clockwise.as_mut(),
            Direction::Counterclockwise => self.counterclockwise.as_mut(),
        }
    }

    /// Iterate over every configured `(direction, action)` pair.
    pub fn entries(&self) -> impl Iterator<Item = (Direction, &SwipeAction)> {
        Direction::ALL
            .into_iter()
            .filter_map(|dir| self.get(dir).map(|action| (dir, action)))
    }

    /// `true` when no direction carries a binding.
    pub fn is_empty(&self) -> bool {
        Direction::ALL.iter().all(|dir| self.get(*dir).is_none())
    }
}

/// A `hold:` binding, which Fusuma accepts in two shapes:
///
/// ```yaml
/// hold:
///   3:
///     command: "..."        # bare action (the common case)
/// ```
///
/// ```yaml
/// hold:
///   3:
///     up: { command: "..." }  # direction-keyed, like swipe/pinch/rotate
/// ```
///
/// A press-and-hold has no direction, so the bare form is the natural one; the
/// direction-keyed form is accepted so a single gesture block can be reused for
/// both `hold:` and `swipe:` without editing.
#[derive(Debug, Clone, Default)]
pub struct HoldActions {
    /// Direction-agnostic action (the bare Fusuma form).
    pub action: Option<SwipeAction>,
    /// Direction-keyed actions.
    pub directions: Directions,
}

impl HoldActions {
    /// A hold binding for any direction.
    pub fn any(action: SwipeAction) -> Self {
        HoldActions {
            action: Some(action),
            directions: Directions::default(),
        }
    }

    /// The binding for a direction, falling back to the bare action.
    ///
    /// A hold has no direction of its own (the listener synthesises `up`), so a
    /// binding keyed under any other direction is still honoured instead of the
    /// gesture being silently dropped.
    pub fn get(&self, direction: Direction) -> Option<&SwipeAction> {
        self.directions
            .get(direction)
            .or(self.action.as_ref())
            .or_else(|| Direction::ALL.iter().find_map(|d| self.directions.get(*d)))
    }

    /// `true` when nothing is bound.
    pub fn is_empty(&self) -> bool {
        self.action.is_none() && self.directions.is_empty()
    }
}

/// The direction keys accepted inside a gesture block.
const DIRECTION_KEYS: [&str; 8] = [
    "up",
    "down",
    "left",
    "right",
    "in",
    "out",
    "clockwise",
    "counterclockwise",
];

impl Serialize for HoldActions {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if self.directions.is_empty() {
            if let Some(action) = &self.action {
                return action.serialize(serializer);
            }
        }
        self.directions.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for HoldActions {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        use serde::de::Error as _;

        let value = serde_yaml::Value::deserialize(deserializer)?;
        match value {
            // `3:` with no body
            serde_yaml::Value::Null => Ok(HoldActions::default()),
            // `3: "dbus-send ..."` — shorthand for a bare command action
            serde_yaml::Value::String(command) => Ok(HoldActions {
                action: Some(SwipeAction {
                    command: Some(command),
                    ..SwipeAction::default()
                }),
                directions: Directions::default(),
            }),
            serde_yaml::Value::Mapping(mapping) => {
                let keyed = mapping
                    .keys()
                    .any(|k| k.as_str().is_some_and(|k| DIRECTION_KEYS.contains(&k)));
                if keyed {
                    let directions: Directions =
                        serde_yaml::from_value(serde_yaml::Value::Mapping(mapping))
                            .map_err(D::Error::custom)?;
                    Ok(HoldActions {
                        action: None,
                        directions,
                    })
                } else {
                    let action: SwipeAction =
                        serde_yaml::from_value(serde_yaml::Value::Mapping(mapping))
                            .map_err(D::Error::custom)?;
                    Ok(HoldActions {
                        action: Some(action),
                        directions: Directions::default(),
                    })
                }
            }
            other => Err(D::Error::custom(format!(
                "a hold binding must be a mapping or a command string, found {}",
                serde_yaml::to_string(&other).unwrap_or_default().trim()
            ))),
        }
    }
}

/// The fully-parsed gesture configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub context: BTreeMap<String, AppContext>,
    pub swipe: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pinch: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rotate: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hold: BTreeMap<u8, HoldActions>,
    /// How the daemon coexists with KWin's built-in touchpad gestures
    /// (the `interference:` block — see [`Interference`]).
    #[serde(skip_serializing_if = "Interference::is_default")]
    pub interference: Interference,
    /// Accept unknown top-level keys (e.g. Fusuma plugin configuration).
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_yaml::Value>,
}

/// Coexistence with KWin's built-in touchpad gestures.
///
/// KWin's touchpad gestures (3F/4F swipe → desktop switch / Overview / Grid)
/// are hardcoded — no `kwinrc` or `kcminputrc` key disables them. Two modes
/// are offered:
///
/// - `coexist` (default): the daemon reacts *and* KWin reacts. Fine when the
///   bound actions do not overlap KWin's fixed gestures.
/// - `shield`: while `min_fingers` or more fingers are down the daemon holds
///   an exclusive `EVIOCGRAB` on the touchpad, so KWin's libinput receives
///   nothing and cannot react. The grab is released the moment the finger
///   count drops below the threshold (with synthetic lift events injected so
///   libinput's contact state stays consistent).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Interference {
    /// `"shield"` or `"coexist"` (anything else is treated as `coexist`).
    pub mode: String,
    /// Finger count at which the shield engages (clamped to 2..=5).
    pub min_fingers: u8,
}

impl Default for Interference {
    fn default() -> Self {
        Interference {
            mode: "coexist".to_owned(),
            min_fingers: 3,
        }
    }
}

impl Interference {
    /// `true` when this is the default `coexist` configuration at 3 fingers.
    pub fn is_default(&self) -> bool {
        !self.shield() && self.min_fingers() == 3
    }

    /// `true` when the exclusive-grab shield is enabled.
    pub fn shield(&self) -> bool {
        self.mode.trim().eq_ignore_ascii_case("shield")
    }

    /// The finger count at which the shield engages, clamped to 2..=5.
    pub fn min_fingers(&self) -> u8 {
        self.min_fingers.clamp(2, 5)
    }
}

/// Per-app gesture bindings, mirroring Fusuma's `context:` / `appmatcher:` schema.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AppContext {
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub swipe: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub pinch: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rotate: BTreeMap<u8, Directions>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub hold: BTreeMap<u8, HoldActions>,
}

impl AppContext {
    /// Resolve a gesture in this app context only.
    pub(crate) fn resolve(
        &self,
        kind: &str,
        fingers: u8,
        direction: Direction,
    ) -> Option<&SwipeAction> {
        match kind {
            "pinch" => self.pinch.get(&fingers).and_then(|d| d.get(direction)),
            "rotate" => self.rotate.get(&fingers).and_then(|d| d.get(direction)),
            "hold" => self.hold.get(&fingers).and_then(|h| h.get(direction)),
            _ => self.swipe.get(&fingers).and_then(|d| d.get(direction)),
        }
    }
}

impl Config {
    pub fn default_config_dir() -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        home.join(".config").join("fusuma")
    }

    pub fn default_path() -> PathBuf {
        Self::default_config_dir().join("config.yml")
    }

    /// Load and parse a `config.yml`.
    pub fn load(path: impl AsRef<Path>) -> Result<Config> {
        let path = path.as_ref();
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        let config: Config = serde_yaml::from_str(&text)
            .with_context(|| format!("failed to parse {}", path.display()))?;
        Ok(config)
    }

    /// Load from the default `~/.config/fusuma/config.yml`, returning `None`
    /// when the file is absent so callers can fall back to the defaults.
    pub fn load_default() -> Result<Option<Config>> {
        let path = Self::default_path();
        if !path.exists() {
            return Ok(None);
        }
        Ok(Some(Self::load(path)?))
    }

    /// Serialize this configuration back to Fusuma-compatible YAML.
    pub fn to_yaml(&self) -> Result<String> {
        serde_yaml::to_string(self).context("failed to serialize config")
    }

    /// Write this configuration to `path`, creating parent directories as needed.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(path, self.to_yaml()?)
            .with_context(|| format!("failed to write {}", path.display()))
    }

    /// Write to the default `~/.config/fusuma/config.yml`.
    pub fn save_default(&self) -> Result<()> {
        self.save(Self::default_path())
    }

    /// Resolve an action, prioritizing the active Wayland app context.
    ///
    /// Precedence is per gesture *kind*: a matching `context:` entry wins, then
    /// the top-level maps. A `context:` block that simply does not mention the
    /// gesture falls through to the global binding rather than swallowing it.
    pub fn resolve_action(
        &self,
        app_class: Option<&str>,
        kind: &str,
        fingers: u8,
        direction: Direction,
    ) -> Option<&SwipeAction> {
        if let Some(app) = app_class {
            if let Some(ctx) = self.context.get(app) {
                if let Some(action) = ctx.resolve(kind, fingers, direction) {
                    return Some(action);
                }
            }
        }
        self.resolve(kind, fingers, direction)
    }

    /// Direction lookup in the top-level (global) gesture maps.
    pub(crate) fn resolve(
        &self,
        kind: &str,
        fingers: u8,
        direction: Direction,
    ) -> Option<&SwipeAction> {
        match kind {
            "pinch" => self.pinch.get(&fingers).and_then(|d| d.get(direction)),
            "rotate" => self.rotate.get(&fingers).and_then(|d| d.get(direction)),
            "hold" => self.hold.get(&fingers).and_then(|h| h.get(direction)),
            _ => self.swipe.get(&fingers).and_then(|d| d.get(direction)),
        }
    }

    /// Total number of configured bindings across every gesture kind.
    pub fn binding_count(&self) -> usize {
        let swipe = self
            .swipe
            .values()
            .map(|d| d.entries().count())
            .sum::<usize>();
        let pinch = self
            .pinch
            .values()
            .map(|d| d.entries().count())
            .sum::<usize>();
        let rotate = self
            .rotate
            .values()
            .map(|d| d.entries().count())
            .sum::<usize>();
        let hold = self
            .hold
            .values()
            .map(|h| h.directions.entries().count() + usize::from(h.action.is_some()))
            .sum::<usize>();
        swipe + pinch + rotate + hold
    }
}

/// Kinetic "momentum" physics tuning, mirroring the legacy `slider.conf`.
///
/// The drag itself is distance-proportional (1:1 finger tracking); these knobs
/// tune the inertial coast after a fast flick, plus the volume cap and unmute.
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
pub struct Physics {
    /// Whether a quick flick coasts after the fingers lift.
    pub momentum: bool,
    /// Legacy base step magnitude in "milli-percent" (1000 = 1.0%). The drag step
    /// is now distance-proportional (1:1), so this only remains for `slider.conf`
    /// round-trip compatibility.
    pub base_step_milli: i64,
    /// Legacy velocity gain, as a percentage. Kept for `slider.conf` round-trip
    /// compatibility; the drag step no longer reads velocity.
    pub vel_gain_pct: i64,
    /// Legacy coast friction (lower = heavier damping), kept for `slider.conf`
    /// round-trip compatibility. The coast now uses iOS-style exponential decay
    /// (`COAST_DECAY_PER_MS`) instead.
    pub friction_pct: i64,
    /// Minimum velocity (milli-percent) required to engage a coast.
    pub flick_threshold_milli: i64,
    /// Coast step duration in seconds (~60 Hz).
    pub coast_frame_sec: f64,
    /// Legacy handoff delay, kept for `slider.conf` round-trip compatibility; the
    /// coast now begins immediately on finger lift.
    pub handoff_gap_sec: f64,
    /// Volume ceiling in percent.
    pub max_volume: u8,
    /// Un-mute automatically when a volume-up step is applied.
    pub auto_unmute_on_up: bool,
}

impl Physics {
    /// The "silky" profile — smooth and balanced.
    pub const SILKY: Physics = Physics {
        momentum: true,
        base_step_milli: 1000,
        vel_gain_pct: 135,
        friction_pct: 84,
        flick_threshold_milli: 1800,
        coast_frame_sec: 0.018,
        handoff_gap_sec: 0.055,
        max_volume: 100,
        auto_unmute_on_up: true,
    };

    /// "airy" — weightless: glides easily (lower flick threshold).
    pub const AIRY: Physics = Physics {
        momentum: true,
        base_step_milli: 1100,
        vel_gain_pct: 165,
        friction_pct: 90,
        flick_threshold_milli: 1500,
        coast_frame_sec: 0.018,
        handoff_gap_sec: 0.055,
        max_volume: 100,
        auto_unmute_on_up: true,
    };

    /// "weighted" — heavy: needs a harder flick to glide (higher threshold).
    pub const WEIGHTED: Physics = Physics {
        momentum: true,
        base_step_milli: 1000,
        vel_gain_pct: 115,
        friction_pct: 74,
        flick_threshold_milli: 2500,
        coast_frame_sec: 0.018,
        handoff_gap_sec: 0.055,
        max_volume: 100,
        auto_unmute_on_up: true,
    };

    /// "linear" — momentum disabled: a pure 1:1 drag with no coast.
    pub const LINEAR: Physics = Physics {
        momentum: false,
        base_step_milli: 1000,
        vel_gain_pct: 115,
        friction_pct: 75,
        flick_threshold_milli: 4000,
        coast_frame_sec: 0.030,
        handoff_gap_sec: 0.055,
        max_volume: 100,
        auto_unmute_on_up: true,
    };

    /// The four built-in presets, in menu order.
    pub fn presets() -> [(&'static str, Physics); 4] {
        [
            ("silky", Self::SILKY),
            ("airy", Self::AIRY),
            ("weighted", Self::WEIGHTED),
            ("linear", Self::LINEAR),
        ]
    }
}

impl Default for Physics {
    fn default() -> Self {
        Self::SILKY
    }
}

impl Physics {
    /// Parse a Bash-style `KEY="value"` file (ignoring comments/blank lines).
    pub fn load_from_file(path: &Path) -> Physics {
        let mut physics = Physics::default();
        let Ok(text) = std::fs::read_to_string(path) else {
            return physics;
        };

        for raw_line in text.lines() {
            let line = raw_line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, rhs)) = line.split_once('=') else {
                continue;
            };
            let key = key.trim().to_ascii_uppercase();
            let rhs = rhs.trim().trim_matches('"').trim_matches('\'');

            match key.as_str() {
                "MOMENTUM_ENABLED" => physics.momentum = rhs == "1",
                "BASE_STEP_MILLI" | "BASE_STEP" => {
                    if let Ok(v) = rhs.parse() {
                        physics.base_step_milli = v;
                    }
                }
                "VEL_GAIN_PCT" | "GAIN" => {
                    if let Ok(v) = rhs.parse() {
                        physics.vel_gain_pct = v;
                    }
                }
                "FRICTION_PCT" | "FRICTION" => {
                    if let Ok(v) = rhs.parse() {
                        physics.friction_pct = v;
                    }
                }
                "FLICK_THRESHOLD_MILLI" | "FLICK_THRESHOLD" => {
                    if let Ok(v) = rhs.parse() {
                        physics.flick_threshold_milli = v;
                    }
                }
                "COAST_FRAME_SEC" => {
                    if let Ok(v) = rhs.parse() {
                        physics.coast_frame_sec = v;
                    }
                }
                "HANDOFF_GAP_SEC" => {
                    if let Ok(v) = rhs.parse() {
                        physics.handoff_gap_sec = v;
                    }
                }
                "MAX_VOLUME" => {
                    if let Ok(v) = rhs.parse() {
                        physics.max_volume = v;
                    }
                }
                "AUTO_UNMUTE_ON_UP" => physics.auto_unmute_on_up = rhs == "1",
                _ => {}
            }
        }
        physics
    }

    /// Load physics from `~/.config/fusuma/slider.conf`, if present.
    pub fn load_default() -> Physics {
        Self::load_from_file(&Config::default_config_dir().join("slider.conf"))
    }
}

/// Volume-feedback behaviour for continuous volume gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SoundMode {
    /// Silent while sliding; a single chime once settled.
    #[default]
    OnStop,
    /// Never play a chime.
    Silent,
    /// Rate-limited soft tick while sliding.
    SoftTick,
    /// Play on every step.
    EveryStep,
}

impl SoundMode {
    pub fn as_str(self) -> &'static str {
        match self {
            SoundMode::OnStop => "on_stop",
            SoundMode::Silent => "silent",
            SoundMode::SoftTick => "soft_tick",
            SoundMode::EveryStep => "every_step",
        }
    }

    pub fn parse(s: &str) -> SoundMode {
        match s {
            "silent" => SoundMode::Silent,
            "soft_tick" => SoundMode::SoftTick,
            "every_step" => SoundMode::EveryStep,
            _ => SoundMode::OnStop,
        }
    }
}

/// The complete contents of `slider.conf` (physics plus profile/audio metadata).
#[derive(Debug, Clone)]
pub struct SliderConfig {
    pub physics: Physics,
    pub profile: String,
    pub sound_mode: SoundMode,
    pub settle_chime_sec: f64,
    pub soft_tick_ms: u64,
}

impl Default for SliderConfig {
    fn default() -> Self {
        SliderConfig {
            physics: Physics::default(),
            profile: "silky".to_owned(),
            sound_mode: SoundMode::OnStop,
            settle_chime_sec: 0.180,
            soft_tick_ms: 180,
        }
    }
}

impl SliderConfig {
    pub fn from_preset(profile: &str, physics: Physics) -> Self {
        SliderConfig {
            physics,
            profile: profile.to_owned(),
            ..SliderConfig::default()
        }
    }

    /// Parse a Bash-style `KEY="value"` slider configuration.
    pub fn load(path: impl AsRef<Path>) -> SliderConfig {
        let path = path.as_ref();
        let mut cfg = SliderConfig {
            physics: Physics::load_from_file(path),
            ..SliderConfig::default()
        };

        if let Ok(text) = std::fs::read_to_string(path) {
            for raw in text.lines() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                let Some((key, value)) = line.split_once('=') else {
                    continue;
                };
                let key = key.trim().to_ascii_uppercase();
                let value = value.trim().trim_matches('"').trim_matches('\'');
                match key.as_str() {
                    "PHYSICS_PROFILE" => cfg.profile = value.to_owned(),
                    "SOUND_MODE" => cfg.sound_mode = SoundMode::parse(value),
                    "SETTLE_CHIME_SEC" => {
                        if let Ok(v) = value.parse() {
                            cfg.settle_chime_sec = v;
                        }
                    }
                    "SOFT_TICK_MS" => {
                        if let Ok(v) = value.parse() {
                            cfg.soft_tick_ms = v;
                        }
                    }
                    _ => {}
                }
            }
        }
        cfg
    }

    pub fn load_default() -> SliderConfig {
        Self::load(Config::default_config_dir().join("slider.conf"))
    }

    /// Render as the legacy Bash `KEY="value"` file.
    pub fn to_conf(&self) -> String {
        let mut out = String::new();
        out.push_str("# Fusuma kinetic slider & audio feedback config\n");
        out.push_str(&format!("PHYSICS_PROFILE=\"{}\"\n", self.profile));
        out.push_str(&format!(
            "MOMENTUM_ENABLED=\"{}\"\n",
            if self.physics.momentum { 1 } else { 0 }
        ));
        out.push_str(&format!(
            "BASE_STEP_MILLI=\"{}\"\n",
            self.physics.base_step_milli
        ));
        out.push_str(&format!("VEL_GAIN_PCT=\"{}\"\n", self.physics.vel_gain_pct));
        out.push_str(&format!("FRICTION_PCT=\"{}\"\n", self.physics.friction_pct));
        out.push_str(&format!(
            "FLICK_THRESHOLD_MILLI=\"{}\"\n",
            self.physics.flick_threshold_milli
        ));
        out.push_str(&format!(
            "COAST_FRAME_SEC=\"{}\"\n",
            self.physics.coast_frame_sec
        ));
        out.push_str(&format!(
            "HANDOFF_GAP_SEC=\"{}\"\n",
            self.physics.handoff_gap_sec
        ));
        out.push_str(&format!("SOUND_MODE=\"{}\"\n", self.sound_mode.as_str()));
        out.push_str(&format!("SETTLE_CHIME_SEC=\"{}\"\n", self.settle_chime_sec));
        out.push_str(&format!("SOFT_TICK_MS=\"{}\"\n", self.soft_tick_ms));
        out.push_str(&format!("MAX_VOLUME=\"{}\"\n", self.physics.max_volume));
        out.push_str(&format!(
            "AUTO_UNMUTE_ON_UP=\"{}\"\n",
            if self.physics.auto_unmute_on_up { 1 } else { 0 }
        ));
        out
    }

    /// Write to `path`, creating parent directories as needed.
    pub fn save(&self, path: impl AsRef<Path>) -> Result<()> {
        let path = path.as_ref();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)
                .with_context(|| format!("failed to create {}", parent.display()))?;
        }
        std::fs::write(path, self.to_conf())
            .with_context(|| format!("failed to write {}", path.display()))
    }

    pub fn save_default(&self) -> Result<()> {
        self.save(Config::default_config_dir().join("slider.conf"))
    }
}
