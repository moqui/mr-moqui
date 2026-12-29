#!/bin/bash
# Starts the demo server and opens its seal with no operator. A production server starts sealed; this one is thrown away
# every night and holds demo data only, so its passphrase is made here at the first start and kept in the container
# (root's, not the server's to read), and its recovery shares are not kept. Never do this for a server with real data.
set -eu
pass=/root/seal-passphrase
socket=/run/moqui-operator/moqui.sock
operator() { /opt/moqui/moqui operator "$@"; }
[ -s "$pass" ] || (umask 077 && openssl rand -hex 32 >"$pass")
(
    for _ in $(seq 1 120); do [ -S "$socket" ] && break; sleep 1; done
    for _ in $(seq 1 30); do
        if [ -s /opt/moqui/db/seal.json ]; then
            operator unseal <"$pass" >/tmp/seal.log 2>&1 && echo "demo: unsealed" && exit 0
        else
            cat "$pass" "$pass" | operator init --method passphrase >/dev/null 2>/tmp/seal.log && echo "demo: sealed and opened" && exit 0
        fi
        sleep 2
    done
    echo "demo: the seal did not open:"; tail -5 /tmp/seal.log
) &
# HOME: Chromium, for PDF, crashes as it starts with root's, which it cannot write
exec /opt/moqui/moqui operator bind "$socket" -- \
    setpriv --reuid=moqui --regid=moqui --init-groups --inh-caps=-all env HOME=/home/moqui /opt/moqui/moqui
