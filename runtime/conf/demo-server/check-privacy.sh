#!/bin/bash
# Looks for a visitor's address in everything the demo stores: starts the image here, with the container's own network
# trusted as Cloudflare's is there, browses it as 203.0.113.77, and searches the whole database and the log for that.
#   ./check-privacy.sh       (after ./build.sh; needs docker, removes its container when it is done)
set -euo pipefail
cd "$(dirname "$0")"
address=203.0.113.77 name=moqui-demo-privacy
root=$(git rev-parse --show-toplevel)
mkdir -p "$root/target/demo-server"
work=$(mktemp -d "$root/target/demo-server/privacy.XXXXXX")
trap 'docker rm -f $name >/dev/null 2>&1 || true; rm -rf -- "$work"' EXIT
docker run -d --name $name --init -p 127.0.0.1:0:8443 --security-opt seccomp=../../../podman/chromium-seccomp.json \
    -e moqui_conf__webapp_list__webapp__WEBROOT__trusted_proxies=172.16.0.0/12 moqui-mr-demo:latest >/dev/null
for _ in $(seq 1 100); do
    [ "$(docker inspect -f '{{.State.Health.Status}}' $name)" = healthy ] && break
    sleep 3
done
failed=0
./check.py --local "$(docker port $name 8443/tcp | head -1)" --address $address || failed=1
sleep 65 # telemetry, were it on, writes each minute
logged=$(docker logs $name 2>&1 | grep -cF $address || true)
# the line of the refused /status is there, so the log was searched for what it would have
refused=$(docker logs $name 2>&1 | grep -cF 'Rejecting /status from hidden' || true)
docker stop -t 60 $name >/dev/null
docker cp -q $name:/opt/moqui/db/embedded/data "$work/data"
docker cp -q $name:/opt/moqui/install/postgres "$work/postgres"
echo 'local all all trust' >"$work/data/pg_hba.conf"
docker run --rm -u "$(id -u):$(id -g)" -v "$work:/work" --entrypoint bash moqui-mr-demo:latest -c '
    bin=$(ls -d /work/postgres/*/bin); mkdir /tmp/socket; chmod 700 /work/data
    "$bin/pg_ctl" -D /work/data -o "-k /tmp/socket -c listen_addresses=" -w start >/dev/null
    "$bin/pg_dumpall" -h /tmp/socket -U postgres --inserts >/work/all.sql
    "$bin/pg_ctl" -D /work/data -m fast stop >/dev/null'
rows=$(grep -acE '^INSERT' "$work/all.sql" || true) stored=$(grep -acF $address "$work/all.sql" || true)
echo "$stored of $rows rows and $logged log lines have the visitor's address; $refused lines of a refused /status hide it"
grep -aF $address "$work/all.sql" | cut -c1-160 | head -5 || true
[ "$failed" = 0 ] && [ "$rows" -gt 10000 ] && [ "$stored" = 0 ] && [ "$logged" = 0 ] && [ "$refused" -gt 0 ]
