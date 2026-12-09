//! Application state, key handling, and interactive tab workflows for `fusuma-manager`.

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use fusuma_daemon::config::{Config, Physics, SliderConfig, SoundMode, SwipeAction};
use fusuma_daemon::dispatcher;
use fusuma_daemon::gesture_board::{
    GestureBoard, GestureSlot, SlotFilter, ToggleOutcome, describe_action, ordered_catalog,
};
use fusuma_daemon::migrate;
use fusuma_daemon::platform::SystemInfo;
use fusuma_daemon::presets::{self, CustomAction};
use fusuma_daemon::service;

/// Top-level TUI tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Presets,
    Custom,
    Sliders,
    Service,
    Setup,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Presets,
        Tab::Custom,
        Tab::Sliders,
        Tab::Service,
        Tab::Setup,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Presets => "1 Presets",
            Tab::Custom => "2 Custom",
            Tab::Sliders => "3 Sliders & Sound",
            Tab::Service => "4 Service & KWin",
            Tab::Setup => "5 Setup",
        }
    }

    pub fn next(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + 1) % Self::ALL.len()]
    }

    pub fn prev(self) -> Self {
        let idx = Self::ALL.iter().position(|t| *t == self).unwrap_or(0);
        Self::ALL[(idx + Self::ALL.len() - 1) % Self::ALL.len()]
    }

    pub fn from_digit(c: char) -> Option<Self> {
        match c {
            '1' => Some(Tab::Presets),
            '2' => Some(Tab::Custom),
            '3' => Some(Tab::Sliders),
            '4' => Some(Tab::Service),
            '5' => Some(Tab::Setup),
            _ => None,
        }
    }
}

/// One entry in the `ActionPicker` modal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerItem {
    Catalog { idx: usize, recommended: bool },
    CustomCommand,
    ClearBinding,
}

/// Which text prompt is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptKind {
    CustomCommand(GestureSlot),
    ExactThreshold(GestureSlot),
}

/// Active modal overlay (swallows all key events while open).
#[derive(Debug, Clone)]
pub enum Modal {
    ActionPicker {
        slot: GestureSlot,
        items: Vec<PickerItem>,
        selected: usize,
    },
    TextPrompt {
        title: String,
        hint: String,
        buffer: String,
        kind: PromptKind,
    },
}

/// Built-in preset descriptors for the `Presets` tab.
pub struct PresetSpec {
    pub name: &'static str,
    pub summary: &'static str,
    pub build: fn() -> Config,
}

pub const PRESETS: [PresetSpec; 5] = [
    PresetSpec {
        name: "Windows Classic (3F Alt-Tab)",
        summary: "3F up/down view toggle, 3F left/right Walk Windows (browser tabs via context), 4F volume slider, 4F desktops.",
        build: presets::windows_classic,
    },
    PresetSpec {
        name: "Windows Slider (3F Volume)",
        summary: "3F up/down view toggle, 3F left/right volume slider, 4F brightness slider, 4F desktop switching.",
        build: presets::windows_slider,
    },
    PresetSpec {
        name: "macOS (Natural scrolling)",
        summary: "3F Overview/Expose, 3F left/right desktops (natural direction), 4F Grid/Show Desktop + volume slider.",
        build: || presets::macos(true),
    },
    PresetSpec {
        name: "macOS (Direct scrolling)",
        summary: "3F Overview/Expose, 3F left/right desktops (direct direction), 4F Grid/Show Desktop + volume slider.",
        build: || presets::macos(false),
    },
    PresetSpec {
        name: "Zoom & Present (3F Pinch Zoom)",
        summary: "Continuous 3F pinch Zoom In/Out, 4F window scrub, 4F volume slider, 4F hold Actual Size.",
        build: presets::zoom_present,
    },
];

