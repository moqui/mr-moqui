#!/usr/bin/env bash
# Minimal-steps, idempotent, per-host homelab installer (plan 17 SC-2b / M3).
#
# 3-command workflow:
#   1. cp deploy/install/homelab.env.example deploy/install/homelab.env && $EDITOR deploy/install/homelab.env
#   2. deploy/install/homelab-install.sh preflight
#   3. deploy/install/homelab-install.sh install --host control-plane|gpu-worker|edge|workstation [--dry-run]
#
# Rollback any single host:
#   deploy/install/homelab-install.sh uninstall --host control-plane|gpu-worker|edge|workstation [--dry-run]
#
# Safety rules:
#   - `preflight` is 100% read-only.
#   - `edge` is NEVER touched unless `--host edge` (or `$HOST_EDGE`) is explicitly requested, and checks for
#     port conflicts before installing a side-by-side edge proxy.
#   - `gpu-worker` preserves its existing Linux OS and proprietary 580-LTS Pascal GPU driver.
set -euo pipefail

root="$(cd "$(dirname "$0")/../.." && pwd)"
env_file="${HOMELAB_ENV:-$root/deploy/install/homelab.env}"
if [[ ! -f "$env_file" ]]; then
    env_file="$root/deploy/install/homelab.env.example"
fi
# shellcheck disable=SC1090
source "$env_file"

DRY_RUN=false
TARGET_HOST=""
LOCAL_HOST="$(hostname -s 2>/dev/null || hostname)"

log() { printf 'homelab-install: %s\n' "$*"; }
warn() { printf 'homelab-install: WARN: %s\n' "$*" >&2; }
die() { printf 'homelab-install: ERROR: %s\n' "$*" >&2; exit 1; }

is_local() {
    local h="$1"
    [[ "$h" == "$LOCAL_HOST" || "$h" == "localhost" || "$h" == "127.0.0.1" ]]
}

run_on() {
    local host="$1"
    shift
    local script="$*"
    if $DRY_RUN; then
        printf '[dry-run %s] %s\n' "$host" "$script"
        return 0
    fi
    if is_local "$host"; then
        bash -euo pipefail -c "$script"
    else
        ssh -o BatchMode=yes -o ConnectTimeout=8 "$host" "bash -euo pipefail -s" <<<"$script"
    fi
}

probe_host() {
    local role="$1" host="$2"
    printf '\n=== Preflight: %s (%s) ===\n' "$role" "$host"
    local probe='
set -u
echo "hostname: $(hostname)"
echo "os: $(. /etc/os-release 2>/dev/null && echo "${PRETTY_NAME:-unknown}" || uname -srm)"
echo "cpu/ram: $(nproc 2>/dev/null || sysctl -n hw.ncpu 2>/dev/null || echo ?) CPUs, $(free -h 2>/dev/null | awk "/^Mem:/{print \$2 \" total, \" \$7 \" avail\"}" || echo n/a)"
echo "swap: $(free -h 2>/dev/null | awk "/^Swap:/{print \$3 \" used / \" \$2 \" total\"}" || echo n/a)"
echo "tmpfs: $(df -h /tmp /dev/shm 2>/dev/null | awk "NR>1{printf \"%s=%s/%s \", \$6, \$3, \$2}" || echo n/a)"
echo "oomd: $(systemctl is-active systemd-oomd 2>/dev/null || echo inactive)"
echo "disk(/): $(df -h / 2>/dev/null | awk "NR==2{print \$4 \" free / \" \$2 \" (\" \$5 \" used)\"}")"
if command -v nvidia-smi >/dev/null 2>&1; then
    echo "gpus: $(nvidia-smi -L 2>&1 | tr "\n" ";" )"
else
    echo "gpus: none detected"
fi
echo "k3s: $(command -v k3s >/dev/null 2>&1 && k3s --version | head -n1 || echo not-installed)"
echo "edge-port(${EDGE_HTTPS_PORT}): $(ss -tln 2>/dev/null | grep -q \":${EDGE_HTTPS_PORT} \" && echo in-use || echo free)"
'
    if is_local "$host"; then
        bash -c "$probe"
    else
        if ssh -o BatchMode=yes -o ConnectTimeout=5 "$host" "bash -s" <<<"$probe" 2>/dev/null; then
            true
        else
            echo "status: UNREACHABLE via non-interactive SSH (check ~/.ssh/config or Tailscale)"
        fi
    fi
}

