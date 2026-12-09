//! Asynchronous EVDEV multi-touch input listener.
//!
//! Auto-detects the touchpad among `/dev/input/event*` nodes, tracks
//! multi-touch (MT) slots asynchronously through Tokio, applies a smoothed
//! (EMA, α = 0.45) velocity filter, and forwards recognised gestures over a
//! bounded `tokio::sync::mpsc` channel.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use evdev::{
    AbsoluteAxisCode, Device, EventStream, EventSummary, EventType, InputEvent, KeyCode, PropType,
    SynchronizationCode,
};
use tokio::sync::mpsc;

use crate::config::Direction;

/// Velocity smoothing factor (matches the legacy engine).
const EMA_ALPHA: f64 = 0.45;
/// Ignore sub-noise movement below this normalised distance.
const MIN_DELTA: f64 = 0.002;
/// Treat inter-sample gaps longer than this (ms) as a brand-new swipe.
const RESET_GAP_MS: f64 = 250.0;
/// How long the fingers must stay (almost) still before a `hold` fires.
const HOLD_MS: u64 = 420;
/// Total normalised travel allowed over the hold window. Above this the gesture
/// is a swipe/pinch/rotate, not a hold.
const HOLD_MAX_MOVE: f64 = 0.05;
/// Minimum fingers for a hold (a single-finger tap is not a gesture).
const HOLD_MIN_FINGERS: u8 = 2;

/// A single incremental movement sample (emitted while fingers are down).
#[derive(Debug, Clone, Copy)]
pub struct Movement {
    pub kind: &'static str,
    pub fingers: u8,
    pub direction: Direction,
    /// Normalised distance travelled since the previous sample (0.0..=1.0).
    pub delta: f64,
    /// Smoothed instantaneous velocity (normalised span per second).
    pub velocity: f64,
}

/// A completed swipe, emitted when the last finger lifts.
#[derive(Debug, Clone)]
pub struct Gesture {
    pub kind: &'static str,
    pub fingers: u8,
    pub direction: Direction,
    /// Total normalised displacement over the swipe (0.0..=1.0).
    pub distance: f64,
    /// Smoothed final velocity (normalised span per second).
    pub velocity: f64,
    pub duration: Duration,
}

/// Events produced by the listener.
#[derive(Debug, Clone)]
pub enum GestureEvent {
    /// Periodic update while fingers are actively moving (~40 Hz).
    Movement(Movement),
    /// Finalized swipe on finger-lift.
    Swipe(Gesture),
    /// A fresh touch began (any finger landed). Lets the consumer brake an
    /// in-progress inertial coast instantly, before the first movement.
    Touch { fingers: u8 },
    /// Fingers held (nearly) still for `HOLD_MS`; emitted at most once per touch
    /// session, before the fingers lift.
    Hold(Gesture),
}

/// A detected touchpad device, ready to be turned into a listener.
pub struct Touchpad {
    pub path: PathBuf,
    pub name: String,
    device: Device,
    pub span_x: f64,
    pub span_y: f64,
}

/// Scan `/dev/input` for the first plausible multi-touch touchpad.
pub fn detect_touchpad() -> Result<Touchpad> {
    for (path, device) in evdev::enumerate() {
        if !is_touchpad(&device) {
            continue;
        }
        let (span_x, span_y) = axis_spans(&device);
        if span_x <= 0.0 || span_y <= 0.0 {
            continue;
        }
        let name = device.name().unwrap_or("unknown touchpad").to_owned();
        log::info!(
            "detected touchpad '{}' at {} (span_x={:.0}, span_y={:.0})",
            name,
            path.display(),
            span_x,
            span_y
        );
        return Ok(Touchpad {
            path,
            name,
            device,
            span_x,
            span_y,
        });
    }
    anyhow::bail!(
        "no multi-touch touchpad found in /dev/input (verify read access, e.g. 'input' group membership)"
    )
}

