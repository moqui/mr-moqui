#!/usr/bin/env bash
# Talos Linux homelab cluster installer (plan 17 SC-2b / M3).
#
# Cluster nodes (control-plane + gpu-worker) run immutable Talos Linux (deploy/tofu/environments/homelab/).
# Workstation runs MR Code Desktop side-by-side with stock T3 Code; edge host is skipped unless explicitly requested.
#
# 3-command workflow:
#   1. cp deploy/install/homelab.env.example deploy/install/homelab.env && $EDITOR deploy/install/homelab.env
#   2. deploy/install/homelab-install.sh preflight
#   3. deploy/install/homelab-install.sh install --host control-plane|gpu-worker|workstation|edge [--dry-run]
#
# Rollback / reset any single node:
#   deploy/install/homelab-install.sh uninstall --host control-plane|gpu-worker|workstation|edge [--dry-run]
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
TOFU_DIR="$root/deploy/tofu/environments/homelab"
GEN_DIR="${MOQUI_TALOS_OUT_DIR:-$root/deploy/install/.generated-talos}"
TALOSCONFIG_PATH="$GEN_DIR/talosconfig"

log() { printf 'homelab-install: %s\n' "$*"; }
die() { printf 'homelab-install: ERROR: %s\n' "$*" >&2; exit 1; }

run_cmd() {
    if $DRY_RUN; then
        printf '[dry-run] %s\n' "$*"
    else
        eval "$@"
    fi
}

cmd_preflight() {
    log "Read-only Talos preflight using config: $env_file"
    printf '\n=== Local CLI Toolchain ===\n'
    for bin in tofu talosctl kubectl helm; do
        if command -v "$bin" >/dev/null 2>&1; then
            printf '  [ok] %s (%s)\n' "$bin" "$("$bin" version --short 2>/dev/null || "$bin" version 2>/dev/null | head -n1)"
        else
            printf '  [missing] %s\n' "$bin"
        fi
    done
    printf '\n=== Talos Targets ===\n'
    printf '  control-plane IP: %s (Talos %s, pool=system)\n' "$CONTROL_PLANE_IP" "${TALOS_VERSION:-v1.14.7}"
    printf '  gpu-worker IP:    %s (Talos %s, pool=homelab, Pascal 580-LTS schematic)\n' "$GPU_WORKER_IP" "${TALOS_VERSION:-v1.14.7}"
    printf '  schematic:        %s\n' "$root/deploy/tofu/modules/talos-cell/schematics/nvidia-pascal-lts.yaml"
    printf '  workstation:      %s (client only, not Talos)\n' "$HOST_WORKSTATION"
    printf '  edge (optional):  %s (untouched unless --host edge)\n' "$HOST_EDGE"
    echo
    log "Preflight complete (zero changes made)."
}

render_talos_configs() {
    mkdir -p "$GEN_DIR"
    log "Rendering Talos machine configs via OpenTofu ($TOFU_DIR)"
    run_cmd "tofu -chdir='$TOFU_DIR' init -upgrade=false"
    run_cmd "tofu -chdir='$TOFU_DIR' apply -auto-approve \
        -var='control_plane_ip=${CONTROL_PLANE_IP}' \
        -var='gpu_worker_ip=${GPU_WORKER_IP}' \
        -var='gpu_driver_flavor=${GPU_DRIVER_FLAVOR:-nonfree-lts}'"
    run_cmd "tofu -chdir='$TOFU_DIR' output -raw controlplane_config > '$GEN_DIR/controlplane.yaml'"
    run_cmd "tofu -chdir='$TOFU_DIR' output -raw worker_config > '$GEN_DIR/worker.yaml'"
    run_cmd "tofu -chdir='$TOFU_DIR' output -raw talosconfig > '$TALOSCONFIG_PATH'"
    run_cmd "chmod 600 '$GEN_DIR/controlplane.yaml' '$GEN_DIR/worker.yaml' '$TALOSCONFIG_PATH'"
}

install_control_plane() {
    render_talos_configs
    log "Applying Talos control-plane config and bootstrapping cluster on $CONTROL_PLANE_IP"
    run_cmd "talosctl apply-config --insecure --nodes '${CONTROL_PLANE_IP}' --file '$GEN_DIR/controlplane.yaml'"
    run_cmd "talosctl --talosconfig '$TALOSCONFIG_PATH' --nodes '${CONTROL_PLANE_IP}' --endpoints '${CONTROL_PLANE_IP}' bootstrap"
    run_cmd "talosctl --talosconfig '$TALOSCONFIG_PATH' --nodes '${CONTROL_PLANE_IP}' --endpoints '${CONTROL_PLANE_IP}' kubeconfig --force"
    log "Installing Cilium CNI, CloudNativePG operator, admission policies, quotas, and Helm release ($HELM_RELEASE)"
    run_cmd "helm upgrade --install cilium cilium/cilium --namespace kube-system --set kubeProxyReplacement=true --set k8sServiceHost='${CONTROL_PLANE_IP}' --set k8sServicePort=6443"
    run_cmd "kubectl apply --server-side -f https://raw.githubusercontent.com/cloudnative-pg/cloudnative-pg/release-1.25/releases/cnpg-1.25.1.yaml"
    run_cmd "helm upgrade --install --force-conflicts '${HELM_RELEASE}' '$root/deploy/helm/moqui' \
        -n '${HELM_NAMESPACE}' --create-namespace \
        --set 'controlPlane.image=${MOQUI_CONTROL_IMAGE}' \
        --set 's3.bucket=${MOQUI_S3_BUCKET}' \
        --set 'postgres.cnpg.enabled=true'"
    run_cmd "kubectl apply -f '$root/deploy/admission/base.yaml' \
        -f '$root/deploy/admission/nodes.yaml' \
        -f '$root/deploy/admission/runner-pods.yaml' \
        -f '$root/deploy/quota/agent-code-quotas.yaml'"
    log "Talos control plane ready on $CONTROL_PLANE_IP."
}

