//! Core model round-trip and preset sanity tests.

use fusuma_daemon::config::{Config, Direction, Physics, SliderConfig, SoundMode};
use fusuma_daemon::presets;

#[test]
fn config_presets_serialize_and_parse() {
    let configs = [
        presets::windows_classic(),
        presets::windows_slider(),
        presets::macos(true),
        presets::macos(false),
    ];

    for cfg in configs {
        let yaml = cfg.to_yaml().expect("serialize");
        let parsed: Config = serde_yaml::from_str(&yaml).expect("parse round-trip");
        assert_eq!(cfg.swipe.len(), parsed.swipe.len());

        // Every preset binds 3F and 4F with all four directions.
        assert_eq!(cfg.swipe[&3].entries().count(), 4);
        assert_eq!(cfg.swipe[&4].entries().count(), 4);

        // The 3F up gesture is always present.
        assert!(
            parsed
                .resolve_action(None, "swipe", 3, Direction::Up)
                .is_some()
        );
    }
}

#[test]
fn every_preset_binds_pinch_and_rotate() {
    for cfg in [
        presets::windows_classic(),
        presets::windows_slider(),
        presets::macos(true),
        presets::macos(false),
    ] {
        let out = cfg
            .resolve_action(None, "pinch", 3, Direction::Out)
            .and_then(|a| a.command());
        assert!(out.is_some_and(|c| c.contains("Overview")));

        let inn = cfg
            .resolve_action(None, "pinch", 3, Direction::In)
            .and_then(|a| a.command());
        assert!(inn.is_some_and(|c| c.contains("Show Desktop")));

        let cw = cfg
            .resolve_action(None, "rotate", 2, Direction::Clockwise)
            .and_then(|a| a.command());
        assert!(cw.is_some_and(|c| c.contains("Switch to Next Desktop")));

        let ccw = cfg
            .resolve_action(None, "rotate", 2, Direction::Counterclockwise)
            .and_then(|a| a.command());
        assert!(ccw.is_some_and(|c| c.contains("Switch to Previous Desktop")));

        // The new `in:` key must survive a YAML round-trip.
        let yaml = cfg.to_yaml().expect("serialize");
        assert!(yaml.contains("in:"), "missing `in:` key in:\n{yaml}");
        let parsed: Config = serde_yaml::from_str(&yaml).expect("parse round-trip");
        assert!(
            parsed
                .resolve_action(None, "pinch", 3, Direction::Out)
                .is_some()
        );
        assert!(
            parsed
                .resolve_action(None, "rotate", 2, Direction::Clockwise)
                .is_some()
        );
    }
}

#[test]
fn app_context_overrides_global_binding() {
    let cfg = presets::windows_classic();

    // Inside a browser the 3F left swipe switches tabs via Ctrl+PageUp ...
    let browser = cfg
        .resolve_action(Some("firefox"), "swipe", 3, Direction::Left)
        .expect("browser context binding");
    assert_eq!(browser.sendkey(), Some("CTRL+PAGEUP"));

    // ... while in another app it falls back to the global KDE shortcut ...
    let global = cfg
        .resolve_action(Some("dolphin"), "swipe", 3, Direction::Left)
        .expect("global binding");
    assert!(
        global
            .command()
            .is_some_and(|c| c.contains("Walk Through Windows (Reverse)"))
    );

    // ... and the same happens when the active window is unknown.
    let unknown = cfg
        .resolve_action(None, "swipe", 3, Direction::Left)
        .expect("global binding");
    assert!(
        unknown
            .command()
            .is_some_and(|c| c.contains("Walk Through Windows (Reverse)"))
    );

    // A per-app map that lacks the gesture falls back per gesture, not per app.
    let fallback = cfg
        .resolve_action(Some("firefox"), "swipe", 3, Direction::Up)
        .expect("global fallback");
    assert_eq!(fallback.view_toggle(), Some("up"));
}

#[test]
fn macos_direction_inverts_natural_scroll() {
    let natural = presets::macos(true);
    let direct = presets::macos(false);

    let natural_left = natural
        .resolve_action(None, "swipe", 3, Direction::Left)
        .and_then(|a| a.command())
        .unwrap();
    let direct_left = direct
        .resolve_action(None, "swipe", 3, Direction::Left)
        .and_then(|a| a.command())
        .unwrap();

    assert_ne!(natural_left, direct_left);
    assert!(natural_left.contains("Switch to Next Desktop"));
    assert!(direct_left.contains("Switch to Previous Desktop"));
}

