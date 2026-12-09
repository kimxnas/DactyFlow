#compdef fusuma-manager
# install: fusuma-manager --completions zsh > "${fpath[1]}/_fusuma-manager"

_fusuma-manager() {
    _arguments \
        '--migrate[normalise a v2 config.yml into the v3 layout]' \
        '--dry-run[with --migrate: report the changes without writing]' \
        '--completions[print a completion script and exit]:shell:(bash zsh fish)' \
        '(-h --help)'{-h,--help}'[print help and exit]' \
        '(-V --version)'{-V,--version}'[print version and exit]'
}

_fusuma-manager "$@"
