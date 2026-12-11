#!/usr/bin/env bash
# End-to-end kind test environment bootstrap and verification (D90, D101).
#
#   deploy/lab/test-env.sh up [small|full]   boot kind cluster, load real control/postgres/session images, install Helm + policies + quotas
#   deploy/lab/test-env.sh images            rebuild & load localhost/moqui-control:lab, postgres, and localhost/moqui-session:poc
#   deploy/lab/test-env.sh verify            run full verification (repo checks, smoke, live Postgres/control/egress/capacity HTTP, 70 admission + D100 GPU, quotas, 24 PoC pods, live kind Rust tests)
#   deploy/lab/test-env.sh status            print cluster nodes, pods, leases, policies, and helm release state
#   deploy/lab/test-env.sh down              tear down the kind test cluster
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"
profile="${2:-small}"
control_image="localhost/moqui-control:lab"
pg_src_image="docker.io/library/postgres@sha256:74935e72241653ca55e0414067e6d8763aceb8a810eb51b452253ec3dcfc4336"
pg_image="localhost/moqui-pg:lab"
bins="${POC_BINS:-$root/target/debug}"
export KIND_EXPERIMENTAL_PROVIDER="${KIND_EXPERIMENTAL_PROVIDER:-podman}"

pin() {
    python3 -I - "$versions" "$1" "$2" <<'EOF'
import sys, yaml
for p in yaml.safe_load(open(sys.argv[1]))["pins"]:
    if p["name"] == sys.argv[2]:
        print(p[sys.argv[3]]); break
else:
    sys.exit(f"test-env: no pin {sys.argv[2]}")
EOF
}

tool() {
    local name="$1" version path
    version="$(pin "$name" version)"
    path="$(type -P "$name" || true)"
    if [[ -n "$path" ]] && "$path" version $([[ $name == kubectl ]] && echo --client) 2>/dev/null | grep -q "v$version"; then
        echo "$path"
    else
        mise exec "$name@$version" -- bash -c "type -P $name"
    fi
}

kind_bin="$(tool kind)"
kubectl_bin="$(tool kubectl)"
helm_bin="$(type -P helm)"

kubectl() { "$kubectl_bin" --context "kind-$cluster" "$@"; }
helm() { "$helm_bin" --kube-context "kind-$cluster" "$@"; }

ensure_cluster() {
    if "$kind_bin" get clusters 2>/dev/null | grep -qx "$cluster"; then
        echo "test-env: reusing existing kind cluster $cluster"
    else
        "$root/deploy/lab/lab.sh" up "$profile"
    fi
}

load_control_images() {
    local ctx
    ctx="$(mktemp -d)"
    trap 'rm -rf "$ctx"' RETURN
    for b in moqui-lab-control moqui-egress moqui-capacity; do
        [[ -x "$bins/$b" ]] || { echo "test-env: missing $bins/$b; run cargo build first" >&2; exit 1; }
        strip -o "$ctx/$b" "$bins/$b"
    done
    podman build -q --build-arg BASE="$(pin fedora-minimal image)@$(pin fedora-minimal digest)" \
        -f "$root/deploy/lab/Containerfile.control" -t "$control_image" "$ctx" >/dev/null
    podman save -q "$control_image" -o "$ctx/control.tar"
    "$kind_bin" load image-archive "$ctx/control.tar" --name "$cluster"
    echo "test-env: $control_image loaded"

    if podman image exists "$pg_src_image"; then
        printf 'FROM %s\nLABEL moqui.lab=postgres\n' "$pg_src_image" > "$ctx/Containerfile.pg"
        podman build -q -f "$ctx/Containerfile.pg" -t "$pg_image" "$ctx" >/dev/null
        podman save -q "$pg_image" -o "$ctx/pg.tar"
        "$kind_bin" load image-archive "$ctx/pg.tar" --name "$cluster"
        echo "test-env: $pg_image loaded"
    fi

    if [[ -x "$bins/code-exec" && -x "$bins/moqui-sh" ]]; then
        "$root/deploy/poc/poc.sh" image
    fi
}

install_chart() {
    echo "test-env: linting Helm chart"
    "$helm_bin" lint "$root/deploy/helm/moqui" -f "$root/deploy/helm/moqui/values-lab.yaml"
    echo "test-env: installing/upgrading Helm release moqui into moqui-system"
    helm upgrade --install moqui "$root/deploy/helm/moqui" \
        -f "$root/deploy/helm/moqui/values-lab.yaml" \
        --namespace moqui-system --create-namespace \
        --force-conflicts \
        --wait --timeout 180s
    kubectl apply -f "$root/deploy/admission/runner-pods.yaml" -f "$root/deploy/admission/nodes.yaml" >/dev/null
    sed -e 's/^  namespace: runners$/  namespace: moqui-runners/' \
        -e 's/^  namespace: verify$/  namespace: moqui-verify/' \
        -e 's/^  namespace: devices$/  namespace: moqui-devices/' \
        "$root/deploy/quota/agent-code-quotas.yaml" | kubectl apply -f - >/dev/null
    echo "test-env: Helm chart, admission policies, and quotas applied"
}

