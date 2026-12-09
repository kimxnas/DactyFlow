//! Built-in gesture layout presets plus the custom action catalog.

use std::collections::BTreeMap;

use crate::config::{AppContext, Config, Directions, HoldActions, SwipeAction, UpdateAction};

/// How a continuous custom action is re-triggered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionMode {
    Continuous,
    OneShot,
}

/// Which YAML key carries a custom action payload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionProp {
    Command,
    SendKey,
    KeyPress,
    ViewToggle,
}

/// A single choice in the interactive custom gesture builder.
#[derive(Debug, Clone)]
pub struct CustomAction {
    pub label: String,
    pub mode: ActionMode,
    pub prop: ActionProp,
    pub payload: String,
    pub threshold: f64,
    pub interval: f64,
}

impl CustomAction {
    pub fn to_swipe_action(&self) -> SwipeAction {
        let command = (self.prop == ActionProp::Command).then(|| self.payload.clone());
        let sendkey = (self.prop == ActionProp::SendKey).then(|| self.payload.clone());
        let keypress = (self.prop == ActionProp::KeyPress).then(|| self.payload.clone());
        let view_toggle = (self.prop == ActionProp::ViewToggle).then(|| self.payload.clone());

        match self.mode {
            ActionMode::Continuous => SwipeAction {
                update: Some(UpdateAction {
                    command,
                    sendkey,
                    keypress,
                    threshold: Some(self.threshold),
                    interval: Some(self.interval),
                }),
                ..Default::default()
            },
            ActionMode::OneShot => SwipeAction {
                command,
                sendkey,
                keypress,
                view_toggle,
                threshold: Some(self.threshold),
                interval: Some(self.interval),
                ..Default::default()
            },
        }
    }
}

/// KDE global-shortcut invocation for the `kwin` component.
pub fn kwin_command(shortcut: &str) -> String {
    format!(
        "dbus-send --session --dest=org.kde.kglobalaccel --type=method_call \
         /component/kwin org.kde.kglobalaccel.Component.invokeShortcut string:\"{shortcut}\""
    )
}

/// KDE global-shortcut invocation for the `kmix` component.
pub fn kmix_command(shortcut: &str) -> String {
    format!(
        "dbus-send --session --dest=org.kde.kglobalaccel --type=method_call \
         /component/kmix org.kde.kglobalaccel.Component.invokeShortcut string:\"{shortcut}\""
    )
}

/// KDE global-shortcut invocation for the `mediacontrol` component.
pub fn media_command(shortcut: &str) -> String {
    format!(
        "dbus-send --session --dest=org.kde.kglobalaccel --type=method_call \
         /component/mediacontrol org.kde.kglobalaccel.Component.invokeShortcut string:\"{shortcut}\""
    )
}

fn dirs(
    up: Option<SwipeAction>,
    down: Option<SwipeAction>,
    left: Option<SwipeAction>,
    right: Option<SwipeAction>,
) -> Directions {
    Directions {
        up,
        down,
        left,
        right,
        in_dir: None,
        out: None,
        clockwise: None,
        counterclockwise: None,
    }
}

fn config_with(three: Directions, four: Directions) -> Config {
    let mut swipe = BTreeMap::new();
    swipe.insert(3, three);
    swipe.insert(4, four);
    with_pinch_rotate(Config {
        swipe,
        ..Config::default()
    })
}

/// Default pinch/rotate bindings shared by every preset, so the newer gesture
/// kinds work out of the box. The actual execution is native KDE global
/// shortcuts, exactly like the swipe bindings above.
///
/// - 3F pinch out -> `Overview`, 3F pinch in -> `Show Desktop`.
/// - 2F rotate clockwise -> next desktop, counter-clockwise -> previous.
fn with_pinch_rotate(mut cfg: Config) -> Config {
    let mut pinch = BTreeMap::new();
    pinch.insert(
        3,
        Directions {
            in_dir: Some(oneshot(kwin_command("Show Desktop"), 0.08)),
            out: Some(oneshot(kwin_command("Overview"), 0.08)),
            ..Directions::default()
        },
    );
    cfg.pinch = pinch;

    let mut rotate = BTreeMap::new();
    rotate.insert(
        2,
        Directions {
            clockwise: Some(oneshot(kwin_command("Switch to Next Desktop"), 0.35)),
            counterclockwise: Some(oneshot(kwin_command("Switch to Previous Desktop"), 0.35)),
            ..Directions::default()
        },
    );
    cfg.rotate = rotate;
    cfg
}