install_gpu_worker() {
    render_talos_configs
    log "Applying Talos GPU worker config (Pascal 580-LTS + CDI) on $GPU_WORKER_IP"
    run_cmd "talosctl apply-config --insecure --nodes '${GPU_WORKER_IP}' --file '$GEN_DIR/worker.yaml'"
    run_cmd "kubectl apply -f https://raw.githubusercontent.com/NVIDIA/k8s-device-plugin/v0.17.1/deployments/static/nvidia-device-plugin.yml"
    run_cmd "kubectl wait --for=condition=Ready node -l 'nvidia.com/gpu.present=true' --timeout=180s"
    log "Talos GPU worker joined ($GPU_WORKER_IP); run deploy/lab/gpu-proof.sh to verify D100 GPU scheduling."
}

install_workstation() {
    log "Configuring MR Code desktop client on $HOST_WORKSTATION (side-by-side with stock T3 Code)"
    local script="
mkdir -p ~/.config/mr-code
cat > ~/.config/mr-code/selfhost.json <<EOF
{
  \"appId\": \"org.moqui.mrcode\",
  \"controlPlaneUrl\": \"http://${CONTROL_PLANE_IP}:8080\",
  \"egressUrl\": \"http://${CONTROL_PLANE_IP}:8443\",
  \"mrCodeServerUrl\": \"http://${CONTROL_PLANE_IP}:${MR_CODE_PORT}\",
  \"edgeFallbackUrl\": \"https://${HOST_EDGE}:${EDGE_HTTPS_PORT}\",
  \"routes\": [\"lan\", \"tailscale\", \"edge\"]
}
EOF
echo 'Wrote ~/.config/mr-code/selfhost.json (stock T3 Code untouched).'
"
    if $DRY_RUN; then
        printf '[dry-run %s] write ~/.config/mr-code/selfhost.json\n' "$HOST_WORKSTATION"
    else
        ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST_WORKSTATION" "bash -euo pipefail -s" <<<"$script"
    fi
}

install_edge() {
    log "Installing side-by-side edge proxy config on $HOST_EDGE (port ${EDGE_HTTPS_PORT}; OS and existing services untouched)"
    local script="
if ss -tlnp 2>/dev/null | grep -q ':${EDGE_HTTPS_PORT} '; then
    echo 'REFUSED: port ${EDGE_HTTPS_PORT} is already in use on ${HOST_EDGE}' >&2
    exit 1
fi
mkdir -p ~/.config/mr-code-edge
cat > ~/.config/mr-code-edge/edge.env <<EOF
EDGE_HTTPS_PORT=${EDGE_HTTPS_PORT}
UPSTREAM_CONTROL_PLANE=https://${CONTROL_PLANE_IP}:8443
UPSTREAM_MR_CODE=http://${CONTROL_PLANE_IP}:${MR_CODE_PORT}
EOF
echo 'Edge side-by-side config written to ~/.config/mr-code-edge/edge.env.'
"
    if $DRY_RUN; then
        printf '[dry-run %s] check port %s and write ~/.config/mr-code-edge/edge.env\n' "$HOST_EDGE" "$EDGE_HTTPS_PORT"
    else
        ssh -o BatchMode=yes -o ConnectTimeout=8 "$HOST_EDGE" "bash -euo pipefail -s" <<<"$script"
    fi
}

uninstall_host() {
    local target="$1"
    case "$target" in
        control-plane|"$CONTROL_PLANE_IP")
            run_cmd "talosctl --talosconfig '$TALOSCONFIG_PATH' --nodes '${CONTROL_PLANE_IP}' reset --graceful=true --reboot"
            ;;
        gpu-worker|"$GPU_WORKER_IP")
            run_cmd "talosctl --talosconfig '$TALOSCONFIG_PATH' --nodes '${GPU_WORKER_IP}' reset --graceful=true --reboot"
            ;;
        workstation|"$HOST_WORKSTATION")
            run_cmd "ssh '$HOST_WORKSTATION' 'rm -rf ~/.config/mr-code'"
            ;;
        edge|"$HOST_EDGE")
            run_cmd "ssh '$HOST_EDGE' 'rm -rf ~/.config/mr-code-edge'"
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
        [[ -n "$TARGET_HOST" ]] || die "pass --host <control-plane|gpu-worker|workstation|edge|core>"
        case "$TARGET_HOST" in
            control-plane|"$CONTROL_PLANE_IP") install_control_plane ;;
            gpu-worker|"$GPU_WORKER_IP") install_gpu_worker ;;
            workstation|"$HOST_WORKSTATION") install_workstation ;;
            edge|"$HOST_EDGE") install_edge ;;
            core)
                install_control_plane
                install_gpu_worker
                install_workstation
                log "Core Talos homelab installed (edge skipped by default; run '--host edge' when ready)."
                ;;
            *) die "unknown --host '$TARGET_HOST' (expected control-plane|gpu-worker|workstation|edge|core)" ;;
        esac
        ;;
    uninstall)
        [[ -n "$TARGET_HOST" ]] || die "pass --host <control-plane|gpu-worker|workstation|edge>"
        uninstall_host "$TARGET_HOST"
        ;;
    *)
        sed -n '2,13p' "$0" >&2
        exit 2
        ;;
esac
