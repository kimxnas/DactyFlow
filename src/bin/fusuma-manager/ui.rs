//! Ratatui presentation layer for `fusuma-manager`.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction as LayoutDirection, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, List, ListItem, Paragraph, Wrap};

use fusuma_daemon::config::{Config, Physics};
use fusuma_daemon::gesture_board::{GestureSlot, SlotFilter, describe_action};
use fusuma_daemon::kde;
use fusuma_daemon::platform::command_exists;
use fusuma_daemon::service;

use super::app::{
    App, Modal, PRESETS, PickerItem, SERVICE_ITEMS, SETUP_ITEMS, Tab, sound_mode_label,
};

pub fn render(f: &mut Frame, app: &App) {
    let root = Layout::default()
        .direction(LayoutDirection::Vertical)
        .constraints([
            Constraint::Length(3),
            Constraint::Length(3),
            Constraint::Min(0),
            Constraint::Length(3),
        ])
        .split(f.area());

    render_header(f, app, root[0]);
    render_tabs(f, app, root[1]);

    match app.tab {
        Tab::Presets => render_presets(f, app, root[2]),
        Tab::Custom => render_custom(f, app, root[2]),
        Tab::Sliders => render_sliders(f, app, root[2]),
        Tab::Service => render_service(f, app, root[2]),
        Tab::Setup => render_setup(f, app, root[2]),
    }

    render_footer(f, app, root[3]);

    if let Some(modal) = &app.modal {
        match modal {
            Modal::ActionPicker {
                slot,
                items,
                selected,
            } => render_action_picker(f, app, *slot, items, *selected),
            Modal::TextPrompt {
                title,
                hint,
                buffer,
                ..
            } => render_text_prompt(f, title, hint, buffer),
        }
    }
}

fn render_header(f: &mut Frame, app: &App, area: Rect) {
    let daemon = if service::daemon_running() {
        Span::styled(
            "RUNNING",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else {
        Span::styled("STOPPED", Style::default().fg(Color::DarkGray))
    };
    let input = if app.sys.input_group_active() {
        Span::styled("input:ok", Style::default().fg(Color::Green))
    } else {
        Span::styled("input:missing", Style::default().fg(Color::Yellow))
    };
    let uinput = if app.sys.uinput_writable() {
        Span::styled("uinput:rw", Style::default().fg(Color::Green))
    } else if app.sys.uinput_present() {
        Span::styled("uinput:ro", Style::default().fg(Color::Yellow))
    } else {
        Span::styled("uinput:n/a", Style::default().fg(Color::DarkGray))
    };
    let shield = if app.board.config.interference.shield() {
        format!("shield({}F+)", app.board.config.interference.min_fingers())
    } else {
        "coexist".into()
    };

    let mut spans = vec![
        Span::raw(format!(" {} ({}) · ", app.sys.distro, app.sys.session_type)),
        daemon,
        Span::raw(" · "),
        input,
        Span::raw(" · "),
        uinput,
        Span::raw(format!(" · {shield}")),
    ];
    if app.any_dirty() {
        spans.push(Span::styled(
            " · [unsaved]",
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD),
        ));
    }

    let header = Paragraph::new(Line::from(spans))
        .block(
            Block::default()
                .borders(Borders::ALL)
                .title(format!(" fusuma-manager v{} ", env!("CARGO_PKG_VERSION"))),
        )
        .alignment(Alignment::Left);
    f.render_widget(header, area);
}

fn render_tabs(f: &mut Frame, app: &App, area: Rect) {
    let mut spans = Vec::new();
    for (idx, tab) in Tab::ALL.iter().enumerate() {
        if idx > 0 {
            spans.push(Span::styled("  │  ", Style::default().fg(Color::DarkGray)));
        }
        let style = if *tab == app.tab {
            Style::default()
                .fg(Color::Black)
                .bg(Color::Cyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        spans.push(Span::styled(format!(" {} ", tab.title()), style));
    }
    let bar = Paragraph::new(Line::from(spans)).block(
        Block::default()
            .borders(Borders::ALL)
            .title(" Tabs (1-5 / Tab) "),
    );
    f.render_widget(bar, area);
}

fn split_two_columns(area: Rect) -> [Rect; 2] {
    let cols = Layout::default()
        .direction(LayoutDirection::Horizontal)
        .constraints([Constraint::Percentage(54), Constraint::Percentage(46)])
        .split(area);
    [cols[0], cols[1]]
}

fn render_presets(f: &mut Frame, app: &App, area: Rect) {
    let [left, right] = split_two_columns(area);
    let items: Vec<ListItem> = PRESETS
        .iter()
        .enumerate()
        .map(|(i, p)| list_row(i == app.selected, p.name.to_owned()))
        .collect();
    f.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Gesture Presets "),
        ),
        left,
    );

    let spec = &PRESETS[app.selected.min(PRESETS.len() - 1)];
    let preview = (spec.build)();
    let mut lines = vec![
        Line::from(Span::styled(
            spec.name,
            Style::default()
                .fg(Color::Cyan)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(spec.summary),
        Line::from(""),
        Line::from(Span::styled(
            "Sample bindings:",
            Style::default().add_modifier(Modifier::BOLD),
        )),
    ];
    for slot in GestureSlot::ALL.into_iter().take(10) {
        if let Some(action) = preview_slot(&preview, slot) {
            lines.push(Line::from(format!(
                "  {:<15} -> {}",
                slot.label(),
                describe_action(action, &app.catalog)
            )));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Enter: apply & save   ·   e: open in Custom tab to tweak",
        Style::default().fg(Color::DarkGray),
    )));

    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(" Preview ")),
        right,
    );
}