cmd_preflight() {
    log "Read-only preflight using config: $env_file"
    probe_host "control-plane" "$HOST_CONTROL_PLANE"
    probe_host "gpu-worker" "$HOST_GPU_WORKER"
    probe_host "edge" "$HOST_EDGE"
    probe_host "workstation" "$HOST_WORKSTATION"
    echo
    log "Preflight complete (zero changes made)."
}

K3S_SYSTEM_RESERVED_MEM="${K3S_SYSTEM_RESERVED_MEM:-4Gi}"
K3S_KUBE_RESERVED_MEM="${K3S_KUBE_RESERVED_MEM:-1Gi}"
K3S_EVICTION_HARD_MEM="${K3S_EVICTION_HARD_MEM:-2Gi}"
K3S_EVICTION_SOFT_MEM="${K3S_EVICTION_SOFT_MEM:-4Gi}"

K3S_KUBELET_ARGS=(
    "--kubelet-arg=system-reserved=memory=${K3S_SYSTEM_RESERVED_MEM},cpu=1000m"
    "--kubelet-arg=kube-reserved=memory=${K3S_KUBE_RESERVED_MEM},cpu=500m"
    "--kubelet-arg=eviction-hard=memory.available<${K3S_EVICTION_HARD_MEM},nodefs.available<10%,imagefs.available<15%"
    "--kubelet-arg=eviction-soft=memory.available<${K3S_EVICTION_SOFT_MEM}"
    "--kubelet-arg=eviction-soft-grace-period=memory.available=30s"
    "--kubelet-arg=pod-pids-limit=4096"
)

harden_host() {
    local host="$1"
    log "Applying host OOM/memory/tmpfs protections on $host (plan 17 §4)"
    if $DRY_RUN; then
        printf '[dry-run %s] deploy/install/harden-host-memory.sh apply\n' "$host"
    elif is_local "$host"; then
        "$root/deploy/install/harden-host-memory.sh" apply
    else
        ssh "$host" "bash -s -- apply" < "$root/deploy/install/harden-host-memory.sh"
    fi
}

install_control_plane() {
    harden_host "$HOST_CONTROL_PLANE"
    log "Installing control plane + MR Moqui + Smithy + PostgreSQL 18 on $HOST_CONTROL_PLANE"
    run_on "$HOST_CONTROL_PLANE" "
if ! command -v k3s >/dev/null 2>&1; then
    curl -sfL https://get.k3s.io | INSTALL_K3S_VERSION='${K3S_VERSION}' sh -s - server \
        --write-kubeconfig-mode 644 \
        --disable traefik \
        --node-label moqui.org/pool=system \
        ${K3S_KUBELET_ARGS[*]}
fi
sudo k3s kubectl wait --for=condition=Ready node --all --timeout=120s
mkdir -p ~/.kube
sudo cp /etc/rancher/k3s/k3s.yaml ~/.kube/config
sudo chown \"\$(id -u):\$(id -g)\" ~/.kube/config
"
    log "Applying admission policies and Helm release ($HELM_RELEASE -> $HELM_NAMESPACE)"
    if $DRY_RUN; then
        printf '[dry-run %s] apply deploy/admission/policies.yaml + helm upgrade --install %s deploy/helm/moqui -n %s\n' \
            "$HOST_CONTROL_PLANE" "$HELM_RELEASE" "$HELM_NAMESPACE"
        printf '[dry-run %s] seed INITIAL_REPO_FORGES=%s via deploy/scripts/migrate-repo.sh\n' \
            "$HOST_CONTROL_PLANE" "$INITIAL_REPO_FORGES"
    else
        local tmp_dir="/tmp/moqui-deploy-$$"
        if is_local "$HOST_CONTROL_PLANE"; then
            kubectl apply -f "$root/deploy/admission/policies.yaml"
            helm upgrade --install --force-conflicts "$HELM_RELEASE" "$root/deploy/helm/moqui" \
                -n "$HELM_NAMESPACE" --create-namespace \
                --set "controlPlane.image=$MOQUI_CONTROL_IMAGE"
        else
            ssh "$HOST_CONTROL_PLANE" "mkdir -p '$tmp_dir'"
            tar -C "$root" -cf - deploy/helm/moqui deploy/admission deploy/scripts/migrate-repo.sh | \
                ssh "$HOST_CONTROL_PLANE" "tar -C '$tmp_dir' -xf -"
            run_on "$HOST_CONTROL_PLANE" "
kubectl apply -f '$tmp_dir/deploy/admission/policies.yaml'
helm upgrade --install --force-conflicts '$HELM_RELEASE' '$tmp_dir/deploy/helm/moqui' \
    -n '$HELM_NAMESPACE' --create-namespace \
    --set 'controlPlane.image=$MOQUI_CONTROL_IMAGE'
rm -rf '$tmp_dir'
"
        fi
    fi
    log "Control plane ready on $HOST_CONTROL_PLANE."
}

