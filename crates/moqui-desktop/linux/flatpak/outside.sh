#!/bin/sh
# Runs the program of this file's name outside the Flatpak's sandbox, where git, cargo and the other developer's programs
# are: /app/lib/outside has a link to it for each (scripts/moq/desktop.sh, FLATPAK_OUTSIDE). It goes in the same directory
# with the same input and output and ends with its caller. Of the environment only what steers these programs goes with it;
# the rest is the person's own there.
name=${0##*/}
set -- --host --watch-bus --directory="$PWD" sh -c 'command -v "$0" >/dev/null || { echo "$0: not found on this computer" >&2; exit 127; }; exec "$0" "$@"' \
    "$name" "$@"
for var in $(env | sed -n 's/^\(GIT_[A-Z0-9_]*\|SSH_ASKPASS\|SSH_ASKPASS_REQUIRE\|CARGO_[A-Z0-9_]*\|RUST[A-Z0-9_]*\|LANG\|LC_[A-Z]*\|TERM\|NO_COLOR\|CI\|HOME\)=.*/\1/p'); do
    eval "value=\$$var"
    set -- --env="$var=$value" "$@"
done
exec flatpak-spawn "$@"
