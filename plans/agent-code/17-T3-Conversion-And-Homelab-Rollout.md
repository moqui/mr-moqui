# 17. `moqui/mr-code` (T3 Code Soft Fork) & Homelab Rollout Plan

Part of [Agent Code](README.md). This plan replaces a full UI rewrite inside `mr-moqui` with a **clean two-repo soft-fork architecture** that guarantees **100% T3 Code behavioral parity from Day 1** while converting Git hosting (`GitHub ↔ Smithy`), GPU compute (`gpu-worker`), control plane (`control-plane`), and edge (`edge`) in small, reversible chunks.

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
  [SC-2a: GPU Worker CUDA Proof] ─────┼─► [SC-2b: 3-Command Homelab Installer]
                                      │
  [Bootstrap moqui/mr-code Fork] ─────┼─► [SC-3: Desktop App (workstation)]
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

### SC-2 — Real GPU Proof on `gpu-worker` + Minimal-Steps Installer (`control-plane`, `gpu-worker`, `edge`)

#### Reference Pascal GPU Worker Hardware Profile
- **OS/CPU/RAM:** Linux (Fedora 44), 16 CPUs, 31 GiB RAM, proprietary NVIDIA driver **`580-LTS`**.
- **Pascal (`sm_61`) constraint:** Pascal GPUs (for example GTX 1080 / GTX 1060) are **`sm_61`**, which **`nvidia-open` does NOT support**. The GPU worker must use the **proprietary 580-LTS driver** (on Linux, or `nonfree-kmod-nvidia-lts` if Talos is used later).
- **Host role split:** `workstation` runs the Desktop app; `gpu-worker` runs headless GPU/heavy compute; `control-plane` runs k3s server + Smithy + PostgreSQL 18; `edge` runs optional side-by-side ingress (never touched unless explicitly opted in).

**Steps:**
1. **Verify GPUs (`nvidia-smi -L`):** Confirm healthy NVIDIA devices and proprietary driver on `gpu-worker`.
2. **Enable CDI on `gpu-worker`:** Install `nvidia-container-toolkit`, generate `/etc/cdi/nvidia.yaml` via `nvidia-ctk cdi generate`, and prove real CUDA compute inside `podman run --rm --device nvidia.com/gpu=all`.
3. **Prove Kubernetes `D100` GPU scheduling (`deploy/lab/gpu-proof.sh`):** Schedule a real non-privileged, no-`hostPath` Pod requesting `nvidia.com/gpu: 1` (passing all 70 `ValidatingAdmissionPolicy` rules), execute a real CUDA kernel inside the Pod, confirm `/v1/cluster/status` reports live GPUs, and confirm a bad `hostPath`/`privileged` GPU Pod is still denied.
4. **Update optional Talos modules:** Pin Pascal-compatible `nonfree-kmod-nvidia-lts` + `nvidia-container-toolkit-lts` in `deploy/tofu/modules/talos-cell/main.tf`.
5. **Build the 3-command chunked installer (`deploy/install/homelab-install.sh` + `homelab.env.example`):**
   - **Step 1:** `cp deploy/install/homelab.env.example deploy/install/homelab.env` (set SSH aliases for `HOST_CONTROL_PLANE`, `HOST_GPU_WORKER`, `HOST_EDGE`, `HOST_WORKSTATION`, LAN/Tailscale IPs, S3 bucket, initial `github` repo list).
   - **Step 2:** `./deploy/install/homelab-install.sh preflight` (100% read-only audit of OS, RAM, swap, `tmpfs`, `systemd-oomd`, disk, GPUs, and ports).
   - **Step 3:** Per-host idempotent install (each host independent, each has `--uninstall --host <role>`):
     - `--host control-plane`: host memory hardening + k3s server (with kubelet reservations) + Helm `deploy/helm/moqui` (PostgreSQL 18, `mr-moqui`, `moqui-egress`, `moqui-capacity`, Smithy, ValidatingAdmissionPolicies, ResourceQuotas) + `mr-code` server.
     - `--host gpu-worker`: host memory hardening + k3s agent (with kubelet reservations) + `nvidia-container-toolkit` CDI + NVIDIA device plugin + `moqui.org/heavy=true` + runs `gpu-proof.sh`.
     - `--host edge`: side-by-side edge ingress/relay on non-conflicting ports (skipped unless `--host edge` is explicitly passed).
     - `--host workstation`: configures the built `mr-code` desktop app beside stock T3 Code.