pub const SLIDER_ROW_COUNT: usize = 8;
pub const SERVICE_ITEMS: [&str; 12] = [
    "Start Daemon",
    "Stop Daemon",
    "Restart Daemon (reload config)",
    "Enable Systemd User Service (recommended)",
    "Enable KDE XDG Autostart (.desktop)",
    "KWin Mode: Coexist (both fusuma and KWin react)",
    "KWin Mode: Shield at 3+ fingers (EVIOCGRAB suppresses KWin 3F/4F)",
    "KWin Mode: Shield at 4+ fingers (keep KWin 3F, suppress KWin 4F)",
    "Check KWin Gesture Overlaps",
    "Spawn Live Debug Trace (FUSUMA_LOG=trace)",
    "Restore Latest Config Backup",
    "Migrate Legacy Config (v2 -> v3 layout)",
];

pub const SETUP_ITEMS: [&str; 6] = [
    "Add current user to 'input' group (read touchpad)",
    "Install /dev/uinput udev rule (key injection)",
    "Install binaries to ~/.local/bin",
    "Show package hints for this distro",
    "Uninstall (keep config backups)",
    "Uninstall (delete everything)",
];

const FLICK_MIN: i64 = 500;
const FLICK_MAX: i64 = 5000;
const MAX_VOL_MIN: u8 = 50;
const MAX_VOL_MAX: u8 = 150;

pub struct App {
    pub tab: Tab,
    pub selected: usize,
    pub filter: SlotFilter,
    pub board: GestureBoard,
    pub slider: SliderConfig,
    pub slider_dirty: bool,
    pub catalog: Vec<CustomAction>,
    pub sys: SystemInfo,
    pub message: Option<String>,
    pub modal: Option<Modal>,
    pub quit_confirm: bool,
    pub should_quit: bool,
}

impl App {
    pub fn new() -> Self {
        App {
            tab: Tab::Presets,
            selected: 0,
            filter: SlotFilter::All,
            board: GestureBoard::load_default(),
            slider: SliderConfig::load_default(),
            slider_dirty: false,
            catalog: presets::custom_catalog(),
            sys: SystemInfo::detect(),
            message: None,
            modal: None,
            quit_confirm: false,
            should_quit: false,
        }
    }

    /// Deterministic, filesystem-free constructor for unit tests.
    #[cfg(test)]
    pub fn for_test() -> Self {
        App {
            tab: Tab::Presets,
            selected: 0,
            filter: SlotFilter::All,
            board: GestureBoard::new(
                presets::windows_classic(),
                std::collections::BTreeMap::new(),
            ),
            slider: SliderConfig::default(),
            slider_dirty: false,
            catalog: presets::custom_catalog(),
            sys: SystemInfo::detect(),
            message: None,
            modal: None,
            quit_confirm: false,
            should_quit: false,
        }
    }

    pub fn any_dirty(&self) -> bool {
        self.board.dirty || self.slider_dirty
    }

    pub fn visible_slots(&self) -> Vec<GestureSlot> {
        self.filter.slots()
    }

    pub fn selected_slot(&self) -> Option<GestureSlot> {
        let slots = self.visible_slots();
        slots.get(self.selected).copied()
    }

    pub fn row_count(&self) -> usize {
        match self.tab {
            Tab::Presets => PRESETS.len(),
            Tab::Custom => self.visible_slots().len(),
            Tab::Sliders => SLIDER_ROW_COUNT,
            Tab::Service => SERVICE_ITEMS.len(),
            Tab::Setup => SETUP_ITEMS.len(),
        }
    }

    pub fn clamp_selection(&mut self) {
        let count = self.row_count();
        if count == 0 {
            self.selected = 0;
        } else if self.selected >= count {
            self.selected = count - 1;
        }
    }

