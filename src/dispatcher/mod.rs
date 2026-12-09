//! Gesture action dispatcher (DBus, wpctl, key injection, and subprocesses).
//!
//! Continuous (`update:`) bindings are paced by their own `threshold` and
//! `interval`, and may carry a slider token, a `sendkey`/`keypress` combo, or a
//! full `command` string.

mod chime;
mod command;
mod dbus;
mod keys;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, bail};

use crate::config::{Config, Direction, Physics, SoundMode, SwipeAction};
use crate::input_listener::{Gesture, GestureEvent, Movement};

pub use self::chime::play_chime_once;
use self::chime::schedule_settle_chime;
use self::command::{
    ParsedCommand, SliderDir, SliderKind, classify_command, output, parse_pactl_volume,
    parse_wpctl_volume, run_ok, slider_from_command, spawn, unix_ms, volume_backend,
};
use self::dbus::{
    active_window_class, dbus_get_property, dbus_set_brightness, extract_first_string,
    extract_last_int, kglobal_args, kwin_overview, kwin_prop,
};
use self::keys::inject_keys;

/// A full normalised swipe span mapped to a percent change (1:1 slider: a
/// full-width swipe covers the whole volume range).
const PERCENT_PER_SPAN: f64 = 100.0;
/// Apple-style friction applied per millisecond of inertial coast.
const COAST_DECAY_PER_MS: f64 = 0.998;
/// Coast velocity scale: percent/second per (normalised) span/second of flick.
const COAST_VELOCITY_GAIN: f64 = 4.0;
/// Minimum glide velocity (percent/second) below which the coast stops.
const COAST_MIN_VELOCITY: f64 = 2.0;
/// Hard cap on the total volume a coast may add (percent).
const COAST_MAX_PERCENT: f64 = 12.0;
/// Minimum interval between Plasma volume-OSD refreshes, in milliseconds.
const OSD_MIN_INTERVAL_MS: u64 = 80;
/// Debounce window between "smart" toggles, in milliseconds.
const SMART_DEBOUNCE_MS: u64 = 420;

