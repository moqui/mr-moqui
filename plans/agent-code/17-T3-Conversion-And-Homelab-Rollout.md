# 17. `moqui/mr-code` (T3 Code Soft Fork) & Homelab Rollout Plan

Part of [Agent Code](README.md). This plan replaces a full UI rewrite inside `mr-moqui` with a **clean two-repo soft-fork architecture** that guarantees **100% T3 Code behavioral parity from Day 1** while converting Git hosting (`GitHub ↔ Smithy`), compute/GPUs (`reddesktop`), control plane (`spongebob`), and edge (`gary`) in small, reversible chunks.

---

## 0. Two-Repo Architecture & Why It Will Work

| Repository | Role | What Lives Here |
|---|---|---|
| **`moqui/mr-code`** *(new repo)* | **Soft fork of `pingdotgg/t3code`** (branched from upstream `984c1485af`, keeping `upstream` remote clean for rebases/merges) | T3 Code's **actual** Web (`apps/web`), Electron Desktop (`apps/desktop`), and Expo / React Native Mobile (`apps/mobile`, Android + iOS) + T3 server (`apps/server`) + one isolated bridge package **`packages/moqui-bridge/`** connecting cleanly to MR Moqui |
| **`moqui/mr-moqui`** *(this repo)* | **Platform, Git/Smithy, Egress, Kubernetes & Homelab Infra** | `crates/moqui-kube/` (`D100` GPU manifests, `moqui-capacity`), `crates/moqui-git/` (Smithy hosting, `SSHSIG`, `mirror_gate`, 3-step `A–C` publish, K8s CI), `crates/moqui-code/` (`moqui-egress` broker, per-repo forge policy, `KubeAdapter`, Vault lease issuer), and `deploy/` (`helm/moqui`, `admission/`, `lab/`, `tofu/`, `fleet/`, `install/homelab-install.sh`, `scripts/migrate-repo.sh`) |

### Why You Don't Have to Bet on a Rewrite
1. **Desktop (`apps/desktop`) & Mobile (`apps/mobile`) literally ARE T3 Code.** Same React UI, same Electron desktop shell, same Expo/React Native Android & iOS mobile app, same keyboard shortcuts, same composer, same streaming/diff/terminal/preview UX, same SQLite state format.
2. **Soft-fork discipline keeps upstream merges easy.** Upstream T3 Code UI/contracts stay untouched. All MR Moqui integrations live inside `packages/moqui-bridge/` behind 4 narrow, toggleable adapter seams (Forge, Compute/GPU, Egress/Vault, Self-Hosted Sync/Edge).
3. **Zero big-bang cutovers.** Every feature flag defaults to stock T3 Code behavior and turns on **per repo**, **per host**, and **per environment** with one-command rollback.

---

## 1. Direct Roadmap to the 4 Success Criteria

```text
  [SC-1: Chunked GitHub <-> Smithy] ──┐
  [SC-2a: reddesktop GPU CUDA Proof] ─┼─► [SC-2b: 3-Command Homelab Installer]
                                      │
  [Bootstrap moqui/mr-code Fork] ──┼─► [SC-3: Desktop App (zenbook)]
                                      └─► [SC-4: Mobile App (Android / iOS)]
                                                   │
                                                   ▼
                                      [Live End-to-End Homelab Proof]
```

### SC-1 — Chunked Migration Between Smithy and GitHub (Per-Repo, Reversible)
Every repo has its own stage (`AgentCodeRepoForge`), movable in **either direction** one repo or batch at a time:

```text
  [github]  <==>  [dual_github_primary]  <==>  [dual_smithy_primary]  <==>  [smithy]
```

| Stage | Primary Writable Forge | Secondary Mirror | `gh.*` Broker Routes | `smithy.*` Broker Routes |
|---|---|---|---|---|
| `github` | GitHub | None | **Allowed** (Vault-leased GitHub App token) | Refused (403) |
| `dual_github_primary` | GitHub | Smithy (pull mirror + shadow CI) | **Allowed** | Read-only (`smithy.mr.view`, CI) |
| `dual_smithy_primary` | Smithy | GitHub (push mirror via `mirror_gate.rs` ACL) | Read-only + mirror sync | **Allowed** (3-step `A–C` + `SSHSIG`) |
| `smithy` | Smithy | None | **Refused (403)** | **Allowed** |

