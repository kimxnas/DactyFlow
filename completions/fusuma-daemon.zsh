#compdef fusuma-daemon
# install: fusuma-daemon --completions zsh > "${fpath[1]}/_fusuma-daemon"

_fusuma-daemon() {
    _arguments \
        '(-c --config)'{-c,--config}'[use an alternative config.yml]:config file:_files' \
        '--once[print device geometry and synthetic gesture resolution, then exit]' \
        '--test-chime[play the volume-change chime and exit]' \
        '--completions[print a completion script and exit]:shell:(bash zsh fish)' \
        '(-h --help)'{-h,--help}'[print help and exit]' \
        '(-V --version)'{-V,--version}'[print version and exit]'
}

_fusuma-daemon "$@"