/// Identifies a running continuous gesture between samples.
type GestureKey = (&'static str, u8, Direction);

/// Rate/threshold state for one continuous gesture.
#[derive(Default)]
struct ContinuousState {
    /// Normalised distance accumulated since the last trigger.
    accumulated: f64,
    last_fired: Option<Instant>,
}

/// Per-gesture pacing for continuous (`update:`) actions.
///
/// The listener samples at a fixed ~40 Hz, so the binding's own `threshold`
/// (minimum accumulated travel) and `interval` (seconds between triggers) are
/// enforced here, matching Fusuma's semantics.
#[derive(Default)]
struct ContinuousThrottle {
    states: Mutex<HashMap<GestureKey, ContinuousState>>,
}

impl ContinuousThrottle {
    /// `Some(accumulated)` when enough distance has accumulated *and* enough time
    /// has passed since the previous trigger; `None` otherwise.
    fn poll(
        &self,
        key: GestureKey,
        delta: f64,
        threshold: f64,
        interval: Duration,
        now: Instant,
    ) -> Option<f64> {
        let mut states = self.states.lock().unwrap();
        let state = states.entry(key).or_default();
        state.accumulated += delta;
        if state.accumulated < threshold {
            return None;
        }
        if let Some(last) = state.last_fired {
            if now.saturating_duration_since(last) < interval {
                return None;
            }
        }
        let accumulated = state.accumulated;
        state.accumulated = 0.0;
        state.last_fired = Some(now);
        Some(accumulated)
    }

    /// Forget every running gesture, so the next one starts from zero.
    fn reset(&self) {
        self.states.lock().unwrap().clear();
    }
}

/// Result of applying an incremental step.
#[derive(Clone, Copy)]
enum StepOutcome {
    Moved,
    /// Hit the 0% / max rail.
    Clamped,
}

/// A KWin/Plasma brightness endpoint discovered via DBus.
#[derive(Clone)]
struct BrightnessMonitor {
    display: String,
    max: i64,
}

/// Executes gesture actions natively (no shell scripts).
pub struct Dispatcher {
    config: Config,
    physics: Physics,
    brightness: Mutex<Option<BrightnessMonitor>>,
    /// Per-gesture cache of the last known `(volume, muted)` sink state.
    volume: Mutex<Option<(i64, bool)>>,
    /// The continuous slider gesture currently in flight (for fresh-gesture reset).
    active_slider: Mutex<Option<GestureKey>>,
    /// Fractional percent pending emission as 1% steps (fine 1:1 tracking).
    slider_pending: Mutex<f64>,
    /// Monotonic ms of the last volume-OSD refresh, for rate limiting.
    last_osd: Mutex<u64>,
    /// Bumped on every new gesture; used to brake an in-progress coast.
    generation: AtomicU64,
    /// (up_ms, down_ms) debounce timestamps for the smart toggles.
    last_smart: Mutex<(u64, u64)>,
    /// Volume-feedback behaviour.
    sound_mode: SoundMode,
    /// Delay before the "on_stop" chime after the fingers settle.
    settle_chime_sec: f64,
    /// Minimum ms between "soft_tick" chimes.
    soft_tick_ms: u64,
    /// Monotonic timestamp of the last chime, for soft-tick rate limiting.
    last_chime: Mutex<u64>,
    /// Continuous-gesture `threshold`/`interval` pacing.
    throttle: ContinuousThrottle,
}

impl Dispatcher {
    pub fn new(
        config: Config,
        physics: Physics,
        sound_mode: SoundMode,
        settle_chime_sec: f64,
        soft_tick_ms: u64,
    ) -> Self {
        Dispatcher {
            config,
            physics,
            brightness: Mutex::new(None),
            volume: Mutex::new(None),
            active_slider: Mutex::new(None),
            slider_pending: Mutex::new(0.0),
            last_osd: Mutex::new(0),
            generation: AtomicU64::new(0),
            last_smart: Mutex::new((0, 0)),
            sound_mode,
            settle_chime_sec,
            soft_tick_ms,
            last_chime: Mutex::new(0),
            throttle: ContinuousThrottle::default(),
        }
    }

    /// Entry point called by the consumer loop.
    pub fn handle_event(self: &Arc<Self>, event: GestureEvent) {
        match event {
            GestureEvent::Movement(m) => self.handle_movement(&m),
            GestureEvent::Swipe(g) => self.handle_swipe(&g),
            GestureEvent::Hold(g) => self.handle_hold(&g),
            // A fresh touch immediately brakes any in-progress inertial coast.
            GestureEvent::Touch { .. } => {
                self.generation.fetch_add(1, Ordering::SeqCst);
                self.throttle.reset();
                *self.active_slider.lock().unwrap() = None;
            }
        }
    }

    fn handle_movement(&self, m: &Movement) {
        let app = active_window_class();
        let Some(action) =
            self.config
                .resolve_action(app.as_deref(), m.kind, m.fingers, m.direction)
        else {
            return;
        };
        log::trace!(
            "movement {} {}F {} (delta {:.3}, velocity {:.2})",
            m.kind,
            m.fingers,
            m.direction,
            m.delta,
            m.velocity
        );
        if !action.is_continuous() {
            return;
        }
        // Sliders track the finger continuously (1:1, fine 1% steps) rather than
        // being gated by the binding's `interval`.
        if let Some((kind, dir)) = slider_from_command(action.command()) {
            self.handle_slider_movement(m, kind, dir);
            return;
        }
        // Non-slider continuous actions keep the threshold/interval pacing.
        let key = (m.kind, m.fingers, m.direction);
        if self
            .throttle
            .poll(
                key,
                m.delta,
                action.threshold(),
                action.interval_duration(),
                Instant::now(),
            )
            .is_none()
        {
            return;
        }
        if let Some(keys) = action.sendkey().or_else(|| action.keypress()) {
            if let Err(e) = inject_keys(keys) {
                log::warn!("continuous key injection failed: {e:#}");
            }
            return;
        }
        if let Some(cmd) = action.command() {
            if let Err(e) = self.execute_command(cmd) {
                log::warn!("continuous command failed: {e:#}");
            }
        }
    }

    /// Fine-grained 1:1 slider tracking: accumulate each tick's finger travel and
    /// emit whole-percent steps, so slow swipes move 1-2% per tick while fast
    /// swipes keep up with the finger's speed.
    fn handle_slider_movement(&self, m: &Movement, kind: SliderKind, dir: SliderDir) {
        let key = (m.kind, m.fingers, m.direction);
        let is_new = {
            let mut slot = self.active_slider.lock().unwrap();
            if *slot != Some(key) {
                *slot = Some(key);
                true
            } else {
                false
            }
        };
        if is_new {
            // Re-read the sink once per gesture and drop any leftover fraction.
            *self.volume.lock().unwrap() = None;
            *self.slider_pending.lock().unwrap() = 0.0;
        }
        let step = {
            let mut pending = self.slider_pending.lock().unwrap();
            *pending += m.delta * PERCENT_PER_SPAN;
            let whole = pending.trunc() as i64;
            *pending -= whole as f64;
            whole
        };
        if step != 0 {
            if let Err(e) = self.apply_slider_step(kind, dir, step) {
                log::warn!("continuous slider step failed: {e:#}");
            }
        }
    }

    fn handle_swipe(self: &Arc<Self>, g: &Gesture) {
        self.throttle.reset();
        *self.active_slider.lock().unwrap() = None;
        let app = active_window_class();
        let Some(action) =
            self.config
                .resolve_action(app.as_deref(), g.kind, g.fingers, g.direction)
        else {
            return;
        };
        log::debug!(
            "swipe {} {}F {} (distance {:.3}, velocity {:.2}, {:?})",
            g.kind,
            g.fingers,
            g.direction,
            g.distance,
            g.velocity,
            g.duration
        );

        if action.is_continuous() {
            let Some((kind, dir)) = slider_from_command(action.command()) else {
                return;
            };
            let mut coasted = false;
            if self.physics.momentum {
                let flick = self.physics.flick_threshold_milli as f64 / 1000.0;
                if g.velocity >= flick {
                    self.start_coast(kind, dir, g.velocity);
                    coasted = true;
                }
            }
            // Without a coast, still confirm the gesture settled with a chime.
            if !coasted
                && matches!(kind, SliderKind::Volume)
                && matches!(self.sound_mode, SoundMode::OnStop)
            {
                schedule_settle_chime(self.settle_chime_sec);
            }
            return;
        }

        if g.distance >= action.threshold() {
            if let Err(e) = self.execute_discrete(action) {
                log::warn!(
                    "failed to execute {}F {} gesture: {e:#}",
                    g.fingers,
                    g.direction
                );
            }
        }
    }

    /// Handle a press-and-hold: a single discrete action, no slider handling.
    fn handle_hold(self: &Arc<Self>, g: &Gesture) {
        self.throttle.reset();
        *self.active_slider.lock().unwrap() = None;
        let app = active_window_class();
        let Some(action) =
            self.config
                .resolve_action(app.as_deref(), g.kind, g.fingers, g.direction)
        else {
            return;
        };
        log::debug!(
            "hold {}F for {:?} -> {:?}",
            g.fingers,
            g.duration,
            action.command().or_else(|| action.sendkey())
        );
        if action.is_continuous() {
            log::warn!(
                "hold {}F has an `update:` block which is ignored (holds fire once)",
                g.fingers
            );
        }
        if let Err(e) = self.execute_discrete(action) {
            log::warn!("failed to execute {}F hold: {e:#}", g.fingers);
        }
    }

    fn apply_slider_step(
        &self,
        kind: SliderKind,
        dir: SliderDir,
        step: i64,
    ) -> Result<StepOutcome> {
        let signed = if matches!(dir, SliderDir::Up) {
            step
        } else {
            -step
        };
        match kind {
            SliderKind::Volume => self.apply_volume_delta(signed),
            SliderKind::Brightness => self.apply_brightness_delta(signed),
            SliderKind::Keyboard => self.apply_keyboard_step(dir).map(|()| StepOutcome::Moved),
        }
    }

    /// Inertial coast after a fast flick, run on a background thread so a new
    /// touch (which bumps `generation` on the dispatcher thread) brakes it.
    fn start_coast(self: &Arc<Self>, kind: SliderKind, dir: SliderDir, velocity: f64) {
        let this = Arc::clone(self);
        let gen_id = self.generation.load(Ordering::SeqCst);
        let frame = self.physics.coast_frame_sec.max(0.001);
        thread::spawn(move || this.coast(kind, dir, velocity, gen_id, frame));
    }

    /// iOS-style inertial coast: exponential friction decay with a subtle,
    /// velocity-proportional glide (no instant overshoot). Returns early when
    /// `generation` moves on (instant brake).
    fn coast(&self, kind: SliderKind, dir: SliderDir, velocity: f64, gen_id: u64, frame: f64) {
        // `velocity` is in normalised spans/second; map to percent/second.
        let mut vel = velocity * COAST_VELOCITY_GAIN;
        let dt_ms = frame * 1000.0;
        let decay = COAST_DECAY_PER_MS.powf(dt_ms);
        let mut pending = 0.0;
        let mut applied = 0.0;

        while vel >= COAST_MIN_VELOCITY && applied < COAST_MAX_PERCENT {
            if self.generation.load(Ordering::SeqCst) != gen_id {
                return; // instant brake
            }
            // position += velocity * dt
            pending += vel * frame;
            let step = pending.trunc() as i64;
            pending -= step as f64;
            if step > 0 {
                applied += step as f64;
                match self.apply_slider_step(kind, dir, step) {
                    Ok(StepOutcome::Clamped) | Err(_) => return,
                    Ok(StepOutcome::Moved) => {}
                }
            }
            // velocity *= pow(0.998, dt_ms)
            vel *= decay;
            thread::sleep(Duration::from_secs_f64(frame));
        }

        // Single confirmation chime after the volume settles.
        if matches!(kind, SliderKind::Volume) && matches!(self.sound_mode, SoundMode::OnStop) {
            schedule_settle_chime(self.settle_chime_sec);
        }
    }

    fn execute_discrete(&self, action: &SwipeAction) -> Result<()> {
        if let Some(dir) = action.view_toggle() {
            match dir.trim().to_ascii_lowercase().as_str() {
                "up" => self.smart_toggle(SliderDir::Up),
                "down" => self.smart_toggle(SliderDir::Down),
                other => bail!("unknown view_toggle direction: {other}"),
            }
            return Ok(());
        }
        if let Some(keys) = action.sendkey().or_else(|| action.keypress()) {
            return inject_keys(keys);
        }
        match action.command() {
            Some(cmd) => self.execute_command(cmd),
            None => Ok(()),
        }
    }

    /// Execute one legacy Fusuma `command` string natively.
    fn execute_command(&self, cmd: &str) -> Result<()> {
        match classify_command(cmd) {
            ParsedCommand::KGlobal {
                component,
                shortcut,
            } => self.invoke_kglobal(&component, &shortcut),
            ParsedCommand::Slider { kind, dir } => self.apply_slider_step(kind, dir, 1).map(|_| ()),
            ParsedCommand::Smart { dir } => {
                self.smart_toggle(dir);
                Ok(())
            }
            ParsedCommand::Raw(tokens) => self.run_raw(&tokens),
        }
    }

    fn run_raw(&self, tokens: &[String]) -> Result<()> {
        if tokens.is_empty() {
            return Ok(());
        }
        spawn(&tokens[0], &tokens[1..])
    }

    /// Invoke a KDE global shortcut (`/component/<name>`).
    fn invoke_kglobal(&self, component: &str, shortcut: &str) -> Result<()> {
        spawn("dbus-send", &kglobal_args(component, shortcut))
    }

    /// Show the Plasma on-screen volume indicator (rate-limited).
    fn show_volume_osd(&self, volume: i64) {
        let now = unix_ms();
        {
            let mut last = self.last_osd.lock().unwrap();
            if now.saturating_sub(*last) < OSD_MIN_INTERVAL_MS {
                return;
            }
            *last = now;
        }
        let mut args = vec![
            "--session".to_string(),
            "--dest=org.kde.plasmashell".to_string(),
            "--type=method_call".to_string(),
            "/org/kde/osdService".to_string(),
            "org.kde.osdService.volumeChanged".to_string(),
            format!("int32:{volume}"),
        ];
        if self.physics.max_volume > 100 {
            args.push(format!("int32:{}", self.physics.max_volume));
        }
        let _ = spawn("dbus-send", &args);
    }

    /// Read the current volume (and mute state) via PipeWire, with a PulseAudio fallback.
    fn current_volume(&self) -> Result<(i64, bool)> {
        if let Ok(s) = output(
            "wpctl",
            &["get-volume".to_string(), "@DEFAULT_AUDIO_SINK@".to_string()],
        ) {
            if let Some(v) = parse_wpctl_volume(&s) {
                return Ok(v);
            }
        }
        if let Ok(s) = output(
            "pactl",
            &["get-sink-volume".to_string(), "@DEFAULT_SINK@".to_string()],
        ) {
            if let Some(pct) = parse_pactl_volume(&s) {
                return Ok((pct, false));
            }
        }
        bail!("unable to read volume (wpctl / pactl unavailable?)")
    }

    fn apply_volume_delta(&self, delta: i64) -> Result<StepOutcome> {
        let max = self.physics.max_volume as i64;
        // Read the sink once per gesture, then track it locally so a continuous
        // slider doesn't fork `wpctl get-volume` on every step.
        let (current, muted) = self.cached_volume()?;
        let new = (current + delta).clamp(0, max);

        let mut muted = muted;
        if self.physics.auto_unmute_on_up && delta > 0 && muted {
            if let Err(e) = self.set_mute(false) {
                log::warn!("auto-unmute failed: {e:#}");
            } else {
                muted = false;
            }
        }
        if new == current {
            self.set_volume_cache(current, muted);
            return Ok(StepOutcome::Clamped);
        }
        if let Err(e) = self.set_volume(new) {
            // Refresh the cache on failure so the next step re-reads reality.
            *self.volume.lock().unwrap() = None;
            return Err(e);
        }
        self.set_volume_cache(new, muted);
        self.show_volume_osd(new);
        self.feedback_chime();
        Ok(StepOutcome::Moved)
    }

    /// Read the current `(volume, muted)` state, reusing the per-gesture cache.
    fn cached_volume(&self) -> Result<(i64, bool)> {
        if let Some(state) = *self.volume.lock().unwrap() {
            return Ok(state);
        }
        let state = self.current_volume()?;
        *self.volume.lock().unwrap() = Some(state);
        Ok(state)
    }

    fn set_volume_cache(&self, volume: i64, muted: bool) {
        *self.volume.lock().unwrap() = Some((volume, muted));
    }

    /// Set the default sink volume, preferring PipeWire and falling back to Pulse.
    fn set_volume(&self, value: i64) -> Result<()> {
        let ok = match volume_backend() {
            Some("wpctl") => run_ok(
                "wpctl",
                &[
                    "set-volume".to_string(),
                    "@DEFAULT_AUDIO_SINK@".to_string(),
                    format!("{value}%"),
                ],
            ),
            Some("pactl") => run_ok(
                "pactl",
                &[
                    "set-sink-volume".to_string(),
                    "@DEFAULT_SINK@".to_string(),
                    format!("{value}%"),
                ],
            ),
            _ => bail!("no volume backend (wpctl / pactl unavailable)"),
        };
        if ok {
            Ok(())
        } else {
            bail!("failed to set volume")
        }
    }

    /// Mute/unmute the default sink, preferring PipeWire and falling back to Pulse.
    fn set_mute(&self, muted: bool) -> Result<()> {
        let flag = if muted { "1" } else { "0" };
        let ok = match volume_backend() {
            Some("wpctl") => run_ok(
                "wpctl",
                &[
                    "set-mute".to_string(),
                    "@DEFAULT_AUDIO_SINK@".to_string(),
                    flag.to_string(),
                ],
            ),
            Some("pactl") => run_ok(
                "pactl",
                &[
                    "set-sink-mute".to_string(),
                    "@DEFAULT_SINK@".to_string(),
                    flag.to_string(),
                ],
            ),
            _ => bail!("no volume backend (wpctl / pactl unavailable)"),
        };
        if ok {
            Ok(())
        } else {
            bail!("failed to set mute")
        }
    }

    /// Play a chime according to `sound_mode` (invoked on actual volume moves only).
    fn feedback_chime(&self) {
        match self.sound_mode {
            SoundMode::EveryStep => self.play_volume_chime(),
            SoundMode::SoftTick => {
                let now = unix_ms();
                let due = {
                    let mut last = self.last_chime.lock().unwrap();
                    let due = now.saturating_sub(*last) >= self.soft_tick_ms;
                    if due {
                        *last = now;
                    }
                    due
                };
                if due {
                    self.play_volume_chime();
                }
            }
            SoundMode::Silent | SoundMode::OnStop => {}
        }
    }

    /// Play the KDE volume-change sound via PipeWire, PulseAudio, or canberra.
    fn play_volume_chime(&self) {
        // A missing sound theme or player is not an error during a gesture.
        let _ = play_chime_once();
    }

    fn apply_brightness_delta(&self, delta: i64) -> Result<StepOutcome> {
        if let Ok(Some(mon)) = self.brightness_monitor() {
            if let Some(current) = self.brightness_current(&mon.display) {
                let step_raw = ((delta as f64 * mon.max as f64) / 100.0).round() as i64;
                let step = if step_raw == 0 {
                    if delta > 0 { 1 } else { -1 }
                } else {
                    step_raw
                };
                let new = (current + step).clamp(0, mon.max);
                if new == current {
                    return Ok(StepOutcome::Clamped);
                }
                if dbus_set_brightness(&mon.display, new) {
                    return Ok(StepOutcome::Moved);
                }
            }
        }
        self.brightness_shortcut_fallback(delta)
    }

    fn brightness_monitor(&self) -> Result<Option<BrightnessMonitor>> {
        if let Some(mon) = self.brightness.lock().unwrap().clone() {
            return Ok(Some(mon));
        }
        let Some(names) = dbus_get_property(
            "org.kde.ScreenBrightness",
            "/org/kde/ScreenBrightness",
            "org.kde.ScreenBrightness",
            "DisplaysDBusNames",
        ) else {
            return Ok(None);
        };
        let Some(display) = extract_first_string(&names) else {
            return Ok(None);
        };
        let path = format!("/org/kde/ScreenBrightness/{display}");
        let Some(max) = dbus_get_property(
            "org.kde.ScreenBrightness",
            &path,
            "org.kde.ScreenBrightness.Display",
            "MaxBrightness",
        )
        .and_then(|s| extract_last_int(&s))
        .filter(|m| *m > 0) else {
            return Ok(None);
        };
        let mon = BrightnessMonitor { display, max };
        *self.brightness.lock().unwrap() = Some(mon.clone());
        Ok(Some(mon))
    }

    fn brightness_current(&self, display: &str) -> Option<i64> {
        let path = format!("/org/kde/ScreenBrightness/{display}");
        dbus_get_property(
            "org.kde.ScreenBrightness",
            &path,
            "org.kde.ScreenBrightness.Display",
            "Brightness",
        )
        .and_then(|s| extract_last_int(&s))
    }

    fn brightness_shortcut_fallback(&self, delta: i64) -> Result<StepOutcome> {
        let up = delta > 0;
        let mag = delta.unsigned_abs();
        let (big, small) = if up {
            (
                "Increase Screen Brightness",
                "Increase Screen Brightness Small",
            )
        } else {
            (
                "Decrease Screen Brightness",
                "Decrease Screen Brightness Small",
            )
        };
        if mag >= 5 {
            self.invoke_kglobal("org_kde_powerdevil", big)?;
        } else {
            for _ in 0..mag {
                self.invoke_kglobal("org_kde_powerdevil", small)?;
            }
        }
        Ok(StepOutcome::Moved)
    }

    fn apply_keyboard_step(&self, dir: SliderDir) -> Result<()> {
        let shortcut = if matches!(dir, SliderDir::Up) {
            "Increase Keyboard Brightness"
        } else {
            "Decrease Keyboard Brightness"
        };
        self.invoke_kglobal("org_kde_powerdevil", shortcut)
    }

    /// State-aware "smart" toggle (Desktop -> Apps -> Overview), mirroring the
    /// legacy `smart_up.sh` / `smart_down.sh` helpers.
    fn smart_toggle(&self, dir: SliderDir) {
        let now = unix_ms();
        {
            let mut last = self.last_smart.lock().unwrap();
            let slot = if matches!(dir, SliderDir::Up) {
                &mut last.0
            } else {
                &mut last.1
            };
            if now.saturating_sub(*slot) < SMART_DEBOUNCE_MS {
                return;
            }
            *slot = now;
        }

        let showing_desktop = kwin_prop("/KWin", "org.kde.KWin", "showingDesktop").unwrap_or(false);
        let overview = kwin_overview();

        match dir {
            SliderDir::Up => {
                if showing_desktop {
                    let _ = self.invoke_kglobal("kwin", "Show Desktop");
                } else {
                    let _ = self.invoke_kglobal("kwin", "Overview");
                }
            }
            SliderDir::Down => {
                if showing_desktop {
                    // Already at the desktop; nothing to do.
                } else if overview {
                    let _ = self.invoke_kglobal("kwin", "Overview");
                } else {
                    let _ = self.invoke_kglobal("kwin", "Show Desktop");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continuous_throttle_enforces_threshold_and_interval() {
        let throttle = ContinuousThrottle::default();
        let key = ("swipe", 3, Direction::Up);
        let start = Instant::now();
        let interval = Duration::from_millis(100);

        // Below the threshold nothing fires.
        assert_eq!(throttle.poll(key, 0.01, 0.03, interval, start), None);
        assert_eq!(throttle.poll(key, 0.01, 0.03, interval, start), None);
        // The accumulated travel crosses the threshold -> fire with the exact total.
        assert_eq!(throttle.poll(key, 0.02, 0.03, interval, start), Some(0.04));
        // Distance is fine but the interval has not elapsed yet.
        assert_eq!(
            throttle.poll(key, 0.10, 0.03, interval, start + Duration::from_millis(50)),
            None
        );
        // ... once it has, the next sample fires with only the post-reset travel.
        assert_eq!(
            throttle.poll(
                key,
                0.10,
                0.03,
                interval,
                start + Duration::from_millis(150)
            ),
            Some(0.20)
        );
        // A different gesture keeps its own state.
        assert_eq!(
            throttle.poll(("pinch", 3, Direction::Out), 0.5, 0.03, interval, start),
            Some(0.5)
        );

        throttle.reset();
        // After a reset the interval no longer blocks.
        assert_eq!(
            throttle.poll(key, 0.5, 0.03, interval, start + Duration::from_millis(60)),
            Some(0.5)
        );
    }
}