/// `true` when `device` reports multi-touch absolute axes but is not a direct
/// input device (touchscreens/tablets advertise `INPUT_PROP_DIRECT`).
fn is_touchpad(device: &Device) -> bool {
    if device.properties().contains(PropType::DIRECT) {
        return false;
    }
    device.supported_absolute_axes().is_some_and(|axes| {
        axes.contains(AbsoluteAxisCode::ABS_MT_POSITION_X)
            && axes.contains(AbsoluteAxisCode::ABS_MT_POSITION_Y)
    })
}

/// Read `ABS_X`/`ABS_Y` ranges (falling back to the MT equivalents) so that
/// reported positions can be normalised to `0.0..=1.0`.
fn axis_spans(device: &Device) -> (f64, f64) {
    let mut map: HashMap<AbsoluteAxisCode, i32> = HashMap::new();
    if let Ok(absinfo) = device.get_absinfo() {
        for (code, info) in absinfo {
            map.insert(code, info.maximum() - info.minimum());
        }
    }
    let span_x = map
        .get(&AbsoluteAxisCode::ABS_X)
        .or_else(|| map.get(&AbsoluteAxisCode::ABS_MT_POSITION_X))
        .copied()
        .unwrap_or(0)
        .abs() as f64;
    let span_y = map
        .get(&AbsoluteAxisCode::ABS_Y)
        .or_else(|| map.get(&AbsoluteAxisCode::ABS_MT_POSITION_Y))
        .copied()
        .unwrap_or(0)
        .abs() as f64;
    (span_x, span_y)
}

/// State machine that consumes raw MT events and emits `GestureEvent`s.
pub struct TouchpadListener {
    stream: EventStream,
    span_x: f64,
    span_y: f64,
    tick: Duration,

    current_slot: i32,
    /// Active finger slots -> their last reported (x, y).
    slots: HashMap<i32, (i32, i32)>,
    active: Option<ActiveGesture>,
    /// A finger landed while no others were down (a genuinely fresh touch).
    pending_touch: bool,
    /// `interference: shield` — hold an exclusive `EVIOCGRAB` while
    /// `shield_min_fingers`+ fingers are down so KWin cannot react.
    shield: bool,
    shield_min_fingers: u8,
    shield_engaged: bool,
    /// Slots whose lift happened while the shield was engaged. Synthetic lift
    /// events are injected for them on disengage so KWin's libinput does not
    /// believe contacts are still down (no stuck-touch state).
    lifted_while_grabbed: Vec<i32>,
    /// A grab failure has been logged (avoid spamming the journal).
    shield_warned: bool,
}

struct ActiveGesture {
    start_avg: (f64, f64),
    last_avg: (f64, f64),
    start_radius: f64,
    last_radius: f64,
    start_angle: f64,
    last_angle: f64,
    /// Radius/angle are only comparable while the tracked finger set is
    /// unchanged, so pinch/rotate are suppressed once a finger comes or goes.
    geometry_stable: bool,
    last_fingers: u8,
    started: Instant,
    last_time: Instant,
    last_tick: Instant,
    ema_velocity: f64,
    /// Highest `ema_velocity` reached during the gesture (used for flicks).
    peak_velocity: f64,
    max_fingers: u8,
    acc_x: f64,
    acc_y: f64,
    /// Total absolute travel since the touch began (normalised); used to decide
    /// whether a still finger set is a `hold` or an (aborted) gesture.
    moved: f64,
    /// A `hold` has already been emitted for this touch session.
    hold_fired: bool,
}