**Steps:**
1. **`mr-moqui`:** Add `AgentCodeRepoForge` entity (`AgentCodeEntities.xml`), re-enable typed `gh.*` routes (`gh.pr.{view,list,checks,create,comment}`, `gh.issue.{view,list,comment}`) in `crates/moqui-code/src/egress/{mod,routes,server}.rs` gated per repo by stage, wire dual-host PR/MR linking in `pr.rs` + `migrate#RepoForge` in `KernelServices.xml` / `services.rs`.
2. **`mr-moqui`:** Add `deploy/scripts/migrate-repo.sh` (`status`, `promote <owner/repo>`, `rollback <owner/repo>`, `batch <manifest>`) with preflight checks (mirror lag == 0, destination CI green).
3. **`mr-code`:** Add Forge Adapter in `packages/moqui-bridge/src/forge.ts` so T3's existing PR/Git UI transparently calls `moqui-egress` and works identically on both GitHub PRs and Smithy MRs.
4. **Done Proof:** Live `kind-moqui-lab` test runs Repo A (`github`, `gh.pr.view` 200) and Repo B (`smithy`, `gh.pr.view` 403 / `smithy.mr.view` 200) simultaneously; `migrate-repo.sh` promotes Repo A through all 4 stages and rolls it back to `github` cleanly.

---

### SC-2 — Real GPU Proof on `reddesktop` + Minimal-Steps Installer (`reddesktop`, `spongebob`, `gary`)

#### Hardware Reality Inspected on `reddesktop`
- **OS/CPU/RAM:** Fedora 44, 16 CPUs, 31 GiB RAM, proprietary NVIDIA driver **`580.196.07` (CUDA 13.0)**.
- **GPU 0 (`0a:00.0`):** GeForce **GTX 1080** (8 GiB, Pascal `sm_61`) — healthy (`/dev/nvidia0`).
- **GPU 1 (`0b:00.0`):** GeForce **GTX 1060 6GB** (Pascal `sm_61`, `/dev/nvidia1`) — currently returning `Unable to determine the device handle for GPU1: 0000:0B:00.0: Unknown Error` in `nvidia-smi`.
- **Pascal constraint:** Both GPUs are `sm_61`, which **`nvidia-open` does NOT support**. `reddesktop` must use the **proprietary 580-LTS driver** (already installed on Fedora 44, or `nonfree-kmod-nvidia-lts` if Talos is ever used later).
- **Workstation split:** `zenbook` is your workstation; `reddesktop` is headless GPU/heavy compute; `spongebob` is control plane + Smithy + PostgreSQL 18; `gary` is public edge (running live Chisel — untouched until explicitly opted in).

**Steps:**
1. **Diagnose & fix GPU 1 (`0b:00.0` GTX 1060 6GB):** Inspect kernel `dmesg` / NVRM logs, resolve PCIe/persistence/module fault (or confirm physical/PCIe state), and verify `nvidia-smi -L`.
2. **Enable CDI on `reddesktop`:** Install `nvidia-container-toolkit`, generate `/etc/cdi/nvidia.yaml` via `nvidia-ctk cdi generate`, and prove real CUDA compute inside `podman run --rm --device nvidia.com/gpu=all`.
3. **Prove Kubernetes `D100` GPU scheduling (`deploy/lab/gpu-proof.sh`):** Schedule a real non-privileged, no-`hostPath` Pod requesting `nvidia.com/gpu: 1` (passing all 70 `ValidatingAdmissionPolicy` rules), execute a real CUDA kernel inside the Pod, confirm `/v1/cluster/status` reports live GPUs, and confirm a bad `hostPath`/`privileged` GPU Pod is still denied.
4. **Update optional Talos modules:** Pin Pascal-compatible `nonfree-kmod-nvidia-lts` + `nvidia-container-toolkit-lts` in `deploy/tofu/modules/talos-cell/main.tf`.
5. **Build the 3-command chunked installer (`deploy/install/homelab-install.sh` + `homelab.env.example`):**
   - **Step 1:** `cp deploy/install/homelab.env.example deploy/install/homelab.env` (host SSH names `spongebob`/`reddesktop`/`gary`/`zenbook`, LAN/Tailscale IPs, S3 bucket, initial `github` repo list).
   - **Step 2:** `./deploy/install/homelab-install.sh preflight` (100% read-only audit of OS, RAM, disk, GPUs, ports, and Chisel on `gary`).
   - **Step 3:** Per-host idempotent install (each host independent, each has `--uninstall --host <h>`):
     - `--host spongebob`: k3s server + Helm `deploy/helm/moqui` (PostgreSQL 18, `mr-moqui`, `moqui-egress`, `moqui-capacity`, Smithy, ValidatingAdmissionPolicies, ResourceQuotas) + `mr-code` server.
     - `--host reddesktop`: k3s agent + `nvidia-container-toolkit` CDI + NVIDIA device plugin + `moqui.org/heavy=true` + runs `gpu-proof.sh`.
     - `--host gary`: Chisel-safe side-by-side edge ingress/relay on non-conflicting ports (skipped unless `--host gary` is explicitly passed).
     - `--host zenbook`: installs the built `mr-code` desktop app beside stock T3 Code.
