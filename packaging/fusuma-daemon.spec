# Fedora / COPR template. Build with `rpmbuild -ba fusuma-daemon.spec` after
# copying the release tarball to ~/rpmbuild/SOURCES, or let COPR's
# `make srpm`-style flow do the checkout. Koji has no network access, so the
# crates must be vendored:
#
#   cargo vendor vendor > .cargo/config.toml
#
# and the resulting `vendor/` directory shipped inside the tarball.

Name:           fusuma-daemon
Version:        0.3.0
Release:        1%{?dist}
Summary:        Native Rust gesture engine and manager TUI for KDE Plasma Wayland

License:        MIT
URL:            https://github.com/kimxnas/fusuma-daemon
Source0:        %{name}-%{version}.tar.gz
Source1:        70-fusuma-uinput.rules

BuildRequires:  rust
BuildRequires:  cargo
Requires:       pipewire
Requires:       kdotool
Recommends:     wtype
Recommends:     libnotify

%description
fusuma-daemon is a Fusuma-compatible multi-touch trackpad gesture engine for KDE
Plasma on Wayland, written in Rust. It reads ~/.config/fusuma/config.yml and
turns swipes, pinches, rotations, holds and continuous sliders into KDE global
shortcuts, DBus calls, volume/brightness steps, injected keys or commands, with
no Ruby, Python or shell helpers at runtime.

fusuma-manager is the accompanying tabbed TUI: layout presets, a custom
on/off gesture board with disabled.yml stashing, interactive slider and sound
controls, systemd/XDG autostart, KWin EVIOCGRAB shield modes, hardware
permission helpers, config backups, and v2 -> v3 config migration.

%prep
%setup -q

%build
cargo build --release --locked --offline

%install
install -Dpm0755 target/release/fusuma-daemon %{buildroot}%{_bindir}/fusuma-daemon
install -Dpm0755 target/release/fusuma-manager %{buildroot}%{_bindir}/fusuma-manager
install -Dpm0644 %{SOURCE1} %{buildroot}%{_udevrulesdir}/70-fusuma-uinput.rules

install -d %{buildroot}%{_datadir}/bash-completion/completions
target/release/fusuma-daemon  --completions bash > %{buildroot}%{_datadir}/bash-completion/completions/fusuma-daemon
target/release/fusuma-manager --completions bash > %{buildroot}%{_datadir}/bash-completion/completions/fusuma-manager

install -d %{buildroot}%{_datadir}/zsh/site-functions
target/release/fusuma-daemon  --completions zsh > %{buildroot}%{_datadir}/zsh/site-functions/_fusuma-daemon
target/release/fusuma-manager --completions zsh > %{buildroot}%{_datadir}/zsh/site-functions/_fusuma-manager

install -d %{buildroot}%{_datadir}/fish/vendor_completions.d
target/release/fusuma-daemon  --completions fish > %{buildroot}%{_datadir}/fish/vendor_completions.d/fusuma-daemon.fish
target/release/fusuma-manager --completions fish > %{buildroot}%{_datadir}/fish/vendor_completions.d/fusuma-manager.fish

%files
%license LICENSE
%doc README.md
%{_bindir}/fusuma-daemon
%{_bindir}/fusuma-manager
%{_udevrulesdir}/70-fusuma-uinput.rules
%{_datadir}/bash-completion/completions/fusuma-daemon
%{_datadir}/bash-completion/completions/fusuma-manager
%{_datadir}/zsh/site-functions/_fusuma-daemon
%{_datadir}/zsh/site-functions/_fusuma-manager
%{_datadir}/fish/vendor_completions.d/fusuma-daemon.fish
%{_datadir}/fish/vendor_completions.d/fusuma-manager.fish

%post
# /dev/uinput permissions change on the next replug or reboot.
udevadm control --reload-rules || :
udevadm trigger --name-match=uinput || :
cat <<'EOF'
fusuma-daemon installed. Add yourself to the 'input' group, then log out:
    sudo usermod -aG input "$USER"
EOF

%changelog
* Wed Nov 06 2026 fusuma-daemon contributors - 0.3.0-1
- Initial packaging: engine, manager TUI, completions, udev rule
