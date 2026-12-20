#!/bin/bash
# The demo as it first was: a new container, which loads its data again. Run by cron each night.
cd "$(dirname "$0")" || exit 1
echo "$(date -Is) reset"
docker compose up -d --force-recreate --remove-orphans 2>&1 | tail -2
for _ in $(seq 1 100); do
    [ "$(docker inspect -f '{{.State.Health.Status}}' moqui-mr-demo 2>/dev/null)" = healthy ] && { echo "$(date -Is) ready"; exit 0; }
    sleep 3
done
echo "$(date -Is) NOT ready after 5 minutes:"; docker logs --tail 20 moqui-mr-demo 2>&1 | cut -c1-300
exit 1