/// A demo `context:` block: inside browsers, the 3F left/right swipes switch
/// tabs instead of triggering the global Walk-Through-Windows binding.
fn browser_context() -> AppContext {
    let mut swipe = BTreeMap::new();
    swipe.insert(
        3,
        Directions {
            left: Some(SwipeAction {
                sendkey: Some("CTRL+PAGEUP".to_owned()),
                threshold: Some(0.30),
                ..SwipeAction::default()
            }),
            right: Some(SwipeAction {
                sendkey: Some("CTRL+PAGEDOWN".to_owned()),
                threshold: Some(0.30),
                ..SwipeAction::default()
            }),
            ..Directions::default()
        },
    );
    AppContext {
        swipe,
        ..AppContext::default()
    }
}

/// A press-and-hold binding (direction-agnostic, so it works with Fusuma's
/// `hold:\n  <fingers>:\n    command: ...` form).
///
/// The presets deliberately leave `hold:` unbound: a still finger set is easy to
/// produce by accident while pausing mid-gesture. Add it from the manager's
/// custom builder (or by hand) when it is wanted, e.g.
///
/// ```yaml
/// hold:
///   4:
///     command: 'dbus-send ... invokeShortcut string:"Overview"'
/// ```
pub fn hold_example() -> HoldActions {
    HoldActions::any(oneshot(kwin_command("Overview"), 0.0))
}

fn oneshot(command: String, threshold: f64) -> SwipeAction {
    SwipeAction {
        command: Some(command),
        threshold: Some(threshold),
        ..Default::default()
    }
}

fn slider(action: &str) -> SwipeAction {
    SwipeAction {
        update: Some(UpdateAction {
            command: Some(action.to_owned()),
            threshold: Some(0.03),
            interval: Some(0.025),
            ..UpdateAction::default()
        }),
        ..Default::default()
    }
}

fn smart(dir: &str) -> SwipeAction {
    SwipeAction {
        view_toggle: Some(dir.to_owned()),
        threshold: Some(0.10),
        ..Default::default()
    }
}

/// Windows "Classic 3F Alt-Tab": smart up/down, Walk Windows left/right, and a
/// kinetic volume slider on 4F up/down with desktop switching on 4F left/right.
pub fn windows_classic() -> Config {
    let three = dirs(
        Some(smart("up")),
        Some(smart("down")),
        Some(oneshot(
            kwin_command("Walk Through Windows (Reverse)"),
            0.30,
        )),
        Some(oneshot(kwin_command("Walk Through Windows"), 0.30)),
    );
    let four = dirs(
        Some(slider("vol_up")),
        Some(slider("vol_down")),
        Some(oneshot(kwin_command("Switch to Previous Desktop"), 0.38)),
        Some(oneshot(kwin_command("Switch to Next Desktop"), 0.38)),
    );
    let mut cfg = config_with(three, four);
    // Showcase `context:` matching: browsers override the 3F left/right swipe.
    for app in ["firefox", "chromium", "google-chrome", "brave-browser"] {
        cfg.context.insert(app.to_owned(), browser_context());
    }
    cfg
}

/// Windows "Kinetic 3F Volume": smart up/down, 3F volume slider left/right,
/// 4F brightness slider up/down and desktop switching left/right.
pub fn windows_slider() -> Config {
    let three = dirs(
        Some(smart("up")),
        Some(smart("down")),
        Some(slider("vol_down")),
        Some(slider("vol_up")),
    );
    let four = dirs(
        Some(slider("bri_up")),
        Some(slider("bri_down")),
        Some(oneshot(kwin_command("Switch to Previous Desktop"), 0.38)),
        Some(oneshot(kwin_command("Switch to Next Desktop"), 0.38)),
    );
    config_with(three, four)
}