verify_live_services() {
    echo "test-env: === 3b. Live Postgres, mr-moqui, moqui-egress & moqui-capacity checks ==="
    # 1. PostgreSQL 18 live query
    kubectl exec -n moqui-system moqui-pg-0 -- psql -U moqui -d moqui -tAc "SELECT 1" | grep -qx "1"
    echo "PASS PostgreSQL 18 in moqui-system answers SELECT 1"

    # 2. Live moqui-capacity Lease holder verification
    local holder
    holder="$(kubectl get lease -n moqui-system moqui-capacity-leader -o jsonpath='{.spec.holderIdentity}' 2>/dev/null || true)"
    [[ "$holder" == moqui-capacity-* ]] || { echo "FAIL moqui-capacity-leader holder=[$holder]" >&2; exit 1; }
    echo "PASS moqui-capacity live pod holds Lease/moqui-capacity-leader ($holder)"

    # 3. Live HTTP probes against mr-moqui-blue & moqui-egress via ephemeral local port-forwards
    local pf_ctl pf_eg
    kubectl port-forward -n moqui-system svc/mr-moqui 18080:8080 >/dev/null 2>&1 &
    pf_ctl=$!
    kubectl port-forward -n moqui-system svc/moqui-egress 18443:8443 >/dev/null 2>&1 &
    pf_eg=$!
    trap 'kill "$pf_ctl" "$pf_eg" 2>/dev/null || true' RETURN

    python3 - <<'PY'
import json, time, urllib.request, urllib.error

def wait_ok(url):
    for _ in range(30):
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                return r.status, json.loads(r.read().decode())
        except Exception:
            time.sleep(0.25)
    raise SystemExit(f"FAIL timeout reaching {url}")

def post(url, payload):
    data = json.dumps(payload).encode()
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"}, method="POST")
    try:
        with urllib.request.urlopen(req, timeout=3) as r:
            return r.status, json.loads(r.read().decode())
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read().decode())

st, body = wait_ok("http://127.0.0.1:18080/readyz")
assert st == 200 and body["ready"] is True and body["postgres"] == "reachable", body
print("PASS mr-moqui /readyz confirms PostgreSQL reachable")

st, desc = wait_ok("http://127.0.0.1:18080/.well-known/moqui/agent-code")
assert st == 200 and desc["protocol"] == 1 and "nvidia.com/gpu" in desc["gpuResources"], desc
print("PASS mr-moqui /.well-known/moqui/agent-code descriptor served")

st, cl = wait_ok("http://127.0.0.1:18080/v1/cluster/status")
assert st == 200 and len(cl["nodes"]) >= 1 and cl["nodes"][0]["heavy"] == "1", cl
print("PASS mr-moqui /v1/cluster/status reads live K8s Node UID & moqui.org/heavy=1")

st, eg = wait_ok("http://127.0.0.1:18443/readyz")
assert st == 200 and eg["ready"] is True and "smithy.mr.view" in eg["operations"] and "gh.pr.view" in eg["operations"], eg
print("PASS moqui-egress /readyz lists Smithy and per-repo gated GitHub routes")

st, res = post("http://127.0.0.1:18443/v1/cli", {
    "caller": {"runId": "lab-e2e", "attempt": 1},
    "labAutoGrant": True,
    "operation": "smithy.mr.view",
    "args": {"repo": "acme/app", "number": 7},
})
assert st == 200 and res["ok"] is True and res["result"]["number"] == 7 and "unregisteredExtra" not in res["result"], res
print("PASS moqui-egress POST /v1/cli smithy.mr.view returns projected fields on smithy-stage repo")

st, gh = post("http://127.0.0.1:18443/v1/cli", {
    "caller": {"runId": "lab-e2e", "attempt": 1},
    "labAutoGrant": True,
    "operation": "gh.pr.view",
    "args": {"repo": "acme/app", "number": 7},
})
assert st == 403 and gh["ok"] is False and "forge stage smithy" in gh["refused"], (st, gh)
print("PASS moqui-egress refuses gh.pr.view on smithy-stage repo (acme/app)")

st, gh_ok = post("http://127.0.0.1:18443/v1/cli", {
    "caller": {"runId": "lab-e2e", "attempt": 1},
    "labAutoGrant": True,
    "operation": "gh.pr.view",
    "args": {"repo": "acme/gh-app", "number": 11},
})
assert st == 200 and gh_ok["ok"] is True and gh_ok["result"]["number"] == 11, (st, gh_ok)
print("PASS moqui-egress allows gh.pr.view on github-stage repo (acme/gh-app)")

for want in ("dual_github_primary", "dual_smithy_primary", "smithy"):
    st, p = post("http://127.0.0.1:18443/v1/forge/promote", {"repo": "acme/gh-app", "mirrorLagCommits": 0, "targetCiGreen": True})
    assert st == 200 and p["policy"]["stage"] == want, (st, p)
