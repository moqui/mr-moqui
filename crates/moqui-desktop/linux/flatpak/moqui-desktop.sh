#!/bin/sh
# The Flatpak's command (/app/bin/moqui-desktop): the app through zypak, which gives Chromium its process sandbox.
export ZYPAK_CEF_LIBRARY_PATH=/app/desktop/libcef.so
# While the app may start programs outside the sandbox (the tray's Developer tools, src/os/flatpak.rs), the dev tools' git,
# cargo and the others are the computer's (outside.sh).
if grep -q '^org\.freedesktop\.Flatpak=talk$' /.flatpak-info; then
    export PATH="/app/lib/outside:$PATH"
fi
exec zypak-wrapper /app/desktop/moqui-desktop "$@"
