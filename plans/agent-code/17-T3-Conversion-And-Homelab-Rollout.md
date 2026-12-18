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

### SC-2 — Talos Linux Cluster (`control-plane` + `gpu-worker`) + Real GPU Proof

#### Target OS: Talos Linux (`1.14.7`)
- **All Kubernetes cluster nodes run immutable Talos Linux** via `deploy/tofu/modules/talos-cell/` + `deploy/tofu/environments/homelab/`. There is no bare-host SSH, no bare-host `cargo`/`gradle`, and no host-side OOM scripts.
- **Pascal (`sm_61`) GPU worker image:** Built via Talos Image Factory schematic `deploy/tofu/modules/talos-cell/schematics/nvidia-pascal-lts.yaml` (`siderolabs/nonfree-kmod-nvidia-lts` + `siderolabs/nvidia-container-toolkit-lts`, proprietary 580-LTS driver; `nvidia-open` drops Pascal).
- **Host role split:** `control-plane` runs Talos (`moqui.org/pool=system`); `gpu-worker` runs Talos (`moqui.org/pool=homelab`, `moqui.org/heavy=true`, `nvidia.com/gpu.present=true`, CDI); `workstation` runs `MR Code` Desktop side-by-side with stock T3 Code; `edge` is optional and untouched unless explicitly opted in.

**Steps:**
1. **Generate Talos Image Factory GPU image:** Post `deploy/tofu/modules/talos-cell/schematics/nvidia-pascal-lts.yaml` to `factory.talos.dev` and boot `gpu-worker` with the resulting ISO/USB; boot `control-plane` with standard Talos `v1.14.7`.
2. **Prove Kubernetes `D100` GPU scheduling (`deploy/lab/gpu-proof.sh`):** Schedule a real non-privileged, no-`hostPath` Pod requesting `nvidia.com/gpu: 1` (passing all `ValidatingAdmissionPolicy` rules), execute a real CUDA kernel inside the Pod, confirm `/v1/cluster/status` reports live GPUs, and confirm a bad `hostPath`/`privileged` GPU Pod is denied.
3. **Provision with the 3-command Talos installer (`deploy/install/homelab-install.sh` + `deploy/tofu/environments/homelab/`):**
   - **Step 1:** `cp deploy/install/homelab.env.example deploy/install/homelab.env` (set `CONTROL_PLANE_IP`, `GPU_WORKER_IP`, `MOQUI_S3_BUCKET`, initial `github` repo list).
   - **Step 2:** `./deploy/install/homelab-install.sh preflight` (100% read-only audit of `tofu`, `talosctl`, `kubectl`, `helm`, and targets).
   - **Step 3:** Per-node apply via OpenTofu + `talosctl`:
     - `--host control-plane`: renders `controlplane.yaml` (`moqui.org/pool=system`, `NoSwap`, kubelet reservations), runs `talosctl apply-config` + `bootstrap` + `kubeconfig`, installs Cilium, CloudNativePG, Helm `deploy/helm/moqui`, `deploy/admission/{base,nodes,runner-pods}.yaml`, and `deploy/quota/agent-code-quotas.yaml`.
     - `--host gpu-worker`: renders `worker.yaml` (`moqui.org/pool=homelab`, `moqui.org/heavy=true`, `nvidia.com/gpu.present=true`, CDI enabled), runs `talosctl apply-config`, installs NVIDIA device plugin DaemonSet.
     - `--host workstation`: configures `MR Code` Desktop beside stock T3 Code.
     - `--host edge`: optional side-by-side edge config (skipped unless `--host edge` is explicitly passed).
4. **Done Proof:** `gpu-proof.sh` executes real CUDA compute inside a `D100`-admitted K8s Pod; `tofu validate` + `homelab-install.sh preflight` + dry-run + live `kind` admission suite pass.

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

## 4. Existing K8s / Talos / CNCF Primitives vs Custom MR Moqui Code (OOM & Hung-Process Analysis)

### Principle: Use Built-In Kubernetes, Talos, and CNCF Primitives First
Do not rebuild cluster infrastructure in MR Moqui when Talos, kube-apiserver, kubelet, or a CNCF operator already solves it natively:

