//! Touchpad gesture daemon for KDE Plasma on Wayland.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Context;
use log::{Level, LevelFilter, Log, Metadata, Record};
use tokio::sync::mpsc;

use fusuma_daemon::config::{Config, Direction, SliderConfig, SwipeAction};
use fusuma_daemon::dispatcher::Dispatcher;
use fusuma_daemon::input_listener::{GestureEvent, TouchpadListener, detect_touchpad};

/// Continuous-movement sampling cadence for update gestures (~40 Hz).
const TICK: Duration = Duration::from_micros(24_000);
const USAGE: &str = "\
fusuma-daemon - touchpad gesture daemon for KDE Plasma Wayland

USAGE:
    fusuma-daemon [OPTIONS]

OPTIONS:
    -c, --config <path>       Use an alternative config.yml
        --once                Print device geometry and synthetic gesture resolution, then exit
        --test-chime          Play the volume-change chime once and exit
        --completions <shell> Print a completion script (bash|zsh|fish) and exit
    -h, --help                Print this help and exit
    -V, --version             Print the version and exit
";

/// What the command line asked for.
enum Cli {
    Run(Option<PathBuf>),
    Once(Option<PathBuf>),
    TestChime,
    Completions(String),
}

#[tokio::main(flavor = "multi_thread", worker_threads = 2)]
async fn main() -> anyhow::Result<()> {
    init_logging();

    let config_path = match parse_args()? {
        Cli::Run(path) => path,
        Cli::Once(path) => {
            run_once(path);
            return Ok(());
        }
        Cli::TestChime => {
            let played = fusuma_daemon::dispatcher::play_chime_once()?;
            println!("[INFO]  chime played: {played}");
            return Ok(());
        }
        Cli::Completions(shell) => {
            return fusuma_daemon::completions::print(
                fusuma_daemon::completions::Program::Daemon,
                &shell,
            );
        }
    };

    let config = load_config(config_path);
    let slider = SliderConfig::load_default();
    let physics = slider.physics;

    let bindings = config.binding_count();
    log::info!("Fusuma daemon starting ({bindings} bindings: swipe/pinch/rotate/hold)");
    log::debug!("environment: {}", fusuma_daemon::kde::environment_summary());
    if !config.hold.is_empty() {
        let counts: Vec<String> = config.hold.keys().map(|f| format!("{f}F")).collect();
        log::info!("hold gesture enabled for {}", counts.join(", "));
    }
    if config.interference.shield() {
        log::info!(
            "KWin interference shield enabled (EVIOCGRAB at {}+ fingers)",
            config.interference.min_fingers()
        );
    } else {
        let conflicts = fusuma_daemon::kde::conflicts(&config);
        if !conflicts.is_empty() {
            log::info!(
                "KWin gesture overlap detected ({}); set `interference: {{ mode: shield }}` to suppress KWin",
                conflicts.len()
            );
            for c in conflicts {
                log::debug!("  overlap: {c}");
            }
        }
    }
    log::debug!("physics: {physics:?}");

    let touchpad = detect_touchpad().context("no usable touchpad device found")?;
    log::info!(
        "listening on touchpad '{}' ({})",
        touchpad.name,
        touchpad.path.display()
    );

    let (tx, rx) = mpsc::channel::<GestureEvent>(256);

    // Asynchronous input listener task. `run` only returns on a fatal error, so
    // keep a handle so the supervisor below can fail fast instead of hanging.
    let listener = TouchpadListener::new(
        touchpad,
        TICK,
        config.interference.shield(),
        config.interference.min_fingers(),
    )?;
    let listener_task = tokio::spawn(async move { listener.run(tx).await });
    let listener_abort = listener_task.abort_handle();

    // Native dispatcher on a dedicated OS thread; blocking DBus/PipeWire calls
    // never stall the Tokio executor.
    let dispatcher = Arc::new(Dispatcher::new(
        config,
        physics,
        slider.sound_mode,
        slider.settle_chime_sec,
        slider.soft_tick_ms,
    ));
    let dispatcher_thread = std::thread::Builder::new()
        .name("fusuma-dispatcher".into())
        .spawn(move || {
            let mut rx = rx;
            while let Some(event) = rx.blocking_recv() {
                dispatcher.handle_event(event);
            }
            log::info!("dispatcher stopped");
        })
        .context("failed to spawn dispatcher thread")?;

    // Supervise both shutdown paths: an external signal, or the listener dying
    // (device removed / read error), which also closes the event channel.
    let result = tokio::select! {
        _ = wait_for_shutdown() => Ok(()),
        outcome = listener_task => match outcome {
            Ok(Ok(())) => {
                log::info!("input listener stopped");
                Ok(())
            }
            Ok(Err(e)) => {
                log::error!("input listener terminated: {e:#}");
                Err(e)
            }
            Err(join) => {
                log::error!("input listener task failed: {join}");
                Err(anyhow::anyhow!("input listener task failed: {join}"))
            }
        },
    };

    // Tear down cleanly: stop the listener (closing the channel) and join the
    // dispatcher thread so nothing is left running when we exit.
    log::info!("shutting down");
    listener_abort.abort();
    if let Err(panic) = dispatcher_thread.join() {
        log::warn!("dispatcher thread panicked: {panic:?}");
    }

    result
}

