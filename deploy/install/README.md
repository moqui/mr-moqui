# Talos Linux Homelab Installer (`control-plane`, `gpu-worker`, `workstation`, optional `edge`)

Declarative, per-node installer for MR Moqui on **Talos Linux (`1.14.7`)** + `moqui/mr-code` (plan 17 §SC-2b / M3).

## Prerequisites (Talos Boot Media)

1. **Control-plane node:** Standard Talos `v1.14.7` ISO/USB.
2. **Pascal (`sm_61`) GPU worker node:** Generate the proprietary 580-LTS Image Factory schematic from [nvidia-pascal-lts.yaml](../tofu/modules/talos-cell/schematics/nvidia-pascal-lts.yaml):

```bash
curl -sS -X POST \
  --data-binary @deploy/tofu/modules/talos-cell/schematics/nvidia-pascal-lts.yaml \
  https://factory.talos.dev/schematics
```

## Three Commands

```bash
# 1. Copy inventory and set Talos node IPs, S3 bucket, and initial GitHub repo list
cp deploy/install/homelab.env.example deploy/install/homelab.env

# 2. Read-only preflight audit (changes nothing)
deploy/install/homelab-install.sh preflight

# 3. Provision one node at a time (preview with --dry-run first)
deploy/install/homelab-install.sh install --host control-plane
deploy/install/homelab-install.sh install --host gpu-worker
deploy/install/homelab-install.sh install --host workstation
# Optional, only when ready (checks port conflicts so existing edge services stay untouched):
deploy/install/homelab-install.sh install --host edge
```

## Reset / Rollback Any Single Node

```bash
deploy/install/homelab-install.sh uninstall --host <control-plane|gpu-worker|workstation|edge>
```

## Chunked GitHub <-> Smithy Repo Migration

All repos start in `github` stage (`INITIAL_REPO_FORGES`). Promote or roll back one repo at a time:

```bash
deploy/scripts/migrate-repo.sh status
deploy/scripts/migrate-repo.sh promote owner/repo
deploy/scripts/migrate-repo.sh rollback owner/repo
```
