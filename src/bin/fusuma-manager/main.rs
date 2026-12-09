//! Interactive configuration and service manager for `fusuma-daemon`.

mod app;
mod ui;

use std::io;

use clap::Parser;
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::ExecutableCommand;
use ratatui::crossterm::event::{self, Event};
use ratatui::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};

use fusuma_daemon::completions::{self, Program};
use fusuma_daemon::migrate;

use app::App;

#[derive(Parser)]
#[command(
    name = "fusuma-manager",
    version,
    about = "Configure and manage the Fusuma touchpad gesture daemon (KDE Plasma Wayland)"
)]
struct Cli {
    /// Print a shell completion script (bash|zsh|fish) and exit
    #[arg(long, value_name = "SHELL")]
    completions: Option<String>,

    /// Rewrite ~/.config/fusuma/config.yml into the v3 layout (backup first)
    #[arg(long)]
    migrate: bool,

    /// With --migrate: report the changes without writing anything
    #[arg(long, requires = "migrate")]
    dry_run: bool,
}

fn run_tui(app: &mut App) -> anyhow::Result<()> {
    enable_raw_mode()?;
    let mut stdout = io::stdout();
    stdout.execute(EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;
    terminal.clear()?;

    let outcome: anyhow::Result<()> = (|| {
        loop {
            terminal.draw(|f| ui::render(f, app))?;
            if let Event::Key(key) = event::read()? {
                app.handle_key(key);
                if app.should_quit {
                    return Ok(());
                }
            }
        }
    })();

    disable_raw_mode()?;
    terminal.backend_mut().execute(LeaveAlternateScreen)?;
    terminal.show_cursor()?;
    outcome
}

fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    if let Some(shell) = cli.completions.as_deref() {
        return completions::print(Program::Manager, shell);
    }

    if cli.migrate {
        let changes = migrate::migrate_default(cli.dry_run)?;
        if changes.is_empty() {
            println!("config.yml is already in the v3 layout — nothing to change.");
        } else {
            for change in &changes {
                println!("{change}");
            }
        }
        if cli.dry_run {
            println!("(dry run — config.yml untouched)");
        }
        return Ok(());
    }

    let mut app = App::new();
    run_tui(&mut app)
}
