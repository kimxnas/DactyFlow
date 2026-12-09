//! Shell completion scripts, embedded at build time.
//!
//! Both binaries accept `--completions <shell>` and print the script to stdout,
//! so the repo stays dependency-free (no `clap_complete`) while packaging can
//! install completions with a one-liner:
//!
//! ```bash
//! fusuma-daemon  --completions bash | sudo tee /usr/share/bash-completion/completions/fusuma-daemon
//! fusuma-manager --completions zsh  > "${fpath[1]}/_fusuma-manager"
//! fusuma-manager --completions fish > ~/.config/fish/completions/fusuma-manager.fish
//! ```

/// Which binary the script belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Program {
    Daemon,
    Manager,
}

impl Program {
    fn as_str(self) -> &'static str {
        match self {
            Program::Daemon => "fusuma-daemon",
            Program::Manager => "fusuma-manager",
        }
    }
}

impl std::fmt::Display for Program {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A shell we can generate a completion script for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shell {
    Bash,
    Zsh,
    Fish,
}

impl Shell {
    /// Every shell, in the order the help text lists them.
    pub const ALL: [Shell; 3] = [Shell::Bash, Shell::Zsh, Shell::Fish];

    pub fn as_str(self) -> &'static str {
        match self {
            Shell::Bash => "bash",
            Shell::Zsh => "zsh",
            Shell::Fish => "fish",
        }
    }

    /// Parse a shell name, accepting the common aliases.
    pub fn parse(name: &str) -> Option<Shell> {
        match name.trim().to_ascii_lowercase().as_str() {
            "bash" | "sh" => Some(Shell::Bash),
            "zsh" => Some(Shell::Zsh),
            "fish" => Some(Shell::Fish),
            _ => None,
        }
    }
}

impl std::fmt::Display for Shell {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

const DAEMON_BASH: &str = include_str!("../completions/fusuma-daemon.bash");
const DAEMON_ZSH: &str = include_str!("../completions/fusuma-daemon.zsh");
const DAEMON_FISH: &str = include_str!("../completions/fusuma-daemon.fish");
const MANAGER_BASH: &str = include_str!("../completions/fusuma-manager.bash");
const MANAGER_ZSH: &str = include_str!("../completions/fusuma-manager.zsh");
const MANAGER_FISH: &str = include_str!("../completions/fusuma-manager.fish");

/// The completion script for `program` + `shell`.
pub fn script(program: Program, shell: Shell) -> &'static str {
    match (program, shell) {
        (Program::Daemon, Shell::Bash) => DAEMON_BASH,
        (Program::Daemon, Shell::Zsh) => DAEMON_ZSH,
        (Program::Daemon, Shell::Fish) => DAEMON_FISH,
        (Program::Manager, Shell::Bash) => MANAGER_BASH,
        (Program::Manager, Shell::Zsh) => MANAGER_ZSH,
        (Program::Manager, Shell::Fish) => MANAGER_FISH,
    }
}

/// Print the script (or a usage hint when `name` is not a known shell).
pub fn print(program: Program, name: &str) -> anyhow::Result<()> {
    let Some(shell) = Shell::parse(name) else {
        anyhow::bail!(
            "unknown shell '{name}' — supported: {}",
            Shell::ALL.map(Shell::as_str).join(", ")
        );
    };
    print!("{}", script(program, shell));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_script_names_its_binary() {
        for program in [Program::Daemon, Program::Manager] {
            for shell in Shell::ALL {
                let text = script(program, shell);
                assert!(
                    text.contains(program.as_str()),
                    "{program}/{shell} script does not mention {program}:\n{text}"
                );
                assert!(!text.trim().is_empty());
            }
        }
    }

    #[test]
    fn shell_aliases_parse() {
        assert_eq!(Shell::parse("BASH"), Some(Shell::Bash));
        assert_eq!(Shell::parse("sh"), Some(Shell::Bash));
        assert_eq!(Shell::parse(" zsh "), Some(Shell::Zsh));
        assert_eq!(Shell::parse("fish"), Some(Shell::Fish));
        assert_eq!(Shell::parse("ksh"), None);
    }

    #[test]
    fn unknown_shell_is_an_error() {
        assert!(print(Program::Daemon, "ksh").is_err());
    }
}