/// macOS trackpad feel: Mission Control/Exposé on 3F up/down, Spaces on 3F
/// left/right, and Grid/Show-Desktop + volume slider on 4F.
pub fn macos(natural_direction: bool) -> Config {
    let (left_desk, right_desk) = if natural_direction {
        ("Switch to Next Desktop", "Switch to Previous Desktop")
    } else {
        ("Switch to Previous Desktop", "Switch to Next Desktop")
    };
    let three = dirs(
        Some(oneshot(kwin_command("Overview"), 0.30)),
        Some(oneshot(kwin_command("ExposeClass"), 0.30)),
        Some(oneshot(kwin_command(left_desk), 0.35)),
        Some(oneshot(kwin_command(right_desk), 0.35)),
    );
    let four = dirs(
        Some(oneshot(kwin_command("Grid View"), 0.38)),
        Some(oneshot(kwin_command("Show Desktop"), 0.38)),
        Some(slider("vol_down")),
        Some(slider("vol_up")),
    );
    config_with(three, four)
}

/// Zoom & Present: continuous pinch zoom on 3F (KWin's Zoom effect), kinetic
/// volume on 4F up/down, continuous window scrubbing on 4F left/right, and a 4F
/// hold that resets the zoom to 100%.
///
/// Continuous pinch is the one gesture kind the discrete presets cannot express:
/// the zoom keeps scaling while the fingers keep spreading, and stops the moment
/// they stop. Enable *System Settings → Desktop Effects → Zoom* (and its
/// "Zoom In"/"Zoom Out" shortcuts) for the pinch to move the screen.
pub fn zoom_present() -> Config {
    let three = dirs(
        Some(oneshot(kwin_command("Overview"), 0.30)),
        Some(oneshot(kwin_command("Show Desktop"), 0.30)),
        Some(oneshot(kwin_command("Switch to Previous Desktop"), 0.35)),
        Some(oneshot(kwin_command("Switch to Next Desktop"), 0.35)),
    );
    let four = dirs(
        Some(slider("vol_up")),
        Some(slider("vol_down")),
        Some(continuous(
            kwin_command("Walk Through Windows (Reverse)"),
            0.15,
            0.20,
        )),
        Some(continuous(kwin_command("Walk Through Windows"), 0.15, 0.20)),
    );

    let mut cfg = config_with(three, four);
    // Replace the discrete pinch of `config_with` with a continuous zoom.
    if let Some(pinch) = cfg.pinch.get_mut(&3) {
        pinch.in_dir = Some(continuous(kwin_command("Zoom Out"), 0.06, 0.12));
        pinch.out = Some(continuous(kwin_command("Zoom In"), 0.06, 0.12));
    }
    // 4F hold resets the zoom level ("Actual Size" in the Zoom effect).
    let mut hold = BTreeMap::new();
    hold.insert(
        4,
        HoldActions::any(oneshot(kwin_command("Actual Size"), 0.0)),
    );
    cfg.hold = hold;
    cfg
}

fn continuous(command: String, threshold: f64, interval: f64) -> SwipeAction {
    SwipeAction {
        update: Some(UpdateAction {
            command: Some(command),
            threshold: Some(threshold),
            interval: Some(interval),
            ..UpdateAction::default()
        }),
        ..SwipeAction::default()
    }
}