6. **Done Proof:** `gpu-proof.sh` executes real CUDA compute inside a `D100`-admitted K8s Pod on `reddesktop`; `homelab-install.sh preflight` + dry-run + `kind` tests pass; `gary` Chisel untouched.

---

### SC-3 — Desktop App (`moqui/mr-code` `apps/desktop`, for `zenbook`)

**Steps:**
1. **Create & bootstrap `moqui/mr-code`:**
   - Fork/mirror `pingdotgg/t3code` (`984c1485af`) into `moqui/mr-code` with `origin` = `moqui/mr-code` and `upstream` = `pingdotgg/t3code`.
   - Keep `upstream` commits clean; add `packages/moqui-bridge/` as an isolated workspace package so future upstream merges have near-zero conflicts.
2. **Wire the 4 narrow adapter seams in `packages/moqui-bridge/`:**
   - `forge.ts`: Per-repo GitHub ↔ Smithy routing through `moqui-egress` (`SC-1`).
   - `compute.ts`: Optional per-project/environment dispatch of heavy & GPU workloads to `mr-moqui` / `moqui-kube` Pods on `reddesktop` (`D100`).
   - `egress.ts`: Optional `moqui-egress` broker & Vault token lease integration (off by default per repo/env until enabled).
   - `selfhost.ts`: Connect directly to `spongebob` + `reddesktop` + `gary` (LAN → Tailscale → `gary` edge) without requiring Clerk or Cloudflare T3 Connect.
3. **Package & smoke-test the Desktop app:**
   - Build `apps/desktop` artifact for `zenbook` (rebranded cleanly as **MR Code** so it installs side-by-side with stock T3 Code without colliding on app ID, config dir, or ports!).
   - Verify stock T3 Code workflows (threads, worktrees, Claude/Codex/ACP, queue/steer, diff, terminal, preview, notifications) + MR Moqui extensions (GitHub repo + Smithy repo side-by-side, `reddesktop` GPU workload dispatch).
4. **Done Proof:** Built `mr-code` desktop artifact installs & launches cleanly beside stock T3 Code, connects to live `mr-moqui` / `moqui-egress`, and passes every T3 desktop workflow + GitHub/Smithy + GPU dispatch check.

---

### SC-4 — Mobile App (`moqui/mr-code` `apps/mobile`, Android & iOS)

**Steps:**
1. **Configure `apps/mobile` for self-hosted `mr-code`:**
   - Point Expo / React Native app config (`app.config.ts`) to a distinct bundle ID (`org.moqui.mrcode`) so it installs side-by-side with stock T3 Mobile.
   - Wire `packages/moqui-bridge/src/selfhost.ts` into T3's existing `packages/client-runtime` route list (`LAN → Tailscale → gary` edge) and self-hosted push/notifications (FCM / MR Moqui edge push instead of Cloudflare T3 Connect).
