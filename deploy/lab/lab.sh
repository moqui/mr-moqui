#!/usr/bin/env bash
# The kind lab (deploy/lab/README.md).
#
#   deploy/lab/lab.sh up [small|full]   make the cluster; small is the default
#   deploy/lab/lab.sh smoke             check the nodes and run one Pod
#   deploy/lab/lab.sh down              delete the cluster
#
# The kind, kubectl and node image pins come from deploy/helm/moqui/versions.yaml. kind and kubectl run through mise
# when they are not on PATH. The provider is Podman unless KIND_EXPERIMENTAL_PROVIDER says otherwise.
# The script runs in a user scope capped at LAB_SCRIPT_MEMORY (1G) and LAB_SCRIPT_TASKS (256).
# up refuses to start with less than LAB_MIN_FREE_GIB (8) free. Each node container is capped at LAB_CPUS (default 2) and LAB_MEMORY (default 3g), for a shared host.
set -euo pipefail

# Run inside a user scope with hard limits, so that no bug here or in a tool can use up the host's memory or processes.
# The node containers are outside this scope; up caps them with podman update.
if [[ -z "${LAB_SCOPED:-}" ]] && command -v systemd-run >/dev/null; then
    export LAB_SCOPED=1
    exec systemd-run --user --scope --quiet -p MemoryMax="${LAB_SCRIPT_MEMORY:-1G}" -p TasksMax="${LAB_SCRIPT_TASKS:-256}" \
        -- nice -n 10 "$0" "$@"
fi

root="$(cd "$(dirname "$0")/../.." && pwd)"
lab="$root/deploy/lab"
versions="$root/deploy/helm/moqui/versions.yaml"
cluster="${LAB_CLUSTER:-moqui-lab}"
export KIND_EXPERIMENTAL_PROVIDER="${KIND_EXPERIMENTAL_PROVIDER:-podman}"

pin() { # pin <name> <field>: one field of one versions.yaml entry
    python3 -I - "$versions" "$1" "$2" <<'EOF'
import sys, yaml
doc = yaml.safe_load(open(sys.argv[1]))
for p in doc["pins"]:
    if p["name"] == sys.argv[2]:
        print(p[sys.argv[3]]); break
else:
    sys.exit(f"lab: no pin {sys.argv[2]} in {sys.argv[1]}")
EOF
}

kind_version="$(pin kind version)"
kubectl_version="$(pin kubectl version)"
node_image="$(pin kindest-node image)@$(pin kindest-node digest)"

bin() { # bin <name> <version>: the path of the pinned tool, from PATH when it is that version, else from mise
    local name="$1" version="$2" path
    path="$(type -P "$name" || true)"
    if [[ -n "$path" ]] && "$path" version $([[ $name == kubectl ]] && echo --client) 2>/dev/null | grep -q "v$version"; then
        echo "$path"
    else
        mise exec "$name@$version" -- bash -c "type -P $name"
    fi
}
kind_bin="$(bin kind "$kind_version")"
kubectl_bin="$(bin kubectl "$kubectl_version")"
kind() { "$kind_bin" "$@"; }
kubectl() { "$kubectl_bin" --context "kind-$cluster" "$@"; }

up() {
    local profile="${1:-small}"
    local config="$lab/kind-$profile.yaml"
    [[ "$profile" == full ]] && config="$lab/kind-traffic.yaml"
    [[ -f "$config" ]] || { echo "lab: no profile $profile" >&2; exit 2; }
    if kind get clusters 2>/dev/null | grep -qx "$cluster"; then
        echo "lab: $cluster exists; run down first" >&2; exit 1
    fi
    local free_kib need_kib=$(( ${LAB_MIN_FREE_GIB:-8} * 1024 * 1024 ))
    free_kib="$(awk '/^MemAvailable:/ {print $2}' /proc/meminfo)"
    if (( free_kib < need_kib )); then
        echo "lab: $((free_kib / 1024 / 1024)) GiB free; up needs ${LAB_MIN_FREE_GIB:-8} (LAB_MIN_FREE_GIB)" >&2; exit 1
    fi
    # No --wait: cap the node containers first, then wait for the nodes (smoke).
    kind create cluster --name "$cluster" --image "$node_image" --config "$config"
    for node in $(kind get nodes --name "$cluster"); do
        "${KIND_EXPERIMENTAL_PROVIDER}" update --cpus "${LAB_CPUS:-2}" --memory "${LAB_MEMORY:-3g}" "$node" >/dev/null
    done
}

smoke() {
    kubectl wait --for=condition=Ready node --all --timeout=120s
    local want
    want="v$(pin kubernetes version)"
    kubectl get nodes -o jsonpath='{range .items[*]}{.metadata.name} {.status.nodeInfo.kubeletVersion}{"\n"}{end}' \
        | while read -r node got; do
            [[ "$got" == "$want" ]] || echo "lab: $node runs $got, the pin is $want (deploy/lab/README.md, Node image)" >&2
        done
    local image
    image="$(pin pause image)@$(pin pause digest)"
    kubectl apply -f - <<EOF
apiVersion: v1
kind: Pod
metadata: {name: lab-smoke}
spec:
  restartPolicy: Never
  automountServiceAccountToken: false
  securityContext: {runAsNonRoot: true, runAsUser: 65534, seccompProfile: {type: RuntimeDefault}}
  containers:
    - name: pause
      image: $image
      securityContext: {allowPrivilegeEscalation: false, readOnlyRootFilesystem: true, capabilities: {drop: [ALL]}}
      resources: {limits: {cpu: 50m, memory: 16Mi}}
EOF
    kubectl wait --for=condition=Ready pod/lab-smoke --timeout=120s
    kubectl delete pod lab-smoke --wait=false >/dev/null
    echo "lab: smoke passed"
}

down() { kind delete cluster --name "$cluster"; }

case "${1:-}" in
    up) up "${2:-small}" ;;
    smoke) smoke ;;
    down) down ;;
    *) sed -n '2,11p' "$0" >&2; exit 2 ;;
esac
