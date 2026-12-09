# bash completion for fusuma-daemon
# install: fusuma-daemon --completions bash | sudo tee /usr/share/bash-completion/completions/fusuma-daemon

_fusuma_daemon() {
    local cur
    cur="${COMP_WORDS[COMP_CWORD]}"
    case "${COMP_WORDS[COMP_CWORD - 1]}" in
        --config | -c)
            COMPREPLY=($(compgen -f -- "$cur"))
            return 0
            ;;
        --completions)
            COMPREPLY=($(compgen -W "bash zsh fish" -- "$cur"))
            return 0
            ;;
    esac
    COMPREPLY=($(compgen -W "--config --once --test-chime --completions --help --version" -- "$cur"))
}

complete -F _fusuma_daemon fusuma-daemon
