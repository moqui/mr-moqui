# Homelab 3-Command Installer (`spongebob`, `reddesktop`, `gary`, `zenbook`)

Idempotent, per-host chunked installer for MR Moqui + `moqui/mr-code` (plan 17 §SC-2b / M3).

## Three Commands

```bash
# 1. Review inventory (SSH aliases, Tailscale/LAN IP, S3 bucket, initial GitHub repo list)
cp deploy/install/homelab.env.example deploy/install/homelab.env

# 2. Read-only preflight audit (changes nothing on any host)
deploy/install/homelab-install.sh preflight

# 3. Install one host at a time (or preview any step first with --dry-run)
deploy/install/homelab-install.sh install --host spongebob
deploy/install/homelab-install.sh install --host reddesktop   # configures CDI + runs real CUDA GPU proof
deploy/install/homelab-install.sh install --host zenbook      # side-by-side with stock T3 Code
# Optional, only when ready (never touches live Chisel):
deploy/install/homelab-install.sh install --host gary
```

## Rollback Any Single Host

```bash
deploy/install/homelab-install.sh uninstall --host <spongebob|reddesktop|gary|zenbook>
```

## Chunked GitHub ↔ Smithy Repo Migration

All repos start in `github` stage (`INITIAL_REPO_FORGES`). Promote or roll back one repo at a time:

```bash
deploy/scripts/migrate-repo.sh status
deploy/scripts/migrate-repo.sh promote owner/repo
deploy/scripts/migrate-repo.sh rollback owner/repo
```
