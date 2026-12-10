# 17. T3 Code Conversion & Homelab Rollout Plan

Part of [Agent Code](README.md). This document is the concrete, step-by-step conversion plan from daily-driving **T3 Code** (`pingdotgg/t3code`) + **GitHub** to daily-driving **MR Moqui Agent Code** + **Smithy** across your actual topology:

- **`zenbook`** — daily workstation (runs the Desktop app `moqui-desktop`, initially side-by-side with T3 Code).
- **Android phone** — runs the Mobile app (`moqui-mobile` APK).
- **`spongebob`** — homelab control plane (MR Moqui, PostgreSQL 18, `moqui-egress`, `moqui-capacity`, Smithy).
- **`reddesktop`** — dedicated headless GPU/heavy compute node (Fedora 44, 16 CPUs, 31 GiB RAM, GTX 1080 + GTX 1060 6GB).
- **`gary`** — public edge / ingress host (running live Chisel today; untouched until its own explicit reversible chunk).

**Core rule:** Zero big-bang cutovers. Every axis — **Git forge (GitHub ↔ Smithy)**, **hosts (`spongebob`, `reddesktop`, `gary`)**, **UI/clients (Web, Desktop, Mobile)**, and **T3 Code thread history** — converts in small, independently proven, one-command-reversible chunks. You never stop using T3 Code until Agent Code passes a side-by-side parity scorecard on your own real workflows.

---

## 0. Direct Plan to the 4 Success Criteria

Every step below maps directly to one of your four success criteria, in execution order:

```text
  [SC-1: Chunked GitHub <-> Smithy] ──┐
  [SC-2a: reddesktop GPU CUDA Proof] ─┼─► [SC-2b: 3-Command Homelab Installer]
                                      │
  [Shared T3 Workbench UI Parity] ────┼─► [SC-3: Desktop App (zenbook)]
                                      └─► [SC-4: Mobile App (Android APK)]
                                                   │
                                                   ▼
                                    [Side-by-Side 12/12 T3 Parity Proof]
```

### SC-1 — Chunked Migration Between Smithy and GitHub (Per-Repo, Reversible)
1. Add `AgentCodeRepoForge` entity (`repoKey`, `stage`: `github | dual_github_primary | dual_smithy_primary | smithy`, `mirrorUrl`, `updatedDate`) in `runtime/components/base/agent-code/entity/AgentCodeEntities.xml`.
2. Re-enable typed `gh.*` routes (`gh.pr.{view,list,checks,create,comment}`, `gh.issue.{view,list,comment}`) in `crates/moqui-code/src/egress/{mod,routes,server}.rs`, gated per-repo by `AgentCodeRepoForge.stage` (a `smithy`-stage repo still hard-refuses `gh.*` with 403; a `github` or `dual_*` repo allows it via Vault-leased GitHub App token).
3. Wire dual-host PR/MR linking & watching in `crates/moqui-code/src/pr.rs` and `migrate#RepoForge` in `KernelServices.xml` + `services.rs`.
4. Add `deploy/scripts/migrate-repo.sh` (`status`, `promote <owner/repo>`, `rollback <owner/repo>`, `batch <manifest>`) with preflight checks (mirror lag == 0, CI green on target forge).
5. **Done Proof:** Live test in `kind-moqui-lab` where Repo A (`github`) runs `gh.pr.view` (200) while Repo B (`smithy`) refuses `gh.pr.view` (403) and runs `smithy.mr.view` (200); `migrate-repo.sh` promotes Repo A `github → dual_github_primary → dual_smithy_primary → smithy` and rolls it back to `github` cleanly.