    pub fn switch_tab(&mut self, tab: Tab) {
        self.tab = tab;
        self.selected = 0;
        self.quit_confirm = false;
        self.clamp_selection();
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if self.modal.is_some() {
            self.handle_modal_key(key.code);
            return;
        }

        match key.code {
            KeyCode::Tab => {
                self.switch_tab(self.tab.next());
                return;
            }
            KeyCode::BackTab => {
                self.switch_tab(self.tab.prev());
                return;
            }
            KeyCode::Char(c) if key.modifiers == KeyModifiers::NONE => {
                if let Some(tab) = Tab::from_digit(c) {
                    self.switch_tab(tab);
                    return;
                }
            }
            _ => {}
        }

        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => {
                if self.any_dirty() && !self.quit_confirm {
                    self.quit_confirm = true;
                    self.message = Some(
                        "Unsaved changes — press s to save, or press q again to quit without saving."
                            .into(),
                    );
                } else {
                    self.should_quit = true;
                }
                return;
            }
            KeyCode::Up | KeyCode::Char('k') => {
                self.quit_confirm = false;
                self.selected = self.selected.saturating_sub(1);
                return;
            }
            KeyCode::Down | KeyCode::Char('j') => {
                self.quit_confirm = false;
                let count = self.row_count();
                if count > 0 && self.selected + 1 < count {
                    self.selected += 1;
                }
                return;
            }
            _ => {}
        }

