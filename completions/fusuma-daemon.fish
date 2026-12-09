# fish completion for fusuma-daemon
# install: fusuma-daemon --completions fish > ~/.config/fish/completions/fusuma-daemon.fish

complete -c fusuma-daemon -s c -l config -r -d 'Use an alternative config.yml'
complete -c fusuma-daemon -l once -d 'Print device geometry and synthetic gesture resolution, then exit'
complete -c fusuma-daemon -l test-chime -d 'Play the volume-change chime and exit'
complete -c fusuma-daemon -l completions -x -a 'bash zsh fish' -d 'Print a completion script and exit'
complete -c fusuma-daemon -s h -l help -d 'Print help and exit'
complete -c fusuma-daemon -s V -l version -d 'Print version and exit'