### SC-2 — GPU Proof on Your Actual Setup + Minimal-Steps Install Script (`reddesktop`, `spongebob`, `gary`)
1. **Fix & verify both GPUs on `reddesktop`:** Inspect kernel `dmesg` / NVRM logs for GPU 1 (`0b:00.0` GTX 1060 6GB), clear the error (or confirm hardware/PCIe status), and confirm `nvidia-smi -L` reports healthy Pascal GPUs on driver `580.196.07`.
2. **Enable CDI & prove container CUDA:** Install `nvidia-container-toolkit` on `reddesktop`, generate `/etc/cdi/nvidia.yaml`, and run a real CUDA compute container via `podman --device nvidia.com/gpu=all`.
3. **Prove K8s `D100` GPU scheduling:** Write `deploy/lab/gpu-proof.sh` to schedule a real non-privileged, no-`hostPath` Pod requesting `nvidia.com/gpu: 1` (passing all 70 `ValidatingAdmissionPolicy` checks), execute CUDA compute inside the Pod, and verify `/v1/cluster/status` reports live allocatable GPUs.
4. **Update Talos optional path for Pascal:** Pin `nonfree-kmod-nvidia-lts` + `nvidia-container-toolkit-lts` (never `nvidia-open`) in `deploy/tofu/modules/talos-cell/`.
5. **Build the 3-command chunked installer (`deploy/install/homelab-install.sh` + `homelab.env.example`):**
   - Command 1: Copy/edit `homelab.env` (host names, Tailscale/LAN IPs, S3 bucket, initial `github` repo list).
   - Command 2: `./deploy/install/homelab-install.sh preflight` (read-only audit of OS, RAM, disk, GPUs, ports, and Chisel on `gary`).
   - Command 3: Per-host idempotent install with rollback (`--uninstall`):
     - `--host spongebob` (k3s server + Helm `moqui` + PostgreSQL 18 + `moqui-egress` + `moqui-capacity` + Smithy + admission policies)
     - `--host reddesktop` (k3s worker + CDI + NVIDIA device plugin + `moqui.org/heavy=true` + runs `gpu-proof.sh`)
     - `--host gary` (Chisel-safe side-by-side edge ingress on non-conflicting ports; skipped unless explicitly passed)
     - `--host zenbook` (installs `moqui-desktop` beside T3 Code)
6. **Done Proof:** `gpu-proof.sh` executes real CUDA compute inside a `D100`-admitted K8s Pod on `reddesktop`; `homelab-install.sh preflight` passes cleanly; `homelab-install.sh` dry-run + live `kind` verification pass; `gary` Chisel untouched.

### SC-3 — Desktop App (`moqui-desktop`) Acting Like T3 Code (for `zenbook`)
1. **Close the shared Workbench UI gap (`runtime/components/base/agent-code/screen/AgentCode/`):**
   - Split and build T3-parity components on top of existing `/agentws` + `agent-code-sync` reducer + `Terminal.qvue`:
     - **Sidebar:** Pinned / Active / Working / Snoozed / Settled sections, unread dots, waiting-for-approval badges, search/filter, multi-environment selector.
     - **Composer:** `/` slash commands, `$` skills, `@` file mentions, paste/drop attachments, model/effort/runtime-mode pickers, queue vs. steer follow-up bar.
     - **Timeline & Drawers:** Streaming markdown/code blocks, collapsible reasoning, live tool-output cards, inline approval/question/secret prompts, turn diff viewer + files-viewed, embedded `Terminal.qvue` drawer, browser/device preview & `html_render` drawer, Forge (GitHub/Smithy) PR/MR + migration panel.
     - **Power-user ergonomics:** `Cmd/Ctrl+K` command palette, T3 keybindings, subagent/delegated thread inspector, searchable Settings pages.
2. **Build desktop native host bridge (`crates/moqui-desktop/src/code/`):**
   - `environments.rs` (simultaneous `/agentws` to local node + `spongebob` + `reddesktop`), `editors.rs` (open `path:line` in VS Code/Cursor/Zed + SSH remote), `pickers.rs` (native folder/file dialogs), `ssh.rs` (`~/.ssh/config` host discovery), `window.rs` + tray (**Agent Code**, **Waiting for you (N)** badge, click-to-open-thread native notifications, `moqui://code/...` deep links).
3. **Import T3 Code snapshot non-destructively:** Add `deploy/scripts/import-t3-snapshot.sh` wrapping `crates/moqui-code/src/t3import/` so your real T3 threads load into Agent Code without touching T3 Code's DB.
4. **Done Proof:** `./moq desktop build` succeeds with 0 warnings; `scripts/check-reducer.js` 0 faults; headless E2E + live launch of `moqui-desktop` connected to the control plane passes all Desktop rows of the §2.1 12-item T3 Parity Scorecard side-by-side with T3 Code.

### SC-4 — Mobile App (`moqui-mobile`) Acting Like T3 Code (Android APK)
1. **Multi-route client supervisor (`crates/moqui-client/src/code/{routes,supervisor}.rs`):**
   - Ordered routes per environment (`LAN → Tailscale/VPN → gary` edge) with TLS key pinning, 500 ms foreground/network-change probe, jittered backoff, and offline outbox (`agent-message`, `agent-command`).
