# fish completion for fusuma-manager
# install: fusuma-manager --completions fish > ~/.config/fish/completions/fusuma-manager.fish

complete -c fusuma-manager -l migrate -d 'Normalise a v2 config.yml into the v3 layout'
complete -c fusuma-manager -l dry-run -d 'With --migrate: report changes without writing'
complete -c fusuma-manager -l completions -x -a 'bash zsh fish' -d 'Print a completion script and exit'
complete -c fusuma-manager -s h -l help -d 'Print help and exit'
complete -c fusuma-manager -s V -l version -d 'Print version and exit'