fn parse_args() -> anyhow::Result<Cli> {
    let mut config = None;
    let mut once = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("fusuma-daemon {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-c" | "--config" => {
                config = Some(
                    args.next()
                        .map(PathBuf::from)
                        .context("--config needs a path")?,
                );
            }
            "--once" => once = true,
            "--test-chime" => return Ok(Cli::TestChime),
            "--completions" => {
                let shell = args
                    .next()
                    .context("--completions needs a shell (bash|zsh|fish)")?;
                return Ok(Cli::Completions(shell));
            }
            other => {
                eprintln!("[WARN]  ignoring unknown argument '{other}'");
            }
        }
    }
    if once {
        Ok(Cli::Once(config))
    } else {
        Ok(Cli::Run(config))
    }
}

fn describe_action(action: &SwipeAction) -> String {
    let kind = if action.is_continuous() {
        "continuous"
    } else {
        "discrete"
    };
    let payload = action
        .view_toggle()
        .map(|d| format!("view_toggle:{d}"))
        .or_else(|| action.sendkey().map(|k| format!("sendkey:{k}")))
        .or_else(|| action.keypress().map(|k| format!("keypress:{k}")))
        .or_else(|| action.command().map(|c| format!("command:{c}")))
        .unwrap_or_else(|| "<empty>".to_owned());
    format!("{kind} ({payload}, threshold={:.3})", action.threshold())
}

fn run_once(config_path: Option<PathBuf>) {
    let config = load_config(config_path);
    println!("environment: {}", fusuma_daemon::kde::environment_summary());
    println!(
        "bindings: {} (interference: {}, min_fingers: {})",
        config.binding_count(),
        config.interference.mode,
        config.interference.min_fingers()
    );
    match detect_touchpad() {
        Ok(tp) => println!(
            "touchpad: '{}' at {} (span {:.0}x{:.0})",
            tp.name,
            tp.path.display(),
            tp.span_x,
            tp.span_y
        ),
        Err(e) => println!("touchpad: none ({e:#})"),
    }
    for (kind, fingers, dir) in [
        ("swipe", 3, Direction::Up),
        ("swipe", 3, Direction::Left),
        ("swipe", 4, Direction::Up),
        ("pinch", 3, Direction::Out),
        ("rotate", 2, Direction::Clockwise),
        ("hold", 3, Direction::Up),
    ] {
        let resolved = config
            .resolve_action(None, kind, fingers, dir)
            .map(describe_action)
            .unwrap_or_else(|| "unbound".to_owned());
        println!("synthetic {kind} {fingers}F {dir}: {resolved}");
    }
}

fn load_config(override_path: Option<PathBuf>) -> Config {
    match override_path {
        Some(path) => match Config::load(&path) {
            Ok(config) => {
                log::info!("loaded config from {}", path.display());
                config
            }
            Err(e) => {
                log::warn!("failed to load {}: {e:#}; using defaults", path.display());
                Config::default()
            }
        },
        None => match Config::load_default() {
            Ok(Some(config)) => {
                log::info!("loaded config from {}", Config::default_path().display());
                config
            }
            Ok(None) => {
                log::warn!(
                    "no config.yml at {}; using defaults",
                    Config::default_path().display()
                );
                Config::default()
            }
            Err(e) => {
                log::warn!("failed to load config: {e:#}; using defaults");
                Config::default()
            }
        },
    }
}

async fn wait_for_shutdown() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate()).expect("install SIGTERM handler");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => log::info!("received SIGINT"),
            _ = term.recv() => log::info!("received SIGTERM"),
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
    }
}

struct Logger {
    max: LevelFilter,
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata) -> bool {
        metadata.level().to_level_filter() <= self.max
    }

    fn log(&self, record: &Record) {
        if !self.enabled(record.metadata()) {
            return;
        }
        match record.level() {
            Level::Error => eprintln!("[ERROR] {}\n", record.args()),
            Level::Warn => eprintln!("[WARN]  {}", record.args()),
            Level::Info => println!("[INFO]  {}", record.args()),
            Level::Debug => println!("[DEBUG] {}", record.args()),
            Level::Trace => println!("[TRACE] {}", record.args()),
        }
    }

    fn flush(&self) {}
}

fn init_logging() {
    let level = std::env::var("FUSUMA_LOG")
        .or_else(|_| std::env::var("RUST_LOG"))
        .ok()
        .and_then(|s| s.parse::<LevelFilter>().ok())
        .unwrap_or(LevelFilter::Info);
    let logger: &'static Logger = Box::leak(Box::new(Logger { max: level }));
    if log::set_logger(logger).is_ok() {
        log::set_max_level(level);
    }
}
