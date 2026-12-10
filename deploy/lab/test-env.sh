#!/usr/bin/env bash
# End-to-end kind test environment bootstrap and verification (D90, D101).
#
#   deploy/lab/test-env.sh up [small|full]   boot kind cluster, install Helm chart + policies + quotas, load session image
#   deploy/lab/test-env.sh verify            run helm lint, smoke, admission (incl. D100 GPU), PoC session Pod, and quota checks
#   deploy/lab/test-env.sh status            print cluster nodes, pods, policies, and helm release state
#   deploy/lab/test-env.sh down              tear down the kind test cluster
#
# Defaults to the `small` single-node profile on a shared dev host; pass `full` for the 1+3 multi-zone topology.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"
profile="${2:-small}"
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

install_chart() {
    echo "test-env: linting Helm chart"
    "$helm_bin" lint "$root/deploy/helm/moqui" -f "$root/deploy/helm/moqui/values-lab.yaml"
    echo "test-env: installing/upgrading Helm release moqui into moqui-system"
    # Pre-create namespaces if not present so Helm owns them cleanly via server-side apply/adopt
    helm upgrade --install moqui "$root/deploy/helm/moqui" \
        -f "$root/deploy/helm/moqui/values-lab.yaml" \
        --namespace moqui-system --create-namespace \
        --force-conflicts \
        --wait --timeout 120s
    # Apply the ValidatingAdmissionPolicies from deploy/admission/
    kubectl apply -f "$root/deploy/admission/runner-pods.yaml" -f "$root/deploy/admission/nodes.yaml" >/dev/null
    # Apply generated ResourceQuotas/LimitRanges mapped to moqui-<ns>
    sed -e 's/^  namespace: runners$/  namespace: moqui-runners/' \
        -e 's/^  namespace: verify$/  namespace: moqui-verify/' \
        -e 's/^  namespace: devices$/  namespace: moqui-devices/' \
        "$root/deploy/quota/agent-code-quotas.yaml" | kubectl apply -f - >/dev/null
    echo "test-env: Helm chart, admission policies, and quotas applied"
}

load_poc_image() {
    local bins="${POC_BINS:-$root/target/debug}"
    if [[ -x "$bins/code-exec" && -x "$bins/moqui-sh" ]]; then
        "$root/deploy/poc/poc.sh" image
    else
        echo "test-env: binaries not built yet at $bins; skipping PoC image build (run cargo build -p moqui-code --bins)"
    fi
}

verify() {
    echo "test-env: === 1. Repo policy checks ==="
    python3 "$root/scripts/check-versions.py"
    python3 "$root/scripts/check-limits.py"
    python3 "$root/scripts/check-coverage.py"

    echo "test-env: === 2. Lab smoke check ==="
    "$root/deploy/lab/lab.sh" smoke

    echo "test-env: === 3. Helm release & pods ready ==="
    kubectl wait --for=condition=Ready pod -n moqui-system -l app.kubernetes.io/part-of=mr-moqui --timeout=120s
    kubectl get pods -n moqui-system -o wide

    echo "test-env: === 4. ValidatingAdmissionPolicy checks (incl. D100 GPU) ==="
    # Pause quotas/limitranges briefly so ValidatingAdmissionPolicy fixtures (which omit CPU fields) test policies directly.
    kubectl delete limitrange,resourcequota agent-code-limits -n moqui-runners --ignore-not-found >/dev/null
    kubectl delete limitrange,resourcequota agent-code-limits -n moqui-verify --ignore-not-found >/dev/null
    kubectl delete job verify-owner -n moqui-verify --ignore-not-found >/dev/null
    "$root/deploy/admission/check.sh" check
    # Re-apply Helm chart and quotas so Helm-managed RBAC/ConfigMap/Services/Quotas/LimitRanges stay active.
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
    if [[ -x "${POC_BINS:-$root/target/debug}/moqui-kube" ]]; then
        "$root/deploy/poc/poc.sh" clean >/dev/null 2>&1 || true
        "$root/deploy/poc/poc.sh" check
        "$root/deploy/poc/poc.sh" clean >/dev/null 2>&1 || true
    else
        echo "test-env: skipping poc.sh check (moqui-kube binary missing)"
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
    kubectl get ns moqui-system moqui-runners moqui-verify moqui-devices 2>/dev/null || true
    kubectl get pods,svc,resourcequota,limitrange,networkpolicy -n moqui-system -o wide 2>/dev/null || true
    kubectl get resourcequota,limitrange,networkpolicy -n moqui-runners 2>/dev/null || true
    kubectl get validatingadmissionpolicy 2>/dev/null || true
    helm list -n moqui-system 2>/dev/null || true
}

case "${1:-}" in
    up)
        ensure_cluster
        "$root/deploy/lab/lab.sh" smoke
        install_chart
        load_poc_image
        status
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
        sed -n '2,8p' "$0" >&2
        exit 2
        ;;
esac
