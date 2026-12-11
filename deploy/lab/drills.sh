#!/usr/bin/env bash
# Live kind test-environment operational drills (OP-BG-SERVER, EDGE-072, CO-BUDGET / D77).
#
#   deploy/lab/drills.sh rollout   blue/green 4307 drain drill on mr-moqui-blue-0 + recovery
#   deploy/lab/drills.sh backup    PostgreSQL 18 logical dump/drop/restore drill on moqui-pg-0 (EDGE-072)
#   deploy/lab/drills.sh all       run all drills cleanly
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"

kubectl_bin() {
    local version path
    version="$(python3 -I -c 'import sys, yaml
print(next(p["version"] for p in yaml.safe_load(open(sys.argv[1]))["pins"] if p["name"] == "kubectl"))' "$versions")"
    path="$(type -P kubectl || true)"
    if [[ -n "$path" ]] && "$path" version --client 2>/dev/null | grep -q "v$version"; then
        echo "$path"
    else
        mise exec "kubectl@$version" -- bash -c 'type -P kubectl'
    fi
}
kbin="$(kubectl_bin)"
kubectl() { "$kbin" --context "kind-$cluster" "$@"; }

drill_rollout() {
    echo "drills: === OP-BG-SERVER: blue/green 4307 drain drill ==="
    kubectl wait --for=condition=Ready pod/mr-moqui-blue-0 -n moqui-system --timeout=60s >/dev/null
    local pf
    kubectl port-forward -n moqui-system pod/mr-moqui-blue-0 18081:8080 >/dev/null 2>&1 &
    pf=$!
    trap 'kill "$pf" 2>/dev/null || true' RETURN

    python3 - <<'PY'
import json, time, urllib.request, urllib.error

def get(url):
    for _ in range(25):
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                return r.status, json.loads(r.read().decode())
        except urllib.error.HTTPError as e:
            return e.code, json.loads(e.read().decode())
        except Exception:
            time.sleep(0.2)
    raise SystemExit(f"FAIL timeout {url}")

st, b = get("http://127.0.0.1:18081/readyz")
assert st == 200 and b["ready"] is True, (st, b)

req = urllib.request.Request("http://127.0.0.1:18081/v1/drain", data=b"{}", method="POST")
with urllib.request.urlopen(req, timeout=2) as r:
    drain = json.loads(r.read().decode())
    assert r.status == 200 and drain["draining"] is True and drain["wsCloseCode"] == 4307, drain

st, b = get("http://127.0.0.1:18081/readyz")
assert st == 503 and b["draining"] is True and b["wsCloseCode"] == 4307, (st, b)
print("PASS OP-BG-SERVER: /v1/drain flips /readyz to 503 with wsCloseCode=4307")
PY
    kill "$pf" 2>/dev/null || true
    trap - RETURN

    # Restart pod so cluster returns to Ready state cleanly
    kubectl delete pod mr-moqui-blue-0 -n moqui-system --wait=true >/dev/null
    kubectl wait --for=condition=Ready pod/mr-moqui-blue-0 -n moqui-system --timeout=90s >/dev/null
    echo "PASS OP-BG-SERVER: mr-moqui-blue-0 recovered to Ready after drain"
}

drill_backup() {
    echo "drills: === EDGE-072: PostgreSQL 18 dump & restore drill ==="
    kubectl wait --for=condition=Ready pod/moqui-pg-0 -n moqui-system --timeout=60s >/dev/null
    local dump
    dump="$(mktemp)"
    trap 'rm -f "$dump"' RETURN

    kubectl exec -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -v ON_ERROR_STOP=1 -c "
        DROP TABLE IF EXISTS drill_restore_proof;
        CREATE TABLE drill_restore_proof (id TEXT PRIMARY KEY, val TEXT NOT NULL);
        INSERT INTO drill_restore_proof VALUES ('edge-072', 'verified-in-kind');
    " >/dev/null
    kubectl exec -n moqui-system moqui-pg-0 -- pg_dump -U moqui -d moqui -t drill_restore_proof > "$dump"
    kubectl exec -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -v ON_ERROR_STOP=1 -c "DROP TABLE drill_restore_proof;" >/dev/null
    kubectl exec -i -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -v ON_ERROR_STOP=1 < "$dump" >/dev/null
    local got
    got="$(kubectl exec -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -tAc "SELECT val FROM drill_restore_proof WHERE id = 'edge-072';")"
    kubectl exec -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -c "DROP TABLE IF EXISTS drill_restore_proof;" >/dev/null
    [[ "$got" == "verified-in-kind" ]] || { echo "FAIL EDGE-072 restore got=[$got]" >&2; exit 1; }
    echo "PASS EDGE-072: PostgreSQL 18 dump -> drop -> restore recovered exact row"
}

case "${1:-all}" in
    rollout) drill_rollout ;;
    backup) drill_backup ;;
    all)
        drill_rollout
        drill_backup
        echo "drills: ALL DRILLS PASSED"
        ;;
    *) echo "usage: $0 rollout|backup|all" >&2; exit 2 ;;
esac