        self.quit_confirm = false;
        match self.tab {
            Tab::Presets => self.handle_presets_key(key.code),
            Tab::Custom => self.handle_custom_key(key.code),
            Tab::Sliders => self.handle_sliders_key(key.code),
            Tab::Service => self.handle_service_key(key.code),
            Tab::Setup => self.handle_setup_key(key.code),
        }
    }

    fn handle_presets_key(&mut self, code: KeyCode) {
        let Some(spec) = PRESETS.get(self.selected) else {
            return;
        };
        match code {
            KeyCode::Enter => {
                self.board.apply_preset((spec.build)());
                match self.board.save_default() {
                    Ok(()) => {
                        let reloaded = service::reload_if_running().unwrap_or(false);
                        let suffix = if reloaded { " (daemon reloaded)" } else { "" };
                        self.message = Some(format!("Applied '{}' {suffix}.", spec.name));
                    }
                    Err(e) => self.message = Some(format!("Error saving preset: {e:#}")),
                }
            }
            KeyCode::Char('e') => {
                self.board.apply_preset((spec.build)());
                self.switch_tab(Tab::Custom);
                self.message = Some(format!(
                    "Loaded '{}' into Custom board (press s to save).",
                    spec.name
                ));
            }
            _ => {}
        }
    }

    fn handle_custom_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Left | KeyCode::Char('h') => {
                self.filter = self.filter.prev();
                self.selected = 0;
            }
            KeyCode::Right | KeyCode::Char('l') => {
                self.filter = self.filter.next();
                self.selected = 0;
            }
            KeyCode::Char(' ') => {
                let Some(slot) = self.selected_slot() else {
                    return;
                };
                match self.board.toggle(slot) {
                    ToggleOutcome::Disabled => {
                        self.message = Some(format!(
                            "{} disabled (action kept in stash; press s to save).",
                            slot.label()
                        ));
                    }
                    ToggleOutcome::Enabled => {
                        self.message = Some(format!("{} enabled (press s to save).", slot.label()));
                    }
                    ToggleOutcome::NeedsAction => self.open_action_picker(slot),
                }
            }
            KeyCode::Enter => {
                if let Some(slot) = self.selected_slot() {
                    self.open_action_picker(slot);
                }
            }
            KeyCode::Char('-') | KeyCode::Char('[') => {
                if let Some(slot) = self.selected_slot() {
                    match self.board.adjust_threshold(slot, -0.02) {
                        Some(v) => {
                            self.message = Some(format!("{} threshold -> {v:.2}", slot.label()))
                        }
                        None => {
                            self.message =
                                Some("Bind an action first (Enter) to adjust threshold.".into())
                        }
                    }
                }
            }
            KeyCode::Char('+') | KeyCode::Char('=') | KeyCode::Char(']') => {
                if let Some(slot) = self.selected_slot() {
                    match self.board.adjust_threshold(slot, 0.02) {
                        Some(v) => {
                            self.message = Some(format!("{} threshold -> {v:.2}", slot.label()))
                        }
                        None => {
                            self.message =
                                Some("Bind an action first (Enter) to adjust threshold.".into())
                        }
                    }
                }
            }
            KeyCode::Char('t') => {
                if let Some(slot) = self.selected_slot() {
                    if let Some(current) = self.board.effective_threshold(slot) {
                        self.modal = Some(Modal::TextPrompt {
                            title: format!("Threshold · {}", slot.label()),
                            hint: "Travel threshold (0.01–1.00). Enter to apply · Esc to cancel"
                                .into(),
                            buffer: format!("{current:.2}"),
                            kind: PromptKind::ExactThreshold(slot),
                        });
                    } else {
                        self.message =
                            Some("Bind an action first (Enter) before setting threshold.".into());
                    }
                }
            }
            KeyCode::Char('x') | KeyCode::Delete | KeyCode::Backspace => {
                if let Some(slot) = self.selected_slot() {
                    self.board.set_action(slot, None);
                    self.message = Some(format!("Cleared {} (press s to save).", slot.label()));
                }
            }
            KeyCode::Char('s') => self.save_custom_board(),
            _ => {}
        }
    }

    fn save_custom_board(&mut self) {
        match self.board.save_default() {
            Ok(()) => {
                let reloaded = service::reload_if_running().unwrap_or(false);
                self.message = Some(if reloaded {
                    "Saved config.yml + disabled.yml and reloaded daemon.".into()
                } else {
                    "Saved config.yml + disabled.yml.".into()
                });
            }
            Err(e) => self.message = Some(format!("Error saving config: {e:#}")),
        }
    }

    fn open_action_picker(&mut self, slot: GestureSlot) {
        let mut items: Vec<PickerItem> = ordered_catalog(slot, &self.catalog)
            .into_iter()
            .map(|(idx, recommended)| PickerItem::Catalog { idx, recommended })
            .collect();
        items.push(PickerItem::CustomCommand);
        items.push(PickerItem::ClearBinding);
        self.modal = Some(Modal::ActionPicker {
            slot,
            items,
            selected: 0,
        });
    }

    fn handle_sliders_key(&mut self, code: KeyCode) {
        match code {
            KeyCode::Char('c') => self.run_test_chime(),
            KeyCode::Char('s') => self.save_sliders(),
            KeyCode::Left | KeyCode::Char('h') | KeyCode::Char('-') => match self.selected {
                0 => self.cycle_profile(-1),
                1 => self.toggle_momentum(),
                2 => self.adjust_flick(-100),
                3 => self.adjust_max_volume(-5),
                4 => self.toggle_auto_unmute(),
                5 => self.cycle_sound_mode(-1),
                _ => {}
            },
            KeyCode::Right | KeyCode::Char('l') | KeyCode::Char('+') | KeyCode::Char('=') => {
                match self.selected {
                    0 => self.cycle_profile(1),
                    1 => self.toggle_momentum(),
                    2 => self.adjust_flick(100),
                    3 => self.adjust_max_volume(5),
                    4 => self.toggle_auto_unmute(),
                    5 => self.cycle_sound_mode(1),
                    _ => {}
                }
            }
            KeyCode::Char(' ') | KeyCode::Enter => match self.selected {
                0 => self.cycle_profile(1),
                1 => self.toggle_momentum(),
                4 => self.toggle_auto_unmute(),
                5 => self.cycle_sound_mode(1),
                6 => self.run_test_chime(),
                7 => self.save_sliders(),
                _ => {}
            },
            _ => {}
        }
    }

    fn cycle_profile(&mut self, dir: i32) {
        let presets = Physics::presets();
        let cur = presets
            .iter()
            .position(|(name, _)| *name == self.slider.profile);
        let next = match cur {
            Some(i) => (i as i32 + dir).rem_euclid(presets.len() as i32) as usize,
            None => 0,
        };
        let (name, physics) = presets[next];
        let max_volume = self.slider.physics.max_volume;
        let auto_unmute = self.slider.physics.auto_unmute_on_up;
        self.slider.profile = name.to_owned();
        self.slider.physics = physics;
        self.slider.physics.max_volume = max_volume;
        self.slider.physics.auto_unmute_on_up = auto_unmute;
        self.slider_dirty = true;
    }

    fn toggle_momentum(&mut self) {
        self.slider.physics.momentum = !self.slider.physics.momentum;
        self.slider.profile = "custom".to_owned();
        self.slider_dirty = true;
    }

    fn adjust_flick(&mut self, delta: i64) {
        self.slider.physics.flick_threshold_milli =
            (self.slider.physics.flick_threshold_milli + delta).clamp(FLICK_MIN, FLICK_MAX);
        self.slider.profile = "custom".to_owned();
        self.slider_dirty = true;
    }

    fn adjust_max_volume(&mut self, delta: i16) {
        let next = (self.slider.physics.max_volume as i16 + delta)
            .clamp(MAX_VOL_MIN as i16, MAX_VOL_MAX as i16) as u8;
        self.slider.physics.max_volume = next;
        self.slider_dirty = true;
    }

    fn toggle_auto_unmute(&mut self) {
        self.slider.physics.auto_unmute_on_up = !self.slider.physics.auto_unmute_on_up;
        self.slider_dirty = true;
    }

    fn cycle_sound_mode(&mut self, dir: i32) {
        const MODES: [SoundMode; 4] = [
            SoundMode::OnStop,
            SoundMode::Silent,
            SoundMode::SoftTick,
            SoundMode::EveryStep,
        ];
        let cur = MODES
            .iter()
            .position(|m| *m == self.slider.sound_mode)
            .unwrap_or(0);
        let next = (cur as i32 + dir).rem_euclid(MODES.len() as i32) as usize;
        self.slider.sound_mode = MODES[next];
        self.slider_dirty = true;
    }

    fn run_test_chime(&mut self) {
        match dispatcher::play_chime_once() {
            Ok(cmd) => self.message = Some(format!("Played chime: {cmd}")),
            Err(e) => self.message = Some(format!("Chime failed: {e:#}")),
        }
    }

    fn save_sliders(&mut self) {
        match self.slider.save_default() {
            Ok(()) => {
                self.slider_dirty = false;
                let reloaded = service::reload_if_running().unwrap_or(false);
                self.message = Some(if reloaded {
                    "Saved slider.conf and reloaded daemon.".into()
                } else {
                    "Saved slider.conf.".into()
                });
            }
            Err(e) => self.message = Some(format!("Error saving slider.conf: {e:#}")),
        }
    }

    fn handle_service_key(&mut self, code: KeyCode) {
        if code != KeyCode::Enter {
            return;
        }
        let outcome: anyhow::Result<String> = match self.selected {
            0 => service::start_daemon().map(|_| "Daemon started.".into()),
            1 => service::stop_daemon().map(|_| "Daemon stopped.".into()),
            2 => service::restart_daemon().map(|_| "Daemon restarted.".into()),
            3 => service::deploy_systemd_unit().map(|_| {
                if self.sys.input_group_active() {
                    "Systemd user service enabled & started.".into()
                } else {
                    "Systemd user service enabled — add user to 'input' group and re-login.".into()
                }
            }),
            4 => service::deploy_autostart().map(|_| "KDE XDG autostart entry installed.".into()),
            5 => service::set_interference("coexist", 3).map(|m| self.refresh_interference_msg(m)),
            6 => service::set_interference("shield", 3).map(|m| self.refresh_interference_msg(m)),
            7 => service::set_interference("shield", 4).map(|m| self.refresh_interference_msg(m)),
            8 => Ok(service::kwin_conflicts_summary()),
            9 => service::live_debug().map(|_| "Spawned debug process (FUSUMA_LOG=trace).".into()),
            10 => service::restore_latest_backup().map(|_| {
                self.board = GestureBoard::load_default();
                "Restored latest backup.".into()
            }),
            11 => migrate::migrate_default(false).map(|changes| {
                self.board = GestureBoard::load_default();
                if changes.is_empty() {
                    "Config is already in the v3 layout.".into()
                } else {
                    format!("Migrated: {}", changes.join("; "))
                }
            }),
            _ => Ok(String::new()),
        };
        self.message = Some(match outcome {
            Ok(msg) if msg.is_empty() => "Done.".into(),
            Ok(msg) => msg,
            Err(e) => format!("Error: {e:#}"),
        });
    }

    fn refresh_interference_msg(&mut self, msg: String) -> String {
        if let Ok(cfg) = Config::load(Config::default_path()) {
            self.board.config.interference = cfg.interference;
        }
        msg
    }

    fn handle_setup_key(&mut self, code: KeyCode) {
        if code != KeyCode::Enter {
            return;
        }
        let outcome: anyhow::Result<String> = match self.selected {
            0 => service::grant_input_group(),
            1 => service::install_uinput_rule(),
            2 => service::install_local_bin(),
            3 => Ok(service::package_hints(&self.sys).join("  |  ")),
            4 => service::uninstall(true).map(|_| {
                self.should_quit = true;
                format!(
                    "Uninstalled service & config; backups kept in {}",
                    Config::default_config_dir().join("backups").display()
                )
            }),
            5 => service::uninstall(false).map(|_| {
                self.should_quit = true;
                "Uninstalled service and deleted ~/.config/fusuma.".into()
            }),
            _ => Ok(String::new()),
        };
        self.message = Some(match outcome {
            Ok(msg) if msg.is_empty() => "Done.".into(),
            Ok(msg) => msg,
            Err(e) => format!("Error: {e:#}"),
        });
        self.sys = SystemInfo::detect();
    }

    fn handle_modal_key(&mut self, code: KeyCode) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::ActionPicker {
                slot,
                items,
                mut selected,
            } => match code {
                KeyCode::Esc => {}
                KeyCode::Up | KeyCode::Char('k') => {
                    selected = selected.saturating_sub(1);
                    self.modal = Some(Modal::ActionPicker {
                        slot,
                        items,
                        selected,
                    });
                }
                KeyCode::Down | KeyCode::Char('j') => {
                    if !items.is_empty() && selected + 1 < items.len() {
                        selected += 1;
                    }
                    self.modal = Some(Modal::ActionPicker {
                        slot,
                        items,
                        selected,
                    });
                }
                KeyCode::PageUp => {
                    selected = selected.saturating_sub(8);
                    self.modal = Some(Modal::ActionPicker {
                        slot,
                        items,
                        selected,
                    });
                }
                KeyCode::PageDown => {
                    if !items.is_empty() {
                        selected = (selected + 8).min(items.len() - 1);
                    }
                    self.modal = Some(Modal::ActionPicker {
                        slot,
                        items,
                        selected,
                    });
                }
                KeyCode::Enter => match items.get(selected).copied() {
                    Some(PickerItem::Catalog { idx, .. }) => {
                        let action = self.catalog[idx].to_swipe_action();
                        let label = describe_action(&action, &self.catalog);
                        self.board.set_action(slot, Some(action));
                        self.message =
                            Some(format!("{} -> {} (press s to save).", slot.label(), label));
                    }
                    Some(PickerItem::CustomCommand) => {
                        let current = self
                            .board
                            .get(slot)
                            .and_then(|a| a.command())
                            .unwrap_or("")
                            .to_owned();
                        self.modal = Some(Modal::TextPrompt {
                            title: format!("Custom Command · {}", slot.label()),
                            hint: "Direct argv command (no shell). Enter to save · Esc to cancel"
                                .into(),
                            buffer: current,
                            kind: PromptKind::CustomCommand(slot),
                        });
                    }
                    Some(PickerItem::ClearBinding) => {
                        self.board.set_action(slot, None);
                        self.message = Some(format!("Cleared {} (press s to save).", slot.label()));
                    }
                    None => {}
                },
                _ => {
                    self.modal = Some(Modal::ActionPicker {
                        slot,
                        items,
                        selected,
                    });
                }
            },
            Modal::TextPrompt {
                title,
                hint,
                mut buffer,
                kind,
            } => match code {
                KeyCode::Esc => {
                    self.message = Some("Cancelled.".into());
                }
                KeyCode::Backspace => {
                    buffer.pop();
                    self.modal = Some(Modal::TextPrompt {
                        title,
                        hint,
                        buffer,
                        kind,
                    });
                }
                KeyCode::Char(c) if !c.is_control() => {
                    buffer.push(c);
                    self.modal = Some(Modal::TextPrompt {
                        title,
                        hint,
                        buffer,
                        kind,
                    });
                }
                KeyCode::Enter => {
                    let trimmed = buffer.trim().to_owned();
                    match kind {
                        PromptKind::CustomCommand(slot) => {
                            if trimmed.is_empty() {
                                self.message =
                                    Some("Empty command ignored; binding unchanged.".into());
                            } else {
                                let threshold =
                                    self.board.effective_threshold(slot).unwrap_or(0.30);
                                self.board.set_action(
                                    slot,
                                    Some(SwipeAction {
                                        command: Some(trimmed.clone()),
                                        threshold: Some(threshold),
                                        ..SwipeAction::default()
                                    }),
                                );
                                self.message = Some(format!(
                                    "{} -> Cmd: {} (press s to save).",
                                    slot.label(),
                                    trimmed
                                ));
                            }
                        }
                        PromptKind::ExactThreshold(slot) => match trimmed.parse::<f64>() {
                            Ok(val) => match self.board.set_threshold(slot, val) {
                                Ok(rounded) => {
                                    self.message = Some(format!(
                                        "{} threshold -> {rounded:.2} (press s to save).",
                                        slot.label()
                                    ));
                                }
                                Err(e) => self.message = Some(format!("{e:#}")),
                            },
                            Err(_) => {
                                self.message = Some(
                                    "Threshold must be a number between 0.01 and 1.00.".into(),
                                );
                            }
                        },
                    }
                }
                _ => {
                    self.modal = Some(Modal::TextPrompt {
                        title,
                        hint,
                        buffer,
                        kind,
                    });
                }
            },
        }
    }
}