2. **Build & verify installable Android APK (and iOS EAS/local project ready):**
   - Build installable Android APK directly on `reddesktop` (Android SDK + `adb` already present).
   - Boot the APK on an Android emulator (`device_open` + `device_screenshot`) connected to the live `mr-code` + `mr-moqui` backend.
3. **Done Proof:** Real installable `mr-code` Android APK boots cleanly, pairs to the self-hosted server, streams live threads, approves a waiting tool call, inspects diffs/PRs (both GitHub and Smithy), and flushes an offline queued message.

---

## 2. Detailed Step-by-Step Execution Chunks (`M1`–`M7`)

| Chunk | Repo | Scope | Hard Exit Proof |
|---|---|---|---|
| **M1** | `mr-moqui` | Per-repo `AgentCodeRepoForge` + gated `gh.*`/`smithy.*` in `moqui-egress` + `pr.rs` dual-host + `migrate-repo.sh` | Live `kind-moqui-lab` dual-forge test + promote/rollback round-trip |
| **M2** | `mr-moqui` (`reddesktop`) | Diagnose GPU 1 (`0b:00.0`), install CDI, build `deploy/lab/gpu-proof.sh`, update Talos Pascal pin | Real CUDA compute passes in a `D100`-admitted `nvidia.com/gpu: 1` K8s Pod on `reddesktop` |
| **M3** | `mr-moqui` | `deploy/install/homelab-install.sh` + `homelab.env.example` (preflight + per-host `spongebob`/`reddesktop`/`gary`/`zenbook` + uninstall) | Preflight + dry-run + `kind` validation pass; `gary` Chisel untouched |
| **M4** | `moqui/mr-code` | Create `moqui/mr-code` soft fork from `pingdotgg/t3code` (`984c1485af`), distinct app/bundle IDs, verify baseline Web/Desktop/Mobile builds | Clean `upstream` tracking + stock build & test suite green |
| **M5** | `moqui/mr-code` | Implement `packages/moqui-bridge/` (Forge `GitHub ↔ Smithy`, `moqui-kube`/GPU compute, `moqui-egress`, self-hosted `spongebob`/`gary` routes) | Integration tests against live `kind-moqui-lab` (`moqui-egress`, `mr-moqui`, GPU dispatch) pass |
| **M6** | `moqui/mr-code` | Build & prove **Desktop app** (`apps/desktop`) for `zenbook` + **Mobile APK** (`apps/mobile`) on Android emulator | Packaged desktop artifact + installable Android APK verified end-to-end side-by-side with stock T3 Code |
| **M7** | Homelab (on your trigger) | Run `homelab-install.sh` chunk by chunk: `spongebob` → `reddesktop` (GPU proof) → `zenbook` (Desktop) + Phone (APK) → optional `gary` → pilot repo Chunk 1 | All 4 success criteria live on your hardware |

---

## 3. Soft-Fork Upgrade & Rollback Rules

- **Keeping up with upstream `pingdotgg/t3code`:** Never edit T3 core UI files unless a tiny 1–5 line hook is unavoidable; put all custom logic in `packages/moqui-bridge/`. Upstream updates are a clean `git fetch upstream && git merge upstream/main`.
- **Zero lock-in / instant rollback:**
  - **Clients:** `mr-code` uses its own app ID (`org.moqui.mrcode`) and data directory — stock T3 Code stays installed and untouched on `zenbook` and your phone.
  - **Repos:** `deploy/scripts/migrate-repo.sh rollback <owner/repo>` moves any repo back toward `github` without losing commits or PR/MR history.
  - **Hosts:** `deploy/install/homelab-install.sh uninstall --host <host>` cleanly removes a single host without affecting others; `gary` is never touched unless `--host gary` is explicitly passed.
- **What stays out of `mr-moqui`:** No further React→QVue rewrite of T3 Code inside `mr-moqui`. `mr-moqui` remains focused on the Rust control plane (`moqui-kube`, `moqui-git`/Smithy, `moqui-egress`, `moqui-llm`, `deploy/`).

---

## 4. Host OOM & Memory-Exhaustion Prevention