fn preview_slot(cfg: &Config, slot: GestureSlot) -> Option<&fusuma_daemon::config::SwipeAction> {
    if slot.kind == fusuma_daemon::gesture_board::GestureKind::Hold {
        cfg.hold.get(&slot.fingers)?.get(slot.direction)
    } else {
        cfg.resolve_action(None, slot.kind.as_str(), slot.fingers, slot.direction)
    }
}

fn render_custom(f: &mut Frame, app: &App, area: Rect) {
    let [left, right] = split_two_columns(area);
    let left_split = Layout::default()
        .direction(LayoutDirection::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(left);

    let mut filter_spans = Vec::new();
    for (idx, filt) in SlotFilter::ALL.iter().enumerate() {
        if idx > 0 {
            filter_spans.push(Span::raw(" "));
        }
        let style = if *filt == app.filter {
            Style::default()
                .fg(Color::Black)
                .bg(Color::LightCyan)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        filter_spans.push(Span::styled(format!(" {} ", filt.label()), style));
    }
    f.render_widget(
        Paragraph::new(Line::from(filter_spans)).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Filter (←/→) "),
        ),
        left_split[0],
    );

    let slots = app.visible_slots();
    let items: Vec<ListItem> = slots
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            let selected = i == app.selected;
            let (badge, badge_style, summary) = if let Some(act) = app.board.get(*slot) {
                (
                    "[ON ]",
                    Style::default()
                        .fg(Color::Green)
                        .add_modifier(Modifier::BOLD),
                    describe_action(act, &app.catalog),
                )
            } else if let Some(stashed) = app.board.stashed(*slot) {
                (
                    "[OFF]",
                    Style::default().fg(Color::DarkGray),
                    format!("{} (stashed)", describe_action(stashed, &app.catalog)),
                )
            } else {
                (
                    "[---]",
                    Style::default().fg(Color::DarkGray),
                    "Unbound".to_owned(),
                )
            };

            let prefix = if selected { "▶ " } else { "  " };
            let label_style = if selected {
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD)
            } else {
                Style::default()
            };
            ListItem::new(Line::from(vec![
                Span::styled(prefix, label_style),
                Span::styled(badge, badge_style),
                Span::raw(" "),
                Span::styled(format!("{:<15}", slot.label()), label_style),
                Span::raw(" "),
                Span::styled(summary, Style::default().fg(Color::Gray)),
            ]))
        })
        .collect();

    f.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Gesture Slots (Space: toggle · Enter: bind) "),
        ),
        left_split[1],
    );

    render_custom_inspector(f, app, right);
}

