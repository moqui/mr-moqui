#!/bin/bash
# Puts the image ./build.sh made and the files beside this script on the demo server, and starts the demo anew there:
#   ./deploy.sh user@host [directory]        (directory: moqui-mr-demo in the user's home)
# The server needs Docker with compose, zstd, and the origin certificate in <directory>/certs (README.md).
set -euo pipefail
cd "$(dirname "$0")"
host=${1:?usage: ./deploy.sh user@host [directory]}
dir=${2:-moqui-mr-demo}
docker save moqui-mr-demo:latest | zstd -T0 -q -9 | ssh "$host" 'zstd -dc | docker load'
ssh "$host" "mkdir -p '$dir/certs'"
scp -q compose.yml reset.sh README.md ../../../podman/chromium-seccomp.json "$host:$dir/"
ssh "$host" "[ -s '$dir/certs/moqui.org.key' ] || { echo 'no certificate in $dir/certs: the image and files are there, the demo is not started' >&2; exit 1; }
    set -o pipefail; './$dir/reset.sh' 2>&1 | tee -a '$dir/reset.log' && docker image prune -f | tail -1"