/// Compute centroid, mean radius, and the angle of the lowest occupied slot.
///
/// Slots are visited in id order so the reported angle does not depend on
/// `HashMap` iteration order — rotation deltas are only meaningful when the
/// same physical finger keeps the same reference position.
fn calc_geometry(slots: &HashMap<i32, (i32, i32)>) -> ((f64, f64), f64, f64) {
    if slots.is_empty() {
        return ((0.0, 0.0), 0.0, 0.0);
    }
    let n = slots.len() as f64;
    let mut keys: Vec<i32> = slots.keys().copied().collect();
    keys.sort_unstable();
    let (sum_x, sum_y) = keys.iter().fold((0.0, 0.0), |acc, key| {
        let (x, y) = slots[key];
        (acc.0 + x as f64, acc.1 + y as f64)
    });
    let cx = sum_x / n;
    let cy = sum_y / n;

    if n < 2.0 {
        return ((cx, cy), 0.0, 0.0);
    }

    let mut radius = 0.0;
    let mut angle = 0.0;
    for (i, key) in keys.iter().enumerate() {
        let (x, y) = slots[key];
        let dx = x as f64 - cx;
        let dy = y as f64 - cy;
        radius += dx.hypot(dy);
        if i == 0 {
            angle = dy.atan2(dx);
        }
    }
    ((cx, cy), radius / n, angle)
}

impl TouchpadListener {
    /// Create a listener for `touchpad`, sampling continuous movement every
    /// `tick`. With `shield` enabled the device is exclusively grabbed while
    /// `min_fingers`+ fingers are down (see the `interference:` config block).
    pub fn new(touchpad: Touchpad, tick: Duration, shield: bool, min_fingers: u8) -> Result<Self> {
        let stream = touchpad
            .device
            .into_event_stream()
            .context("failed to open asynchronous event stream")?;
        Ok(Self {
            stream,
            span_x: touchpad.span_x,
            span_y: touchpad.span_y,
            tick,
            current_slot: 0,
            slots: HashMap::new(),
            active: None,
            pending_touch: false,
            shield,
            shield_min_fingers: min_fingers.clamp(2, 5),
            shield_engaged: false,
            lifted_while_grabbed: Vec::new(),
            shield_warned: false,
        })
    }

    /// Consume events until the channel closes or a fatal error occurs.
    ///
    /// While a gesture is in progress the read is bounded by the `hold`
    /// deadline, so resting fingers still produce an event. `EventStream`
    /// keeps its read state in `self` (not in the future), which makes the
    /// timed await cancel-safe: no evdev sample can be lost.
    pub async fn run(mut self, tx: mpsc::Sender<GestureEvent>) -> Result<()> {
        loop {
            match self.hold_deadline() {
                Some(deadline) => {
                    match tokio::time::timeout_at(deadline, self.stream.next_event()).await {
                        Ok(event) => {
                            let event = event.context("error reading from touchpad")?;
                            self.consume(event, &tx).await?;
                        }
                        Err(_elapsed) => self.fire_hold(&tx).await?,
                    }
                }
                None => {
                    let event = self
                        .stream
                        .next_event()
                        .await
                        .context("error reading from touchpad")?;
                    self.consume(event, &tx).await?;
                }
            }
        }
    }

    /// The instant at which a still finger set becomes a `hold`.
    ///
    /// Returns `None` when no gesture is in flight, when the hold already fired,
    /// or when the fingers are moving too much for a hold to be plausible.
    fn hold_deadline(&self) -> Option<tokio::time::Instant> {
        let active = self.active.as_ref()?;
        let fingers = self.slots.len().min(255) as u8;
        if active.hold_fired || !hold_eligible(fingers, active.moved) {
            return None;
        }
        let due = active.started + Duration::from_millis(HOLD_MS);
        Some(tokio::time::Instant::from_std(due))
    }

    /// Emit the `hold` event for the current finger set.
    async fn fire_hold(&mut self, tx: &mpsc::Sender<GestureEvent>) -> Result<()> {
        let now = Instant::now();
        let fingers = self.slots.len().min(255) as u8;
        let Some(active) = self.active.as_mut() else {
            return Ok(());
        };
        // Re-check: the deadline may have been reached while a finger landed or
        // the fingers started moving.
        if active.hold_fired
            || !hold_eligible(fingers, active.moved)
            || fingers < active.last_fingers
        {
            return Ok(());
        }
        active.hold_fired = true;
        let started = active.started;
        let duration = now.duration_since(started);
        log::trace!("hold {fingers}F for {duration:?}");
        tx.send(GestureEvent::Hold(Gesture {
            kind: "hold",
            fingers,
            // A hold carries no direction; the resolver falls back to the
            // direction-agnostic binding.
            direction: Direction::Up,
            distance: active.moved,
            velocity: 0.0,
            duration,
        }))
        .await
        .context("gesture consumer closed")?;
        Ok(())
    }

