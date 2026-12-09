# bash completion for fusuma-manager
# install: fusuma-manager --completions bash | sudo tee /usr/share/bash-completion/completions/fusuma-manager

_fusuma_manager() {
    local cur
    cur="${COMP_WORDS[COMP_CWORD]}"
    case "${COMP_WORDS[COMP_CWORD - 1]}" in
        --completions)
            COMPREPLY=($(compgen -W "bash zsh fish" -- "$cur"))
            return 0
            ;;
    esac
    COMPREPLY=($(compgen -W "--migrate --dry-run --completions --help --version" -- "$cur"))
}

complete -F _fusuma_manager fusuma-manager