2. **Mobile native bridge & responsive phone UX (`crates/moqui-mobile/src/code.rs` + `Workbench`):**
   - Compact (<600 px) / Medium / Expanded breakpoints with Quasar bottom sheets for approvals, diffs, terminal (with existing phone key bar), git/MRs, and cluster GPUs.
   - QR pairing scan (`moqui pair`) to add `spongebob`/`reddesktop` in one tap; Android push notifications with tap-to-thread & inline approval action; predictive back handling.
3. **Done Proof:** `scripts/check-android.sh` passes for both `aarch64-linux-android` and `x86_64-linux-android`; `./moq android build` produces an installable signed/debug APK; live Android emulator walk (`device_open` + `device_screenshot`) proves QR/account pairing, live `/agentws` thread stream, approving a waiting tool call, offline message flush, and Kernel/GPU view.

---

## 1. Honest Readiness Audit (What Exists Today vs. Real Gaps)

Skepticism about replacing a tool you use all day is justified. Here is the unvarnished state of the codebase on branch `agent-code/ip-0` today:

### 1.1 What Is Already Built & Verified

| Subsystem | Location | Verified State Today |
|---|---|---|
| Core orchestration, command pipeline, receipts, queue/steer/interrupt, settle/snooze/pin | `crates/moqui-code/src/command/`, `thread.rs`, `run/` | **Built & tested** (`341/341` `moqui-code` lib tests passing) |
| Real harness drivers (Claude CLI stream-JSON, Codex app-server, ACP/Antigravity/Grok) + replay parity | `crates/moqui-code/src/driver/{claude,codex,acp,replay}.rs`, `parity_tests.rs` | **Built & tested** (T3 transcript replay scenarios verified end-to-end) |
| T3 Code state & transcript importer (idempotent, read-only copy) | `crates/moqui-code/src/t3import/{mod,state,transcript,commit}.rs` | **Built & tested** (`AgentImportReceipt` prevents duplicates; never modifies T3's own files) |
| Real-time `/agentws` socket + cursor resume + identical Rust/JS reducer + offline outbox | `crates/moqui-code/src/ws.rs`, `crates/moqui-client/src/code/{reducer,sync,outbox}.rs` | **Built & tested** (`scripts/check-reducer.js` 10 run + 1 view vectors, 0 faults) |
| Worktrees, checkpoints, turn rollback, reflink workspaces | `crates/moqui-code/src/{worktree,workroot,checkpoint,reflink}.rs` | **Built & tested** |
| Subagents/delegation, schedules/webhooks, `request_secret`, preview/devices backend, peer links | `crates/moqui-code/src/{delegate,automation,person,link,preview,device,device_host}.rs` | **Built & tested** (backend engines & entities in place) |
| Kubernetes runtime, `D100` GPU admission policies, `moqui-egress`, `moqui-capacity`, PostgreSQL 18 | `crates/moqui-kube/`, `crates/moqui-code/src/egress/server.rs`, `deploy/helm/moqui/`, `deploy/lab/` | **Verified live in `kind-moqui-lab`** (70/70 admission checks, 24/24 PoC pods, live PG 18 & drain/restore drills) |
| Smithy commit signing (`SSHSIG`), push-mirror ACL gate, 3-step `A–C` publish, K8s CI driver | `crates/moqui-git/src/{signing,mirror_gate,publish,ci/driver/kube}.rs` | **Built & tested** (`14/14` targeted + live `kind` dry-run) |
| Existing Tauri 3 Desktop app (CEF) & Android Mobile app | `crates/moqui-desktop/`, `crates/moqui-mobile/`, `crates/moqui-client-tauri/` | **Already exist in repo**, `/agentws` already in `PATHS`; `cargo-tauri`, Android SDK, `adb`, and Android Rust targets are already installed on `reddesktop` |

### 1.2 The Five Real Gaps (Why You Should NOT Switch Today)

| # | Gap | Honest Current State |
|---|---|---|
| **G1** | **Web/Desktop/Mobile UI Parity** | `runtime/components/base/agent-code/screen/AgentCode/Workbench.qvue` is only a **502-line PoC**. It lacks T3 Code's daily-driver UX: sidebar sections (Pinned/Active/Working/Snoozed/Settled + unread + search), rich composer (`/` slash commands, `$` skills, `@` files, attachments, model/effort/mode pickers, queue/steer bar), inline diff viewer & files-viewed, terminal drawer, browser/device preview drawer, `Cmd/Ctrl+K` palette, keybindings, and Settings pages. |
| **G2** | **Desktop & Mobile Agent Code Native Glue** | `crates/moqui-desktop/src/code/` and `crates/moqui-mobile/src/code.rs` do not exist yet. Multi-environment simultaneous `/agentws`, tray "Waiting for you (N)" badge, open-in-editor, native pickers, SSH discovery, mobile multi-route (`LAN → Tailscale → gary`) supervisor, QR pairing, and push reply are still unbuilt. |
| **G3** | **Chunked GitHub ↔ Smithy Coexistence** | `crates/moqui-code/src/egress/` currently hard-blocks all `gh.*` calls globally (`NO_ROUTE`). You cannot yet keep 90% of repos on GitHub while moving 10% to Smithy (or roll a repo back from Smithy to GitHub). |
| **G4** | **Real GPU Proof on `reddesktop`** | `reddesktop` has two **Pascal (`sm_61`)** GPUs on proprietary driver `580.196.07`: GPU 0 (`0a:00.0`, GTX 1080) is healthy; GPU 1 (`0b:00.0`, GTX 1060 6GB) currently errors in `nvidia-smi` (`Unknown Error`). `nvidia-container-toolkit` / CDI is not installed yet, and no real `nvidia.com/gpu` Pod has run CUDA compute on `reddesktop` yet. |
| **G5** | **Minimal-Steps Homelab Installer** | `deploy/tofu/` assumes bare-metal Talos images everywhere. There is no idempotent, per-host chunked installer for `spongebob`, `reddesktop`, and `gary` (preserving `gary`'s live Chisel and `reddesktop`'s Pascal 580 driver), nor a one-step desktop installer for `zenbook`. |

---

## 2. Why This Conversion Will Act Like T3 Code (Architectural Proof)

Why can a port onto MR Moqui match T3 Code's feel and behavior instead of becoming a degraded clone?

1. **Same underlying coding harnesses — zero model/agent regression.**
   MR Moqui does not replace Claude Code, Codex, or ACP/Antigravity agents. `crates/moqui-code/src/driver/` spawns the exact same provider CLIs/app-servers with the exact same protocols and streams every delta, tool call, approval, reasoning block, and usage counter into `/agentws` with sub-50 ms push latency.
2. **Same client state semantics, mechanically enforced.**
   The thread list and turn timeline are driven by one pure reducer (`crates/moqui-client/src/code/reducer.rs`) verified identically against the browser/desktop/mobile JS reducer via golden test vectors (`scripts/check-reducer.js`). Command dispatch (`send`, `queue`, `steer`, `interrupt`, `rollback`, `approve`, `answer`) uses the exact T3 server-owned queue semantics (`command/run.rs`).
3. **One real Chromium/WebView UI across all three screens (no 3-way drift).**
   - Desktop (`moqui-desktop`) uses **Tauri 3 + CEF (Chromium)** — the same Chromium rendering engine Electron uses in T3 Desktop, with lower memory overhead and native Rust host IPC.
   - Mobile (`moqui-mobile`) uses **Tauri 3 + Android WebView** for the responsive Quasar UI, plus native Kotlin/Rust where WebViews fall short (Keystore device keys, multi-route supervisor, offline outbox WorkManager flush, FCM/push notifications with inline reply, QR scanner, predictive back).
   - Web (`/qapps/code`) serves the exact same Vue/Quasar screens directly from MR Moqui.
4. **Hard architectural upgrades you gain over stock T3 Code:**
   - **Durable PostgreSQL 18 state** instead of per-laptop SQLite (crash-safe, replayable, multi-device synced).
   - **True compute & GPU scheduling (`D100`)** so heavy builds and CUDA jobs land on `reddesktop`'s GPUs without privileged containers or `hostPath`.
   - **Zero-trust brokered credentials (`moqui-egress`)** so agent sandboxes never hold GitHub/Smithy/S3/LLM secrets directly.
   - **No third-party SaaS dependency** (replaces Clerk + Cloudflare relay with your own `spongebob` + `gary` + Tailscale/LAN routes).

### 2.1 T3 Code → Agent Code Feature Parity Scorecard (Mandatory Gate)

You do **not** retire T3 Code until all 12 rows pass side-by-side on your real machines:

| # | Daily-Driver Workflow in T3 Code | Agent Code Equivalent | Verification Gate |
|---|---|---|---|
| 1 | Open desktop app on `zenbook`; see all projects & threads grouped (Pinned / Active / Working / Snoozed / Settled) | `moqui-desktop` connected to `spongebob` + local node over `/agentws` | Side-by-side launch; <200 ms thread switch; unread/waiting counts match |
| 2 | Start Claude / Codex / ACP thread in a new git worktree with model, effort & runtime mode pickers | `thread.create` + `worktree.rs` + `driver/{claude,codex,acp}.rs` | Live streaming deltas, reasoning collapse, tool rows match T3 transcript |
| 3 | Type follow-up while agent is running: **Queue** or **Steer**, or **Interrupt** & **Rollback** a turn | `message.dispatch` (`queue`/`steer`), `run.interrupt`, `checkpoint.rollback` | Server-owned queue order + git working tree rollback verified |
| 4 | Use `/` slash commands, `$` skills, `@` file mentions, image/file attachments, `Cmd/Ctrl+K` palette & keybindings | Rich composer + `AgentCodeCommands` + `person/keybindings.rs` | Every core T3 shortcut (`Cmd/Ctrl+K`, `Cmd/Ctrl+N`, `Esc`, `Cmd/Ctrl+J` terminal) works |
| 5 | Approve/deny shell tool calls, answer `ask_question`, provide `request_secret` | `runtime-request.respond` + `person/secret.rs` + desktop tray badge + mobile push | Approve on phone while thread runs on `spongebob`/`reddesktop`; resumes in <1 s |
| 6 | Inspect turn diff, mark files viewed, commit/push/create PR or MR | Diff drawer + `moqui-git` + `pr.rs` + `moqui-egress` | Works on a **GitHub** repo AND on a **Smithy** repo in the same workspace |
| 7 | Open integrated terminal drawer in the thread's worktree; open file at `path:line` in local editor | `Terminal-Fancy2` thread PTY + `moqui-desktop/src/code/editors.rs` | Interactive shell in worktree + editor opens exact line on `zenbook` |
| 8 | Delegate subagents / parallel tasks and inspect child threads | `delegate/*` + linked thread drawer | Parent spawns child on same or linked node; result streams back |
| 9 | Preview web app / HTML render / Android emulator | `preview.rs` + `device.rs` + desktop CEF preview / mobile screencast | Live preview tab + element pick + `html_render` artifact |
| 10 | Switch between `zenbook`, `spongebob`, `reddesktop`, `gary` in one sidebar | Multi-env `/agentws` + `link/ssh.rs` + `routes.rs` | Simultaneous connection; auto-failover LAN → Tailscale → `gary` |
| 11 | Run GPU compute workload from a thread / CI job on `reddesktop` | `nvidia.com/gpu` Pod under `D100` ValidatingAdmissionPolicy | Real CUDA compute passes on `reddesktop` GTX 1080 (and GTX 1060 once cleared) |
| 12 | Use Android app off-LAN (cellular/Wi-Fi), queue message offline, tap push notification to approve | `moqui-mobile` APK + `code/supervisor.rs` + `outbox.rs` | Emulator + real Android phone walk passes |

---

## 3. Four-Axis Chunked Migration Strategy (Reversible At Every Step)

### Axis A — Git Forge: Chunked `GitHub ↔ Smithy` Migration (Per-Repo, Bidirectional)

Instead of a global `D5` flag that breaks GitHub repos, every repository has an explicit forge policy row (`AgentCodeRepoForge` entity + `moqui-egress` policy map):

```text
  [github]  <==>  [dual_github_primary]  <==>  [dual_smithy_primary]  <==>  [smithy]
```

| Stage | Primary Writable Forge | Secondary Mirror | `gh.*` Broker Routes | `smithy.*` Broker Routes | Rollback Action |
|---|---|---|---|---|---|
| `github` | GitHub | None | **Allowed** (Vault-leased GitHub App token) | Refused (403) | — |
| `dual_github_primary` | GitHub | Smithy (pull mirror + shadow CI) | **Allowed** | Read-only (`smithy.mr.view`, CI status) | Set stage → `github` |
| `dual_smithy_primary` | Smithy | GitHub (push mirror via `mirror_gate.rs` ACL) | Read-only + mirror sync | **Allowed** (3-step `A–C` publish + `SSHSIG`) | Set stage → `dual_github_primary` |
| `smithy` | Smithy | None (or archived GitHub) | **Refused (403)** | **Allowed** | Set stage → `dual_smithy_primary` |

**How you switch in chunks:**
1. Start with **all existing repos in `github` stage** — zero disruption to your current GitHub workflows, PRs, or CI.
2. Pick **one low-risk pilot repo** (Chunk 1) and run `deploy/scripts/migrate-repo.sh promote owner/repo`:
   - `github` → `dual_github_primary`: creates Smithy mirror, verifies git refs & shadow CI green while GitHub stays primary.
   - `dual_github_primary` → `dual_smithy_primary`: verifies mirror lag = 0, flips Agent Code primary MR target to Smithy, keeps GitHub push-mirrored (guarded by `crates/moqui-git/src/mirror_gate.rs`) so anyone/anything reading GitHub still sees every commit.
   - `dual_smithy_primary` → `smithy`: turns off GitHub mirror and blocks `gh.*` for that repo.
3. Repeat **repo by repo** (or in batches via a chunk manifest file) on your own schedule. If any repo hits an issue, `deploy/scripts/migrate-repo.sh rollback owner/repo` reverses one stage cleanly without data loss.

### Axis B — Infrastructure & GPU Rollout (`kind` → `reddesktop` → `spongebob` → `gary`)

1. **Hardware reality on `reddesktop`:**
   - Pascal GPUs (`GTX 1080` + `GTX 1060 6GB`, compute capability `sm_61`) require the **proprietary NVIDIA 580-LTS driver**. `nvidia-open` drops Pascal and will fail to bind.
   - Because `reddesktop` is headless compute (not your workstation — `zenbook` is your workstation), we support **two clean options**:
     - **Recommended (fastest, zero wipe):** **k3s** on existing Linux (`spongebob` = k3s server, `reddesktop` = k3s agent using its existing Fedora 44 + 580 driver + `nvidia-container-toolkit` CDI, `gary` = optional edge node running alongside live Chisel until you flip DNS/ports).
     - **Optional bare-metal Talos path:** Keep [deploy/tofu/modules/talos-cell](file:///home/user/wt/mr-moqui-ip0/deploy/tofu/modules/talos-cell/main.tf) updated with the exact Pascal-compatible `nonfree-kmod-nvidia-lts` + `nvidia-container-toolkit-lts` Image Factory schematic if you later decide to flash `spongebob` or `reddesktop` to Talos.
2. **Minimal-steps installer (`deploy/install/homelab-install.sh`):**
   - **Step 1:** Copy `deploy/install/homelab.env.example` → `homelab.env` (host SSH names `spongebob`/`reddesktop`/`gary`/`zenbook`, Tailscale/LAN IPs, S3 bucket, initial `github` repo list).
   - **Step 2:** `./deploy/install/homelab-install.sh preflight` (read-only audit of all hosts: OS, RAM, disk, GPUs, ports, Chisel status on `gary`).
   - **Step 3:** Per-host chunked install:
     - `./deploy/install/homelab-install.sh install --host spongebob`
     - `./deploy/install/homelab-install.sh install --host reddesktop` (sets up CDI + NVIDIA device plugin + runs live CUDA Pod proof)
     - `./deploy/install/homelab-install.sh install --host gary` (Chisel-safe side-by-side edge; only when ready)
     - `./deploy/install/homelab-install.sh install --host zenbook` (installs the built `moqui-desktop` package without touching T3 Code)

### Axis C — T3 Code UI & Client Parity Conversion

Convert the 502-line PoC `Workbench.qvue` + native desktop/mobile shells into full T3 Code parity in strict vertical slices (each slice ships simultaneously across Web + Desktop + Mobile):

- **Slice 1 (Daily-Driver Workbench):** Full T3 sidebar (Pinned / Active / Working / Snoozed / Settled, unread dot, waiting badge, search/filter, multi-environment selector), rich composer (`/` commands, `$` skills, `@` file mentions, drag/paste attachments, model/effort/runtime-mode pickers, queue/steer follow-up bar), full timeline rendering (streaming markdown, code blocks with copy, collapsible reasoning, tool cards with live output, inline approval/question/secret prompts, plan cards).
- **Slice 2 (Code, Diff, Terminal & Forge):** Side-by-side / unified turn diff viewer with files-viewed tracking, integrated thread terminal drawer, git status/branch/commit sheet, PR/MR panel supporting **both** GitHub PRs and Smithy MRs plus per-repo forge migration badge/controls.
- **Slice 3 (Power-User T3 Ergonomics):** `Cmd/Ctrl+K` command palette, full T3 keybinding map + custom keybinding editor, subagent/delegated thread inspector, browser/device preview drawer & `html_render` viewer, Settings pages with search.
- **Slice 4 (Desktop Native Parity — `crates/moqui-desktop/src/code/`):** Multi-environment simultaneous `/agentws`, tray menu (**Agent Code**, **Waiting for you (N)**, **Pause automations**), dock/tray unread badge, native notifications with click-to-thread, `moqui://code/...` deep links, native folder/file pickers, open-in-editor (`code`/`cursor`/`zed` at `path:line` + SSH remote), SSH host discovery, packaged installer for `zenbook`.
- **Slice 5 (Mobile Native Parity — `crates/moqui-mobile/src/code.rs` + `crates/moqui-client/src/code/`):** Multi-route connection supervisor (`LAN → Tailscale → gary` with TLS key pinning and 500 ms foreground probe), responsive Compact/Medium/Expanded phone layout with bottom sheets, QR code pairing scan, background push notifications with inline approval/reply actions, offline outbox flush, verified Android APK.

### Axis D — Safe User Data Cutover (Side-by-Side Shadow → Primary)

1. **Snapshot import (non-destructive):** Copy your T3 Code state directory from `zenbook` to a staging path and import via `crates/moqui-code/src/t3import/` (`AgentImportReceipt` guarantees idempotency; T3 Code's live SQLite DB is never modified).
2. **Shadow week (zero risk):** Keep T3 Code installed on `zenbook`. Run `moqui-desktop` beside it on 1–2 real projects (still in `github` stage!). Verify all 12 rows of the §2.1 Parity Scorecard.
3. **Chunked cutover:** Move projects one by one to Agent Code, then promote repos one by one along `github → dual_github_primary → dual_smithy_primary → smithy`.

---

## 4. Detailed Step-by-Step Execution Schedule (Chunks C0–C8)

| Chunk | Goal | Exact Files / Deliverables | Hard Exit Proof (No Hand-Waving) |
|---|---|---|---|
| **C0** | **Commit this plan** | `plans/agent-code/17-T3-Conversion-And-Homelab-Rollout.md`, `plans/agent-code/README.md` | Committed & pushed to PR #287 |
| **C1** | **Chunked GitHub ↔ Smithy per-repo routing** | `crates/moqui-code/src/egress/{mod,routes,server,vault_issuer}.rs`, `pr.rs`, `services.rs`, `KernelServices.xml`, `AgentCodeEntities.xml`, `deploy/scripts/migrate-repo.sh` | Live `kind-moqui-lab` test: Repo A (`github`) runs `gh.pr.view` 200; Repo B (`smithy`) refuses `gh.pr.view` 403 and runs `smithy.mr.view` 200; `migrate-repo.sh` promotes Repo A through all 4 stages and rolls it back cleanly |
| **C2** | **Real GPU Proof on `reddesktop`** | Diagnose & clear `0b:00.0` GTX 1060 error; install `nvidia-container-toolkit` + `/etc/cdi/nvidia.yaml`; `deploy/lab/gpu-proof.sh`; update `deploy/tofu/modules/talos-cell/` for Pascal `nonfree-kmod-nvidia-lts` | `nvidia-smi -L` shows healthy GPUs; `podman --device nvidia.com/gpu=all` passes CUDA compute; real `nvidia.com/gpu: 1` K8s Pod passes `D100` admission (no `privileged`/`hostPath`), executes CUDA compute, and appears in `/v1/cluster/status` |
| **C3** | **Minimal-steps Homelab Installer (`spongebob`, `reddesktop`, `gary`, `zenbook`)** | `deploy/install/homelab-install.sh`, `deploy/install/homelab.env.example`, `deploy/install/README.md` | Read-only `preflight` succeeds; dry-run & `kind` validation pass; idempotent per-host install + `--uninstall` verified; `gary` Chisel untouched |
| **C4** | **Workbench Daily-Driver UI (Slices 1–3)** | `runtime/components/base/agent-code/screen/AgentCode/` (split modular components: `Sidebar`, `Timeline`, `Composer`, `DiffDrawer`, `TerminalDrawer`, `PreviewDrawer`, `ForgePanel`, `Palette`, `Settings`), `AgentCode.js`, updated `d80-manifest.tsv` | `scripts/check-reducer.js` 0 faults; `moqui lint --screens` clean; headless browser E2E exercises all core T3 flows (create/stream/queue/steer/interrupt/rollback/approve/diff/terminal/forge) against live server |
| **C5** | **Desktop App Parity & Build (`crates/moqui-desktop`)** | `crates/moqui-desktop/src/code/{mod,environments,editors,pickers,window,ssh,platform}.rs`, tray badge + deep links (`moqui://code/...`) | `./moq desktop build` succeeds with 0 clippy warnings; launches on Linux/desktop target connected to live server, passing multi-env `/agentws`, approval badge, open-in-editor, and Kernel/GPU panel checks |
| **C6** | **Mobile App Parity & APK Build (`crates/moqui-mobile`)** | `crates/moqui-client/src/code/{routes,supervisor}.rs`, `crates/moqui-mobile/src/code.rs`, responsive phone sheets in `Workbench`, QR pairing & push approval handler | `scripts/check-android.sh` passes (`aarch64` + `x86_64`); `./moq android build` produces installable APK; Android emulator smoke run (`device_open` + `device_screenshot`) verifies pairing, live thread stream, approval tap, and offline outbox |
| **C7** | **T3 Import & Side-by-Side Shadow Proof** | `deploy/scripts/import-t3-snapshot.sh` wrapping `t3import`, parity scorecard verification script | Real T3 Code state copy imports cleanly with 0 duplicates on re-run; all 12 rows of §2.1 Parity Scorecard verified green |
| **C8** | **Live Homelab Rollout (Your Explicit Trigger)** | Run `homelab-install.sh install --host spongebob`, then `--host reddesktop`, then `--host zenbook`, then (only when ready) `--host gary` + pilot repo chunk 1 promotion | Full stack running on your real hardware, `zenbook` Desktop + Android APK connected to `spongebob` + `reddesktop` GPUs, first repo promoted & rollback-verified |

---

## 5. Risk Register & Instant Rollback

| Risk | Likelihood | Concrete Mitigation | Instant Rollback |
|---|---|---|---|
| **UI feels sluggish vs. T3 Code** (WebView / QVue rendering large diffs or rapid token streams) | Medium | Virtualize long timelines & diffs; batch `/agentws` text deltas per animation frame (`requestAnimationFrame`); measure frame time in C4 E2E before signing off | Keep using T3 Code on `zenbook`; zero data lock-in |
| **GTX 1060 (`0b:00.0`) hardware/PCIe fault on `reddesktop`** | Medium | Inspect `dmesg` for NVRM Xid/PCIe errors in C2 before touching K8s; isolate whether GPU 1 needs PCIe power/slot reset or `nvidia-persistenced` | Schedule GPU workloads on healthy GPU 0 (`GTX 1080`) immediately; add GPU 1 once cleared |
| **Pascal (`sm_61`) driver incompatibility with Talos `nvidia-open`** | High (if Talos open kmod used) | Default installer to **k3s on existing Linux** (uses `reddesktop`'s working 580 proprietary driver); pin `nonfree-kmod-nvidia-lts` in Talos modules | Stay on Fedora + k3s worker on `reddesktop` |
| **Disrupting live Chisel on `gary`** | High (if unmanaged) | `homelab-install.sh` skips `gary` unless `--host gary` is explicitly passed; uses non-conflicting ports / side-by-side Envoy listener; `preflight` detects Chisel ports and refuses overlap | `--uninstall --host gary` (Chisel never stopped or overwritten) |
| **Disk pressure on `reddesktop` (`/` ~20 GiB free)** | High | Keep builds sequential (no parallel Cargo builds), prune unused container layers between builds, move heavy artifact caches off `/` if needed | `podman system prune` / `cargo clean -p` |
| **Repo migration breaks CI or external collaborators** | Medium | Never skip `dual_github_primary` / `dual_smithy_primary`; enforce `mirror_gate.rs` ACL & mirror-lag == 0 preflight | `deploy/scripts/migrate-repo.sh rollback owner/repo` |