    async fn consume(&mut self, event: InputEvent, tx: &mpsc::Sender<GestureEvent>) -> Result<()> {
        match event.destructure() {
            EventSummary::AbsoluteAxis(_, AbsoluteAxisCode::ABS_MT_SLOT, slot) => {
                self.current_slot = slot;
            }
            EventSummary::AbsoluteAxis(_, AbsoluteAxisCode::ABS_MT_TRACKING_ID, id) => {
                self.track(self.current_slot, id);
            }
            EventSummary::AbsoluteAxis(_, AbsoluteAxisCode::ABS_MT_POSITION_X, x) => {
                if let Some(pos) = self.slots.get_mut(&self.current_slot) {
                    pos.0 = x;
                }
            }
            EventSummary::AbsoluteAxis(_, AbsoluteAxisCode::ABS_MT_POSITION_Y, y) => {
                if let Some(pos) = self.slots.get_mut(&self.current_slot) {
                    pos.1 = y;
                }
            }
            EventSummary::Synchronization(_, SynchronizationCode::SYN_REPORT, _) => {
                self.on_report(tx).await?;
            }
            _ => {}
        }
        Ok(())
    }

    /// Track a contact: `id < 0` means the finger lifted from `slot`.
    fn track(&mut self, slot: i32, id: i32) {
        if id < 0 {
            self.slots.remove(&slot);
            if self.shield_engaged && !self.lifted_while_grabbed.contains(&slot) {
                self.lifted_while_grabbed.push(slot);
            }
            return;
        }
        self.lifted_while_grabbed.retain(|&s| s != slot);
        // The first finger of a fresh session (touchpad was empty) marks a new
        // touch, which the dispatcher uses to brake an in-progress coast.
        if self.slots.is_empty() {
            self.pending_touch = true;
        }
        self.slots.entry(slot).or_insert((0, 0));
    }

    /// Acquire an exclusive `EVIOCGRAB` on the touchpad so KWin's libinput sees
    /// nothing while a multi-finger gesture is in flight.
    fn engage_shield(&mut self) {
        if !self.shield || self.shield_engaged {
            return;
        }
        match self.stream.device_mut().grab() {
            Ok(()) => {
                self.shield_engaged = true;
                log::trace!("shield engaged (EVIOCGRAB)");
            }
            Err(e) => {
                if !self.shield_warned {
                    self.shield_warned = true;
                    log::warn!("failed to engage KWin interference shield (EVIOCGRAB): {e}");
                }
            }
        }
    }

    /// Release `EVIOCGRAB` and inject synthetic lift events for any slots that
    /// lifted while grabbed so KWin's libinput stays in sync.
    fn disengage_shield(&mut self) {
        if !self.shield_engaged {
            return;
        }
        if let Err(e) = self.stream.device_mut().ungrab() {
            log::warn!("failed to release KWin interference shield: {e}");
        }
        self.shield_engaged = false;
        log::trace!("shield disengaged");

        if !self.lifted_while_grabbed.is_empty() {
            let slots = std::mem::take(&mut self.lifted_while_grabbed);
            let all_lifted = self.slots.is_empty();
            let events = build_synthetic_lifts(&slots, all_lifted);
            if let Err(e) = self.stream.device_mut().send_events(&events) {
                log::trace!("synthetic lift injection skipped: {e}");
            }
        }
    }