6. **Done Proof:** `gpu-proof.sh` executes real CUDA compute inside a `D100`-admitted K8s Pod on `gpu-worker`; `homelab-install.sh preflight` + dry-run + `kind` tests pass; existing edge services untouched.

---

### SC-3 — Desktop App (`moqui/mr-code` `apps/desktop`, for `workstation`)

**Steps:**
1. **Create & bootstrap `moqui/mr-code`:**
   - Fork/mirror `pingdotgg/t3code` into `moqui/mr-code` with `origin` = `moqui/mr-code` and `upstream` = `pingdotgg/t3code`.
   - Keep `upstream` commits clean; add `packages/moqui-bridge/` as an isolated workspace package so future upstream merges have near-zero conflicts.
2. **Wire the 4 narrow adapter seams in `packages/moqui-bridge/`:**
   - `forge.ts`: Per-repo GitHub ↔ Smithy routing through `moqui-egress` (`SC-1`).
   - `cluster.ts`: Optional per-project/environment dispatch of heavy & GPU workloads to `mr-moqui` / `moqui-kube` Pods on `gpu-worker` (`D100`).
   - `selfhost.ts`: Connect directly to self-hosted control plane / worker / edge (`lan` → `tailscale` → `edge`) without requiring hosted relay services.
3. **Package & smoke-test the Desktop app:**
   - Build `apps/desktop` artifact for `workstation` (rebranded cleanly as **MR Code** so it installs side-by-side with stock T3 Code without colliding on app ID, config dir, or ports!).
   - Verify stock T3 Code workflows (threads, worktrees, Claude/Codex/ACP, queue/steer, diff, terminal, preview, notifications) + MR Moqui extensions (GitHub repo + Smithy repo side-by-side, GPU workload dispatch).
4. **Done Proof:** Built `mr-code` desktop artifact installs & launches cleanly beside stock T3 Code, connects to live `mr-moqui` / `moqui-egress`, and passes every T3 desktop workflow + GitHub/Smithy + GPU dispatch check.

---

### SC-4 — Mobile App (`moqui/mr-code` `apps/mobile`, Android & iOS)

**Steps:**
1. **Configure `apps/mobile` for self-hosted `mr-code`:**
   - Point Expo / React Native app config (`app.config.ts`) to a distinct bundle ID (`org.moqui.mrcode`) so it installs side-by-side with stock T3 Mobile.
   - Wire `packages/moqui-bridge/src/selfhost.ts` into T3's existing `packages/client-runtime` route list (`lan` → `tailscale` → `edge`) and self-hosted push/notifications.
2. **Build & verify installable Android APK (and iOS EAS/local project ready):**
   - Build installable Android APK (`org.moqui.mrcode`, `arm64-v8a` + `x86_64`).
   - Install and boot the APK on Android hardware or emulator (`device_open` + `device_screenshot`) connected to the live `mr-code` + `mr-moqui` backend.
3. **Done Proof:** Real installable `mr-code` Android APK boots cleanly, pairs to the self-hosted server, streams live threads, approves a waiting tool call, inspects diffs/PRs (both GitHub and Smithy), and flushes an offline queued message.

---

## 2. Detailed Step-by-Step Execution Chunks (`M1`–`M7`)