install_gpu_worker() {
    harden_host "$HOST_GPU_WORKER"
    log "Installing GPU worker + CDI + NVIDIA device plugin on $HOST_GPU_WORKER (preserving existing OS & 580-LTS Pascal driver)"
    local k3s_token="DRY_RUN_TOKEN"
    if ! $DRY_RUN; then
        k3s_token="$(run_on "$HOST_CONTROL_PLANE" "sudo cat /var/lib/rancher/k3s/server/node-token")"
    fi
    run_on "$HOST_GPU_WORKER" "
# 1. Verify proprietary NVIDIA driver (Pascal sm_61 requires 580-LTS, never nvidia-open)
nvidia-smi -L || true
# 2. Install nvidia-container-toolkit & generate system CDI spec when root available
if command -v dnf >/dev/null 2>&1 && ! command -v nvidia-ctk >/dev/null 2>&1; then
    sudo dnf -y install nvidia-container-toolkit || true
fi
if command -v nvidia-ctk >/dev/null 2>&1; then
    sudo mkdir -p /etc/cdi
    sudo nvidia-ctk cdi generate --output=/etc/cdi/nvidia.yaml
fi
# 3. Join k3s cluster as heavy + GPU worker (general-purpose D100 GPUs)
if ! command -v k3s >/dev/null 2>&1; then
    curl -sfL https://get.k3s.io | INSTALL_K3S_VERSION='${K3S_VERSION}' \
        K3S_URL='https://${CONTROL_PLANE_ADDR}:6443' \
        K3S_TOKEN='${k3s_token}' \
        sh -s - agent \
        --node-label moqui.org/pool=homelab \
        --node-label moqui.org/heavy=true \
        --node-label nvidia.com/gpu.present=true \
        ${K3S_KUBELET_ARGS[*]}
fi
"
    log "Applying NVIDIA device plugin DaemonSet on control plane (D100 general-purpose GPUs)"
    run_on "$HOST_CONTROL_PLANE" "
kubectl apply -f https://raw.githubusercontent.com/NVIDIA/k8s-device-plugin/v0.17.1/deployments/static/nvidia-device-plugin.yml
"
    log "Running real GPU CUDA + CDI proof on $HOST_GPU_WORKER"
    if $DRY_RUN; then
        printf '[dry-run %s] deploy/lab/gpu-proof.sh\n' "$HOST_GPU_WORKER"
    elif is_local "$HOST_GPU_WORKER"; then
        "$root/deploy/lab/gpu-proof.sh"
    else
        ssh "$HOST_GPU_WORKER" "bash -s" < "$root/deploy/lab/gpu-proof.sh"
    fi
}