    /// Emit the final `Swipe` for a finished gesture, if it moved far enough.
    async fn finalize_swipe(
        &self,
        tx: &mpsc::Sender<GestureEvent>,
        active: ActiveGesture,
        now: Instant,
    ) -> Result<()> {
        let dxn = (active.last_avg.0 - active.start_avg.0) / self.span_x;
        let dy_norm = (active.last_avg.1 - active.start_avg.1) / self.span_y;
        let dr_norm = (active.last_radius - active.start_radius) / self.span_x;
        let d_ang = active.last_angle - active.start_angle;

        let (kind, direction, delta) = if active.geometry_stable
            && active.max_fingers >= 2
            && dr_norm.abs() > 0.03
            && dr_norm.abs() > dxn.hypot(dy_norm)
        {
            let dir = if dr_norm > 0.0 {
                Direction::Out
            } else {
                Direction::In
            };
            ("pinch", dir, dr_norm.abs())
        } else if active.geometry_stable
            && active.max_fingers >= 2
            && d_ang.abs() > 0.2
            && d_ang.abs() > dxn.hypot(dy_norm)
        {
            let dir = if d_ang > 0.0 {
                Direction::Clockwise
            } else {
                Direction::Counterclockwise
            };
            ("rotate", dir, d_ang.abs())
        } else {
            ("swipe", classify(dxn, dy_norm), dxn.hypot(dy_norm))
        };

        if delta >= MIN_DELTA {
            tx.send(GestureEvent::Swipe(Gesture {
                kind,
                fingers: active.max_fingers,
                direction,
                distance: delta,
                velocity: active.peak_velocity,
                duration: now.duration_since(active.started),
            }))
            .await
            .context("gesture consumer closed")?;
        }
        Ok(())
    }