st, blocked = post("http://127.0.0.1:18443/v1/cli", {
    "caller": {"runId": "lab-e2e", "attempt": 1},
    "labAutoGrant": True,
    "operation": "gh.pr.view",
    "args": {"repo": "acme/gh-app", "number": 11},
})
assert st == 403, (st, blocked)
for want in ("dual_smithy_primary", "dual_github_primary", "github"):
    st, rb = post("http://127.0.0.1:18443/v1/forge/rollback", {"repo": "acme/gh-app"})
    assert st == 200 and rb["policy"]["stage"] == want, (st, rb)
print("PASS moqui-egress live chunked promote (github->smithy) & rollback (smithy->github) verified")

st, okp = post("http://127.0.0.1:18443/v1/provider/complete", {"prompt": "check smithy", "costMicros": 250})
assert st == 200 and okp["ok"] is True and okp["usage"]["costMicros"] == 250, (st, okp)
print("PASS moqui-egress POST /v1/provider/complete answers with fixture completion + usage")

st, leak = post("http://127.0.0.1:18443/v1/provider/complete", {"prompt": "leak lab-fixture-smithy-tok-7f8a9b0c", "costMicros": 100})
assert st == 403 and leak["error"] == "withheld_secret_in_intake", (st, leak)
print("PASS moqui-egress D77 intake scan withholds held broker token")
PY
    kill "$pf_ctl" "$pf_eg" 2>/dev/null || true
    trap - RETURN
}

verify() {
    echo "test-env: === 1. Repo policy checks ==="
    python3 "$root/scripts/check-versions.py"
    python3 "$root/scripts/check-limits.py"
    python3 "$root/scripts/check-coverage.py"

    echo "test-env: === 2. Lab smoke check ==="
    "$root/deploy/lab/lab.sh" smoke

    echo "test-env: === 3. Helm release & real pods ready ==="
    kubectl wait --for=condition=Ready pod -n moqui-system -l app.kubernetes.io/part-of=mr-moqui --timeout=120s
    kubectl get pods -n moqui-system -o wide
    verify_live_services

    echo "test-env: === 4. ValidatingAdmissionPolicy checks (incl. D100 GPU) ==="
    kubectl delete limitrange,resourcequota agent-code-limits -n moqui-runners --ignore-not-found >/dev/null
    kubectl delete limitrange,resourcequota agent-code-limits -n moqui-verify --ignore-not-found >/dev/null
    kubectl delete job verify-owner -n moqui-verify --ignore-not-found >/dev/null
    "$root/deploy/admission/check.sh" check
    install_chart

    echo "test-env: === 4b. ResourceQuota & LimitRange enforcement ==="
    kubectl get resourcequota agent-code-limits -n moqui-runners >/dev/null
    kubectl get limitrange agent-code-limits -n moqui-verify >/dev/null
    local quota_out
    quota_out="$(kubectl create --dry-run=server --as=system:serviceaccount:kube-system:job-controller -f "$root/deploy/admission/fixtures/verifier.yaml" 2>&1 || true)"
    if [[ "$quota_out" == *"maximum memory usage per Container is 1Gi"* || "$quota_out" == *"failed quota: agent-code-limits"* ]]; then
        echo "PASS ResourceQuota/LimitRange enforces moqui-verify ceilings"
    else
        echo "FAIL ResourceQuota/LimitRange did not reject over-limit verifier Pod: $quota_out" >&2
        exit 1
    fi

    echo "test-env: === 5. PoC session Pod checks (H4 / SEC-01 / revoke) ==="
    if [[ -x "$bins/moqui-kube" ]]; then
        "$root/deploy/poc/poc.sh" clean >/dev/null 2>&1 || true
        "$root/deploy/poc/poc.sh" check
        "$root/deploy/poc/poc.sh" clean >/dev/null 2>&1 || true
    fi

    echo "test-env: === 6. Live kind Rust integration tests (moqui-kube, KubeAdapter, Smithy CI kube) ==="
    if command -v cargo >/dev/null; then
        (cd "$root" && cargo test -p moqui-kube -- --ignored --nocapture)
        (cd "$root" && cargo test -p moqui-code --lib "compute::kube::tests::live_kind" -- --ignored --nocapture)
        (cd "$root" && cargo test -p moqui-git --lib "ci::driver::kube::tests::live_kind" -- --ignored --nocapture)
    fi

    echo "test-env: ALL CHECKS PASSED"
}

status() {
    kubectl get nodes -o wide
    kubectl get pods,svc,lease -n moqui-system -o wide 2>/dev/null || true
    kubectl get resourcequota,limitrange,networkpolicy -n moqui-runners 2>/dev/null || true
    kubectl get validatingadmissionpolicy 2>/dev/null || true
    helm list -n moqui-system 2>/dev/null || true
}

case "${1:-}" in
    up)
        ensure_cluster
        "$root/deploy/lab/lab.sh" smoke
        load_control_images
        install_chart
        status
        ;;
    images)
        load_control_images
        ;;
    verify)
        verify
        ;;
    status)
        status
        ;;
    down)
        "$root/deploy/lab/lab.sh" down
        ;;
    *)
        sed -n '2,9p' "$0" >&2
        exit 2
        ;;
esac
