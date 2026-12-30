#!/usr/bin/env bash
# Per-repo chunked GitHub <-> Smithy migration CLI (plan 17 SC-1).
#
# Usage:
#   deploy/scripts/migrate-repo.sh status
#   deploy/scripts/migrate-repo.sh set <owner/repo> <github|dual_github_primary|dual_smithy_primary|smithy> [mirror-url]
#   deploy/scripts/migrate-repo.sh promote <owner/repo> [--lag N] [--ci-green true|false]
#   deploy/scripts/migrate-repo.sh rollback <owner/repo>
#   deploy/scripts/migrate-repo.sh batch <promote|rollback> <manifest-file>
#
# Targets EGRESS_URL (default http://127.0.0.1:18443). If EGRESS_URL is unset and
# KUBE_CONTEXT (default kind-moqui-lab) is reachable, automatically opens a temporary
# port-forward to svc/moqui-egress in namespace moqui-system.
set -euo pipefail

egress_url="${EGRESS_URL:-}"
kube_ctx="${KUBE_CONTEXT:-kind-moqui-lab}"
kube_ns="${KUBE_NAMESPACE:-moqui-system}"
pf_pid=""

cleanup() {
    if [[ -n "$pf_pid" ]]; then
        kill "$pf_pid" 2>/dev/null || true
    fi
}
trap cleanup EXIT

ensure_egress() {
    if [[ -n "$egress_url" ]]; then
        return 0
    fi
    local kbin
    kbin="$(type -P kubectl 2>/dev/null || true)"
    if [[ -z "$kbin" ]] || ! "$kbin" version --client >/dev/null 2>&1; then
        kbin="$(mise exec kubectl@1.35.11 -- bash -c 'type -P kubectl' 2>/dev/null || true)"
    fi
    if [[ -z "$kbin" ]]; then
        echo "migrate-repo: set EGRESS_URL or install kubectl" >&2
        exit 1
    fi
    egress_url="http://127.0.0.1:18444"
    "$kbin" --context "$kube_ctx" -n "$kube_ns" port-forward svc/moqui-egress 18444:8443 >/dev/null 2>&1 &
    pf_pid=$!
    for _ in $(seq 1 30); do
        if curl -fsS "$egress_url/healthz" >/dev/null 2>&1; then
            return 0
        fi
        sleep 0.2
    done
    echo "migrate-repo: timed out waiting for port-forward to $kube_ctx/$kube_ns svc/moqui-egress" >&2
    exit 1
}

req_get() {
    ensure_egress
    curl -fsS "$egress_url$1"
}

req_post() {
    ensure_egress
    local path="$1" payload="$2"
    python3 - "$egress_url$path" "$payload" <<'PY'
import json, sys, urllib.request, urllib.error
url, body = sys.argv[1], sys.argv[2].encode()
req = urllib.request.Request(url, data=body, headers={"Content-Type": "application/json"}, method="POST")
try:
    with urllib.request.urlopen(req, timeout=5) as r:
        print(r.read().decode())
except urllib.error.HTTPError as e:
    print(e.read().decode(), file=sys.stderr)
    sys.exit(1)
PY
}

cmd="${1:-}"
shift || true

case "$cmd" in
    status)
        req_get "/v1/forge/repos" | python3 -c "import sys,json; d=json.load(sys.stdin); print(json.dumps(d, indent=2))"
        ;;
    set)
        repo="${1:?usage: set <owner/repo> <stage> [mirror-url]}"
        stage="${2:?usage: set <owner/repo> <stage> [mirror-url]}"
        mirror="${3:-}"
        payload="$(python3 -c "import json,sys; d={'repo':sys.argv[1],'stage':sys.argv[2]}; d['mirrorUrl']=sys.argv[3] if sys.argv[3] else None; print(json.dumps(d))" "$repo" "$stage" "$mirror")"
        req_post "/v1/forge/set" "$payload"
        ;;
    promote)
        repo="${1:?usage: promote <owner/repo> [--lag N] [--ci-green true|false]}"
        shift
        lag=0
        ci_green=true
        while [[ $# -gt 0 ]]; do
            case "$1" in
                --lag) lag="$2"; shift 2 ;;
                --ci-green) ci_green="$2"; shift 2 ;;
                *) echo "unknown flag: $1" >&2; exit 2 ;;
            esac
        done
        payload="$(python3 -c "import json,sys; print(json.dumps({'repo':sys.argv[1],'mirrorLagCommits':int(sys.argv[2]),'targetCiGreen':sys.argv[3].lower()=='true'}))" "$repo" "$lag" "$ci_green")"
        req_post "/v1/forge/promote" "$payload"
        ;;
    rollback)
        repo="${1:?usage: rollback <owner/repo>}"
        payload="$(python3 -c "import json,sys; print(json.dumps({'repo':sys.argv[1]}))" "$repo")"
        req_post "/v1/forge/rollback" "$payload"
        ;;
    batch)
        action="${1:?usage: batch <promote|rollback> <manifest-file>}"
        manifest="${2:?usage: batch <promote|rollback> <manifest-file>}"
        [[ -f "$manifest" ]] || { echo "manifest not found: $manifest" >&2; exit 1; }
        while IFS= read -r line; do
            repo="${line%%#*}"
            repo="$(echo "$repo" | xargs)"
            [[ -z "$repo" ]] && continue
            echo "migrate-repo: $action $repo"
            "$0" "$action" "$repo"
        done < "$manifest"
        ;;
    *)
        sed -n '2,13p' "$0" >&2
        exit 2
        ;;
esac
