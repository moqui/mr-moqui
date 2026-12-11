# OpenTofu Talos Cell & Homelab Modules (IP-1.5, plan 17, D100)

Declarative OpenTofu modules targeting Talos Linux (`1.14.7`) via `siderolabs/talos` (`0.12.0`), matching the pins in `deploy/helm/moqui/versions.yaml`.

## Contents

- `modules/talos-cell/`: Reusable cell module producing Talos control-plane and worker machine configurations with:
  - Kubelet hardening from plan 10 §3.2 (`podPidsLimit: 4096`, `singleProcessOOMKill: true`, `NoSwap`, `systemReserved`, `kubeReserved`)
  - Pool labels & taints (`system`, `runners`, `verify`, `homelab`)
  - General-purpose GPU support (`D100`: NVIDIA/AMD CDI device plugin or Kata VFIO-PCI for untrusted T3 workloads)
- `environments/homelab/`: Reference homelab instantiation (`homelab` pool + general-purpose GPU nodes such as `reddesktop` with 2 GPUs).

> **Note:** Never point `tofu apply` at a live Chisel host (`gary`). Validate plans with `tofu validate` / `tofu plan` first and qualify new machine images in a lab/staging cell.