    async fn on_report(&mut self, tx: &mpsc::Sender<GestureEvent>) -> Result<()> {
        let now = Instant::now();

        // All fingers lifted -> finalise the swipe.
        if self.slots.is_empty() {
            if let Some(active) = self.active.take() {
                self.finalize_swipe(tx, active, now).await?;
            }
            self.disengage_shield();
            return Ok(());
        }

        let (avg, radius, angle) = calc_geometry(&self.slots);
        let fingers = self.slots.len().min(255) as u8;
        if fingers >= self.shield_min_fingers {
            self.engage_shield();
        } else {
            self.disengage_shield();
        }

        // A finger lifted mid-gesture: finalise and stop, rather than continuing
        // the gesture with the remaining fingers.
        if self
            .active
            .as_ref()
            .is_some_and(|a| fingers < a.last_fingers)
        {
            if let Some(active) = self.active.take() {
                self.finalize_swipe(tx, active, now).await?;
            }
            return Ok(());
        }

        match &mut self.active {
            None => {
                // A genuinely fresh touch (first finger on an empty pad) signals
                // the consumer so an in-progress coast can brake instantly. A
                // partial lift that leaves fingers down must NOT fire this.
                if self.pending_touch {
                    self.pending_touch = false;
                    tx.send(GestureEvent::Touch { fingers })
                        .await
                        .context("gesture consumer closed")?;
                }
                self.active = Some(ActiveGesture {
                    start_avg: avg,
                    last_avg: avg,
                    start_radius: radius,
                    last_radius: radius,
                    start_angle: angle,
                    last_angle: angle,
                    geometry_stable: true,
                    last_fingers: fingers,
                    started: now,
                    last_time: now,
                    last_tick: now,
                    ema_velocity: 0.0,
                    peak_velocity: 0.0,
                    max_fingers: fingers,
                    acc_x: 0.0,
                    acc_y: 0.0,
                    moved: 0.0,
                    hold_fired: false,
                });
            }
            Some(active) => {
                let dt = (now - active.last_time).as_secs_f64();
                if dt * 1000.0 > RESET_GAP_MS {
                    self.active = None;
                    return Ok(());
                }

                let dx = (avg.0 - active.last_avg.0) / self.span_x;
                let dy = (avg.1 - active.last_avg.1) / self.span_y;
                let speed = if dt > 0.0 { dx.hypot(dy) / dt } else { 0.0 };
                active.ema_velocity = active.ema_velocity * (1.0 - EMA_ALPHA) + speed * EMA_ALPHA;
                active.peak_velocity = active.peak_velocity.max(speed);
                active.max_fingers = active.max_fingers.max(fingers);
                active.moved += dx.hypot(dy);
                active.acc_x += dx;
                active.acc_y += dy;
                active.last_avg = avg;

                // A finger landing or lifting changes both the centroid and the
                // order fingers are sampled in, so radius/angle are no longer
                // comparable: re-anchor them and fall back to swipe detection
                // for the remainder of this gesture.
                if fingers == active.last_fingers {
                    active.last_radius = radius;
                    active.last_angle = angle;
                } else {
                    // A finger landed: the centroid, radius and angle all jump, so
                    // re-anchor the swipe origin, velocity and hold timer. (A
                    // finger *lifting* is handled earlier by finalising the swipe.)
                    active.geometry_stable = false;
                    active.last_fingers = fingers;
                    active.started = now;
                    active.last_tick = now;
                    active.start_avg = avg;
                    active.start_radius = radius;
                    active.start_angle = angle;
                    active.last_radius = radius;
                    active.last_angle = angle;
                    active.ema_velocity = 0.0;
                    active.peak_velocity = 0.0;
                    active.moved = 0.0;
                    active.acc_x = 0.0;
                    active.acc_y = 0.0;
                }
                active.last_time = now;

                if now.duration_since(active.last_tick) >= self.tick {
                    let dr_norm = (active.last_radius - active.start_radius) / self.span_x;
                    let d_ang = active.last_angle - active.start_angle;

                    let (kind, direction, delta) = if active.geometry_stable
                        && active.max_fingers >= 2
                        && dr_norm.abs() > active.acc_x.hypot(active.acc_y)
                    {
                        let dir = if dr_norm > 0.0 {
                            Direction::Out
                        } else {
                            Direction::In
                        };
                        ("pinch", dir, dr_norm.abs())
                    } else if active.geometry_stable
                        && active.max_fingers >= 2
                        && d_ang.abs() > 0.1
                        && d_ang.abs() > active.acc_x.hypot(active.acc_y)
                    {
                        let dir = if d_ang > 0.0 {
                            Direction::Clockwise
                        } else {
                            Direction::Counterclockwise
                        };
                        ("rotate", dir, d_ang.abs())
                    } else {
                        (
                            "swipe",
                            classify(active.acc_x, active.acc_y),
                            active.acc_x.hypot(active.acc_y),
                        )
                    };

                    if delta >= MIN_DELTA {
                        tx.send(GestureEvent::Movement(Movement {
                            kind,
                            fingers: active.max_fingers,
                            direction,
                            delta,
                            velocity: active.ema_velocity,
                        }))
                        .await
                        .context("gesture consumer closed")?;
                    }
                    active.acc_x = 0.0;
                    active.acc_y = 0.0;
                    active.last_tick = now;
                }
            }
        }
        Ok(())
    }
}

impl Drop for TouchpadListener {
    fn drop(&mut self) {
        if self.shield_engaged {
            let _ = self.stream.device_mut().ungrab();
            self.shield_engaged = false;
        }
    }
}

/// Build synthetic MT slot-lift events for contacts that lifted while the
/// device was grabbed, keeping KWin/libinput's slot state consistent.
fn build_synthetic_lifts(slots: &[i32], all_lifted: bool) -> Vec<InputEvent> {
    let mut events = Vec::with_capacity(slots.len() * 2 + 2);
    for &slot in slots {
        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_SLOT.0,
            slot,
        ));
        events.push(InputEvent::new(
            EventType::ABSOLUTE.0,
            AbsoluteAxisCode::ABS_MT_TRACKING_ID.0,
            -1,
        ));
    }
    if all_lifted {
        events.push(InputEvent::new(EventType::KEY.0, KeyCode::BTN_TOUCH.0, 0));
    }
    events.push(InputEvent::new(
        EventType::SYNCHRONIZATION.0,
        SynchronizationCode::SYN_REPORT.0,
        0,
    ));
    events
}