| Chunk | Repo | Scope | Hard Exit Proof |
|---|---|---|---|
| **M1** | `mr-moqui` | Per-repo `AgentCodeRepoForge` + gated `gh.*`/`smithy.*` in `moqui-egress` + `pr.rs` dual-host + `migrate-repo.sh` | Live `kind-moqui-lab` dual-forge test + promote/rollback round-trip |
| **M2** | `mr-moqui` (`gpu-worker`) | Install CDI, build `deploy/lab/gpu-proof.sh`, update Talos Pascal pin | Real CUDA compute passes in a `D100`-admitted `nvidia.com/gpu: 1` K8s Pod |
| **M3** | `mr-moqui` | `deploy/install/homelab-install.sh` + `homelab.env.example` + K8s `PriorityClass` + `ValidatingAdmissionPolicy` (`emptyDir` cap, `moqui.org/heavy: 1`) | Preflight + dry-run + live `kind` admission checks pass; existing edge services untouched |
| **M4** | `moqui/mr-code` | Create `moqui/mr-code` soft fork from `pingdotgg/t3code`, distinct app/bundle IDs, verify baseline Web/Desktop/Mobile builds | Clean `upstream` tracking + stock build & test suite green |
| **M5** | `moqui/mr-code` | Implement `packages/moqui-bridge/` (Forge `GitHub ↔ Smithy`, `moqui-kube`/GPU compute, `moqui-egress`, self-hosted routes) | Integration tests against live `kind-moqui-lab` (`moqui-egress`, `mr-moqui`, GPU dispatch) pass |
| **M6** | `moqui/mr-code` | Build & prove **Desktop app** (`apps/desktop`) + **Mobile APK** (`apps/mobile`) on Android | Packaged desktop bundle + installable Android APK verified end-to-end side-by-side with stock T3 Code |
| **M7** | Homelab (on operator trigger) | Run `homelab-install.sh` chunk by chunk: `control-plane` → `gpu-worker` (GPU proof) → `workstation` (Desktop) + Phone (APK) → optional `edge` → pilot repo Chunk 1 | All 4 success criteria live on target hardware |

---

## 3. Soft-Fork Upgrade & Rollback Rules

- **Keeping up with upstream `pingdotgg/t3code`:** Never edit T3 core UI files unless a tiny 1–5 line hook is unavoidable; put all custom logic in `packages/moqui-bridge/`. Upstream updates are a clean `git fetch upstream && git merge upstream/main`.
- **Zero lock-in / instant rollback:**
  - **Clients:** `mr-code` uses its own app ID (`org.moqui.mrcode`) and data directory — stock T3 Code stays installed and untouched on the workstation and phone.
  - **Repos:** `deploy/scripts/migrate-repo.sh rollback <owner/repo>` moves any repo back toward `github` without losing commits or PR/MR history.
  - **Hosts:** `deploy/install/homelab-install.sh uninstall --host <role>` cleanly removes a single host without affecting others; `edge` is never touched unless `--host edge` is explicitly passed.
- **What stays out of `mr-moqui`:** No further React→QVue rewrite of T3 Code inside `mr-moqui`. `mr-moqui` remains focused on the Rust control plane (`moqui-kube`, `moqui-git`/Smithy, `moqui-egress`, `moqui-llm`, `deploy/`).

---

## 4. Kubernetes-Native Memory, Build Concurrency, and Eviction Protection

### Why a Host OOM Wedge Cannot Happen Once Workloads Run in Kubernetes
A bare-host build stampede (for example concurrent Android Gradle/NDK + `cargo` builds plus multi-GiB `/tmp` `tmpfs` files filling RAM and zram) only occurs when builds bypass Kubernetes. Under this plan, **all agent workspaces, heavy builds, and verifier runs execute inside Kubernetes Pods** governed by six Kubernetes-native controls:

| Control | Kubernetes Mechanism | File | What It Guarantees |
|---|---|---|---|
| **1. Serialize heavy builds per node** | `moqui.org/heavy: "1"` extended resource advertised by `moqui-capacity` + required by `ValidatingAdmissionPolicy` on `role=heavy` Pods | `crates/moqui-kube/src/capacity.rs`, `crates/moqui-kube/src/manifests.rs`, `deploy/admission/runner-pods.yaml` | Kubernetes scheduler never places two heavy builds (Gradle/NDK + Cargo) on the same node at once. |
| **2. Zero memory overcommit (Guaranteed QoS)** | `ResourceQuota` + `LimitRange` (`maxLimitRequestRatio: 1`) + `ValidatingAdmissionPolicy` memory limit check | `deploy/quota/agent-code-quotas.yaml`, `deploy/admission/runner-pods.yaml`, `crates/moqui-kube/src/manifests.rs` | Every container has `requests == limits` for CPU, memory, and `ephemeral-storage`; a runaway build is OOM-killed inside its own Pod cgroup. |
| **3. Forbid RAM-backed `tmpfs` (`emptyDir: Memory`) on build/scratch volumes** | `ValidatingAdmissionPolicy` denies `medium: Memory` on every `emptyDir` except the 3 tiny launcher volumes (`launcher-bin`, `launch-secret`, `launch-socket`) | `deploy/admission/runner-pods.yaml`, `deploy/admission/check.sh` | Build `/tmp` uses disk-backed `ephemeral` PVCs or disk `emptyDir` (counted against `ephemeral-storage`, never RAM `tmpfs`), and Kubernetes deletes Pod volumes automatically on Pod completion. |
| **4. Eviction priority ordering** | `PriorityClass` hierarchy: `moqui-system-critical` (`1000000`) > `moqui-session` (`10000`) > `moqui-build-batch` (`1000`, `preemptionPolicy: Never`) | `deploy/helm/moqui/templates/priorityclasses.yaml`, `crates/moqui-kube/src/manifests.rs` | Under memory pressure, kubelet always evicts heavy batch builds first — never `mr-moqui`, `moqui-egress`, `moqui-capacity`, Postgres, or storage providers. |
| **5. Kubelet node reservations, `NoSwap`, and early eviction** | `systemReserved` (`4Gi`), `kubeReserved` (`1Gi`), `evictionSoft` (`4Gi` / 30s), `evictionHard` (`2Gi` / `nodefs<10%`), `podPidsLimit=4096`, `NoSwap` | `deploy/install/homelab-install.sh`, `deploy/tofu/modules/talos-cell/main.tf` | Kubelet reserves RAM/CPU for the host OS (SSH, Tailscale) and evicts Pods while 2–4 GiB of RAM is still free, with zero Pod swap thrashing. |
| **6. Node pressure taint + inner OOM targeting** | `moqui-capacity` applies `moqui.org/agent-unavailable:NoSchedule` on `MemoryPressure`/`DiskPressure`/`PIDPressure`; `code-exec` sets `oom_score_adj=1000` on every tool spawn | `crates/moqui-kube/src/capacity.rs`, `crates/moqui-code/src/exec/mod.rs` | Pressured nodes stop receiving new Pods immediately, and tool spawns inside `work` die before anything else. |

---

## 5. Backups & Disaster Recovery (Amazon S3, D96)

- **Class A system of record (`crates/moqui-code/src/backup.rs`):** PostgreSQL 18 (`moqui` + `moqui_content` blobs and Smithy Git storage), Vault keys, deletion/audit ledger, OpenTofu state, and cluster etcd snapshots.
- **Helm production backup manifests:**
  - `deploy/helm/moqui/templates/cnpg-postgres.yaml` (`postgres.cnpg.enabled=true`): CloudNativePG PostgreSQL 18 `Cluster` (`moqui-system-critical`) + `ScheduledBackup` (`0 0 3 * * *`) with zstd WAL archiving and 30-day retention to Amazon S3 (`s3://<bucket>/cnpg/<env>`).
  - `deploy/helm/moqui/templates/backup-cronjob.yaml` (`backups.cronJob.enabled=true`): lightweight Kubernetes `CronJob` (`moqui-s3-backup`, `moqui-build-batch`) uploading `pg_dump -Fc` + SHA-256 manifests to Amazon S3 when running without CloudNativePG.
- **Restore gate:** `AgentRestoreGate` (`crates/moqui-code/src/backup.rs`) verifies the Ed25519 deletion hash chain, replays post-restore deletions, marks open spend holds `unknown`, and holds outbound effects closed until fresh activation.