pub fn sound_mode_label(mode: SoundMode) -> &'static str {
    match mode {
        SoundMode::OnStop => "Pop on Stop",
        SoundMode::Silent => "Silent",
        SoundMode::SoftTick => "Soft Tick",
        SoundMode::EveryStep => "Every Step",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn tab_navigation_cycles_and_jumps_by_digit() {
        let mut app = App::for_test();
        assert_eq!(app.tab, Tab::Presets);
        app.handle_key(key(KeyCode::Tab));
        assert_eq!(app.tab, Tab::Custom);
        app.handle_key(key(KeyCode::BackTab));
        assert_eq!(app.tab, Tab::Presets);

        app.handle_key(key(KeyCode::Char('3')));
        assert_eq!(app.tab, Tab::Sliders);
        app.handle_key(key(KeyCode::Char('5')));
        assert_eq!(app.tab, Tab::Setup);
    }

    #[test]
    fn custom_tab_toggles_slots_adjusts_thresholds_and_opens_picker() {
        let mut app = App::for_test();
        app.switch_tab(Tab::Custom);
        let first_slot = app.selected_slot().unwrap();
        assert!(app.board.is_enabled(first_slot));

        // Space turns an enabled slot OFF while stashing its binding.
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(!app.board.is_enabled(first_slot));
        assert!(app.board.stashed(first_slot).is_some());
        assert!(app.board.dirty);

        // Space again turns it back ON.
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(app.board.is_enabled(first_slot));

        // `-` and `+` nudge threshold.
        let before = app.board.effective_threshold(first_slot).unwrap();
        app.handle_key(key(KeyCode::Char('+')));
        assert!(
            (app.board.effective_threshold(first_slot).unwrap() - (before + 0.02)).abs() < 1e-6
        );

        // Filter to Hold -> 3F Hold is unbound -> Space opens ActionPicker.
        app.filter = SlotFilter::Hold;
        app.selected = 0;
        let hold_3f = app.selected_slot().unwrap();
        assert!(!app.board.is_enabled(hold_3f));
        app.handle_key(key(KeyCode::Char(' ')));
        assert!(matches!(app.modal, Some(Modal::ActionPicker { .. })));

        // Selecting the first item binds it and closes the modal.
        app.handle_key(key(KeyCode::Enter));
        assert!(app.modal.is_none());
        assert!(app.board.is_enabled(hold_3f));
    }

    #[test]
    fn text_prompt_swallows_quit_and_digit_keys() {
        let mut app = App::for_test();
        app.switch_tab(Tab::Custom);
        let slot = app.selected_slot().unwrap();
        app.modal = Some(Modal::TextPrompt {
            title: "Custom Command".into(),
            hint: String::new(),
            buffer: String::new(),
            kind: PromptKind::CustomCommand(slot),
        });

        app.handle_key(key(KeyCode::Char('q')));
        app.handle_key(key(KeyCode::Char('2')));
        assert!(!app.should_quit);
        assert_eq!(app.tab, Tab::Custom);
        assert!(matches!(
            app.modal,
            Some(Modal::TextPrompt { ref buffer, .. }) if buffer == "q2"
        ));
    }

    #[test]
    fn custom_command_trims_and_rejects_blank_input() {
        let mut app = App::for_test();
        app.switch_tab(Tab::Custom);
        let slot = app.selected_slot().unwrap();
        app.modal = Some(Modal::TextPrompt {
            title: "Custom Command".into(),
            hint: String::new(),
            buffer: "  notify-send hi  ".into(),
            kind: PromptKind::CustomCommand(slot),
        });
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            app.board.get(slot).and_then(|a| a.command()),
            Some("notify-send hi")
        );

        // Blank submission leaves existing binding intact.
        app.modal = Some(Modal::TextPrompt {
            title: "Custom Command".into(),
            hint: String::new(),
            buffer: "   ".into(),
            kind: PromptKind::CustomCommand(slot),
        });
        app.handle_key(key(KeyCode::Enter));
        assert_eq!(
            app.board.get(slot).and_then(|a| a.command()),
            Some("notify-send hi")
        );
    }

    #[test]
    fn sliders_tab_toggles_momentum_and_clamps_sliders() {
        let mut app = App::for_test();
        app.switch_tab(Tab::Sliders);

        // Row 1: Momentum toggle
        app.selected = 1;
        let orig = app.slider.physics.momentum;
        app.handle_key(key(KeyCode::Char(' ')));
        assert_eq!(app.slider.physics.momentum, !orig);
        assert!(app.slider_dirty);

        // Row 2: Flick threshold slider
        app.selected = 2;
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Right));
        }
        assert_eq!(app.slider.physics.flick_threshold_milli, FLICK_MAX);
        for _ in 0..100 {
            app.handle_key(key(KeyCode::Left));
        }
        assert_eq!(app.slider.physics.flick_threshold_milli, FLICK_MIN);

        // Row 3: Max volume slider
        app.selected = 3;
        for _ in 0..40 {
            app.handle_key(key(KeyCode::Right));
        }
        assert_eq!(app.slider.physics.max_volume, MAX_VOL_MAX);
    }

    #[test]
    fn dirty_guard_requires_second_quit_when_unsaved() {
        let mut app = App::for_test();
        app.handle_key(key(KeyCode::Char('q')));
        assert!(app.should_quit);

        let mut dirty_app = App::for_test();
        dirty_app.slider_dirty = true;
        dirty_app.handle_key(key(KeyCode::Char('q')));
        assert!(!dirty_app.should_quit);
        assert!(dirty_app.quit_confirm);
        dirty_app.handle_key(key(KeyCode::Char('q')));
        assert!(dirty_app.should_quit);
    }
}