#[test]
fn custom_catalog_builds_valid_actions() {
    let catalog = presets::custom_catalog();
    assert_eq!(catalog.len(), 26);
    for action in catalog {
        let swipe = action.to_swipe_action();
        // Every entry must carry exactly one payload, in the right location.
        if let Some(update) = &swipe.update {
            assert!(
                update.command.is_some() || update.sendkey.is_some() || update.keypress.is_some()
            );
        } else {
            assert!(
                swipe.command.is_some()
                    || swipe.sendkey.is_some()
                    || swipe.keypress.is_some()
                    || swipe.view_toggle.is_some()
            );
        }
    }
}

#[test]
fn slider_conf_round_trips() {
    let path = std::env::temp_dir().join(format!("fusuma_slider_test_{}.conf", std::process::id()));

    let cfg = SliderConfig {
        physics: Physics::AIRY,
        profile: "airy".to_owned(),
        sound_mode: SoundMode::SoftTick,
        settle_chime_sec: 0.25,
        soft_tick_ms: 140,
    };
    cfg.save(&path).expect("save");

    let loaded = SliderConfig::load(&path);
    assert_eq!(loaded.profile, "airy");
    assert_eq!(loaded.sound_mode, SoundMode::SoftTick);
    assert!((loaded.settle_chime_sec - 0.25).abs() < f64::EPSILON);
    assert_eq!(loaded.soft_tick_ms, 140);
    assert_eq!(loaded.physics.vel_gain_pct, Physics::AIRY.vel_gain_pct);

    let _ = std::fs::remove_file(&path);
}

#[test]
fn hold_bindings_accept_both_fusuma_forms() {
    // Bare form (`4:` with an action body) and direction-keyed form, plus the
    // one-line command shorthand Fusuma also allows.
    let yaml = r#"
swipe:
  3:
    up: {command: 'echo swipe'}
hold:
  2: 'echo bare-shorthand'
  3:
    command: 'echo bare-hold'
    threshold: 0.25
  4:
    up: {command: 'echo keyed-up'}
"#;
    let cfg: Config = serde_yaml::from_str(yaml).expect("parse hold config");

    // Every direction of the bare form resolves to the same action.
    for dir in Direction::ALL {
        let action = cfg
            .resolve_action(None, "hold", 3, dir)
            .expect("bare hold resolves");
        assert_eq!(action.command(), Some("echo bare-hold"));
        assert_eq!(action.threshold, Some(0.25));
    }

    // A hold is direction-agnostic: the listener synthesises `up`, so a binding
    // keyed under another direction still resolves.
    for dir in Direction::ALL {
        assert_eq!(
            cfg.resolve_action(None, "hold", 4, dir)
                .and_then(|a| a.command()),
            Some("echo keyed-up"),
            "hold 4F keyed `up` should resolve for {dir:?}"
        );
    }
    assert_eq!(
        cfg.resolve_action(None, "hold", 2, Direction::Down)
            .and_then(|a| a.command()),
        Some("echo bare-shorthand")
    );

    // Unbound finger counts stay unbound.
    assert!(cfg.resolve_action(None, "hold", 5, Direction::Up).is_none());

    // The bare form must survive a round-trip without being rewritten.
    let out = cfg.to_yaml().expect("serialize");
    assert!(out.contains("hold:"), "missing hold block in:\n{out}");
    let reparsed: Config = serde_yaml::from_str(&out).expect("reparse");
    assert_eq!(
        reparsed
            .resolve_action(None, "hold", 3, Direction::Right)
            .and_then(|a| a.command()),
        Some("echo bare-hold")
    );
}

#[test]
fn context_hold_overrides_global_hold() {
    let yaml = r#"
hold:
  4: {command: 'echo global-hold'}
context:
  firefox:
    hold:
      4: {command: 'echo browser-hold'}
"#;
    let cfg: Config = serde_yaml::from_str(yaml).expect("parse context hold");
    assert_eq!(
        cfg.resolve_action(Some("firefox"), "hold", 4, Direction::Up)
            .and_then(|a| a.command()),
        Some("echo browser-hold")
    );
    assert_eq!(
        cfg.resolve_action(Some("dolphin"), "hold", 4, Direction::Up)
            .and_then(|a| a.command()),
        Some("echo global-hold")
    );
}