| Requirement | Solved by Existing K8s / Talos / CNCF Primitive | Minimal Custom Code in MR Moqui |
|---|---|---|
| **Immutable OS, zero host builds, zero host `/tmp` leak, Pascal 580-LTS GPU + CDI** | **Talos Linux + Image Factory** (`siderolabs/nonfree-kmod-nvidia-lts`, `siderolabs/nvidia-container-toolkit-lts`, `siderolabs/talos` OpenTofu) + **NVIDIA k8s-device-plugin** | None (declarative OpenTofu in `deploy/tofu/`). |
| **Node RAM reserve, `NoSwap`, PID limit, early eviction** | **Talos `kubelet.extraConfig`** (`NoSwap`, `systemReserved`, `kubeReserved`, `evictionHard`, `evictionSoft`, `podPidsLimit=4096`, `singleProcessOOMKill`) + **K8s `PriorityClass`** (`moqui-system-critical > moqui-session > moqui-build-batch`) + **`ResourceQuota`/`LimitRange`** | None (declarative YAML/Tofu). |
| **Ban RAM-backed `tmpfs` on build scratch volumes** | **K8s `ValidatingAdmissionPolicy` (CEL)** in `deploy/admission/runner-pods.yaml` | None (5 lines of K8s CEL). |
| **Hard wall-clock deadline + auto-cleanup for hung Jobs** | **K8s `batch/v1` `Job.spec.activeDeadlineSeconds` + `terminationGracePeriodSeconds: 15` + `ttlSecondsAfterFinished: 300`** enforced by `moqui-runner-jobs` CEL (`1 <= activeDeadlineSeconds <= 14400`) | Set `activeDeadlineSeconds` in `crates/moqui-kube/src/manifests.rs`. |
| **Fast silent-hang kill (e.g. `GroovyMain` JVM stuck on a non-daemon thread after printing `MOQUI_CLEAN_SHUTDOWN_OK`)** | K8s `activeDeadlineSeconds` only caps total runtime (e.g. 1h), not 5–10m of stdout/stderr silence while PID 1 stays alive | **`code-exec` idle watchdog** (`crates/moqui-code/src/exec/mod.rs`: `default_idle = 10m`, overridable per spawn via `idle_seconds`) kills the entire process group (`kill_process_group(pgid)` — killing both the hung JVM and its waiting shell) and emits `EndReason::Idle`. |
| **Heavy build serialization & node pressure** | **K8s `node-lifecycle-controller`** (automatic `memory-pressure`/`disk-pressure`/`not-ready` taints) + **Kueue** (CNCF job queueing) or `moqui.org/heavy: 1` extended resource enforced by `moqui-runner-pods` CEL | Keep `moqui-capacity` minimal (advertise `moqui.org/heavy: 1` + GPU/UID reporting); adopt **Kueue** rather than building a custom Rust queue scheduler if multi-node queueing grows. |
| **PostgreSQL 18 HA & continuous S3 WAL backups** | **CloudNativePG (`CNPG`)** + **Talos automated `etcd` snapshots** + **Amazon S3** | Declarative `cnpg-postgres.yaml` + domain-specific **`AgentRestoreGate`** (`crates/moqui-code/src/backup.rs`: verify signed deletion ledger & hold spend/effects closed after restore). |
| **Per-repo `GitHub <-> Smithy` brokering & Vault leases** | No generic K8s controller knows MR Moqui's 4-stage forge policy | **`moqui-egress`**, **`moqui-git` (Smithy)**, and **`moqui/mr-code` `@moqui/bridge`**. |