fn render_custom_inspector(f: &mut Frame, app: &App, area: Rect) {
    let Some(slot) = app.selected_slot() else {
        f.render_widget(
            Paragraph::new("No slots in this filter.")
                .block(Block::default().borders(Borders::ALL).title(" Inspector ")),
            area,
        );
        return;
    };

    let active = app.board.get(slot);
    let stashed = app.board.stashed(slot);
    let state_span = if active.is_some() {
        Span::styled(
            "ENABLED",
            Style::default()
                .fg(Color::Green)
                .add_modifier(Modifier::BOLD),
        )
    } else if stashed.is_some() {
        Span::styled(
            "DISABLED (stashed in disabled.yml)",
            Style::default().fg(Color::Yellow),
        )
    } else {
        Span::styled("UNBOUND", Style::default().fg(Color::DarkGray))
    };

    let mut lines = vec![
        Line::from(vec![
            Span::styled(
                slot.label(),
                Style::default()
                    .fg(Color::Cyan)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::raw("  ·  "),
            state_span,
        ]),
        Line::from(""),
        Line::from(Span::styled(
            slot.kind.guide(slot.fingers),
            Style::default().fg(Color::Gray),
        )),
        Line::from(""),
    ];

    if let Some(action) = active.or(stashed) {
        let mode = if action.is_continuous() {
            "continuous (update:)"
        } else {
            "discrete (fires once)"
        };
        let threshold = action.threshold();
        lines.push(Line::from(format!(
            "Action: {}",
            describe_action(action, &app.catalog)
        )));
        lines.push(Line::from(format!("Mode:   {mode}")));
        lines.push(Line::from(vec![
            Span::raw("Threshold: "),
            Span::styled(
                gauge_bar(threshold, 0.01, 1.0, 14),
                Style::default().fg(Color::Cyan),
            ),
            Span::raw(format!(" {threshold:.2}  (-/+ to adjust, t to type)")),
        ]));
        if action.is_continuous() {
            lines.push(Line::from(format!(
                "Interval:  {:.0} ms",
                action.interval() * 1000.0
            )));
        }
    } else {
        lines.push(Line::from("No action bound yet."));
        lines.push(Line::from("Press Enter or Space to pick an action."));
    }

    lines.push(Line::from(""));
    if let Some(kwin) = slot.kwin_overlap() {
        let shield_note = if app.board.config.interference.shield()
            && slot.fingers >= app.board.config.interference.min_fingers()
        {
            "suppressed by EVIOCGRAB shield"
        } else {
            "KWin also reacts (see Service & KWin tab)"
        };
        lines.push(Line::from(Span::styled(
            format!("KWin built-in: {kwin} ({shield_note})"),
            Style::default().fg(Color::Yellow),
        )));
    } else {
        lines.push(Line::from(Span::styled(
            "KWin built-in: none (conflict-free)",
            Style::default().fg(Color::Green),
        )));
    }

    f.render_widget(
        Paragraph::new(lines)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(" Inspector ")),
        area,
    );
}

fn render_sliders(f: &mut Frame, app: &App, area: Rect) {
    let [left, right] = split_two_columns(area);

    let p = &app.slider.physics;
    let rows = [
        format!("Profile              < {} >", app.slider.profile),
        format!("Momentum Coast       {}", toggle_badge(p.momentum)),
        format!(
            "Flick Threshold      {} {} milli",
            gauge_bar(p.flick_threshold_milli as f64, 500.0, 5000.0, 10),
            p.flick_threshold_milli
        ),
        format!(
            "Volume Limit         {} {}%",
            gauge_bar(p.max_volume as f64, 50.0, 150.0, 10),
            p.max_volume
        ),
        format!("Auto-Unmute on Up    {}", toggle_badge(p.auto_unmute_on_up)),
        format!(
            "Sound Feedback       < {} >",
            sound_mode_label(app.slider.sound_mode)
        ),
        "Test Volume Chime    [Run now (c)]".to_owned(),
        "Save Slider & Sound  [Write slider.conf (s)]".to_owned(),
    ];

    let items: Vec<ListItem> = rows
        .into_iter()
        .enumerate()
        .map(|(i, row)| list_row(i == app.selected, row))
        .collect();
    f.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Sliders & Sound (←/→ adjust · Space toggle) "),
        ),
        left,
    );

    let detail = match app.selected {
        0 => format!(
            "Selects a coasting preset (silky, airy, weighted, linear).\n\nCurrent: {}\nPresets adjust momentum and flick threshold while keeping your volume cap.",
            Physics::presets()
                .iter()
                .find(|(n, _)| *n == app.slider.profile)
                .map(|(n, _)| *n)
                .unwrap_or("custom")
        ),
        1 => "Enables exponential glide (coast) after a fast slider flick. Touching the touchpad again brakes immediately.".into(),
        2 => "Minimum normalised swipe speed (milli-percent/sec) before a flick triggers inertial coasting.\nLower = glides on gentle flicks; higher = requires a deliberate flick.".into(),
        3 => "Maximum volume percentage the trackpad slider can reach (50%–150%). Values above 100% pass overdrive bounds to Plasma OSD.".into(),
        4 => "Automatically unmutes the default audio sink when you slide volume up.".into(),
        5 => "Controls PipeWire/PulseAudio chime playback during volume slides:\n- Pop on Stop: single chime after slider settles\n- Soft Tick: rate-limited ticks\n- Every Step: chime on each step\n- Silent: no chime".into(),
        6 => "Plays the KDE volume-change chime once using the same player probing as the daemon (pw-play -> paplay -> canberra-gtk-play).".into(),
        _ => "Writes ~/.config/fusuma/slider.conf and reloads fusuma-daemon if it is currently running.".into(),
    };
    f.render_widget(
        Paragraph::new(detail)
            .wrap(Wrap { trim: true })
            .block(Block::default().borders(Borders::ALL).title(" Details ")),
        right,
    );
}