/// `true` when a still finger set may still turn into a `hold`.
fn hold_eligible(fingers: u8, moved: f64) -> bool {
    fingers >= HOLD_MIN_FINGERS && moved <= HOLD_MAX_MOVE
}

/// Classify a normalised displacement into a direction.
///
/// In EVDEV coordinates the origin is the top-left, so positive Y is "down".
fn classify(dx: f64, dy: f64) -> Direction {
    if dx.abs() >= dy.abs() {
        if dx >= 0.0 {
            Direction::Right
        } else {
            Direction::Left
        }
    } else if dy < 0.0 {
        Direction::Up
    } else {
        Direction::Down
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_swipe_directions() {
        assert_eq!(classify(0.5, 0.1), Direction::Right);
        assert_eq!(classify(-0.5, 0.1), Direction::Left);
        assert_eq!(classify(0.0, -0.5), Direction::Up);
        assert_eq!(classify(0.0, 0.5), Direction::Down);
        // The dominant axis wins, even when the other one is non-zero.
        assert_eq!(classify(0.3, -0.2), Direction::Right);
        assert_eq!(classify(0.1, -0.4), Direction::Up);
    }

    #[test]
    fn computes_centroid_radius_and_angle() {
        let mut one = HashMap::new();
        one.insert(0, (100, 100));
        assert_eq!(calc_geometry(&one), ((100.0, 100.0), 0.0, 0.0));

        // Four fingers on a 200 px circle centred at (100, 100).
        let mut square = HashMap::new();
        square.insert(0, (100, 200));
        square.insert(1, (200, 100));
        square.insert(2, (100, 0));
        square.insert(3, (0, 100));
        let ((cx, cy), radius, _angle) = calc_geometry(&square);
        assert!((cx - 100.0).abs() < 1e-9);
        assert!((cy - 100.0).abs() < 1e-9);
        assert!((radius - 100.0).abs() < 1e-9);

        // Two fingers: radius is the mean distance, angle is that of the first.
        let mut pair = HashMap::new();
        pair.insert(0, (200, 100));
        pair.insert(1, (0, 100));
        let ((cx, cy), radius, angle) = calc_geometry(&pair);
        assert!((cx - 100.0).abs() < 1e-9);
        assert!((cy - 100.0).abs() < 1e-9);
        assert!((radius - 100.0).abs() < 1e-9);
        // Slot 0 is at a zero angle from the centroid.
        assert!(angle.abs() < 1e-9);
    }

    #[test]
    fn empty_geometry_is_zero() {
        assert_eq!(calc_geometry(&HashMap::new()), ((0.0, 0.0), 0.0, 0.0));
    }

    #[test]
    fn hold_requires_two_quiet_fingers() {
        assert!(!hold_eligible(0, 0.0));
        assert!(!hold_eligible(1, 0.0));
        assert!(hold_eligible(HOLD_MIN_FINGERS, 0.0));
        assert!(hold_eligible(4, HOLD_MAX_MOVE));
        // Movement beyond the window means an (aborted) gesture, not a hold.
        assert!(!hold_eligible(3, HOLD_MAX_MOVE + 0.001));
    }

    #[test]
    fn synthetic_lifts_end_with_syn_report() {
        let events = build_synthetic_lifts(&[0, 2], true);
        // 2 slots * 2 events + BTN_TOUCH(0) + SYN_REPORT
        assert_eq!(events.len(), 6);
        assert_eq!(events[4].event_type(), EventType::KEY);
        assert_eq!(events[4].value(), 0);
        assert_eq!(events[5].event_type(), EventType::SYNCHRONIZATION);

        let partial = build_synthetic_lifts(&[1], false);
        // 1 slot * 2 events + SYN_REPORT (no BTN_TOUCH since fingers remain)
        assert_eq!(partial.len(), 3);
        assert_eq!(partial[2].event_type(), EventType::SYNCHRONIZATION);
    }
}
