#!/bin/sh
# Prepare the data volume, then run the moqui binary as uid 1000.
# Embedded Postgres refuses to run as root. This script starts as root only so it can
# chown a fresh volume, then setpriv drops to the moqui user before the binary.
set -eu

data=/var/lib/moqui
runtime=/opt/moqui

link() {
    name=$1
    target=$2
    dest=$runtime/$name
    if [ -L "$dest" ] || [ ! -e "$dest" ]; then
        ln -sfn "$target" "$dest"
    fi
}

if [ "$(id -u)" = 0 ]; then
    # What is in the volume is the moqui user's to name, so root gives it only the directories and the env file that are
    # there under these names (a new volume, one restored by root, a mounted file): what a link names is left as it is.
    # The runtime directory stays as the image made it (root's, group moqui, sticky), so the binary and the conf in it
    # are not the moqui user's to replace (SEC-OUT-13).
    for dir in "$data" "$data/db" "$data/log" "$data/cert" "$data/tmp" "$data/install" "$data/txlog"; do
        [ -e "$dir" ] || [ -L "$dir" ] || mkdir -m 755 "$dir"
        if [ -d "$dir" ] && [ ! -L "$dir" ]; then
            chown -h moqui:moqui "$dir"
        fi
    done
    if [ ! -e "$data/env" ] && [ ! -L "$data/env" ]; then
        (umask 077 && : >"$data/env")
    fi
    if [ -f "$data/env" ] && [ ! -L "$data/env" ]; then
        # one mounted read only keeps its owner: enough that the moqui user reads it
        chown -h moqui:moqui "$data/env" 2>/dev/null ||
            setpriv --reuid=moqui --regid=moqui --init-groups test -r "$data/env" || {
            echo "The moqui user (uid 1000) cannot read $data/env" >&2
            exit 1
        }
    fi
    link db "$data/db"
    link log "$data/log"
    link cert "$data/cert"
    link tmp "$data/tmp"
    link install "$data/install"
    link txlog "$data/txlog"
    link .env "$data/env"
    # the operator socket of the sealed start, made as root in a directory of root's and handed on to the server
    # (docs/Run-Deploy.md, Sealed start): only root in the container (podman exec -u 0) runs moqui operator
    exec /opt/moqui/moqui operator bind /run/moqui-operator/moqui.sock -- \
        setpriv --reuid=moqui --regid=moqui --init-groups --inh-caps=-all /opt/moqui/moqui "$@"
fi

exec /opt/moqui/moqui "$@"