#[test]
fn continuous_actions_clamp_their_step_interval() {
    let yaml = r#"
pinch:
  3:
    in:
      update: {command: 'echo slower', interval: 0.4, threshold: 0.02}
    out:
      update: {command: 'echo faster', interval: 0.0001}
rotate:
  2:
    clockwise:
      update: {command: 'echo default-cadence'}
    counterclockwise:
      interval: 0.0001
      command: 'echo discrete-with-interval'
"#;
    let cfg: Config = serde_yaml::from_str(yaml).expect("parse continuous config");

    let slow = cfg
        .resolve_action(None, "pinch", 3, Direction::In)
        .expect("pinch in");
    assert!(slow.is_continuous());
    assert_eq!(slow.command(), Some("echo slower"));
    assert_eq!(slow.threshold(), 0.02);
    assert_eq!(
        slow.interval_duration(),
        std::time::Duration::from_millis(400)
    );

    // 0.1 ms is clamped up to the 5 ms floor.
    let fast = cfg
        .resolve_action(None, "pinch", 3, Direction::Out)
        .expect("pinch out");
    assert_eq!(
        fast.interval_duration(),
        std::time::Duration::from_millis(5)
    );

    // No `interval:` at all -> the 40 Hz default.
    let default = cfg
        .resolve_action(None, "rotate", 2, Direction::Clockwise)
        .expect("rotate clockwise");
    assert_eq!(
        default.interval_duration(),
        std::time::Duration::from_millis(25)
    );

    // A discrete action may still carry `interval:`; it is only used by the
    // continuous path, but the getter must not panic on the tiny value.
    let discrete = cfg
        .resolve_action(None, "rotate", 2, Direction::Counterclockwise)
        .expect("rotate counterclockwise");
    assert!(!discrete.is_continuous());
    assert_eq!(
        discrete.interval_duration(),
        std::time::Duration::from_millis(5)
    );
}

#[test]
fn zoom_preset_uses_continuous_pinch_and_a_hold() {
    let cfg = presets::zoom_present();

    let out = cfg
        .resolve_action(None, "pinch", 3, Direction::Out)
        .expect("pinch out");
    assert!(out.is_continuous(), "pinch zoom must be continuous");
    assert!(out.command().is_some_and(|c| c.contains("Zoom In")));

    let inn = cfg
        .resolve_action(None, "pinch", 3, Direction::In)
        .expect("pinch in");
    assert!(inn.is_continuous());
    assert!(inn.command().is_some_and(|c| c.contains("Zoom Out")));

    // 4F hold resets the zoom; the bare form must survive serialisation.
    let hold = cfg
        .resolve_action(None, "hold", 4, Direction::Up)
        .expect("4F hold");
    assert!(hold.command().is_some_and(|c| c.contains("Actual Size")));

    let yaml = cfg.to_yaml().expect("serialize");
    assert!(yaml.contains("hold:"), "missing hold block in:\n{yaml}");
    let parsed: Config = serde_yaml::from_str(&yaml).expect("parse round-trip");
    assert!(
        parsed
            .resolve_action(None, "pinch", 3, Direction::Out)
            .is_some_and(|a| a.is_continuous())
    );
    assert_eq!(
        parsed
            .resolve_action(None, "pinch", 3, Direction::Out)
            .map(|a| a.interval_duration()),
        Some(std::time::Duration::from_millis(120))
    );

    // The kinetic sliders and the desktop switching survive unchanged.
    assert_eq!(cfg.swipe[&3].entries().count(), 4);
    assert_eq!(cfg.swipe[&4].entries().count(), 4);
    assert!(cfg.swipe[&4].up.as_ref().expect("4F up").is_continuous());
}

#[test]
fn binding_count_tracks_every_gesture_kind() {
    let cfg = presets::windows_classic();
    let swipes: usize = cfg.swipe.values().map(|d| d.entries().count()).sum();
    let pinches: usize = cfg.pinch.values().map(|d| d.entries().count()).sum();
    let rotates: usize = cfg.rotate.values().map(|d| d.entries().count()).sum();
    let holds: usize = cfg.hold.values().filter(|h| !h.is_empty()).count();
    assert_eq!(cfg.binding_count(), swipes + pinches + rotates + holds);
    assert!(cfg.binding_count() > swipes);
}