### Why a Host Wedge Can Happen Without Host Guards
Kubernetes Pod quotas (`deploy/quota/agent-code-quotas.yaml`), `exec/mod.rs` (`oom_score_adj=1000`), and `deploy/tofu/modules/talos-cell/main.tf` protect **containerized Pods**, but they do **not** stop bare-host build stampedes on in-place Linux nodes (`reddesktop` 31 GiB RAM + 8 GiB zram):
1. Concurrent bare-host builds (for example Android Gradle + NDK `clang++` at 16.5 GiB alongside `cargo check` / `clippy-driver`) run unconfined in `user-1000.slice` with no memory cap or lock.
2. Fedora mounts `/tmp` and `/dev/shm` as `tmpfs` at 50% of RAM each (16 GiB + 16 GiB), so stale temp files silently consume gigabytes of RAM and push workloads into `/dev/zram0` swap thrashing.
3. Without explicit kubelet memory reservations and systemd protections for `sshd`, `tailscaled`, and `t3code.service`, the kernel OOM-kills system Pods (`local-path-prov`) and stalls SSH/Tailscale/T3.

### 5-Layer Defense (Enforced in Code & Installer)

| Layer | File | Hard Enforcement |
|---|---|---|
| **1. Protect reachability daemons** | `deploy/install/harden-host-memory.sh` | Systemd drop-ins set `OOMScoreAdjust=-900`, `MemoryMin=128M`, `CPUWeight=500`, `IOWeight=500` on `sshd` and `tailscaled`, plus `MemoryLow=512M`, `CPUWeight=500`, `IOWeight=500` on user `t3code.service`. |
| **2. Serialize & hard-cap heavy host builds** | `deploy/scripts/moqui-build-run.sh` + `moqui-builds.slice` | `flock` allows only 1 heavy build at a time; redirects `TMPDIR` to disk-backed `/var/tmp/moqui-build-$UID`; sets `GRADLE_OPTS="-Xmx4g -XX:MaxMetaspaceSize=1g -Dorg.gradle.daemon=false"` and `CARGO_BUILD_JOBS=$((nproc - 2))`; runs in `moqui-builds.slice` with `MemoryHigh=50%`, `MemoryMax=60%`, `MemorySwapMax=1G`, `CPUQuota`, `ManagedOOMMemoryPressure=kill`, and `choom -n +900`. |
| **3. Cap RAM-backed `/tmp` + auto-sweep** | `deploy/install/harden-host-memory.sh` | Caps `/tmp` `tmpfs` at `size=2G` (`tmp.mount.d/10-moqui-size-cap.conf`), installs 6h `systemd-tmpfiles.d` + hourly user `moqui-tmp-clean.timer` for `/tmp` and `/dev/shm`, and sets `systemd-oomd` `SwapUsedLimit=60%` / `DefaultMemoryPressureDurationSec=15s`. |
| **4. K3s kubelet memory reservations** | `deploy/install/homelab-install.sh` | Passes `--kubelet-arg` reservations matching `talos-cell`: `system-reserved=memory=4Gi,cpu=1000m`, `kube-reserved=memory=1Gi,cpu=500m`, `eviction-hard=memory.available<2Gi,nodefs.available<10%,imagefs.available<15%`, `eviction-soft=memory.available<4Gi` (`30s`), and `pod-pids-limit=4096`. |
| **5. Guaranteed-QoS K8s Pods for builds/agents** | `deploy/quota/agent-code-quotas.yaml`, `crates/moqui-code/src/exec/mod.rs` | `maxLimitRequestRatio: 1` (zero overcommit), bounded `emptyDir` `sizeLimit`, and `oom_score_adj=1000` on every agent tool spawn. |

### Immediate Activation & Verification
- **User-level (no sudo, active immediately):** `deploy/install/harden-host-memory.sh apply-user`
- **System-level (sudo, automatic in `homelab-install.sh install`):** `deploy/install/harden-host-memory.sh apply`
- **Wrap heavy local builds:** `deploy/scripts/moqui-build-run.sh -- cargo test ...` or `deploy/scripts/moqui-build-run.sh -- ./gradlew assembleDebug ...`
- **Audit live host health:** `deploy/install/harden-host-memory.sh status` and `deploy/install/homelab-install.sh preflight`
