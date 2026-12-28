#!/bin/sh
# Make Triton the login screen: sudo sh enable.sh LOGIN
# LOGIN is whose wallpaper it shows. `disable.sh` puts the old one back.
set -eu

here=$(dirname "$0")
who=${1:?whose wallpaper? sudo sh enable.sh LOGIN}
conf=/etc/greetd/config.toml
# Installed under $prefix/share/triton/greetd; the session script is in $prefix/bin.
ours=$(cd "$here/../../.." && pwd)/bin/triton-greeter-session
[ -x "$ours" ] || {
    echo "install Triton first: $ours is missing" >&2
    exit 1
}

# Read and update only the `command =` inside `[default_session]` so
# `[initial_session]` (auto-login) is never overwritten.
old=$(awk '
    /^\[default_session\]/ { in_def = 1; next }
    /^\[/ { in_def = 0 }
    in_def && /^command *=/ {
        sub(/^command *= *"/, "")
        sub(/" *$/, "")
        print
        exit
    }
' "$conf")
[ -n "$old" ] || {
    echo "no [default_session] command found in $conf; nothing changed" >&2
    exit 1
}

install -m644 "$here/niri.kdl" /etc/greetd/triton-niri.kdl
niri validate -c /etc/greetd/triton-niri.kdl
install -d -o "$who" -m755 /var/lib/triton-greeter

if [ "$old" != "$ours" ]; then
    cp -a "$conf" "$conf.before-triton"
    printf '%s\n' "$old" >/etc/greetd/triton-fallback
    tmp=$(mktemp)
    awk -v ours="$ours" '
        /^\[default_session\]/ { in_def = 1; print; next }
        /^\[/ { in_def = 0 }
        in_def && !done && /^command *=/ {
            printf "command = \"%s\"\n", ours
            done = 1
            next
        }
        { print }
    ' "$conf" >"$tmp"
    mv "$tmp" "$conf"
fi
echo "Triton is the login screen from the next time greetd starts."
echo "To go back: sudo sh $here/disable.sh"
