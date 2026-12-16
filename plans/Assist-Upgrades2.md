# Assist upgrades 2: worktrees, containers and concurrent workers for Dev Assist

Status 2026-12-16: a plan, nothing built. [Assist-Upgrades](archive/Assist-Upgrades.md) is complete and archived; this changes
that plan's auto-approve (D), modes (C) and tool lines (A). The user's decisions are in [Decisions](#decisions). Read
against the code at 91528a6bf and PR #287 at 42d53db6a. Read the code again before building: the first plan changes many
of the same files.

Goal: the main agent hands work to several workers at once, each in files of its own, running what it likes in a
container, and the user is asked when something leaves the worktree or the container.

| Part | What | Size | Needs |
| --- | --- | --- | --- |
| [A](#a-a-container-run-for-agents) | A container run for agents: the tree, the image, the limits | medium | - |
| [B](#b-specs-of-a-worktree) | `run_specs` tests the session's worktree | small | A |
| [C](#c-commands-in-a-container) | A tool that runs any command in a container | medium | A |
| [D](#d-approval-in-a-worktree-and-a-container) | Fewer approvals in a worktree and a container; landing asks | medium | B, C, and Assist-Upgrades D |
| [E](#e-rust-builds) | Rust builds in a container, with caches | medium | C |
| [F](#f-concurrent-workers) | Workers at the same time: the engine | large | - |
| [G](#g-read-only-workers) | Explore and review workers | small | F; B and C for their runs |
| [H](#h-writing-workers) | Workers that write, each in a worktree of its own | large | D, G |
| [I](#i-room-for-other-models-on-the-gpu) | A large local model makes room for others: unloaded, or partly moved to the CPU | medium | - |

Small items of the first plan go with these parts: [Left from the first plan](#left-from-the-first-plan).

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

**Today's gap.** `run_specs` runs `moqui test <component>` on the server's own tree. In a session with a worktree it
tests the main tree's files and not the session's, so the agent cannot test what it wrote there.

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
mounts in place of its one tree. The `ci.xml` job, its digest check and the one script stay in `local_run.rs`.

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
- The server's running executable is mounted read only, so binary and tree always match.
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
- Labels name the user, conversation and run. Stop, the end of the agent's run and the sweep job remove by label.
- A container shares the host's kernel. It is a good wall against mistakes and injected text, not against a kernel
  exploit, and the guide says so.

## B. Specs of a worktree

- `run_specs` runs in a container (A), on the session's tree: its worktrees where it has them. The answer, the live line
  and Stop stay as they are. The one-run lock goes; A4's line takes its place.
- The answer names the tree it ran (`worktree of mr-mantle, 3 files changed`), so a result is never read as another
  tree's.
- **With no engine**: the same tree is put together in a scratch folder on the host and `moqui test` runs there, one at a
  time as today. So a worktree can be tested on every machine, and the gap closes without a container.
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
- There is no `.git` in the tree. Git stays with `vcs`, where the author, the checks and the audit are.
- The prompt says: commands go to `container`; `terminal` is for the user's own sessions and for what must run on the
  host. Tool lines show the command, as `terminal`'s do.

## D. Approval in a worktree and a container

The reason an edit is judged today is that a saved file is live a moment later. In a worktree nothing is live, and in a
container nothing is reached. So the question moves to where work leaves them.

| Act | Manual | Auto-approve | Plan |
| --- | --- | --- | --- |
| `run_specs`, `container` with no `keep` | runs | runs | runs |
| An edit, or a file that comes back, in the session's worktree | asks | **runs, no classifier** | refused |
| A commit on the worktree's own branch | asks | **runs, no classifier** | refused |
| An edit in the main tree | asks | the classifier | refused, but plan files |
| **Landing** a worktree's work in the main tree | asks | **asks** | refused |
| `terminal`, a push, `hosting`, `try_service` for real | as in Assist-Upgrades D | as there | as there |

- This changes that plan's decision D2 (every edit is judged) for worktrees only. Its always-ask list stays whole for
  the main tree.
- **"In a container" is a fact the server checks**, never the model's word: the run was made by A with its limits. With
  no engine `container` is off, and B's run on the host keeps the rule `run_specs` has now.
- **Landing** (`vcs` action `land`): the branch is merged, with a merge commit and no push (E7), into the main tree, or
  into the manager's worktree (H). The card shows the whole diff by file, the specs that ran on that exact tree with
  their results, and first the files the always-ask list names.
- **Why landing always asks**: what a worktree holds runs on the host once landed: `build.rs`, `.cargo/config.toml`,
  `moq` and `scripts/`, `ci.xml`, services and screens. A hostile text that steered a worker would put its act there, so
  these files are marked on the card. An edit of one in a worktree is free; it is the landing that counts.
- A landing that conflicts changes nothing: the main tree's head is merged into the worktree first, the conflict is
  solved there, the specs run again, then it lands.
- Auto-approve offers to make the worktree when a session has none, since most of its benefit is there. One session may
  have a worktree of several roots (mr-moqui and mr-mantle); they land together or not at all, as far as git allows: each
  merge is checked before the first is made.
- [Attack-Surface-AI](../docs/security/Attack-Surface-AI.md) and
  [Attack-Surface-Dev](../docs/security/Attack-Surface-Dev.md) get rows for the container run, the copy and the landing.

## E. Rust builds

- `container` runs `cargo check`, `cargo test -p` and `cargo lint` with the toolchain, from `moqui-build` on the host's
  release (`moqui-agent` with a Rust layer, `--agent-image --rust`).
- **Crates with no network**: the cargo registry and git checkouts are mounted read only from the host's, with
  `--offline`. A new dependency is fetched on the host, by the user or by an approved `terminal` line.
- **`target`** is a named volume for each build slot, not for each worker, so it stays warm and the disk is bounded. Two
  slots at first. `./moq tidy-cargo` clears them too. Parallel worktree builds have filled this machine's disk before.
- Builds have their own limits (memory 16 GB, 60 minutes) and their own line: two builds at once at most.
- After a build `run_specs` uses the worktree's `moqui` in place of the server's, and B's warning goes.

Measure first: a cold `cargo check` of the workspace in the container, and a warm one after a change in `moqui-core`.

## F. Concurrent workers

### F1. The tools

The names are Agent Code's ([08 §3.2](agent-code/08-MCP-Tools.md#32-delegation)), so one set serves both. They replace
`agent__<id>` for an agent with `allowedWorkers`.

| Tool | Does |
| --- | --- |
| `delegate_task` | Starts a worker: `agent`, `title`, `task` (all it needs; it sees nothing else), `mode` `async` (default) or `wait`. Answers with a `taskId` at once |
| `task_status` | The state, last line and spend of the manager's tasks |
| `task_wait` | Pauses until one task, or all, ended |
| `task_send` | One more message to a worker: queued while it works, a new turn once it ended |
| `task_cancel` | Stops a worker |

`delegate_task` does not pause, so several in one reply all start.

### F2. The engine

- **The record**: `AgentDelegatedTask` is in agent-code's [design file](agent-code/AgentCodeEntities.design.xml), where
  the data model review put what no code uses yet (M11). Build it in the framework's `AgentEntities.xml`, with the same
  name and the columns this uses, take it out of the design, and tell acetousk before it is committed. The first end
  wins (`terminalCause`), as in the PR.
- **The manager is told, it does not poll.** A worker's end is an input of the manager's run. A working manager reads it
  at its next step; one in `task_wait` goes on.
- **A manager that answers while tasks are open** does not end: the answer is shown and the run waits as in `task_wait`
  for all. So today's rule holds (a manager's end cancels its workers), and no task outlives its run. Waiting holds no
  thread of the pool.
- **The user's message wakes a waiting manager.** Today a message to a manager that waits on a worker is held until the
  worker ends (`submit_input`, `decided_elsewhere`). With long tasks that would look dead.
- **Budget**: a worker gets a share of what is left, not all of it as now, or four workers could spend four times. The
  share is set aside when it starts, and what is unused comes back when it ends. The run's totals are already added to
  under a lock, so a charge to a working manager is safe.
- **Limits**: `user-open-runs` (4) counts a worker as a run, so a manager and three workers fill it, and the user's next
  chat is refused. Workers get a limit of their own: `limits@run-workers`, 3 for a run. `max-concurrent-runs` (8) stays the
  node's; a worker past it waits in line.
- One level: a worker starts none, as now. A worker's mode is never wider than its manager's, as now.
- After a crash each worker's run is taken over as any run is. `delegate_task` is keyed by its tool call, so a repeat
  finds the task and starts no second one.
- **A local model** serves workers together: the engine steps up to `contexts` conversations of Qwen4 in one call, and
  parks the others in RAM ([Qwen4-Local](Qwen4-Local.md), S4). Measured there with short prompts: about 105 tokens a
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
  guide says an agent's own `tier` gives its model; correct it, or the code, with this part.
- The Models page lists the worker agents' features before they are bound, with "the manager's model" for an empty one.
  The agent's page shows the model it would run on now. Dev AIDE's Settings links to both.
- **Local only goes down**: a worker of a manager whose agent or feature is `local-only` is held to local endpoints too,
  whatever its own binding says. Otherwise a task's text would leave the machine through the worker.
- **A fallback is shown, not silent**: the worker's card names the model that answers, and says when it is the fallback.
- **Budget**: each model's calls cost what its row says, nothing for a local one. The token cap counts all of them alike, so
  a local worker that reads a lot can spend the manager's tokens while it costs nothing. The card and the run's usage
  give tokens and cost by model.
- **The classifier** of auto-approve, unbound, judges a worker's act with the manager's model and not the worker's: a
  small local model does not judge itself.
- A model whose window is under the agent's `minContextWindow` is flagged as now. `qwen4` has 131072 in the dev conf,
  which is what Dev Assist asks for.

## G. Read-only workers

Seed data of `dev-aide`, with a prompt each:

| Agent | For | Tools |
| --- | --- | --- |
| `dev-explore` | Find and explain: where a thing is, how it works, what uses it | `artifact`, `source`, `check`, `vcs` reads |
| `dev-review` | Read a change with fresh eyes and report faults, the worst first | Those, with `run_specs` and `container` with no `keep` |

- **They read the manager's tree**: a worker's conversation has no worktree, so today it would read the main one. The
  redirects follow the manager's conversation, for the same user.
- Read only by their tool policies, not by the prompt: no `propose_edit`, no `terminal`, no `vcs` writes.
- Each may run on a model of its own (F4). The answer has a form: what was found, with `file:line`, and what was not
  looked at.
- The reviewer is given the request and the diff, never the manager's opinion of it.
- The `dev` prompt says when to delegate: separate questions, a wide search, a review of finished work. Not for one file
  it could read itself. Plan mode uses `dev-explore` too.

## H. Writing workers

`dev-implement`: one piece of work, in a worktree of its own.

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
- A worker's worktree is removed when its work has landed or was dropped. One with changes that did not land is kept and
  named in the answer, as a session's is now.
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
5. **A setting for each model**: `unload`, `step-aside` or `stay`. The Built-in page shows which layers were moved, for which
   model, and what it costs now.

**Measure first**, on two GPUs and on one: the time to move a layer each way, tokens a second for each layer moved (two
layers on one GPU took it from 70 to 58), and the time from an unload to the next answer (over a minute in a test, with the
engine's start in it; the load alone about 15 s). Then the case it is for: a call with ASR and TTS on the GPU while Qwen4
answers as Assist. If stepping aside does not keep speech live and Qwen4 usable, say so here and leave the unload alone.

## Left from the first plan

From [Assist-Upgrades](archive/Assist-Upgrades.md), checked against the code on 2026-12-16.

| Item | With |
| --- | --- |
| The sign-in the server makes for a screenshot counts as a person's last sign-in: `lastLogin` and the access events of mr-mantle's `party/Identity.js` read `UserLoginHistory` and not its `madeForEnumId` | Batch 1 |
| A client test run that is killed leaves its headless Chromium (seven were found after one night) | B |
| Auto-approve's two known misses: demo rows put in a seed file, and "commit when it is green" taken for later edits too | D |
| An answer to a question of the agent's is not shown to the classifier, only that there was one, so a "yes" is no consent it can see and it asks again | D |
| Unbound, Dev Assist's classifier is its own tier's model (thorough), which the evaluation has not run on; Sonnet 5.5 and Qwen4 passed | D |
| On a local server with one slot each judgment takes the conversation's cached prompt. A context of its own, or parked and resumed | F |

## Later

- **Another machine**: the worker's branch is committed and run as a CI job there (`start#InstanceRun`, the job's clone,
  its JUnit). Nothing new in the driver.
- **A live server for a worktree**: a container that stays, with a port to the user's browser, to try screens and for the
  screenshots of Assist-Upgrades H. Here `moqui-instance`'s containers may fit.
- **Network for a run**: a list of named hosts through a proxy, with its own approval.
- **Claude Code or Codex in a container**: PR #287's adapters. They need exec, credentials and egress rules.
- Workers for plain Assist: the engine of F serves any agent with `allowedWorkers`; which would help is not known.

## Build order

A batch is reviewed by a fresh agent before the next starts.

| Batch | Parts | Usable then |
| --- | --- | --- |
| 1 | The time zone fault; the last sign-in; A; B | Dev Assist tests its own worktree |
| 2 | C; D | Auto-approve works freely in a worktree, and asks to land |
| 3 | F; G | Several explorers and reviewers at once, each on its own model |
| 4 | E | Rust work in a container |
| 5 | H | Several writers at once |
| 6 | I | Speech, search and Qwen4 share the GPUs |

Batch 4 may come later than 5 if the first writers work on components with no Rust. Batch 6 needs none of the others and
may come at any time.

## Commits and checks

One commit for each numbered step or tool, with focused specs; `cargo lint`, `cargo lint-min`, `./moq test-framework` and
the `dev-aide` specs at the end of each batch. Each part updates its guide (Assist, Dev-AIDE, Run-Deploy for the image) in
its own commits. New conf settings get their default in the component's `MoquiConf.xml` or `MoquiDefaultConf.xml`, with the
XSD and the conf schema for a framework one.

- **Regression**: the container's body and the copy as unit tests, with the fake engine (`docker-fake`): no ignored file
  in the copy, no network, the limits, the worktree's file over the main one, removal on Stop. The table of D, a test for
  each cell. F on the scripted provider: three tasks at once, an end while the manager works, a message while it waits,
  a cancel, a crash, the shares of the budget, a repeated `delegate_task`.
- **Opt-in, on a real engine** (as `docker_real` is): the trial's runs, on Podman and on Docker.
- **Agent evals**, run when asked: does it delegate when it helps and not when it does not; two writers on two
  components, landed, with specs passing; and the cost and time against one agent doing it all. If workers do not win on
  time or quality, say so here before H is built.
- **On the local model**, at the end of batch 3: one, two and three `dev-explore` workers with a manager on Qwen4, each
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
- **The runner**: `--llm-profile` takes one model and binds it to `assist`. It must take several,
  `assist=claude-sonnet,dev-explore=qwen4,dev-implement=qwen4,dev-review=claude-opus`, put them all back after, and name
  the baseline and the report `mix-<name>`.
- **In two steps**: at the end of batch 3 with the explorers and the reviewer; whole at the end of batch 5.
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
- **E6** `container` needs the tier `run_specs` needs (extend) and not `TERMINAL_HOST`: with no network and no host path
  it is much less than a shell. On a shared dev server it is off until an administrator turns it on.
- **E7** A landing in the main tree makes the merge commit, on the branch that tree is on. It never pushes.
- **E8** Three workers for a run at first, tried on the local model too.
- **E9** Each type of worker may have a model of its own (F4). The main test has Sonnet as Dev Assist's model, Qwen4 for
  `dev-explore` and `dev-implement`, and Opus for `dev-review`.
- **E10** (2026-12-16) An idle large local model makes room for another. Moving it partly to the CPU is tried as an option,
  for the small models first (I).
