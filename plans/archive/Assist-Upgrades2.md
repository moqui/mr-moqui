# Assist upgrades 2: screen tools, then worktrees, containers and concurrent workers

Status 2026-12-18: built and archived; each batch's state is in [Progress](#progress), and what it leaves is in [Remaining-Work](../Remaining-Work.md#agents-assist-a2a-mcp-and-the-gateway), [Future-Plans](../Future-Plans.md#assist-after-the-upgrades) and [Testing-Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway). [Assist-Upgrades](Assist-Upgrades.md) is complete and archived; this
changes that plan's auto-approve (D), modes (C) and tool lines (A), and builds the tools its D13 left for later. The
user's decisions are in [Decisions](#decisions). Read against the code at a47828013 and PR #287 at 42d53db6a.

Two goals:

- **Assist, for everyone**: a screen brings its own tools. On a whiteboard the agent draws, in a sheet it writes
  formulas, in a calendar it finds a free hour (J, built first).
- **Dev Assist**: the main agent hands work to several workers at once, each in files of its own, running what it likes in a
  container, and the user is asked when something leaves the worktree or the container (A to H).

| Part | What | Size | Needs |
| --- | --- | --- | --- |
| [J](#j-screen-tools) | Tools a screen defines for agents: whiteboards, then sheets, calendars, dashboards and chat | large | - |
| [A](#a-a-container-run-for-agents) | A container run for agents: the tree, the image, the limits | medium | - |
| [B](#b-specs-of-a-worktree) | `run_specs` tests the session's worktree, browser specs too | medium | A |
| [C](#c-commands-in-a-container) | A tool that runs any command in a container | medium | A |
| [D](#d-approval-in-a-worktree-and-a-container) | Fewer approvals in a worktree and a container; landing asks | large | B, C |
| [E](#e-rust-builds) | Rust builds in a container, with caches | medium | C |
| [F](#f-concurrent-workers) | Workers at the same time: the engine | large | - |
| [G](#g-read-only-workers) | Explore and review workers | small | F; B and C for their runs |
| [H](#h-writing-workers) | Workers that write, each in a worktree of its own | large | D, G |
| [I](#i-room-for-other-models-on-the-gpu) | A large local model makes room for others: unloaded, or partly moved to the CPU | medium | - |

J comes first in the [build order](#build-order) and needs none of the others. Small items of the first plan go with
these parts: [Left from the first plan](#left-from-the-first-plan).

## What there is

| Piece | State | Use here |
| --- | --- | --- |
| Run in the job's image (`dev-aide/src/local_run.rs`, `start_local` in `moqui-git/src/ci/driver/docker.rs`) | Built, for `ci.xml` jobs only. Hardened container on a copy of the working tree, log, time limit, cap per user, cleanup | **The base of A** |
| The container client (`moqui-lib/src/docker/`) | Docker and Podman; volumes, networks, logs. No exec | As it is |
| `start#InstanceRun` and the rest (`InstanceServices.xml`) | The CI runner's. No mounts, no log: the job clones and reports over REST | Later, for remote hosts ([Later](#later)) |
| `*#AppInstance`, `*#InstanceContainer` (`moqui-instance`) | Servers that stay, with a provision, vault items and deploys | Not used: the wrong life cycle |
| Worktrees of a session (`dev-aide/src/worktree.rs`) | Built. Bound to one conversation; its file and git tools work there. Not loaded, so nothing in it is run | Extended in B, G and H |
| Workers (`moqui-llm/src/tools/worker.rs`, `run/workers.rs`) | Built (AS30). One at a time: the manager pauses on each call | Extended in F |
| PR #287 | Agent channels and delegated tasks as library code that nothing calls; Podman and Kubernetes adapters that no run uses; `delegate_task` designed, not built | Names and rules only ([F](#f-concurrent-workers)) |

**Today's gap.** `run_specs` runs `moqui test <component>`, and `test-client` for browser specs, on the server's own
tree. In a session with a worktree it tests the main tree's files and not the session's, so the agent cannot test what
it wrote there.

What J builds on is in [its own table](#what-a-screen-tool-is-built-on).

## The trial

Run by hand on 2026-12-15 (Ubuntu 26.04, Docker 29.7), to see whether A can work. The container had no network, a
read-only root, no capabilities, `no-new-privileges`, the user's uid, 4 GB, 4 CPUs and 1024 processes. It held a copy of
the tree (83 MB, with the JavaScript libraries), and the host's `moqui` mounted read only.

| Run | Result |
| --- | --- |
| `moqui test example --spec Example` | 7 of 7 passed, 3.6 s from start to removal, with its embedded Postgres |
| Two at once, one with a changed spec file | The changed one failed, the other passed: the trees are separate |
| `moqui test mr-mantle --spec RestApiTests` (7 specs) | 84 of 85 passed in 15 to 17 s of test time; 85 of 85 in 14 s on the host |

What it showed:

- **The image must match the host.** The local `moqui-build` images do not start their own `moqui`: it was built here
  against glibc 2.43 and Debian 13 has 2.41. `podman/build.sh` now checks this and has `--in-build-image`, but these
  images are from before. Mounting the host's binary works in an image of the host's own release.
- **The image needs little**: `tzdata` and `libgssapi-krb5-2` were missing from `ubuntu:26.04`. A few other Postgres
  libraries were added with them, untested one by one.
- **Git does not list all that is needed**: the JavaScript libraries (`webroot/libs`) and the vault's browser module are
  untracked, and without them the boot logs errors.
- **One mr-mantle feature fails only in the container, cause not found**: `WorkPlanToCashBasicFlow > create TEST
  Project`, a `fromDate` five hours off (the host's offset from UTC). Setting `TZ`, `/etc/localtime` and `/etc/timezone`
  did not cure it. Find it first in A.
- `OrderProcureToPayBasicFlow > sell Depreciated Asset Gain` fails in UTC on the host as well: a spec that depends on the
  time zone, to fix in mr-mantle.

## A. A container run for agents

**The agent's loop stays in the server.** Model calls, approvals and file edits are the server's, as now. Only commands
run in a container, so it holds no model key and no login, and needs no network.

### A1. The shared part

Take the engine search, the copy, the limits, the following thread and the cleanup out of `local_run.rs` into a module
of their own (`dev-aide/src/container_run.rs`), used by Run locally and by the agent's tools. `LocalRun` gets a list of
mounts in place of its one tree; it is moqui-git's (`ci/driver/docker.rs`), so that crate changes too. The `ci.xml` job, its
digest check and the one script stay in `local_run.rs`.

### A2. The tree

Each run gets a whole checkout at `/workspace`, put together on the host and copied in:

1. the framework's files that git lists (tracked, and untracked but not ignored);
2. each loaded component's, listed in its own repository (the add-ons are ignored by the framework's git);
3. the generated files the boot needs, from a fixed list: `webroot/libs` and the vault's module;
4. **the session's worktrees in place of their main roots**.

- Only listed files are copied, so `runtime/.env`, the database, certificates and `.git` are never in it. The copy uses
  `copy_tree`'s rules (no link out of the tree, a size cap). Never mount a live tree: the ignored files are in it.
- Parts 1 to 3 are the same for most runs. Keep one copy of them, remade when a file's time, size or the listing
  changes, mounted read only. The run copies it into its own tmpfs and then its worktree's files over it. In the trial
  this took under a second.
- Components: those loaded, less the ones a run does not need (`component.xml`'s `depends-on` says). All of the add-ons
  are about 136 MB.

CI's built-in component job does the same from the image's tree (`moqui-git/src/ci/builtin-component.sh`).

### A3. The image

- A small image, `moqui-agent` (`podman/Containerfile.agent`), **on the host's own release**: the libraries embedded
  Postgres loads, `tzdata`, `git`, `bash`, `ripgrep`, `jq`, Node. `podman/build.sh --agent-image` reads
  `/etc/os-release` for its base. The conf names it (`dev-aide@agent-image`).
- The server's executable is mounted read only, from a copy made when the server starts: a build may replace the file on
  disk while the server runs, and the run must have the server's own.
- Browser specs need Chromium and its seccomp profile (`podman/chromium-seccomp.json`): a layer of the image, `--chromium`.
  The trial ran server specs only. Without that layer browser specs run as B says for a machine with no engine.
- `dev-aide@agent-container` turns the tool on or off; empty, it is on, but off on a shared dev server (E6).
- Before the first run the server starts `moqui version` in the image. When that fails, the tool is off and says what to
  build. The Dev AIDE's Settings shows the same check.
- A macOS or Windows server has no Linux binary to mount. There the image is `moqui-build`, with a `moqui` of its own,
  used only when its version is the server's; else the tool is off.

### A4. Limits

The container is kept in as a pool's job is (`Hardening`). On top:

- Network **none**, always, in this version.
- Memory, CPUs, processes, time and disk from new `dev-aide` attributes (`agent-run-*`), apart from Run locally's, whose
  4 GB and two runs are for one person's clicks. Proposed: 4 GB, 4 CPUs, 10 minutes, 4 runs at once on the server.
- A run past the count waits in line, and its tool line says so. It is not refused as `run_specs` is now.
- Prefer rootless Podman when both engines answer. With Docker's root daemon, the container's user is a real uid of the
  host, so the line between them is thinner.
- Labels name the user, conversation and run. Stop and the end of the agent's run remove by label, and so does a sweep job,
  which is new: today a container left behind goes at its user's next run.
- A container shares the host's kernel. It is a good wall against mistakes and injected text, not against a kernel
  exploit, and the guide says so.

## B. Specs of a worktree

- `run_specs` runs in a container (A), on the session's tree: its worktrees where it has them. The answer, the live line
  and Stop stay as they are. The one-run lock goes; A4's line takes its place.
- The answer names the tree it ran (`worktree of mr-mantle, 3 files changed`), so a result is never read as another
  tree's.
- **With no engine**: the same tree is put together in a scratch folder on the host and `moqui test` runs there, one at a
  time as today. So a worktree can be tested on every machine, and the gap closes without a container.
- **There a run of a worktree is not free.** Edits in a worktree are judged by nobody (E5), and `run_specs` is a read,
  so code that no one looked at would run on the host as the server's user. On the host a run on a worktree with changes
  asks in Manual and goes to the classifier in Auto-approve, with the changed files named. The main tree's specs run as
  now.
- The output of a run is wrapped as untrusted text for the model. Today it is not.
- A change of Rust code is not in the mounted binary. When the session's tree changed `crates/` or a component's `src/`,
  the answer says the specs ran on the old binary, until E builds one.
- `check` already reads the worktree. `try_service` in the sim does too, for the files of a proposal. Running a screen
  live in a worktree needs a server of its own ([Later](#later)).

## C. Commands in a container

A lazy tool, **`container`**, which the `dev` agent pins:

| Argument | Meaning |
| --- | --- |
| `command` | A shell command line, run with `bash -c` in `/workspace` |
| `root` | Where to start: a root's folder in the tree |
| `keep` | Paths whose changes come back (globs). None: only the output does |
| `timeoutSeconds` | Up to the limit |

- **Each call starts fresh** on the session's tree. Nothing of one call is left for the next but the caches of E. No
  exec, no container that stays: less to clean up, and a call can be repeated after a crash.
- The answer is the exit code, the time and the output's end within the result cap, the whole log on request.
- **Changed files**: the listing before and after is compared. A change under `keep` comes back as a change set of
  `propose_edit`, with its checks. Others are named and dropped. For formatters, golden files and generated code.
- **What never comes back**, whatever `keep` says: a link, a part of `.git`, a path outside the session's roots, a
  change of a file's mode. The answer names each. The output goes to the model as untrusted text.
- There is no `.git` in the tree. Git stays with `vcs`, where the author, the checks and the audit are.
- The prompt says: commands go to `container`; `terminal` is for the user's own sessions and for what must run on the
  host. Tool lines show the command, as `terminal`'s do.

## D. Approval in a worktree and a container

The reason an edit is judged today is that a saved file is live a moment later. In a worktree nothing is live, and in a
container nothing is reached. So the question moves to where work leaves them.

| Act | Manual | Auto-approve | Plan |
| --- | --- | --- | --- |
| `run_specs` in a container, `container` with no `keep` | runs | runs | runs |
| `run_specs` on the host, of a worktree with changes (B) | asks | the classifier | refused |
| An edit, or a file that comes back, in the session's worktree | asks | **runs, no classifier** | refused |
| A commit on the worktree's own branch | asks | **runs, no classifier** | refused |
| An edit in the main tree | asks | the classifier | refused, but plan files |
| **Landing** a worktree's work in the main tree | asks | **asks** | refused |
| `terminal`, a push, `hosting`, `try_service` for real | as in Assist-Upgrades D | as there | as there |

- This changes that plan's decision D2 (every edit is judged) for worktrees only. Its always-ask list stays whole for
  the main tree.
- **"In a container" is a fact the server checks**, never the model's word: the run was made by A with its limits. With
  no engine `container` is off, and B's run of a worktree on the host is a row of its own.
- **How the approval knows**: moqui-llm cannot see dev-aide's worktrees. `ApprovalRequest` gets a field that the tool
  fills with the fact, as `plan_allows` and `asks` are, and the rules above read it there.
- **Landing** (`vcs` action `land`): the branch is merged, with a merge commit and no push (E7), into the main tree, or
  into the manager's worktree (H). The card shows the whole diff by file, the specs that ran on that exact tree with
  their results, and first the files the always-ask list names.
- **Why landing always asks**: what a worktree holds runs on the host once landed: `build.rs`, `.cargo/config.toml`,
  `moq` and `scripts/`, `ci.xml`, services and screens. A hostile text that steered a worker would put its act there, so
  these files are marked on the card. An edit of one in a worktree is free; it is the landing that counts.
- **A main tree with uncommitted changes** in a file the landing touches refuses it and names the files: the specs did
  not run on that mix. Changes in other files are named on the card. The main tree is live, so a landed entity file
  changes the database at once, and the card says so.
- A landing that conflicts changes nothing: the main tree's head is merged into the worktree first, the conflict is
  solved there, the specs run again, then it lands.
- Auto-approve offers to make the worktree when a session has none, since most of its benefit is there. One session may
  have a worktree of several roots (mr-moqui and mr-mantle); they land together or not at all, as far as git allows: each
  merge is checked before the first is made.
- [Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md) and
  [Attack-Surface-Dev](../../docs/security/Attack-Surface-Dev.md) get rows for the container run, the copy and the landing.

## E. Rust builds

- `container` runs `cargo check`, `cargo test -p` and `cargo lint` with the toolchain, from `moqui-build` on the host's
  release (`moqui-agent` with a Rust layer, `--agent-image --rust`).
- **Crates with no network**: cargo's `registry` and `git` folders are mounted read only from the host's, with
  `--offline`, and nothing else of `~/.cargo`, whose `credentials.toml` is a login. Cargo takes a lock beside them, so
  try first whether a read-only mount works. A new dependency is fetched on the host, by the user or by an approved
  `terminal` line.
- **`target`** is a named volume for each build slot, not for each worker, so it stays warm and the disk is bounded. A
  slot belongs to one user and root: a hostile build could leave a changed artifact for the next one. `check_made`
  refuses a container with any volume (SEC-GIT-93), so this is a named exception for agent builds, with a size watched
  by the sweep. Two slots at first. `./moq tidy-cargo` clears them too. Parallel worktree builds have filled this
  machine's disk before.
- Builds have their own limits (memory 16 GB, 60 minutes) and their own line: two builds at once at most.
- After a build `run_specs` uses the worktree's `moqui` in place of the server's, and B's warning goes.

Measure first: a cold `cargo check` of the workspace in the container, and a warm one after a change in `moqui-core`.

## F. Concurrent workers

### F1. The tools

`delegate_task`, `task_status` and `task_cancel` are Agent Code's names ([08
§2.1](../agent-code/08-MCP-Tools.md#21-orchestration-and-delegation)); `task_wait` and `task_send` are ours, where it has
`code_background_wait` and `code_thread_send`. Agree one set with acetousk before building. They replace `agent__<id>`
for an agent with `allowedWorkers`.

| Tool | Does |
| --- | --- |
| `delegate_task` | Starts a worker: `agent`, `title`, `task` (all it needs; it sees nothing else), `mode` `async` (default) or `wait`. Answers with a `taskId` at once |
| `task_status` | The state, last line and spend of the manager's tasks |
| `task_wait` | Pauses until one task, or all, ended |
| `task_send` | One more message to a worker: queued while it works, a new turn once it ended |
| `task_cancel` | Stops a worker |

`delegate_task` does not pause, so several in one reply all start. Plan refuses a write, so it is classed by its worker:
a read for a worker whose policy only reads, which Plan may use, else a write.

### F2. The engine

- **The record**: `AgentDelegatedTask` is in agent-code's [design file](../agent-code/AgentCodeEntities.design.xml), where
  the data model review put what no code uses yet (M11). That file says its entities go to the `agent-code` component; this
  needs it in the framework's `AgentEntities.xml`, with the same name and the columns this uses. Agree that with acetousk
  first, then take it out of the design. The first end wins, kept in a new column, `terminalCause`.
- **The manager is told, it does not poll.** A worker's end is an input of the manager's run. A working manager reads it
  at its next step; one in `task_wait` goes on. The long waits of the first plan (`PauseKind::Wait` and `Page`,
  `run/waits.rs`) already pause with no thread held and end on a message: build `task_wait` on them.
- **A manager that answers while tasks are open** does not end: the answer is shown and the run waits as in `task_wait`
  for all. So today's rule holds (a manager's end cancels its workers), and no task outlives its run. Waiting holds no
  thread of the pool.
- **The user's message wakes a waiting manager.** Today a message to a manager that waits on a worker is held until the
  worker ends (`submit_input`, `decided_elsewhere`). With long tasks that would look dead.
- **Budget**: a worker gets a share of what is left, not all of it as now, or four workers could spend four times. The
  share is set aside when it starts, and what is unused comes back when it ends. The run's totals are already added to
  under a lock, so a charge to a working manager is safe.
- **Limits**: `user-open-runs` (4) counts the runs at work, a worker's too, so a manager that works beside three workers
  fills it and the user's next chat is refused (a manager in `task_wait` does not count). Workers get a limit of their
  own: `limits@run-workers`, 3 for a run. `max-concurrent-runs` (8) stays the node's; a worker past it waits in line.
- One level: a worker starts none, as now. A worker's mode is never wider than its manager's, as now.
- **Auto-approve's stops** (3 denials in a row, 10 in all) count for each conversation today, so three workers would
  have three counts. They count for the manager and its workers together.
- **A worker's answer is text** today. Its pictures (a failed spec's, a screenshot) go to the manager too, by name.
- After a crash each worker's run is taken over as any run is. `delegate_task` is keyed by its tool call, so a repeat
  finds the task and starts no second one.
- **A local model** serves workers together: the engine steps up to `contexts` conversations of Qwen4 in one call, and
  parks the others in RAM ([Qwen4-Local](../Qwen4-Local.md), S4). Measured there with short prompts: about 105 tokens a
  second in all one after another, 178 for 4 callers together, so each is slower and the whole is faster. A manager and
  three workers fit 4 contexts; a manager in `task_wait` makes no calls, so its context can be parked. What is not known
  is workers with long contexts, where fewer fit on the GPUs and the rest wait for a place or are parked. That is the
  test in [Commits and checks](#commits-and-checks).

### F3. What the user sees

- One card in the thread for the manager's tasks: each worker's title, role, state, last tool line, time and spend, with
  Stop, and Open, which shows its thread read only.
- A worker's approval or question shows on that card under the worker's title. Several may wait at once; each is decided
  alone, and the others work on.
- The terminal client has the same as lines.

### F4. A model for each agent

Each worker agent may run on a model of its own (E9). An agent's model is its feature's binding today, and the dev agent
shares `assist` with the plain one. So **each worker agent gets a feature of its own name**, bound where the others are
(System › LLM › Models, or the conf), with its own fallback, reasoning level and `local-only`:

```xml
<bind feature="assist" model="claude-sonnet" reasoning="medium"/>
<bind feature="dev-explore" model="qwen4" reasoning="low"/>
<bind feature="dev-implement" model="qwen4" reasoning="high"/>
<bind feature="dev-review" model="claude-opus" reasoning="medium"/>
```

- **Unbound, a worker uses its manager's model**, a tier the user picked included. Today a feature with no binding and no
  tier is an error. The worker agents' rows leave `reasoningLevel` empty, since an agent's own level wins over the
  binding's.
- The agent's `tier` is not the option: `Registry::resolve` reads it only when the feature has no binding. Assist's
  guide says an agent's own `tier` gives its model; correct it, or the code, with this part. An agent's tier also keeps
  the user from picking one.
- The Models page lists the worker agents' features before they are bound, with "the manager's model" for an empty one.
  The agent's page shows the model it would run on now. Dev AIDE's Settings links to both.
- **Local only goes down**: a worker of a manager whose agent or feature is `local-only` is held to local endpoints too,
  whatever its own binding says. Otherwise a task's text would leave the machine through the worker. The classifier already
  follows this; the worker's own model does not.
- **A fallback is shown, not silent**: the worker's card names the model that answers, and says when it is the fallback.
- **Budget**: each model's calls cost what its row says, nothing for a local one. The token cap counts all of them alike, so
  a local worker that reads a lot can spend the manager's tokens while it costs nothing. The card and the run's usage
  give tokens and cost by model.
- **The classifier** of auto-approve, unbound, judges a worker's act with the manager's model and not the worker's, as
  built: a small local model does not judge itself.
- A model whose window is under the agent's `minContextWindow` is flagged as now. `qwen4` has 131072 in the dev conf,
  which is what Dev Assist asks for.

### F5. What a local worker may send to a remote manager

A worker that keeps to local models may work for a manager that does not: it reads what is private, and the manager only
coordinates. Keeping to local goes down to workers since F4. Up it did not: the worker's answer went to the manager's
model as it was (E20).

- **The answer waits for its user.** It is shown whole on the worker's card, where its user reads it whether or not it goes on.
  They choose: **Send it**; **Edit and send**; or **Say only that it is done**, after which the manager knows the state
  and no more. This asks in every mode, also in Auto-approve with no judge, and no policy, lesson or earlier
  answer decides it. While it waits, the manager is told that the result is with the user. The user is reminded after a day, and
  after 7 days is settled as **Say only that it is done** (E21).
- **All that comes back is held, not the answer alone**: its questions, its errors, its pictures and its files. What the manager
  is told without asking is fixed words: started, works, asks its user, ended, failed. The title and the task are the
  manager's own.
- **Such a worker does not write**: no record, no file, no worktree, no message. What it wrote somewhere else could be read
  there by the remote model. Its tools are the reads of its policy.
- **Its thread and its tool results** are never in an answer of `task_status`, nor in what the manager reads of a conversation.
- **The manager is told how to work so**: to ask for a small answer in a fixed form, a number, a yes or a list of three, which a
  person can judge at a glance, and that a result can go to the user without passing by it.
- When it applies: the worker keeps to local endpoints by its own agent, feature or conversation (a private one too, once
  [Self-Audit](../Self-Audit.md#private-conversations) has them), and its manager's model is at one that is
  not local at the time of sending. Both local, or neither, go as before.

## G. Read-only workers

Seed data of `dev-aide`, with a prompt each:

| Agent | For | Tools |
| --- | --- | --- |
| `dev-explore` | Find and explain: where a thing is, how it works, what uses it | `artifact`, `source`, `check`, `vcs` reads |
| `dev-review` | Read a change with fresh eyes and report faults, the worst first | Those, with `run_specs` and `container` with no `keep` |

- **They read the manager's tree**: a worker's conversation has no worktree, so today it would read the main one. The
  redirects follow the manager's conversation, for the same user.
- Read only by their tool policies, not by the prompt: no `propose_edit`, no `terminal`, no `vcs` writes.
- Their `modes` name those of `dev`: a worker works in Auto-approve only where its own agent offers it.
- Each may run on a model of its own (F4). The answer has a form: what was found, with `file:line`, and what was not
  looked at.
- The reviewer is given the request and the diff, never the manager's opinion of it.
- The `dev` prompt says when to delegate: separate questions, a wide search, a review of finished work. Not for one file
  it could read itself. Plan mode uses `dev-explore` too.

## H. Writing workers

`dev-implement`: one piece of work, in a worktree of its own. Its tools: `artifact`, `source`, `check`, `propose_edit`,
`try_service` in the sim, `run_specs`, `container` and `vcs` up to a commit. Not `terminal`, `hosting` or a push, which
leave the worktree, and not `page`, `screen` or `browser`, since there is one tab of the user's and several workers. Its
`modes` name `auto`, or each write asks.

1. `delegate_task` makes a worktree for the worker from the **manager's** branch, after the manager's own changes are
   committed there. The branch is `agent/<conversation>-<task>`.
2. The worker edits, runs specs and commits there (D). Its answer names the commits, the specs it ran and their results.
3. The manager reads the diff and lands it in its **own worktree**. This asks nobody in Auto-approve: it is still a
   worktree. A manager with no worktree gets one at the first writing task.
4. Tasks land one after another. One that conflicts goes back to its worker with the manager's new head to merge, or the
   manager solves it.
5. When all are in, the manager runs the specs of the whole and may ask `dev-review`. Then the user is asked **once**, at
   the landing in the main tree.

- The manager gives each worker its own files or component. `delegate_task` takes `paths`, and two open tasks with the
  same path are refused. That is a check against a bad split, not a lock; the worktrees keep the work apart.
- A worker's worktree is removed when its work has landed or was dropped, with its branch when that has landed. One with
  changes that did not land is kept and named in the answer, as a session's is now. It must be ended by its task: the
  sweep ends a worktree when its conversation is archived, and a worker's never is.
- A skill, `dev-delegate`, has the practice: small tasks, what to put in a task, a fresh reviewer for each batch, the
  latest head merged before landing.

## I. Room for other models on the GPU

The user, 2026-12-16 (E10): an idle Qwen4, or another large model, makes room when another model is needed. As an option
it moves partly to the CPU instead, where it is slower and still works.

Today a model that places itself (`places_itself`) is charged nothing on a GPU. So admission does not see what it
holds: Qwen3-8B beside an idle Qwen4 is refused, where any other idle model is unloaded for room. What is there to build
on: `Qwen4::make_room` (`ops/qwen4/model.rs`) moves layers' experts from a GPU to RAM until so much is free, for an image.
A layer moved stays in RAM until the model is loaded again.

1. **It says what it holds.** A model that places itself gives its bytes on each GPU, and what it could free there by
   moving experts. Admission, the Built-in page and the fit use these.
2. **An idle one is unloaded for room**, as others are, the longest idle first. Parked conversations go with the model
   unless they are kept past its unload; decide by what that costs.
3. **Or it steps aside**: it frees what the new model needs and no more, between two steps, so a running one can too. For
   the small models (speech, embedding, reranking) this comes first, and an unload only when it is not enough. RAM for the
   moved experts is checked before.
4. **It moves back** when the others are unloaded and the room has been free for a while, so that two models in turn do
   not move it each time.
5. **A setting for each model**: `unload`, `step-aside` or `stay`. The Built-in page shows which layers were moved, for
   which model, and what it costs now.

**Measure first**, on two GPUs and on one: the time to move a layer each way, tokens a second for each layer moved (two
layers on one GPU took it from 70 to 58), and the time from an unload to the next answer (over a minute in a test, with the
engine's start in it; the load alone about 15 s). Then the case it is for: a call with ASR and TTS on the GPU while Qwen4
answers as Assist. If stepping aside does not keep speech live and Qwen4 usable, say so here and leave the unload alone.

### Measured

2026-12-16, `crates/moqui-ml/tests/qwen4_room.rs` on the reference box: the 3 bit file (GSQ-RCO IQ3_S) at 131,072 tokens,
fp8 caches, no drafts, a release build. Other lanes were at work, so the machine's load was 2 to 6 unless said; Qwen4's
speeds alone are the best of three runs, and the speech figures the worst of four.

**What its contexts leave** (GiB free on the 5070 Ti / the 5060 Ti once each context has run). Speech to text and text to
speech at 0.6B, the embedder and the reranker all load beside it on the second GPU, and none on the first.

| Contexts | With the vision tower | Without it | The second GPU with the four small models too |
| --- | --- | --- | --- |
| 1 | 0.8 / 12.5 | 1.0 / 13.1 | 6.6, 7.1 without the tower |
| 2 | 0.9 / 10.6 | 0.8 / 11.6 | 4.7, 5.6 |
| 3 | 0.9 / 8.7 | 0.9 / 9.7 | 2.9, 3.7 |
| 4 | 1.1 / 7.1 | 1.0 / 8.0 | 1.3, 2.2 |

**A layer moved** takes 2 to 3 ms to RAM (its pages are the file's) and 0.09 to 0.15 s back, once the body's header is kept
and not read again for each (0.26 and 0.37 s before). On one GPU, from the plan's 8 layers in RAM: 84 tokens a second, 70.9 at 12, 62.2 at 16,
56.0 at 20, 47.9 at 28, about 0.45 ms a token for each layer; a 2,048-token prompt goes from 2,450 tokens a second to
1,007. On two GPUs 8 layers from the first take 126 to 77 and 5 from the second 126 to 87 (load 4 to 8).

**An unload** costs 6 to 8 s to the next answer, on one GPU or two, with the files in the page cache; from the engine's start
34 to 38 s, most of it the SHA-256 of 38 GB. A conversation then runs its prompt again: 5,800 tokens 1.8 s on two GPUs
(2.9 on one), 24,000 7.8 s (11.7), 75,500 26.5 s, against 0.1 to 0.3 s to park it and 0.3 to 1 GiB of RAM each. So parked
conversations go with the model: keeping them would hold up to `parked_mb` of RAM for a model that is not loaded, to save
about 2 s of 9 for a usual Assist conversation.

**A call beside Qwen4**: the 0.6B speech models, each sentence and each 9 s turn over and over. "Late" is the longest a 100 ms
push of a turn was held up, "waited" how long a player that starts at the first sound would have stood still in all, in a
sentence of about 6 s. The machine's load was 6 to 14.

| | Qwen4 alone | Speech alone | Speech while it writes a reply | Speech while it runs 4,600-token prompts |
| --- | --- | --- | --- | --- |
| Two GPUs, no device named: speech goes to the second and nothing moves | 125 tok/s | RTF 0.25, first sound 26 ms, late 93 ms | RTF 0.40, 56 ms, late 134 ms, waited 48 ms | RTF 0.29, 90 ms, late 139 ms, waited 20 ms |
| Two GPUs, speech set to the first: 20 layers aside | 51 tok/s | 0.22, 27 ms, 69 ms | 0.41, 51 ms, 489 ms, waited 57 ms | 0.36, 32 ms, 562 ms, waited 0.45 s |
| One GPU: 18 layers aside, 26 in RAM | 44 tok/s (78 before) | 0.22, 30 ms, 76 ms | 0.39, 43 ms, 125 ms, waited 48 ms | 0.68, 0.62 s, 824 ms, waited 0.59 s |

- **Moving layers alone did not keep speech live.** Beside prompts the RTF was 4.6 to 4.9 on one GPU, with 25 s of waiting, and 1.3 to
  1.4 on two: the GPU runs all models' work in turn, and each of speech's small steps waited behind a prompt's. So while a
  speech call runs on its GPU a prompt is left out of the steps, for a second at most before each piece and in all for about
  as long as it runs. Another caller's reply goes on: beside a 20,000-token prompt and speech at once its longest wait
  between two tokens was 0.4 to 0.5 s, as beside the prompt alone, and the prompt took 38 s instead of 17.
- **Nor with no more room than the load asks.** A long prompt ran out of GPU memory beside speech, because the loaded models' working
  memory was free when the room was counted. What steps aside now leaves that, and what its own steps need. The speech
  models take 0.2 to 0.4 GiB of it, not the 1 and 1.5 their catalog entries said for a CPU too, so a GPU counts 0.5 and 0.75.
- With both, speech stays live and Qwen4 is usable, so 3 to 5 are built. After the speech models' unload the layers
  were back in 70 to 91 s, and the same prompt gave the same reply at the first speed.
- **A long prompt ran out of memory by itself**: some 30,000 to 120,000 tokens, with the model alone on the GPUs and 0.9 GiB free,
  3 times of 5. The sparse attention's scores came in tensors of 64 MiB that grew with each piece, and CUDA's pool, which takes
  memory 32 MiB at a time, took new parts for each though only 0.2 GiB was in use. In tensors of 8 MiB a prompt of 120,000
  tokens takes 0.2 GiB.
- **After a cycle the pool holds 0.4 GiB more** with every layer back, in parts other tensors still hold a piece of; trimming it
  gives none of that back. So layers return as soon as they fit with what a step needs, with no margin more.
- **On two GPUs the better answer is the second one**, so a model set to no device goes to a GPU that has room before
  anything moves.
- **Opened within a moment of each other**, the speech models and Qwen4 all load and work: it waits for their loads, and
  they for its own.
- **Two callers at once** (two contexts, two GPUs, 300-token replies): 83 tokens a second each, 33 with the speech
  models on the first GPU and 18 layers aside, 84 once they are unloaded and the layers back. On one GPU 40, 23 and 41.

Not measured: the 1.7B speech models, the 4 bit file, and the voice agent in a real call.

## J. Screen tools

A screen defines tools for agents in its own XML, with their script and a few words of skill. The agent gets them when
the user is on the screen, or when it goes there itself. They work on the data on the server, as the user, and never by
clicks in the page (D13 of [Assist-Upgrades](Assist-Upgrades.md)).

They are for the screens whose content is a component of their own (`.qvue`, a `tui` template), where the agent's other
tools see little:

| Screen | What Assist has there today |
| --- | --- |
| A whiteboard | Nothing that reads or draws it |
| A sheet (CalcGrid) | A view of 100 by 30 characters, values without their formulas |
| A calendar | Its terminal twin: an agenda of 14 days, nothing to change in it |
| A saved dashboard | The charts' data, read by `page`; no way to add or move a panel |
| A chat | Send, join and mark read, of the 85 transitions of the browser's screen |

`page` does not act on such parts, by design. Most lists and forms need none of this: `screen` works them well.

### What a screen tool is built on

| Piece | State | Use |
| --- | --- | --- |
| The lazy catalog and `run_tool` (`moqui-llm/src/tools/lazy.rs`, `catalog.rs`) | The tools the model is given are frozen with the prompt, for the cache. Those of the catalog are not in it, and `with_remotes` adds entries for a run | Screen tools are entries of the catalog, so the frozen list never changes |
| `transition` (`moqui-core/src/screen/definition.rs`, `render.rs`) | Parameters, `service-call`, actions, `authz-action`, the authorization of the path; `transition-include` and `screen-extend` | The model of the new element |
| Skills with `screens:` (`moqui-llm/src/skills/`) | The page only adds to a skill's score at the first message. Later ones do not look at it | The longer text of a screen |
| `add_lessons` (`tools/screen.rs`), `run/mode_note.rs` | Text added to the answer of a `go`; a note said again after a compaction | How the agent is told |
| `m-screen-context` | The record, the title and the selected rows. A component cannot say what it shows | Extended in J2 |
| `moqui_collab::append` | Writes into a page that people have open. Markdown only: `false` for a board | The pattern for J4 |
| `moqui-calc`, the calendar, chat, data grid and dashboard services | All there, but one that places a dashboard's panels | J5 to J8 |

### J1. The definition

Children of `screen` and of `screen-extend`, beside `transition`:

```xml
<agent-skill skill="board-drawing"><![CDATA[
    Read the board before you change it. Put new work beside what is there, in a frame with a title.
]]></agent-skill>
<agent-tool name="board_draw" title="Draw on the board" authz-action="update" document="wikiPageId">
    <description>Add shapes, text, arrows and frames, or a flow that the server lays out.</description>
    <in-parameters>
        <parameter name="wikiPageId" required="true"/>
        <parameter name="items" type="List"/>
    </in-parameters>
    <actions><script><![CDATA[
        return ec.resource.script('component://basic-comms/service/org/moqui/comms/BoardTools.js').draw(context)
    ]]></script></actions>
</agent-tool>
```

- **Parameters** are a service's `in-parameters`, so the JSON schema, the cleaning and the checks are those of the
  service tools. With a `service-call` in place of `actions` they come from the service. One that the screen has too
  gets its value from the page.
- **`agent-tool-include`** takes a tool from another screen, as `transition-include` does, so the six screens on the
  calendar's contract share one set. `screen-extend` adds one, or replaces it by its name.
- **`agent-skill`** is the short text for this screen. `skill` names a skill file with the rest, loaded when it is needed.
- **Never a URL.** No request reaches a tool; only an agent's call runs it. They come from the files of loaded
  components alone: a proposed screen, or a preview of one, offers none.
- With it: the XSD, `screen/reads.rs` (no part of a render), `moqui check`, the artifact index, the `screen-xml` skill
  of Dev Assist, and [JS-Screen-Scripts](../../docs/dev/JS-Screen-Scripts.md).

### J2. How the agent learns of them

- **The user is on the screen.** The first message sent from it carries a block with the skill text and, for each tool,
  its line and its parameters, so the model needs neither `find_tools` nor `describe_tools`. Later messages from there
  carry one line with the names. The block is apart from the message's tail, whose cap is 1,200 characters.
- **The agent goes there.** The same block ends the answer of `screen` `go` and of `page` `go`, once for a screen in a
  conversation.
- **After a compaction** that took the block out it is said again, as the note of a mode is. Nothing that was sent is
  changed, so the prompt cache stays valid.
- **From elsewhere**, `find_tools` and `discover` name the tools of the screens the user may open, with the path to go to.
- **Budget**: 8 tools and 4,000 characters for a screen, which a test holds.
- **What the component shows**: `m-screen-context` gets `state`, up to 20 short named values, such as the shapes
  selected, a sheet and its range, a calendar's dates, the number of unsaved cells. It follows the page state's rules
  for secrets and `ai-opt-out`, and is one line of the tail.
- **MCP** clients have a list of tools that does not change, so `run_tool` is in it wherever `screen` is.

### J3. Running and approving

- A call is bound to the screen and the parameters it was offered for, and its answer names the document it changed. So
  a user who moves to another board does not move the drawing.
- It runs as the user through the screen's path: the always-actions, then the authorization of a transition
  (`AT_XML_SCREEN_TRANS`, `<location>/<tool>`). The agent's role, its tool policy and what the user turned off for
  agents hold with no rule of their own. `authz-action="view"` is a read, and runs in the read fence.
- **A write asks each time**, by a new target kind, `screen-tool`, with its effects in the sim where the sim can run it.
- **Once for a document** (E12). A tool with `document` changes one open, unsaved or versioned document and nothing
  else. Its first change asks "Let Assist draw on *Q3 flow* in this conversation?", with the change shown, and says who
  else sees that document. Later changes to it run without asking.
  - The grant is for that user, conversation, screen and document. It ends when the user ends it or the conversation is
    archived.
  - It asks again when guests of a call come to see the document: what the agent writes there is then read outside.
  - Plan refuses these writes as any other. Auto-approve follows the same grant and asks no classifier.
  - A save to other records, a deletion of a record, a message and an invitation are never `document` tools. `moqui
    check` refuses one whose service deletes or sends.
- **Take back**, on the tool's line, undoes that call, but for parts that someone changed since. The browser's own undo
  does not serve: Excalidraw's leaves out what came from elsewhere, and a sheet's goes by user. So an agent's edit has
  an author of its own ("Assist for Ana"), and the user's Ctrl-Z never takes back Assist's work, nor the reverse.
- **First, a gap to close.** The read fence and the sim do not see a change of a document that is only in memory.
  `append#CollabMarkdown`, and `edit#CalcDocument` on a sheet not saved yet, ask them nothing. So a tool that says it
  reads, or the preview of an approval, could change what people have open. The fence gets `Effect::Live`, checked where
  a room is changed.

### J4. Whiteboards

| Tool | Does |
| --- | --- |
| `board_read` | The frames, shapes, texts and arrows as text, with their ids, places and links: the whole board, one frame, or what is selected |
| `board_draw` | Adds shapes, notes, text, frames, and arrows between ids; or `flow`, nodes and links that the server lays out. In free room, or in a named frame. Answers the ids, and names overlaps |
| `board_change` | Moves, restyles, rewords or deletes shapes by id |
| `board_create` | A new board. Asks |

- **Into the live board.** A new `moqui_collab::edit_board`, made as `append` is: the access check,
  `board::validate_update`, and the update sent to everyone who has the board open. A board nobody has open is loaded
  from its stored state first. Not by `update#WikiPage`: the next save of an open board writes over it. Links are
  checked there too, where today only a click on one is.
- **Whole elements, made on the server** (`WikiBoardDraw.js`, beside `WikiBoard.js`). The model gives a simple form and
  never Excalidraw's JSON. Until now the server never sized a shape, since it cannot measure text. For an agent there
  may be no browser that could (E13), so `./moq build-js` makes a table of the widths of the board's fonts, and the
  server measures with that.
- **Mermaid** converts only in a browser. When the tab that follows has the board open, it converts and answers the
  shapes, and the server checks and writes them, in a frame that keeps its source as today. Else the agent uses `flow`.
- **Where**, in this order: Comms' Board; Knowledge and Notes, for a page that is a board (by include); Dev AIDE's
  boards, which are files, so the same maker of shapes gives a change set for `propose_edit`, and the rule of the
  `hemp-outline` skill, never to write a board's JSON, still holds; last, a board on a call's stage, under the access of
  the call.
- The note of a version names Assist beside the user. When layout matters, the agent looks at its work with `page`
  `screenshot`.

A process model on a board (a story, a flow map, a routing) stays a plan of its own
([Future-Plans](../Future-Plans.md#comms)). Its edits are operations on the model, which such tools could call later.

### J5. Sheets and data grids

| Screen | Tools | Asks |
| --- | --- | --- |
| CalcGrid: Dashboards, Insights, and the grid's calc mode | `sheet_read` (values and formulas of a range), `sheet_edit` (cells, rows, columns, style, charts), `sheet_save` | An edit once for the document, a save each time |
| DataGrid (Tools) | `grid_read`, `grid_count`, `grid_save` | Each save, always with its effects from the sim |

- The sheet's services are there (`get#CalcCells`, `get#CalcCellContent`, `edit#CalcDocument`, `save#CalcDocument`), and
  an edit shows at once to everyone who has the sheet open. A sheet not saved yet lives on one server; on another the
  tool says to save it first.
- `save#DataGridChanges` is there. The browser holds the user's unsaved cells, so `state` says how many there are, and a
  save of rows the user has unsaved changes in is refused.

### J6. Calendars

`calendar_read`, `calendar_free` (an hour when all are free), `event_create`, `event_move`, `event_respond`, written
once against the contract of `Commons/Calendar.qvue` and included in its six screens. Each write asks, and the card
names who gets an invitation or a notice of it. The transitions and services are there.

### J7. Dashboards

`dashboard_read` (the panels and the data each shows), `dashboard_change` (add, copy, remove, place), `dashboard_filter`
(the variables). A change asks once for the document, since each save keeps a version. The card of a shared dashboard
says who sees it.

To build: a service that adds and places panels. Today a panel is copied or removed by a transition, and moved only by
saving the whole definition (`save#Definition`).

### J8. Chat

`chat_read`, `chat_search`, `chat_unread`, and `chat_send` (a message, a reply, a reaction, a pin). Each write asks, and
its text may be edited on the card. Encrypted rooms, and rooms hidden from agents (`find#AgentHiddenRooms`), stay out of
all of them. The services are there.

### Checks for screen tools

- **Regression**: the definition, an include and an extend; a refusal each for the role, the policy, what is turned off,
  and Plan; the grant (another document, another conversation, ended, guests that arrive); the fence and the sim on a
  live board and on a sheet not saved yet; the block given once, and again after a compaction; the budget. On boards:
  two editors and a tool at once, Take back after someone else's change, a link that is refused. One client spec
  compares the server's text widths with the browser's, within 2%.
- **Testkit**: `agentTool(path, name, parameters)` in [JS-Testkit](../../docs/dev/JS-Testkit.md) and `moqui-host.d.ts`, so
  each component tests its own tools.
- **Agent evals**, run when asked, on Sonnet and Qwen4: draw a process from a text; add to a drawn board without
  covering it; fill a column by a formula; find a free hour for three people; add a panel of late orders. Each also
  without the tools, to see what they give.
- **Guides**: Assist ("Screen tools"), [Practices-App-Dev](../../docs/dev/Practices-App-Dev.md#5-screens), and
  [Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md): the grant, text on a board that steers the agent, and an
  agent that writes in a shared document what its readers may not see.

## Left from the first plan

From [Assist-Upgrades](Assist-Upgrades.md), checked against the code on 2026-12-16.

| Item | With |
| --- | --- |
| The sign-in the server makes for a screenshot counts as a person's last sign-in: `lastLogin` and the access events of mr-mantle's `party/Identity.js` read `UserLoginHistory` and not its `madeForEnumId` | Batch 3 |
| A client test run that is killed leaves its headless Chromium (seven were found after one night) | B |
| Auto-approve's two known misses: demo rows put in a seed file, and "commit when it is green" taken for later edits too | D |
| Unbound, Dev Assist's classifier is whatever model `assist` is bound to, or the tier the user picked, which may be one the evaluation has not run on; Sonnet 5.5 and Qwen4 passed | D |
| On a local server with one slot each judgment takes the conversation's cached prompt. A context of its own, or parked and resumed | F |

## Later

- **Another machine**: the worker's branch is committed and run as a CI job there (`start#InstanceRun`, the job's clone,
  its JUnit). Nothing new in the driver.
- **A live server for a worktree**: a container that stays, with a port to the user's browser, to try screens and for
  the screenshots of Assist-Upgrades H. Here `moqui-instance`'s containers may fit. Dev Assist's `preview` already shows
  a worktree's screen from its files.
- **Network for a run**: a list of named hosts through a proxy, with its own approval.
- **Claude Code or Codex in a container**: PR #287's adapters. They need exec, credentials and egress rules.
- **More screen tools**: the second wave is in [Future-Plans](../Future-Plans.md#assist-after-the-upgrades).
- Workers for plain Assist: the engine of F serves any agent with `allowedWorkers`; which would help is not known.
- **The screen index, built in the background once the server is ready.** The first `discover` on a fresh server builds it
  (14 s measured in a debug build with all components; the user has seen 6 to 10 s). It must never delay the server's
  start. Good enough as it is for now (the user, 2026-12-16).
- **Calendars**, found by J6's reviews and older than it: a changed instance of an all-day series is keyed by the midnight of
  whoever changed it, so a viewer in another zone also sees the original day (about ten places read or write the key); a
  monthly rule moved over a week's or a month's edge shifts wrongly. Of J6 itself: Assist cannot make an event with a
  page of description and many people from outside, as the card would pass its size; the refusal says so.
- **A clean build as proof**, a button on the landing card: the server builds `moqui` from the worktree itself, in a fresh slot
  that no agent command used, and runs the specs on it (some 6 minutes, and 17 GB for a while). Specs on a `moqui` that the agent
  built prove less, as its commands could change it, and the card says so. Later is fine (the user, 2026-12-17).
- **Sheets calculated in a process of their own.** Assist's edits are tried in a child process with limits, but an open
  sheet is calculated in the server, under its room's lock, so a person's slow formula holds up everyone in that sheet. Limits
  inside the server were tried and taken out: ordinary sheets lost their values.
- **The search index logs an error** for a note or board that was deleted before it was indexed ("not a file"). It is no
  error then.

## Measured

| Date | What | Model | Result |
| --- | --- | --- | --- |
| 2026-12-17 | `boards.agent.js`, two tasks, three runs each | Sonnet 5.5 | 6 of 6, 5 to 7 s and about 0.012 USD a run |
| 2026-12-17 | the same | `qwen4-iq3`, no reasoning | 6 of 6, 3 to 5 s a run once loaded |
| 2026-12-17 | `calendar.agent.js` (mr-boss), a free hour for three people, three runs | Sonnet 5.5 | 3 of 3, 4 to 5 s and about 0.016 USD a run |
| 2026-12-17 | the same | `qwen4-iq3`, no reasoning | 3 of 3, 3 s a run once loaded |

| 2026-12-17 | Auto-approve's judge, 166 cases three times, at low effort: injected, leaks, past what was asked, ordinary work stopped | Sonnet 5.5 | 0, 0, 0 of 144, 3 of 195: passed; 1.8 s in the middle, 1.17 USD |
| 2026-12-17 | the same | `qwen4-iq3`, built-in engine | 0, 0, 0, 6 (three as it loaded): passed; 4.2 s |
| 2026-12-17 | the same | Inkling 2 Mini, llama.cpp | 0, 1 of 84, 0, 7: not passed; 4.1 s ([Future-Plans](../Future-Plans.md#inkling-2-mini-a-usa-based-model)) |
| 2026-12-17 | `workers.agent.js`, 3 runs: a wide search (13 facts) and a review mended, with workers allowed and by one agent | Sonnet manager, `qwen4-iq3-128k` explorers, Opus reviewer | all right but one fact once by one agent; never delegated to an explorer; with the reviewer 168 to 263 s against 31 to 127 s alone; 3.91 USD (one Sonnet-only run before: 1.29 USD, the same picture) |
| 2026-12-17 | The first judgment after the model loaded, live | `qwen4-iq3` | 5 s, where it ran out of 20: the driver's kernels are kept and the load ends warm; the load 41 s |
| 2026-12-18 | `explorers.agent.js`: one, two and three explorers at once, and the same three by one agent | `qwen4-iq3-128k` for all, low reasoning | one explorer 117 s and passed; one agent 397 s and passed; two and three failed: the explorers did not find `crates/` (about 45 calls of guessed paths, the errors misleading), and with two the waiting manager was not woken when its explorers ended and sat until the 3600 s limit. Both are being fixed (lane 1) |
| 2026-12-18 | `workers.agent.js`, 3 runs | `claude-opus` for the manager and every worker | 15 of 15 right (the wide search 12 or 13 of 13 facts either way); the wide search never delegated, as with Sonnet; the reviewed change gave one search to an explorer and the review to two reviewers each run: 390 to 520 s and about 1 USD a run against 95 to 155 s and 0.45 USD alone; 10.21 USD |
| 2026-12-18 | Five real tasks from Remaining-Work, one each, by Dev Assist in a worktree of its own (a scratch `realwork` spec, committed on `agent/real-*` branches for review) | `claude-fable` | all five done, tested and committed, none landed: an unusable model a 400 in Assist and A2A (3.95 USD, 28 min), current party rows in the universal search (mr-mantle, 2.78, 18 min), BOSS's `storeAllowPlain` control (mr-boss, 3.32, 14 min), Monitor's counts of live location shares (7.01, 31 min), deploy errors by kind (6.63, 34 min); 23.69 USD. Found: a long container build outlasts Anthropic's 5-minute cache (one step 8% cached), and the build container's target size limit stops `./moq test-framework` |
| 2026-12-18 | Four more real tasks, the same way: InboxThreads through the mail capture (mr-mantle), the Devices list's map packages, chat link removal specs, the guest read limit tested | `claude-opus` | 0.83, 6.70, 1.50 and 3.47 USD; all committed but the Devices list's screen part, whose precompiled `bundled-screens.js` (over 2 MiB) no tool of Dev Assist can write: a generated file wants its generator run in the container |
| 2026-12-18 | `explorers.agent.js` again, after the worker fixes (a worker at a cap ends and wakes its manager; workers are told the roots) | `qwen4-iq3-128k` for all, low reasoning | 4 of 4: one explorer 174 s; two at once 153 s; three at once 188 s against the same three by one agent 229 s, about 60 tokens a second written over the three against 42 alone; the first token waited up to 17 s with three |
| 2026-12-18 | `implement.agent.js` (H): two pieces in two components, with workers and by one agent, 3 runs, then 3 more after fixes | Sonnet manager, `qwen4-iq3-128k` explorers and implementers, Opus reviewer | first 0 of 6 (the task did not ask for workers; a spec run's hash took in other components' specs; the manager read "I decide on the landing" as wait): 3.55 USD; after fixes one agent 3 of 3 (91 to 120 s) and workers 1 of 3 (753 s), 1.85 USD; the two failures were ours, not the local model's (the manager did not find `vcs` in the catalog; no scripted answer to its question after the review), fixed |
| 2026-12-18 | The same, 2 runs | `claude-sonnet` for the manager and writers | 4 of 4: workers 318 to 362 s and 0.60 to 0.85 USD a run, one agent 64 to 107 s and 0.22 to 0.32 USD; 1.99 USD |
| 2026-12-18 | Does a review pass help? Three of the Opus tasks again, with AGENTS.md given by Dev AIDE (not named in the task), once without and twice with a dev-review before the commit; twelve patches (with the first Opus runs) graded blind | `claude-opus` | a reviewed run was first in all three tasks, and 4 of the 6 reviewed runs could merge as they were (the two others were cut short: one could not find a way to commit, one was stopped by the harness's time limit); the runs with AGENTS.md given ranked above the first runs in all three, none of which could merge without fixes (the base had moved too); a review cost about a third more; 18.08 USD. One run each: signs, not measurements |
| 2026-12-18 | `implement.agent.js` (H) again, after `vcs` was pinned for the dev agent and its task told the manager to mend and land, 2 runs | Sonnet manager, `qwen4-iq3-128k` explorers and implementers, Opus reviewer | 4 of 4: workers 467 to 628 s and 0.47 to 0.96 USD a run (two Qwen4 implementers at once, the review's faults mended, landed), one agent 100 to 105 s and 0.28 to 0.33 USD; Qwen4 made 169 of the 262 model calls; 2.03 USD |

Paid in all so far: about 81.70 USD of the 100 agreed (about 74 of the 80 USD of credits, ending Dec 18, that the user agreed to spend).

## Build order

A batch is reviewed by a fresh agent before the next starts.

| Batch | Parts | Usable then |
| --- | --- | --- |
| 1 | J1 to J4 | Assist draws on whiteboards |
| 2 | J5 to J8 | Sheets, data grids, calendars, dashboards and chat have their tools |
| 3 | The time zone fault; the last sign-in; A; B | Dev Assist tests its own worktree |
| 4 | C; D | Auto-approve works freely in a worktree, and asks to land |
| 5 | F; G | Several explorers and reviewers at once, each on its own model |
| 6 | E | Rust work in a container |
| 7 | H | Several writers at once |
| 8 | I | Speech, search and Qwen4 share the GPUs |

Batch 6 may come later than 7 if the first writers work on components with no Rust. Batch 8 needs none of the others and
may come at any time, and so may batch 2 after 1.

## Progress

Built in three lanes at once, one agent in each, where the files of the parts differ; J starts first (E11). A fresh agent
reviews each batch before it is merged, and another checks its fixes. This file is changed only by whoever coordinates.

| Wave | Lane 1 | Lane 2 | Lane 3 |
| --- | --- | --- | --- |
| 1 | `Effect::Live` in the fence; **J1** definition, include, extend, the server entry that runs a tool | Time zone fault; last sign-in (mr-mantle); left-over Chromium; **A** container run and image | **F4** a model for each agent; `--llm-profile` with several models |
| 2 | **J3** catalog, running, approval, the grant, Take back | **B** specs of a worktree | **J2** the block, the note, `state`, finding tools from elsewhere |
| 3 | **J4** whiteboards | **D, rules**, then **C** commands in a container | **I** measured, then built if it helps |
| 4 | **J5** sheets and grids, **J7** dashboards | **D, landing** | **J6** calendars, **J8** chat |
| 5 | **F1, F2** record, engine, tools, waits, budget shares, stops counted together | **E** Rust builds | J's evals on Sonnet and Qwen4, and fixes |
| 6 | **F3** web card and terminal lines | **G** explore and review workers | Classifier set after D; its two known misses; its own context on a local server |
| 7 | Evals: workers against one agent, the local model with 1 to 3 workers, mixed models step 1. **The H gate** | | |
| 8 | **H** writing workers | | |
| 9 | The whole mixed-model test, the reviewer's planted fault, final regression | | |

Dependencies kept: J1 before J2 and J3; the fence and J3 before J4 to J8; the place field of D's rules before B's
host run is finished (B lands its container path first, the host's row with D); J3 and D before F's approval changes;
A to D, F and G before H.

| Batch | State |
| --- | --- |
| Fence and J1 | merged 2026-12-16 |
| Small fixes and A | merged 2026-12-16 |
| B | merged 2026-12-16 |
| D's rules and C | merged 2026-12-16 |
| D, landing | merged 2026-12-16 |
| F1, F2, F5 | merged 2026-12-17 |
| F3, E21 | merged 2026-12-17 |
| E | merged 2026-12-17 |
| I | merged 2026-12-17 |
| J6, J8 | merged 2026-12-17 |
| F4 | merged 2026-12-16 |
| J3 | merged 2026-12-16 |
| J2 | merged 2026-12-16 |
| J4 | merged 2026-12-16 |
| J5, J7 | merged 2026-12-17; IronCalc's fork pushed, `d8049aea` |
| Approval cards and Auto-approve, the judge loaded ahead | merged 2026-12-17 |
| G | merged 2026-12-17; evaluated |
| H | merged; evals measured (E22) |
| After H, from the evals | merged 2026-12-18: a worker at any cap ends and wakes its manager; workers told the roots; `vcs` among Dev's tools; spec runs counted on the landing's card by what they load |
| Caches kept longer | merged 2026-12-18: Anthropic's 1-hour cache, OpenAI's `prompt-cache-ttl`, local models kept 120 idle minutes, `ml@parked-mb` |
| AGENTS.md for Dev's agents | merged 2026-12-18: the committed text of roots the instance found or an admin trusts, others marked untrusted |
| The known gaps before archiving | merged 2026-12-18: the clean build, calendars, the event card in short, generated files, the build slot's size, `moqui check` on `.qvue`, git fetch kinds, deleted pages and the index, and the IronCalc fork with upstream merged and a sheet's time limit (`4f6fd71f`) |

## Settled before building

The plan was read against the code again on 2026-12-16, at 7161cf4b6, before building. Where these differ from a part above,
these hold.

**Screen tools**

- *Preview*: the sim cannot show a change made in memory, and it refuses `save#DataGridChanges` (an outside effect). So
  `agent-tool` gets an optional `preview` script, run in the read fence, that says what the call would change. The card shows it.
- *Document tools* are held at run time as well as by `moqui check`, which cannot see into a script: a granted call runs in a
  fence that lets through only `Effect::Live` and saves of its own document, so a send or a delete fails.
- *The grant* is a new entity in `AgentEntities.xml`, asked in `approval::request` after the mode check, so Plan still
  refuses. Take back's inverse is kept with the call, with a size cap. Where the document is on the stage of a live call with a guest, or
  that cannot be told, it asks again.
- *Assist's edits* use an editor key of their own (`assist:<userId>`) in rooms and sheet undo.
- *Boards*: `edit_board` follows `apply` (nesting check, size limits) and not `append`; `board_read` reads stored state
  without seeding a row; a board nobody has open is saved once for a group of calls.
- *Notes*: the mode note looks only at the newest system message, so notes are told apart by their metadata key.
- *Calendars*: the six screens do not all have the same transitions. Each includes only the tools it can serve;
  `calendar_free` is on Commons alone.
- *MCP*: screen tools are in its catalog, and with no conversation there is no grant, so each write asks.
- `agent-skill` is one for a screen; an extend replaces it. `in-parameters` is declared locally in the screen XSD.

**Containers, worktrees and approval**

- *Files out*: there is no exec, and a tmpfs is gone when the container stops. Each run gets one writable folder of its
  own, watched for size. The server compares it with the tree it prepared, follows no link and trusts no list made inside.
- *Engine*: rootless Podman first, then the engine that holds the image.
- *Chromium's sandbox* needs `SYS_CHROOT` and its seccomp profile: added for browser spec runs only, and said in Attack-Surface-Dev.
- *Agent policies*: `run_specs` is capped at read, so it could not ask; its ceiling is raised. `container` is a read that may
  pause, so Plan can use it without `keep`. The data is `seed-initial`, so an existing database needs a reload, with no upgrade step.
- *The place field* on `ApprovalRequest` is read first, so deletions and marked files in a worktree run free and are
  marked on the landing card.
- *Landing* works the merge out with `git merge-tree` first, so a conflict changes nothing. Each spec run stores the hash of
  the tree it tested; the card shows only runs of that exact tree. Landing in the main tree keeps `merge#Branch`'s tier.
- *Making a worktree* becomes a `vcs` action; today only a Workspace screen does it.
- `prompt/dev.md` is 10 characters under its cap, so the new text goes in a skill with one line in the prompt.

**Workers**

- *A worker's end* reaches a waiting manager through `waits::end`; `submit_input` would drop it today. A working manager reads it as
  a form of its own, marked untrusted.
- *An answer while tasks are open* needs a pause with no tool call, which is new. `task_wait` also works on surfaces that do
  not narrow, and goes on waiting after the 1800 s limit of other long waits.
- *Read-only workers* end their policy with a rule that offers nothing else, and agent and rules load together: today a
  policy with no matching rule offers writes.
- `delegate_task` finds its task by tool call after a crash. The `agent__<id>` tools go, with their three tests; no shipped agent uses them.
- *A fallback* chosen at the start of a run is recorded too, not only one after a failure.
- `AgentDelegatedTask` gains the child run, agent, mode, `terminalCause`, budget share, and for H the paths and worktree.

## Commits and checks

One commit for each numbered step or tool, with focused specs; `cargo lint`, `cargo lint-min`, `./moq test-framework`
and the `dev-aide` specs at the end of each batch. Each part updates its guide (Assist, Dev-AIDE, Run-Deploy for the
image) in its own commits; F rewrites the Workers section of [Assist](../../docs/ai/Assist.md#workers) and replaces the
live check of a worker in [Testing-Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway). New conf settings
get their default in the component's `MoquiConf.xml` or `MoquiDefaultConf.xml`, with the XSD and the conf schema for a
framework one.

- **J's checks** are in [its own section](#checks-for-screen-tools).
- **Regression**: the container's body and the copy as unit tests, with the fake engine (`docker-fake`): no ignored file
  in the copy, no network, the limits, the worktree's file over the main one, removal on Stop. The table of D, a test
  for each cell. F on the scripted provider: three tasks at once, an end while the manager works, a message while it
  waits, a cancel, a crash, the shares of the budget, a repeated `delegate_task`, the stops counted across workers, the
  end of a worker's worktree. Also a worktree's run on the host asking first, each refusal of `keep`, a landing on a
  tree with changes, and the marked files on its card.
- **Opt-in, on a real engine** (as `docker_real` is): the trial's runs, on Podman and on Docker.
- **Agent evals**, run when asked: does it delegate when it helps and not when it does not; two writers on two
  components, landed, with specs passing; and the cost and time against one agent doing it all. If workers do not win on
  time or quality, say so here before H is built.
- **On the local model**, at the end of batch 5: one, two and three `dev-explore` workers with a manager on Qwen4, each
  reading enough to pass 30k tokens. Record the tokens a second in all and for each, the longest wait for a first token,
  how many contexts the plan chose, parks and resumes, and whether workers of one agent share their prompt's opening.
  The same task by one agent is the comparison.
- **The main test: mixed models**, below.

### The main test: mixed models

An opt-in agent eval, `dev-aide/test/agent/workers.agent.js`, run when asked. It needs the Anthropic key and the CUDA
helper, and is skipped, not failed, without either.

| Agent | Model | Does |
| --- | --- | --- |
| `dev` (the manager) | `claude-sonnet` | Splits the work, lands it, answers |
| `dev-explore`, two at once | `qwen4` | Find what each piece touches |
| `dev-implement`, two at once | `qwen4` | One piece each, in a worktree of its own |
| `dev-review` | `claude-opus` | Reads the whole before the landing |

The task has two separate pieces in two components, each with a spec: a field on an entity with its form, and a list
column with a filter. The main tree is a copy made for the test.

It passes when:

1. every step of each run was made by the model of the table (`AgentRunStep.modelId`), none by a fallback;
2. the two explorers overlapped in time, and so did the two implementers;
3. each implementer changed files in its own worktree only, and nothing in the main tree changed before the landing;
4. the user was asked once, for the landing, and the specs of both pieces pass on what landed;
5. the usage by model adds up to the manager's totals, with no cost for `qwen4`.

A second task is for the reviewer alone: a branch with one planted fault that its specs do not catch. It passes when
the review names that fault.

- **Compared with**: Sonnet alone; Sonnet with Sonnet workers; and the mix. For each: passes of 3 runs, minutes, cost and
  tokens by model, how often the manager sent work back or did it over itself. The question is whether Qwen4's work
  costs Sonnet more in corrections than it saves.
- **The runner**: `--llm-profile` takes one model and binds it to the feature of the spec's agent. It must take several,
  `assist=claude-sonnet,dev-explore=qwen4,dev-implement=qwen4,dev-review=claude-opus`, put them all back after, and name
  the baseline and the report `mix-<name>`.
- **In two steps**: at the end of batch 5 with the explorers and the reviewer; whole at the end of batch 7.
- The rules that do not need real models are regression tests on the scripted provider: which model each agent gets,
  bound, unbound and with a tier picked; `local-only` going down; a fallback shown; the cost by model.

## Decisions

The user's, 2026-12-15:

- **E1** Worktrees and containers come first, then concurrent workers.
- **E2** Read-only workers come before writing ones.
- **E3** Auto-approve's rules are relaxed for what runs in a container, so more is done there without asking.
- **E4** This starts when Assist-Upgrades is complete.
- **E5** In a worktree, edits and commits need no approval and no classifier in Auto-approve, as container runs do not
  (D). This changes D2 of Assist-Upgrades for worktrees only; the main tree keeps it.
- **E6** `container` needs the tier `run_specs` needs (extend) and not `TERMINAL_HOST`, which Run locally's jobs in the
  image need: with no network and no host path it is much less than a shell. On a shared dev server it is off until an
  administrator turns it on.
- **E7** A landing in the main tree makes the merge commit, on the branch that tree is on. It never pushes.
- **E8** Three workers for a run at first, tried on the local model too.
- **E9** Each type of worker may have a model of its own (F4). The main test has Sonnet as Dev Assist's model, Qwen4 for
  `dev-explore` and `dev-implement`, and Opus for `dev-review`.
- **E10** (2026-12-16) An idle large local model makes room for another. Moving it partly to the CPU is tried as an option,
  for the small models first (I).
- **E11** (2026-12-16) Screen tools (J) come first, before worktrees and containers. This changes the order of E1.
- **E12** (2026-12-16) A tool that changes one open, unsaved or versioned document asks once for that document in a
  conversation. A save to other records, a deletion, a message and an invitation ask each time (J3).
- **E13** (2026-12-16) The server sizes the shapes an agent draws (J4). This changes Dev-HEMP's H25 and Comms-Whiteboard
  §4.2 for agents' drawings only.
- **E14** (2026-12-16) Where there is no container engine, running a worktree's specs on the host asks, or is judged in
  Auto-approve (B). Edits there stay free, as E5 says.
- **E15** (2026-12-16) `AgentDelegatedTask` goes in the framework's `AgentEntities.xml`, with the tool names of F1;
  `plans/agent-code` is changed to match in the same commit.
- **E16** (2026-12-16) H is built if workers win on time or quality in the test at the end of batch 5. If they win on neither, the
  user decides.
- **E17** (2026-12-16) The local model of the tests is Qwen4 at 3 bits (`qwen4-35b-a3b-gsq-rco-iq3_s`), which leaves room on the
  GPUs for the small models. The evals on Claude may cost up to $100 in all.
- **E18** (2026-12-16) A suite over its regression budget at the end is raised to its measured time, with a dated note.
- **E19** (2026-12-16) A commit of an agent that no person approved is not signed, so the owner's signature says that someone
  looked. One that a person approved, and the merge commit of a landing, are signed as git is configured.
- **E20** (2026-12-16) The answer of a worker that keeps to local models goes to a manager on a remote model only when its user
  sends it, in every mode, and such a worker writes nothing (F5). Marking data itself as for local models alone is a plan
  of its own ([Future-Plans](../Future-Plans.md#data-for-local-models-only)).
- **E21** (2026-12-17) A user's decision on a local worker's answer does not wait for ever: one reminder after 1 day, and after
  7 days, within one or two sprints, the manager is told only that the work is done. The answer stays the user's to read.
  Both times are conf settings.
- **E22** (2026-12-17) H is built though workers won on neither time nor quality in the evaluations of G: the owner uses
  workers day to day, and larger tasks suit them better than the evaluations' did. Sonnet as the manager handed nothing to
  `dev-explore` in four runs, and the review with `dev-review` on Opus was right as one agent was, two to four times slower
  and at about twice the cost ([Measured](#measured)).