/// Built-in action catalog for the gesture picker.
pub fn custom_catalog() -> Vec<CustomAction> {
    let mut cat = Vec::new();

    let mut add = |label: &str,
                   mode: ActionMode,
                   prop: ActionProp,
                   payload: String,
                   threshold: f64,
                   interval: f64| {
        cat.push(CustomAction {
            label: label.to_owned(),
            mode,
            prop,
            payload,
            threshold,
            interval,
        });
    };

    add(
        "Kinetic Volume UP Slider",
        ActionMode::Continuous,
        ActionProp::Command,
        "vol_up".into(),
        0.03,
        0.025,
    );
    add(
        "Kinetic Volume DOWN Slider",
        ActionMode::Continuous,
        ActionProp::Command,
        "vol_down".into(),
        0.03,
        0.025,
    );
    add(
        "Kinetic Brightness UP Slider",
        ActionMode::Continuous,
        ActionProp::Command,
        "bri_up".into(),
        0.03,
        0.025,
    );
    add(
        "Kinetic Brightness DOWN Slider",
        ActionMode::Continuous,
        ActionProp::Command,
        "bri_down".into(),
        0.03,
        0.025,
    );
    add(
        "Smooth Keyboard Light UP",
        ActionMode::Continuous,
        ActionProp::Command,
        "kbd_up".into(),
        0.03,
        0.10,
    );
    add(
        "Smooth Keyboard Light DOWN",
        ActionMode::Continuous,
        ActionProp::Command,
        "kbd_down".into(),
        0.03,
        0.10,
    );
    add(
        "Continuous Window Scrub (Next)",
        ActionMode::Continuous,
        ActionProp::Command,
        kwin_command("Walk Through Windows"),
        0.12,
        0.22,
    );
    add(
        "Continuous Window Scrub (Prev)",
        ActionMode::Continuous,
        ActionProp::Command,
        kwin_command("Walk Through Windows (Reverse)"),
        0.12,
        0.22,
    );
    add(
        "Continuous Tab Scrub (Ctrl+Tab)",
        ActionMode::Continuous,
        ActionProp::SendKey,
        "LEFTCTRL+TAB".into(),
        0.12,
        0.18,
    );
    add(
        "Continuous Tab Scrub (Prev)",
        ActionMode::Continuous,
        ActionProp::SendKey,
        "LEFTCTRL+LEFTSHIFT+TAB".into(),
        0.12,
        0.18,
    );
    add(
        "Smart Up (Desktop->Apps->Overview)",
        ActionMode::OneShot,
        ActionProp::ViewToggle,
        "up".into(),
        0.70,
        0.0,
    );
    add(
        "Smart Down (Overview->Apps->Desktop)",
        ActionMode::OneShot,
        ActionProp::ViewToggle,
        "down".into(),
        0.70,
        0.0,
    );
    add(
        "KDE Overview (Mission Control)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Overview"),
        0.75,
        0.0,
    );
    add(
        "KDE Grid View (Desktop Grid)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Grid View"),
        0.75,
        0.0,
    );
    add(
        "Show Desktop (Toggle)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Show Desktop"),
        0.75,
        0.0,
    );
    add(
        "App Exposé (Current App Windows)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("ExposeClass"),
        0.75,
        0.0,
    );
    add(
        "Walk Through Windows (Once Next)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Walk Through Windows"),
        0.65,
        0.0,
    );
    add(
        "Walk Through Windows (Once Prev)",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Walk Through Windows (Reverse)"),
        0.65,
        0.0,
    );
    add(
        "Switch to Next Desktop",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Switch to Next Desktop"),
        0.75,
        0.0,
    );
    add(
        "Switch to Previous Desktop",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Switch to Previous Desktop"),
        0.75,
        0.0,
    );
    add(
        "Maximize / Restore Window",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Window Maximize"),
        0.75,
        0.0,
    );
    add(
        "Minimize Active Window",
        ActionMode::OneShot,
        ActionProp::Command,
        kwin_command("Window Minimize"),
        0.75,
        0.0,
    );
    add(
        "Media Play / Pause",
        ActionMode::OneShot,
        ActionProp::Command,
        media_command("playpausemedia"),
        0.75,
        0.0,
    );
    add(
        "Media Next",
        ActionMode::OneShot,
        ActionProp::Command,
        media_command("nextmedia"),
        0.75,
        0.0,
    );
    add(
        "Media Previous",
        ActionMode::OneShot,
        ActionProp::Command,
        media_command("previousmedia"),
        0.75,
        0.0,
    );
    add(
        "Mute Audio Toggle",
        ActionMode::OneShot,
        ActionProp::Command,
        kmix_command("mute"),
        0.75,
        0.0,
    );

    cat
}