### How Hung Processes (Like `GroovyMain` Stuck Without `System.exit(0)`) Are Prevented
1. **Inside session Pods (`moqui-runners`):** Every tool command runs through `code-exec` in its own process group (`process_group(0)`). When stdout and stderr go silent for `idle_seconds` (default **10 minutes**; shorter per command when set), `code-exec` kills the entire process group (`pgid` — both the hung JVM and its parent shell) and returns `EndReason::Idle` immediately.
2. **Inside verifier / heavy Jobs (`moqui-verify`):** Kubernetes `ValidatingAdmissionPolicy` (`moqui-runner-jobs`) rejects any Job without `activeDeadlineSeconds` (`1..=14400`). When the deadline hits, kubelet sends `SIGTERM` (clean JVM exit), waits `terminationGracePeriodSeconds: 15`, then sends `SIGKILL`, releasing `moqui.org/heavy: 1` and GPU slots automatically.
3. **Node memory & eviction safety:** Because nodes run immutable Talos (`NoSwap`, `systemReserved: 2Gi`, `kubeReserved: 1Gi`, `evictionSoft: 2Gi / 30s`, `evictionHard: 1Gi`) and builds run inside Guaranteed-QoS Pods with `moqui-build-batch` priority and disk-backed scratch volumes only, a runaway build can never wedge a node or OOM-kill system services.

---

## 5. Backups & Disaster Recovery (Amazon S3, D96)

- **Class A system of record (`crates/moqui-code/src/backup.rs`):** PostgreSQL 18 (`moqui` + `moqui_content` blobs and Smithy Git storage), Vault keys, deletion/audit ledger, OpenTofu state, and cluster etcd snapshots.
- **Helm production backup manifests:**
  - `deploy/helm/moqui/templates/cnpg-postgres.yaml` (`postgres.cnpg.enabled=true`): CloudNativePG PostgreSQL 18 `Cluster` (`moqui-system-critical`) + `ScheduledBackup` (`0 0 3 * * *`) with zstd WAL archiving and 30-day retention to Amazon S3 (`s3://<bucket>/cnpg/<env>`).
  - `deploy/helm/moqui/templates/backup-cronjob.yaml` (`backups.cronJob.enabled=true`): lightweight Kubernetes `CronJob` (`moqui-s3-backup`, `moqui-build-batch`) uploading `pg_dump -Fc` + SHA-256 manifests to Amazon S3 when running without CloudNativePG.
- **Restore gate:** `AgentRestoreGate` (`crates/moqui-code/src/backup.rs`) verifies the Ed25519 deletion hash chain, replays post-restore deletions, marks open spend holds `unknown`, and holds outbound effects closed until fresh activation.

## 6. Cutover Order: MR Code → Smithy (No GitHub) → Talos

Stock T3 Code has no Smithy provider. It can push and pull raw Git to Smithy, but its Pulls tab, change request tools, and CI tools do not work there. So the order is MR Code first, then Smithy, then Talos.

| Phase | Done by the agent | Done by the user |
|---|---|---|
| 1. MR Code | Desktop AppImage on `workstation` (own `T3CODE_HOME=~/.mr-code`, own Electron profile, port `3874`); release Android APK (`org.moqui.mrcode`) | Open MR Code; install the APK |
| 2. Smithy | `packages/source-control-smithy` in `moqui/mr-code` (Smithy REST under `/rest/s1/moqui/git`); [`deploy/scripts/smithy-cutover.sh`](../../deploy/scripts/smithy-cutover.sh) copies all branches and tags, verifies refs, and rewires local clones | Give the repository list, the Smithy host, and a git-scoped Smithy token |
| 3. Talos | ISOs, OpenTofu + `talosctl` bootstrap, CNPG restore from S3, GPU proof | Boot `control-plane` and `gpu-worker` from USB and give their IPs |

### Phase 2 steps

1. Make an empty Smithy repository for each GitHub repository.
2. Run `smithy-cutover.sh copy <manifest>`. Each line is `<github-owner/repo> <smithy-path>`.
3. Run `smithy-cutover.sh rewire <clone> <smithy-path>` for each local clone. `origin` points to Smithy. The `github` remote stays for fetch only; its push URL is disabled.
4. Set `MR_CODE_SMITHY_HOSTS` and `MR_CODE_SMITHY_TOKEN` (or `~/.config/mr-code/smithy.json`) for the MR Code server.
5. Rollback for one clone: `smithy-cutover.sh rollback <clone>`.

Tokens go to git through `GIT_CONFIG_*` environment variables, never through argv, so they do not show in the process list.