fn render_service(f: &mut Frame, app: &App, area: Rect) {
    let [left, right] = split_two_columns(area);
    let items: Vec<ListItem> = SERVICE_ITEMS
        .iter()
        .enumerate()
        .map(|(i, label)| list_row(i == app.selected, (*label).to_owned()))
        .collect();
    f.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Service & KWin Interference "),
        ),
        left,
    );

    let conflicts = kde::conflicts(&app.board.config);
    let mut lines = vec![
        Line::from(Span::styled(
            service::status_summary(),
            Style::default().fg(Color::Cyan),
        )),
        Line::from(""),
        Line::from(format!("Env: {}", kde::environment_summary())),
        Line::from(format!(
            "Systemd unit: {}   ·   XDG autostart: {}",
            if service::unit_exists() { "yes" } else { "no" },
            if service::autostart_exists() {
                "yes"
            } else {
                "no"
            }
        )),
        Line::from(""),
        Line::from(Span::styled(
            format!("KWin overlaps ({}):", conflicts.len()),
            Style::default().add_modifier(Modifier::BOLD),
        )),
    ];
    if conflicts.is_empty() {
        lines.push(Line::from("  None."));
    } else {
        for c in conflicts.iter().take(6) {
            lines.push(Line::from(format!("  - {c}")));
        }
    }
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Diagnostics "),
        ),
        right,
    );
}

fn render_setup(f: &mut Frame, app: &App, area: Rect) {
    let [left, right] = split_two_columns(area);
    let items: Vec<ListItem> = SETUP_ITEMS
        .iter()
        .enumerate()
        .map(|(i, label)| list_row(i == app.selected, (*label).to_owned()))
        .collect();
    f.render_widget(
        List::new(items).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" Hardware, Permissions & Install "),
        ),
        left,
    );

    let lines = vec![
        Line::from(format!("Distro:       {}", app.sys.distro)),
        Line::from(format!(
            "Immutable OS: {}",
            if app.sys.immutable {
                "yes (ostree/image)"
            } else {
                "no"
            }
        )),
        Line::from(format!(
            "Package mgr:  {}",
            app.sys.package_manager.as_str()
        )),
        Line::from(format!(
            "Session:      {} ({})",
            app.sys.session_type, app.sys.desktop
        )),
        Line::from(""),
        Line::from(format!(
            "input group:  {}",
            if app.sys.input_group_active() {
                "ok"
            } else {
                "missing"
            }
        )),
        Line::from(format!(
            "/dev/uinput:  {}",
            if app.sys.uinput_writable() {
                "writable"
            } else if app.sys.uinput_present() {
                "no write access"
            } else {
                "missing"
            }
        )),
        Line::from(format!(
            "wpctl / wtype / kdotool: {} / {} / {}",
            yn(command_exists("wpctl")),
            yn(command_exists("wtype")),
            yn(command_exists("kdotool"))
        )),
    ];
    f.render_widget(
        Paragraph::new(lines).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .title(" System Checklist "),
        ),
        right,
    );
}

