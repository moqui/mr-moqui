# Homelab 3-Command Installer (`control-plane`, `gpu-worker`, `edge`, `workstation`)

Idempotent, per-host chunked installer for MR Moqui + `moqui/mr-code` (plan 17 §SC-2b / M3).

## Three Commands

```bash
# 1. Copy inventory and fill in your SSH aliases, LAN/Tailscale IP, S3 bucket, and initial GitHub repo list
cp deploy/install/homelab.env.example deploy/install/homelab.env

# 2. Read-only preflight audit (changes nothing on any host)
deploy/install/homelab-install.sh preflight

# 3. Install one role/host at a time (or preview any step first with --dry-run)
deploy/install/homelab-install.sh install --host control-plane
deploy/install/homelab-install.sh install --host gpu-worker    # configures CDI + runs real CUDA GPU proof
deploy/install/homelab-install.sh install --host workstation   # side-by-side with stock T3 Code
# Optional, only when ready (checks port conflicts so existing edge services stay untouched):
deploy/install/homelab-install.sh install --host edge
```

## Rollback Any Single Host

```bash
deploy/install/homelab-install.sh uninstall --host <control-plane|gpu-worker|edge|workstation>
```

## Chunked GitHub ↔ Smithy Repo Migration

All repos start in `github` stage (`INITIAL_REPO_FORGES`). Promote or roll back one repo at a time:

```bash
deploy/scripts/migrate-repo.sh status
deploy/scripts/migrate-repo.sh promote owner/repo
deploy/scripts/migrate-repo.sh rollback owner/repo
```