install_edge() {
    harden_host "$HOST_EDGE"
    log "Installing side-by-side edge proxy on $HOST_EDGE (port ${EDGE_HTTPS_PORT})"
    run_on "$HOST_EDGE" "
if ss -tlnp 2>/dev/null | grep -q ':${EDGE_HTTPS_PORT} '; then
    echo 'REFUSED: port ${EDGE_HTTPS_PORT} is already in use on ${HOST_EDGE} (protecting existing services)' >&2
    exit 1
fi
mkdir -p ~/.config/mr-code-edge
cat > ~/.config/mr-code-edge/edge.env <<EOF
EDGE_HTTPS_PORT=${EDGE_HTTPS_PORT}
UPSTREAM_CONTROL_PLANE=https://${CONTROL_PLANE_ADDR}:8443
UPSTREAM_MR_CODE=http://${CONTROL_PLANE_ADDR}:${MR_CODE_PORT}
EOF
echo 'Edge side-by-side config written to ~/.config/mr-code-edge/edge.env (existing services untouched).'
"
}

install_workstation() {
    log "Configuring MR Code desktop client on $HOST_WORKSTATION (side-by-side with stock T3 Code)"
    run_on "$HOST_WORKSTATION" "
mkdir -p ~/.config/mr-code
cat > ~/.config/mr-code/selfhost.json <<EOF
{
  \"appId\": \"org.moqui.mrcode\",
  \"controlPlaneUrl\": \"http://${CONTROL_PLANE_ADDR}:8080\",
  \"egressUrl\": \"http://${CONTROL_PLANE_ADDR}:8443\",
  \"mrCodeServerUrl\": \"http://${CONTROL_PLANE_ADDR}:${MR_CODE_PORT}\",
  \"edgeFallbackUrl\": \"https://${HOST_EDGE}:${EDGE_HTTPS_PORT}\",
  \"routes\": [\"lan\", \"tailscale\", \"edge\"]
}
EOF
echo 'Wrote ~/.config/mr-code/selfhost.json (stock T3 Code untouched).'
"
}

uninstall_host() {
    local target="$1"
    case "$target" in
        "$HOST_CONTROL_PLANE"|control-plane)
            run_on "$HOST_CONTROL_PLANE" "if [[ -x /usr/local/bin/k3s-uninstall.sh ]]; then sudo /usr/local/bin/k3s-uninstall.sh; fi"
            ;;
        "$HOST_GPU_WORKER"|gpu-worker)
            run_on "$HOST_GPU_WORKER" "if [[ -x /usr/local/bin/k3s-agent-uninstall.sh ]]; then sudo /usr/local/bin/k3s-agent-uninstall.sh; fi"
            ;;
        "$HOST_EDGE"|edge)
            run_on "$HOST_EDGE" "rm -rf ~/.config/mr-code-edge && echo 'Removed MR Code edge config (existing services untouched).'"
            ;;
        "$HOST_WORKSTATION"|workstation)
            run_on "$HOST_WORKSTATION" "rm -rf ~/.config/mr-code && echo 'Removed MR Code client config (stock T3 Code untouched).'"
            ;;
        *) die "unknown host for uninstall: $target" ;;
    esac
}

cmd="${1:-}"
shift || true
while [[ $# -gt 0 ]]; do
    case "$1" in
        --host) TARGET_HOST="${2:?missing host}"; shift 2 ;;
        --dry-run) DRY_RUN=true; shift ;;
        *) die "unknown option: $1" ;;
    esac
done

case "$cmd" in
    preflight)
        cmd_preflight
        ;;
    install)
        [[ -n "$TARGET_HOST" ]] || die "pass --host <control-plane|gpu-worker|edge|workstation|core>"
        case "$TARGET_HOST" in
            control-plane|"$HOST_CONTROL_PLANE") install_control_plane ;;
            gpu-worker|"$HOST_GPU_WORKER") install_gpu_worker ;;
            edge|"$HOST_EDGE") install_edge ;;
            workstation|"$HOST_WORKSTATION") install_workstation ;;
            core)
                install_control_plane
                install_gpu_worker
                install_workstation
                log "Core homelab installed (edge skipped by default; run '--host edge' when ready)."
                ;;
            *) die "unknown --host '$TARGET_HOST' (expected control-plane|gpu-worker|edge|workstation|core)" ;;
        esac
        ;;
    uninstall)
        [[ -n "$TARGET_HOST" ]] || die "pass --host <control-plane|gpu-worker|edge|workstation>"
        uninstall_host "$TARGET_HOST"
        ;;
    *)
        sed -n '2,16p' "$0" >&2
        exit 2
        ;;
esac
