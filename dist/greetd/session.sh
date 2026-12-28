#!/bin/sh
# What greetd runs: Triton's login screen in a niri of its own. If either of
# them fails, the login screen that was there before takes over. What they say
# goes to the journal (`journalctl -t triton-greeter`), not onto the console.
if [ -n "${XDG_RUNTIME_DIR:-}" ] && [ -d "$XDG_RUNTIME_DIR" ]; then
    failed="$XDG_RUNTIME_DIR/triton-greeter-failed"
    rm -f "$failed"
else
    dir=$(mktemp -d -t triton-greeter.XXXXXX)
    failed="$dir/failed"
fi
TRITON_GREETER_FAILED="$failed" systemd-cat -t triton-greeter \
    niri --config /etc/greetd/triton-niri.kdl &&
    [ ! -e "$failed" ] && exit 0
if [ -r /etc/greetd/triton-fallback ]; then
    exec sh -c "exec $(cat /etc/greetd/triton-fallback)"
fi
exit 1