fn render_footer(f: &mut Frame, app: &App, area: Rect) {
    let default_hint = match app.tab {
        Tab::Presets => "↑/↓ select · Enter apply & save · e customize · 1-5 tabs · q quit",
        Tab::Custom => {
            "←/→ filter · Space toggle · Enter bind · -/+ threshold · t type · x clear · s save"
        }
        Tab::Sliders => "↑/↓ row · ←/→ adjust · Space toggle · c test chime · s save · q quit",
        Tab::Service => "↑/↓ select · Enter run · 1-5 tabs · q quit",
        Tab::Setup => "↑/↓ select · Enter run · 1-5 tabs · q quit",
    };
    let text = app.message.as_deref().unwrap_or(default_hint);
    let style = if app.message.is_some() {
        Style::default().fg(Color::Yellow)
    } else {
        Style::default().fg(Color::Gray)
    };
    f.render_widget(
        Paragraph::new(Span::styled(text, style))
            .block(Block::default().borders(Borders::ALL).title(" Status ")),
        area,
    );
}

fn render_action_picker(
    f: &mut Frame,
    app: &App,
    slot: GestureSlot,
    items: &[PickerItem],
    selected: usize,
) {
    let area = centered_rect(76, 74, f.area());
    f.render_widget(Clear, area);

    let visible_height = area.height.saturating_sub(2) as usize;
    let start = if visible_height == 0 {
        0
    } else {
        selected
            .saturating_sub(visible_height / 2)
            .min(items.len().saturating_sub(visible_height))
    };
    let end = (start + visible_height.max(1)).min(items.len());

    let list_items: Vec<ListItem> = items[start..end]
        .iter()
        .enumerate()
        .map(|(offset, item)| {
            let idx = start + offset;
            let is_sel = idx == selected;
            let label = match item {
                PickerItem::Catalog { idx, recommended } => {
                    let prefix = if *recommended { "[*] " } else { "    " };
                    format!("{prefix}{}", app.catalog[*idx].label)
                }
                PickerItem::CustomCommand => "    Custom command (argv, no shell)...".into(),
                PickerItem::ClearBinding => "    Clear binding".into(),
            };
            list_row(is_sel, label)
        })
        .collect();

    let title = format!(
        " Bind {} ([*] recommended · Enter pick · Esc cancel) ",
        slot.label()
    );
    f.render_widget(
        List::new(list_items).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(title),
        ),
        area,
    );
}

fn render_text_prompt(f: &mut Frame, title: &str, hint: &str, buffer: &str) {
    let area = centered_rect(70, 30, f.area());
    f.render_widget(Clear, area);
    let body = vec![
        Line::from(Span::styled(
            format!("{buffer}_"),
            Style::default()
                .fg(Color::LightGreen)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(""),
        Line::from(Span::styled(hint, Style::default().fg(Color::Gray))),
    ];
    f.render_widget(
        Paragraph::new(body).wrap(Wrap { trim: true }).block(
            Block::default()
                .borders(Borders::ALL)
                .border_style(Style::default().fg(Color::Cyan))
                .title(format!(" {title} ")),
        ),
        area,
    );
}

fn list_row(selected: bool, label: String) -> ListItem<'static> {
    let style = if selected {
        Style::default()
            .fg(Color::Cyan)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default()
    };
    let prefix = if selected { "▶ " } else { "  " };
    ListItem::new(Line::from(Span::styled(format!("{prefix}{label}"), style)))
}

fn toggle_badge(on: bool) -> &'static str {
    if on { "[ON ]" } else { "[OFF]" }
}

fn gauge_bar(value: f64, min: f64, max: f64, width: usize) -> String {
    let ratio = ((value - min) / (max - min)).clamp(0.0, 1.0);
    let filled = (ratio * width as f64).round() as usize;
    let empty = width.saturating_sub(filled);
    format!("[{}{}]", "#".repeat(filled), "-".repeat(empty))
}

fn yn(val: bool) -> &'static str {
    if val { "Y" } else { "N" }
}

fn centered_rect(percent_x: u16, percent_y: u16, area: Rect) -> Rect {
    let vertical = Layout::default()
        .direction(LayoutDirection::Vertical)
        .constraints([
            Constraint::Percentage((100 - percent_y) / 2),
            Constraint::Percentage(percent_y),
            Constraint::Percentage((100 - percent_y) / 2),
        ])
        .split(area);

    Layout::default()
        .direction(LayoutDirection::Horizontal)
        .constraints([
            Constraint::Percentage((100 - percent_x) / 2),
            Constraint::Percentage(percent_x),
            Constraint::Percentage((100 - percent_x) / 2),
        ])
        .split(vertical[1])[1]
}
