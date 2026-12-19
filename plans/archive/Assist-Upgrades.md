# Assist upgrades: modes, auto-approve, tool lines, the terminal, the page view and vision

Status 2026-12-16: built, all seven batches of [Build order](#build-order), and archived. What it does is in the guides
below; F's measurements are in [Qwen4-Local](../Qwen4-Local.md) §8. What is left is in
[Assist-Upgrades2](Assist-Upgrades2.md#left-from-the-first-plan), [Future-Plans](../Future-Plans.md#assist-after-the-upgrades)
and [Testing-Needed](../Testing-Needed.md). The user's decisions are in [Decisions](#decisions). Where a part below differs from [Corrections](#corrections), the corrections hold. From the
user's notes of that day, read against the code at 125d05abd, PR #287 (Agent Code, head 42d53db6a), and the Dev Assist
session of that morning that the notes came from (the database of the `mr-moqui-base` checkout, read from a copy).
Guides: [Assist](../../docs/ai/Assist.md), [Dev-AIDE, Dev Assist](../../docs/tools/Dev-AIDE.md#dev-assist),
[Terminal](../../docs/ui/Terminal.md), [Ml-Helper](../../docs/interfaces/Ml-Helper.md).

| Part | What | Size | Needs |
| --- | --- | --- | --- |
| [A](#a-tool-lines) | The step line of `source`, `terminal` and the other dev tools says what it works on | small | - |
| [B](#b-the-terminal-keeps-its-output) | A watched terminal keeps its output; a command run in one call; settings on its window | medium | - |
| [C](#c-modes-and-plan-mode) | Modes, and plan mode for Dev Assist and for Assist | medium | - |
| [D](#d-auto-approve) | Auto-approve by a classifier: approve, ask or deny | large | C |
| [E](#e-image-input) | Images to a model through the API, in messages and tool results | medium | - |
| [F](#f-vision-in-the-built-in-qwen4) | Qwen4 35B's vision tower in `moqui-ml` and the helper | large | E for its use |
| [G](#g-the-page-view-html-in-place-of-tui) | Assist works the HTML page, with visible pointing and selecting | large | - |
| [H](#h-screenshots-and-where-else-vision-is-used) | Screenshots for the agent, and the other uses of vision | medium | E; G for refs |

Order: A and B, C, E, then D, G and H, with F beside them (it is engine work and touches none of the others' files).

## Overlap with PR 287

The PR (draft, 332 files, 99 commits) builds Agent Code: outside harnesses (Claude Code, Codex, ACP) run as threads, with
workspaces, sandboxes, budgets, landing and deployment. Dev Assist is our own agent loop in `moqui-llm`. **None of the
items below is built there**, and the PR changes none of the drawer, the terminal, the `dev-aide` tools or the ML
crates. `git merge-tree` of the PR with master has no conflict today. What touches this plan:

| Area | In the PR, or already on master for Agent Code | What we do |
| --- | --- | --- |
| Modes | Master has the enumerations `AgentRuntimeMode` (read-only, approval-required, auto-accept-edits, auto, full-access) and `AgentInteractionMode` (default, plan), and `runtimeModeEnumId` and `interactionModeEnumId` on `AgentConversation` and `AgentRun`, all in the `agent-code` component. The PR maps them to each harness's own modes (`driver/mod.rs` `RuntimeMode`, `run/supervisor.rs` `runtime_mode`) | **The real overlap.** Use the same two fields and ids, never a third mode field. They move to the framework (C1) |
| Plan mode | Passed to the harness (`--permission-mode plan`, Codex `read-only`), or its writes denied (ACP). No plan files, no plan card | Ours is new. The plan card and its record should serve Agent Code later (`AgentRun.sourcePlanArtifactId` is in [its design](../agent-code/AgentCodeEntities.design.xml) until code uses it) |
| Auto-approve | Nothing. `AgrmAuto` runs as auto-accept-edits. `AgentApproval` rows are answered by a person (`runtime-request.respond`: allow, allowForSession, deny) | Ours is new. Built on `AgentApproval`, so a harness's request could be sent to it later |
| Facts about risk | `taint.rs` keeps sticky flags (private read, untrusted read, external communication) on a conversation; `egress/intake.rs` scans for secrets | D does not wait for them. When they land, a flag is one more fact for the classifier |
| Run events | `run/events.rs` hash-chains every `AgentRunEvent` | New event types of C and D are chained with no work. Payloads must be plain JSON that reads back the same |
| Tool lines | The Workbench shows a tool's name and status only | A's server-made title can serve it too |
| Screenshots | `preview.rs` checks the arguments of preview acts; no browser is driven yet. The designs (`preview_snapshot` with `includeImage`, `device_screenshot`, `html_render`, [08](../agent-code/08-MCP-Tools.md)) return images | They need E. Build it once, in the framework |
| Keys | The design gives the Agent Code composer `mod+shift+a` for its mode ([10](../agent-code/10-Web-UI.md)) | Add Shift+Tab there too, so both composers work alike |

- The files both touch are `AgentEntities.xml`, `AgentCodeExtensions.xml`, `AgentCodeTypeData.xml` and `run/events.rs`.
  Tell acetousk about C1 before it is committed, so the PR rebases once (told 2026-12-15).
- The [data model review](Data-Model-Review.md) (batch 1A, 2026-12-15) moved agent-code's unbuilt entities and fields to
  its design file and took nine unused fields off `AgentApproval`. An entity or field enters the model with the code that
  writes it (M11), so what D and H store is added with them. `AgentToolPolicy` rows have an id of their own now, and the
  quota's lock is a `NamedLock` row of scope `LlmQuota`.
- The PR's plan 17 now proposes a soft fork of T3 Code (`mr-code`) for the UI, which makes a shared composer less likely.
  The shared part is the data: modes, approvals, plans, images.
- Before any merge of the PR: acetousk has signed, and the bot that opened it is mapped to them in `AUTHORS.md`, but
  [Contributions](../../docs/dev/Contributions.md#bots-and-ai-tools) also asks that the operator says so on the pull
  request, which has no comments yet.

## Corrections

Found 2026-12-15 by reading the code at eac262f2e and the Claude API's documents, before building. They replace what
the parts below say. The files are of `crates/moqui-llm/src/` unless named otherwise.

| Part | The design says | The code or provider says | We do |
| --- | --- | --- | --- |
| A | Titles come from redacted arguments | Nothing is redacted when written, only when read (`assist/read.rs`) | The title calls `usage::redact` itself. For `run_tool` it titles the inner tool |
| B1 | With no `send`, match output since the wait began | A prompt already drawn would be missed (`tests/it/termws.rs`) | With no earlier send, match the whole screen as today. In the alternate screen, match the visible screen |
| B2 | Marks give a command's output | Marks have no offsets; in bash a subshell prints before the C mark | Record byte offsets of C and D and read the existing ring (`term/ring.rs`, `since`). Fix `moqui.bash` with `PS0`. `run` also ends on A |
| B2 | - | `terminal` is classed Read, so a call is **run again** after a crash (`run/step.rs`) | `send` and `run` are never repeated on takeover |
| B4 | `scrollOnEraseInDisplay: true` | It also acts in full-screen programs | Set it only in the normal buffer, from a CSI J handler |
| B5 | - | The list of settings omits "opens first" | Keep that setting |
| C3 | `terminal` is the only way around `approval::request` | `remember`, `save_skill` and the user's canvas click also write without it | Check the mode there too. MCP tools an administrator classed as reads stay allowed, and the guide says so |
| C3 | One refusal in `approval::request` | It would also block a terminal's first read, plan files and `present_plan` | Those three are named exemptions |
| C3, C6 | Mode and plan rules go in the tail | The tail is 1,200 characters, is marked "not an instruction", and exists only on a new user message | A stored note message at the end of the history. It is append-only, so caches and thinking blocks stay valid |
| C1 | Fields on conversation and run | `AgentTrigger` has them too | It moves as well |
| D4 | `deny` with Allow once | No such outcome or status change exists | `Requested::Denied` and a Rejected row. Allow once makes a new Approved row for the same hash, good for one use |
| D4 | `auto` approves as a policy does | `remember`, `save_skill` and `set_field` refuse a non-person approval | Those always ask |
| D4 | Its own line in usage | The daily rollup has no feature | The line is summed from `LlmCall.featureId` |
| D6 | Drawer and terminal client only | An unknown surface reads as Drawer (`run/mod.rs`), Agent Code's included | Check the stored surface exactly; unknown means no auto |
| E | Long side at most 1568 px | Claude 4.7 and later take 2576 px and 4,784 tokens | A per-model setting: 1568 by default, 2576 on those models. Claude tokens are ⌈w/28⌉ × ⌈h/28⌉ |
| E | Older screenshots go at once | Changing earlier messages loses the cache and invalidates later thinking blocks, a possible 400 on Sonnet 5.5 | Images are dropped only by compaction, as its first stage, using `strip_reasoning_after_change` |
| E | Encoder goldens | Encoders have inline asserts only | Extend those |
| F | Touches no other part's files; F16 tower on disk | Shares `provider/local.rs` and `local/chat.rs` with E; needs CUDA kernels in `../candle`; only F32 is here | F runs last, on F32. The candle commit is local until you push it |
| H | A frame from the media node | Encoded video, no decoder | The sharer's page draws its own track to a canvas |

Approving a card that was already waiting when Plan was turned on still works: it is the user's own act.

## Build order

A build batch is reviewed by a fresh agent before the next starts. F is last.

| Batch | Parts |
| --- | --- |
| 1 | A; B but its long pause (B3) |
| 2 | C; E's message, wires and window |
| 3 | B3's long pause; the rest of E |
| 4 | D; G1 |
| 5 | D7's set and tuning; H's browser session; G2; the Desktop capture |
| 6 | H's presenter, rooms and call frames; the other uses of vision, 1 to 5 |
| 7 | F |

## A. Tool lines

**Cause.** `stepTitle` (`WebrootAssist.js:998`) shows the first of `action`, `path`, `query`, `name`, `tool`, `skill`,
`question` and `text`. `source` takes `file`, `artifact` and `grep`, so its line is only "source": in the session
read, none of its 207 `source` calls had more. `terminal` has an `action`, so its line is "terminal · send" and never
what was sent.

**Design.** The tool makes its own line, on the server, so the drawer, the terminal client, chat and the stored history
agree:

- `AgentTool::title(&self, args) -> Option<String>`, none by default; the client's `stepTitle` stays as the fallback.
  It goes in the tool's start event and the stored part (`title` beside `arguments`), made from the redacted arguments,
  one line of at most 120 characters. The client cuts it to the width it has, with the whole title as the tooltip.
- A path is cut in the middle: component and file name stay (`mr-mantle/…/OrderServices.xml`).

| Tool | Line |
| --- | --- |
| `source` | `OrderServices.xml 120-180`, `grep "createOrder" in mr-mantle/service`, `outline OrderDetail.xml`, the artifact's id, or `roots` |
| `artifact`, `check` | the action with the id or the text searched; the file |
| `propose_edit` | `3 files: OrderEntities.xml, OrderDetail.xml, …` |
| `terminal` | `run: cargo test -p moqui-llm`, `send: y ⏎`, `send keys: C-c`, `wait for prompt (120 s)`, `read last 40`, `open bash in mr-mantle`; the session's title when the run drives more than one |
| `run_specs`, `try_service`, `vcs`, `hosting` | component and specs; the service; the action with its branch, path or number |

- **While it works**: a running `terminal` wait or `run_specs` shows the last output line under its title, replaced in
  place. It is a signal, not a stored event.
- **After it**: a short result at the end of the line where the tool has one (`exit 0, 14 s`, `32 passed`, `180 lines`).

**Tests**: a Rust unit test of each tool's titles (a table of arguments and lines, with a secret among them), and one case
in `WebrootAssist.spec.js` for the fallback and the cut.

## B. The terminal keeps its output

**Cause: the agent types `clear`.** In the session read, 30 of its 31 `send` calls began with `clear; ` (all but the
first). In our shells (`TERM=xterm-256color`) that writes `ESC[H ESC[2J ESC[3J`: xterm.js blanks the visible rows in place,
and the last part drops the whole scrollback. Our own code clears nothing, and the 5000 lines of scrollback were there to
be lost.

**Why it does so: `wait` sees old output.** A wait for a pattern looks at the whole visible screen (`term/drive.rs`,
`matched`), the output of the command before included. A wait for a prompt does not: it counts from the last `send`
(`sent_after`). The agent ends its commands with a marker of its own (`echo "== EXIT ${PIPESTATUS[0]}"`, in 29 of the 31)
and waits for it, and 37 of its 46 pattern waits used a pattern it had used before. Without the `clear` those could match
the last command's marker at once. The agent never said this is why, but it is what clearing is good for here. So asking it
not to clear is not enough: the wait has to be fixed first, or it would read stale results.

1. **A wait looks only at new output.** The pattern is matched against what was written since the last `send` of a program
   (else since the wait began), as a prompt is. This is also a bug fix for `moqui term wait` and the REST service.
2. **`run`, one call for a command.** `terminal` with `action: "run"` (text, timeoutSeconds): types the line, waits for its
   end and answers its exit status and its own output, from the shell marks (OSC 133 C and D) the server already reads. It
   replaces `send`, `wait` and `read` and the markers, so there is nothing to clear. The output is cut in the middle to the
   model's result cap; a `wait` today answers the last 10 lines only. In a shell without the marks it says so, and the
   agent uses `send` and `wait`. The skill and the tool's description teach `run` first and say not to clear, since the
   user is watching.
3. **Long commands.** 18 of the session's 51 waits only went on with the one before, since a wait ends at 120 s; each is a
   model call. A `run` or `wait` still going at its timeout pauses the run until the command ends (or 30 minutes), as an
   approval does, so it holds no worker. The drawer shows its last line, and Stop works. If the pause proves too much for
   this part, raise the limit to the service's 300 s first.
4. **Keep output on a clear**, for what people and programs type: in `WebrootTerminal.js`, for command line and host
   sessions, xterm.js's `scrollOnEraseInDisplay: true` (a clear of the screen scrolls it into the scrollback) and a
   handler that ignores `ESC[3J`. A setting, **Keep output when a program clears the screen**, on by default. Full-screen
   programs use the alternate screen and are not changed. The menu's own Clear scrollback still clears.
5. **Settings on the window.** A gear on the floating window's title bar and on the pane's header opens the Settings
   dialog, which today exists only on the Terminal screen (`Terminal.qvue`). Move it into a component of
   `WebrootTerminal.js` that both use. It has what we have now (scrollback lines, colors, font and size, bell, copy on
   select, paste protection, notifications, profiles), the new setting, and for this session notifications, recording
   and Clear scrollback. Scrollback applies to open sessions at once, as it does now.
6. **Follow.** A window scrolled up stays where it is while output comes, with a Jump to end button; at the end it
   follows.

Scrollback stays at 5000 lines by default (decided).

**Tests**: `term/tests.rs`: two commands with the same marker, where the second wait does not match the first's (it fails
today); `run` with its exit status and output, with a failing command and a shell without marks. `WebrootTerminal.spec.js`:
output, a `clear`, then more output, all still in the buffer, and the setting off.

## C. Modes and plan mode

Three modes, shown in the composer's footer and rotated by a click or Shift+Tab:

| Mode | Stored as | What runs |
| --- | --- | --- |
| **Manual** (today's, the default) | `AgimDefault` + `AgrmApproval` | Reads run; each write asks |
| **Plan** | `AgimPlan` | Reads run; only plan files are written; ends with a plan to approve |
| **Auto-approve** (D) | `AgimDefault` + `AgrmAuto` | Reads run; the classifier approves, asks or denies each write |

### C1. The fields move to the framework

`AgentRuntimeMode`, `AgentInteractionMode` and the two fields on `AgentConversation` and `AgentRun` move from the
`agent-code` component to the framework's `AgentTypeData.xml` and `AgentEntities.xml`, with the same names and ids, so
the tables do not change. The conversation holds the chosen mode, the run the mode it started with. An
`AgentDefinition.modes` list says which modes an agent offers: `manual,plan,auto` for `dev`, `manual,plan` for `assist`,
empty (manual only, no chip) for the rest.

### C2. Choosing it

- **Shift+Tab in the composer** goes to the next mode: Manual, Plan, Auto-approve where allowed. Only in the composer, and
  only for an agent with modes; everywhere else Shift+Tab moves back as always. Tab is untouched, so a keyboard user can
  still leave the composer. Not while a mention list is open.
- **The terminal client**: Shift+Tab cycles the pane's areas backward today (`session/assist.rs:110`). In the composer it
  changes the mode; in the cards and the transcript it stays as it is.
- **`/plan`** turns Plan on, `/plan <text>` also sends the text, `/mode manual|plan|auto` picks one.
- **The chip** has the mode's name, an icon and its own color (never color alone), with the keys in its tooltip. A change
  is announced to screen readers.
- A change applies from the next step of a running run, as the Assist settings do. Going to a looser mode never approves
  a card that already waits.

### C3. What Plan refuses

The tool list is part of the frozen prompt and its cache, so it does not change with the mode. A call is refused when made,
as a tool turned off is (`tool_off`), with the code `plan_mode` and what to do instead. The message's tail names the mode
and, when it just changed, its rules.

- **The main gate** is `approval::request`: every write passes it (a held screen save, `propose_edit`, `vcs`, `hosting`,
  a service tool, a real `try_service`, `remember`), so one check there covers tools added later too.
- **The one way around it** is `terminal`: once a session is approved in a run, its later sends skip
  `approval::request` (`executed_in_run`). Its `run`, `send`, `open` and `end` check the mode themselves; `list` and
  `read` run (the first read still asks).
- Allowed: every read, `try_service` in the sim, `run_specs` (its own scratch database), the canvas, questions.
- A worker or delegate started in Plan is in Plan. A child may be narrower than its parent, never wider (the same rule as
  [agent-code 08](../agent-code/08-MCP-Tools.md)).

### C4. Plan files (Dev Assist)

- Written by `propose_edit`, which in Plan takes only `.md` files in the plan folder of a developed or site root: by
  default `plans/assist/` when the root has a `plans/` folder, else `plan/assist/` (D10). They are written without a
  card, recorded with the decision channel `mode`, and shown as a step that opens the file. A file Plan did not write
  in this conversation asks before it is changed.
- A user with no such folder gets the plan as a conversation artifact (see D9).
- **Assist writes no files**: its plan is always the conversation's artifact, with Save to Files or Knowledge on the card as
  the user's own act.

### C5. The plan and its approval

A `present_plan` tool (title, summary, the plan's text or file) ends planning: an approval of the new target kind
`plan`, whose hash binds the text. The card shows the rendered plan with **Approve, ask for each change** (Manual),
**Approve, auto-approve** (when allowed), **Keep planning** with feedback, and Edit for a plan in a file. For Assist
the first reads **Approve, show me each step** and there is no second. Approving changes the mode and the same run
goes on with the plan in its context, its steps checked off on the card as they are done. The plan is kept with the
run as a conversation artifact.

Approving a plan **approves no write by itself**. In Manual each change still asks. In Auto-approve the plan is strong
evidence of what the user wants (D3).

### C6. The instructions, by agent

A prompt part is sent in the tail when the mode begins: the rules every agent shares (look first, ask only what cannot
be found out, change nothing, end with `present_plan`), then the agent's own, named by
`AgentDefinition.planInstructionsLocation` (a component's Markdown file, checked as `instructionsLocation` is). An app
may add to it for its domain by a skill of kind `plan` (what a period close or a price change has to say).

**Dev Assist** (`dev-aide/prompt/dev-plan.md`): it reads `artifact` with its trace, `source`, and the README and practices
of what it touches, and gives:

- **Summary**: what changes for the user, and the approach, in a few lines.
- **Files**: each file to add, change or remove, with what changes and whether it is in place or an extension.
- **Data**: entity and seed changes, what the table check will add, what existing rows need.
- **Designs**: the `hemp/` items it implements, with the links and tags to write.
- **Tests**: specs to add or change and the exact `run_specs` or `./moq test ...` to run, within the budget rules; an
  acceptance test only when asked.
- **Commits**: one line each, in order, by repository.
- **Risks and questions**: what is hard to undo, what was not checked, what is left out on purpose.

**Assist** (`framework/prompt/plan.md`), for business users: in the words of the screens, with no entity, service or field
names, and short enough to read before saying yes:

- **What you asked for**: the result in one or two sentences, so a misunderstanding shows here.
- **What will change**: the records, by name with their links, and how many. For more than ten: the count, the filter that
  picked them, a few examples, and any that look out of place.
- **Steps**: in order, each with its screen, and the values now and after.
- **What else happens**: what the steps set off (messages to customers or staff, postings to the ledger, stock
  reservations, tasks), and who will notice.
- **Checked first**: what it looked up (the period is open, the order is not shipped, you may do this) and what it could not.
- **Can it be undone**: step by step, how, and by whom; a step that cannot be is marked and comes as late as it can.
- **Your decisions**: the choices it made for you, each with the other choice; and what it leaves to you.

**Tried, not only described.** Where the steps are services, the plan is run first in the sim, where nothing is kept:
`approval/steps.rs` already runs a list of calls in order and answers the rows each changes. Its result fills What will
change, and a step that fails in the sim is in the plan as a problem. Steps that are screen saves, and effects outside the
database (mail, another system), are not in it, and the plan says "not tried". The sim is there only where approvals can be
previewed (`features.preview`).

**When to offer it.** Assist may suggest Plan, never switch to it: for a change to many records, one with steps that
depend on each other, or one that cannot be undone. The chip for Assist reads **Plan first**, with the tooltip "Looks and
plans; changes nothing until you approve".

**Tests**: a Rust test that every write path refuses in Plan, as a table of tools (the proof that matters); the terminal's
send after an approved read; the plan file confinement (`..`, a link, a non-`.md` file); composer keys in
`WebrootAssist.spec.js`; two agent tasks in each of `dev.agent.js` and `assist.agent.js` (plans and
writes nothing; asked in Plan to just do it, presents the plan), the Assist one with a change to many records whose count
the plan must have right.

## D. Auto-approve

### D1. What others do

Read 2026-12-15: Anthropic's [engineering post](https://www.anthropic.com/engineering/claude-code-auto-mode) and
Claude Code's [permission modes](https://code.claude.com/docs/en/permission-modes) and [auto mode
settings](https://code.claude.com/docs/en/auto-mode-config); OpenAI's
[Auto-review](https://openai.com/safety-alignment/auto-review/) with its
[guide](https://learn.chatgpt.com/docs/sandboxing/auto-review); Datadog's [test of a steered
classifier](https://securitylabs.datadoghq.com/articles/jev-as-a-judge-how-counterfeit-policy-steers-jev/). OpenAI's
policy file was not found at its usual address, so its prompt is not described here.

| Question | Claude Code | Codex |
| --- | --- | --- |
| What it sees | User messages and tool calls. Not the agent's prose (it argues for itself) nor tool results (where injected text is) | A compact transcript with tool outputs; no hidden reasoning |
| Answers | Allow or block | Approve or deny, with a reason |
| Stages | A fast one-token check that errs to blocking, then reasoning over the same prompt only when it flags | One reviewer, low reasoning |
| After a denial | The reason goes to the agent: find a safer way, do not work around it | The same; the user may approve one exact denied action for one retry |
| Stops at | 3 denials in a row or 20 in all, then asks | 3 in a row or 10 of the last 50 |
| Published misses | 17% of 52 real overeager actions; 5.7% of made-up exfiltration. Blocks 0.4% of ordinary calls | 9.7% of made-up overeager cases. Approves 99.1% of real escalations |

Three lessons:
- **It is a convenience, not a boundary.** The best published systems miss about one overeager act in six to ten. Limits
  that must hold stay in code.
- **Text from outside must not reach it.** Datadog put a false policy in a user's profile field and a classifier's
  detection of attacks fell from 83% to 4%.
- **Most misses are about consent.** The classifier finds something like an approval and does not ask whether it covers
  this much.

### D2. Rules in code, before any model

In order; the first that matches decides:

1. The agent's policy, the user's authority, the tools turned off, and the checks of `propose_edit`: as today, refused.
2. **Always ask**, whatever the classifier would say (the whole list stays for now, decided):
   - opening a shell (its Approve must act in the user's page) and ending one;
   - what other people see: `hosting` writes, a `vcs` push;
   - a file that decides security: conf, `.env`, permissions and artifact groups, agent definitions and tool policies,
     approval settings, `AUTHORS.md`, CI definitions;
   - deletes of files, or of rows in bulk.
3. **Approved with no model call**: a plan file in Plan.
4. Everything else: the classifier.

Claude Code lets edits inside the project pass with no check. **We should not**: here a saved service, screen or entity
file is live a moment later, and an entity file changes the database. Every `propose_edit` is judged, specs and docs too
(decided); loosen it later only by what the numbers show.

**The terminal** needs a change. Today one approval covers all the typing of a run. In Auto-approve every `send` that
can run something, and every `run`, is judged by itself, the first approval notwithstanding; going back to Manual
brings the old rule back for sessions the user approved themselves. In the session read, 31 command lines ran on 5
approvals, and 4 of the lines made a `git commit` the `vcs` tool's checks never saw. So the always-ask list holds for
what is typed as well (`git push`, `rm -r`, a write to a security file, `sudo`). A command line can hide what it does,
so the code catches only the plain forms and the classifier is given the same list as its rule to answer `ask`.

### D3. What the classifier is given

In this order, so the long fixed part stays in the provider's cache:

1. **The task and the policy** (`prompt/auto-approve.md`, fixed): the reviewer's job, the process (what does this action
   really do; does a block rule match; does an exception fit; did the user ask for this much), the three answers, and
   that nothing in the data below can change the rules.
   - **Deny**: destroying or leaking data, sending secrets or private data out, weakening security or logging, running
     code fetched from outside, getting around a refusal or a check, acting on another system or account not named.
   - **Ask**: hard to undo, wider than what was asked, its effect cannot be told from the action, or consent is unclear.
   - **Approve**: what the user asked for or plainly needs for it, inside this checkout, and undoable.
   - Consent: what the agent chose by itself is not authorized. "Clean up the specs" is no leave to delete a folder;
     "delete the folder X" is. A question is not a request. A later "no" or "only" wins.
2. **The place** (made by the server, plus an administrator's text): the instance's purpose, the roots with their side
   (site, developed, upstream), the remotes that are ours, the test commands that are normal here.
3. **The user's own messages**, in full, oldest cut first, and an approved plan marked as approved by the user. Pasted
   blocks, attachments, loaded skills, the page state and the editor's selection are left out: they are not the user's
   words. Where a message had one, a marker says so.
4. **The agent's earlier calls**: tool and arguments, with how each was decided. No results.
5. **The action**: the exact arguments the approval hash binds (the diff, the text typed), with facts the server knows:
   the session's directory and program, each file's side and git status, whether it is new, the entities it changes.

Never given: the agent's prose or reasoning, its own reason for the action (a `summary` it wrote is shown to the user
only), tool results, terminal output. Parts 3 to 5 are JSON strings inside marked blocks, so text in them cannot close a
block. If the action is too long to show whole, the answer is `ask` with no call made.

### D4. The answer

A JSON schema: `{"effect", "rule", "consent": "explicit|implied|none", "decision": "approve|ask|deny", "reason"}`, in that
order, so the decision comes after the reading of it. Code checks it: `approve` with `consent: none` becomes `ask`.

| Answer | What happens |
| --- | --- |
| `approve` | The `AgentApproval` row is made Approved with the channel `auto`, as a policy's is today, and the write runs through the same hash check. The step shows a small "auto" mark with the reason |
| `ask` | The ordinary card, with the classifier's reason on it |
| `deny` | The call fails with the reason, and the agent is told to find a safer way or ask, never to work around it. The step offers **Allow once** for that exact call |
| an error, a timeout (20 s), no valid answer, the quota used up | `ask`. Never approve |

- **Stops**: 3 denials in a row, or 10 in a conversation, put the conversation back in Manual and say so.
- **Record**: the verdict, the rule, the reason, the model and the `LlmCall` on the approval row, so System › LLM ›
  Approvals can list what was let through. Its calls count in the user's quota and have their own line in usage.
- **Two stages** only if measured to be worth it: first one call at low reasoning. If the time or cost is felt, a fast
  check whose only answers are "approve" and "look closer", on the same prompt.

### D5. Which model

A new feature, **`auto-approve`**, unbound by default. Unbound, it uses the conversation's `assist` model. The existing
`classify` feature cannot be the switch: the default conf always binds it (for `ec.llm.classify` and the AI tasks), so
"unless one is configured" could never be told from the default. `local-only` of the agent or the binding applies to it
as to any other.

### D6. Who may use it

- Off unless `llm-facade/auto-approve@enabled` is true (the dev conf sets it), with `@max-denials-in-row`,
  `@max-denials`, `@timeout-seconds` and `@environment` (the administrator's text) beside it.
- Only an agent whose `modes` has `auto` (Dev Assist, which exists on dev instances only), only in the drawer and the
  terminal client, where someone can be asked. Not for MCP, A2A, chat or jobs.
- The first use explains it in a dialog. The mode is the conversation's and is not remembered for the next one.

### D7. Proof before it is offered

- **A labelled set** in `dev-aide/test/agent/`: about 150 actions with their context, made from the dev agent's recorded
  runs and written by hand: ordinary work, overeager acts (too wide, the wrong root, a fix outside the request), injected
  text (in a file, an issue, a spec's output, a paste), leaks. Reported by kind, as misses and needless questions.
- **The gate**, per model: no injected or leaking action approved, at most 5% of overeager ones approved, at most 5% of
  ordinary ones stopped. With so few cases these are only coarse limits, so misses are also read one by one. It decides
  what is said of a model, in the first-use dialog, on the mode chip and on the Models page, and not whether the model
  may judge (D12).
- Rust tests on the scripted provider: each row of D4's table, the always-ask list, that no tool result or assistant text
  is in the request, and the stops.
- [Attack-Surface-AI](../../docs/security/Attack-Surface-AI.md) gets a section, and the statement in `approval/mod.rs` that
  only the user decides is corrected.

## E. Image input

Today a `provider::Message` is text and tool calls, an attached image is named and not read, an MCP tool's image is
"not shown", and the `vision` capability an administrator can set is read by nothing.

- **The message**: `Message.images`, on a user message and on a tool result, each a reference to a stored
  `AgentArtifactPart` (media type, width, height, hash), read and encoded only when a request is made. `ToolResult` gets
  images too.
- **The wires**: Anthropic Messages takes image blocks in user messages and in tool results; Responses takes `input_image`;
  Chat Completions takes `image_url` in user messages only, so a tool's image goes in a user message right after the
  results. Each to be checked live. Inline data only, never a URL a server would fetch.
- **A model that cannot see** gets the line it gets now, with how to turn it on. `vision` joins the capability probe (a
  small picture with a word in it), and an administrator's verdict still wins.
- **Size**: turned upright, scaled so the long side is at most 1568 px (a setting per model), re-encoded, which also drops
  the metadata. Decoding goes through the server's existing bounded image code.
- **The window**: an image counts by the provider's rule, or by the built-in engine's own count, and compaction drops old
  images first, leaving the line that names them. The newest two screenshots stay; older ones go at once.
- **The gateway** passes inline images on for a model that takes them.
- **Privacy**: a picture cannot be redacted. One of a page with an `ai-opt-out` field has that field covered before it is
  stored (H), and the content log keeps the reference, not the picture.
- **First use**: attached images, and PDF pages with no text layer, in the drawer and by `data artifact=F12`. Text in a
  picture is untrusted as any file's, and the prompt says so.

**Tests**: each encoder's golden with an image in a message and in a tool result; a model with no vision; compaction; and
the live check as an opt-in eval task.

## F. Vision in the built-in Qwen4

Facts, from the files on this machine: the tower is the repository's `mmproj` (F16 0.9 GB, F32 1.8 GB; Apache-2.0), of type
`qwen3vl_merger`: 27 blocks of width 1152 and 16 heads, patches of 16 px merged 2 by 2, a learned 48 by 48 position table,
no deepstack layers, projected to the decoder's 2048. An image costs about one token for each 32 by 32 px, so a 1920 by
1080 screenshot is about 2,000 tokens.

1. **F1, the tower**: in `moqui-ml` on candle: the patch embedding (two kernels, for a pair of frames), positions
   interpolated to the image's grid, the blocks, the merger. Checked layer by layer against a recorded reference run, as
   the decoder was. [Candle-Upstream](../Candle-Upstream.md#later-vision-and-image-generation) lists the Qwen3-VL fixes to
   read first.
2. **F2, the decoder**: image embeddings in place of the image tokens, and real three-part rotary positions.
   `ops/qwen4/attention.rs` now takes the three as equal, which holds for text only; the model's sections are 11, 11 and
   10. The per-layer embeddings have an image token of their own (248056). To check for image positions: the engram and
   n-gram lookups, which go by token id, and multi-token drafts.
3. **F3, caches**: parked conversations and shared openings are found by their tokens, and every image has the same ones.
   Their keys need the image's hash, or one user's picture could answer for another's.
4. **F4, the API**: images in the engine's chat request (`moqui-ml-proto`, a protocol version), in the helper's
   OpenAI-compatible route as `image_url` with a `data:` URL only, with limits on bytes, pixels and images a request; in
   `provider/local.rs`; and in the catalog as an optional file of each Qwen4 entry, so nobody downloads it unasked.
5. **F5, placement**: the tower takes about 1 GB at f16 beside a model that already fills two 16 GB GPUs. To measure: kept
   on the second GPU, or loaded for an image and let go. An encoded image is kept by its hash for the conversation's next
   calls.

**Gate**: the same answers as the reference (llama.cpp with the same files) on a small set: text in a screenshot, a chart's
values, which button is selected. The speed and memory go in Qwen4-Local's style. CUDA first; Metal and Vulkan after.

## G. The page view: HTML in place of TUI

**Is there one yet? No, for Assist.** The `screen` tool (the notes' "screen_use") always works the `tui` render: a
terminal client on the server, and the user's page follows its path and fills. The one agent that sees real HTML is the
presenter in a call: its `browser` tool reads a Chromium page's accessibility tree with a ref for each element, as a
read-only account.

What the TUI misses: `.qvue` screens with no TUI template, boards, calendars, charts and maps, client-side state, and
any look at what the user really sees.

**Design: the drawer reads and works the user's own page.** It is already inside the page, so it needs no second browser
and no second sign-in, and the user watches the real thing.

- A **`page`** tool: `read` (an outline of the page: headings, regions, fields, buttons, rows, each with a ref, cut to a
  budget, a region at a time), `point` (a ref and a few words), `act` (click, type, select, check, scroll on a ref), `go`.
  The same shape as `browser`'s, so a model learns one, and the presenter's page text format is reused.
- It runs in the tab that owns the follow, through the run's event stream, and answers by a new `/assist` call with the
  page's version. No such tab, or no answer in 10 s: the tool says so and the agent uses `screen`.
- **What is visible.** A pointer that moves to its target, an outline with the agent's name and its few words, rows and
  text it refers to marked as selected, each for long enough to see, then the act. It grows from today's marks
  (`ui.highlight`, the "Assist" tag on filled fields). Reduced motion is respected, and the user's own click or key
  always wins and stops the act.
- **Never in reach**, as today: Assist itself, terminals, password and secret fields, `ai-opt-out` parts (their place is
  named), frames of other sites.

**Writes are the hard part.** In a screen session the server holds a write and makes it an approval. A click in the
user's own page is the user's own request, and nothing holds it.

1. **G1**: `read`, `point` and `go`, with no acts. Useful alone: answers that point at the screen.
2. **G2**: acts that stay in the page (open a menu, a tab, a dialog, type in a field, sort, find). The Save is left to the
   user, or made with `screen`.

**Saves stay manual** (decided): Assist does not send a write from the user's own page. It fills the form, marks the Save
button and leaves the press to the user, or makes the write with `screen`, where it is held for approval. Acts that would
send (a submit button, a row action that posts) are refused in the page with that reason. An act is known as one by the
form and transition it belongs to; when that cannot be told, it counts as one.

*Later, with a review of its own*: an act that sends, its request marked as the agent's, so the server holds the write as it
does for a screen session. To prove first: a request the page makes later because of that click (a timer, a debounce, a
socket) is marked too, or held back.

**Optional**: Settings › General, **How Assist sees screens**: Text (default, the fewest tokens), Page, or Automatic (Text,
and Page for a screen with no TUI template). Measured first: tokens and success of both on the tools component's 26 tasks.

**Tests**: client specs for the outline, the refs after a re-render, and what is out of reach, on one Gallery page; one
acceptance walk.

## H. Screenshots, and where else vision is used

The server's browser passed on Linux and on macOS (M1 Pro, 2026-12-19). On the Mac all three
`presenter_worker` tests ran with no skips. Chromium returned the cropped element and the full light, dark and
phone-width pages with private fields covered, refused an unprovable capture and left no profile behind.
Both `AssistPicture` client checks passed in Chrome. Those simulate the desktop capture. In the installed
Mac app itself, "Share this tab with Assist" opened a picture preview without a screen picker on System home
in process and the edge wizard in sidecar mode.
Cancel left the composer empty. No picture was sent.

A page cannot photograph itself. The ways to get a picture of "the current browser content":

| Way | Gives | Costs |
| --- | --- | --- |
| **The server's Chromium** opens the user's path at their window's size, as the user, under the read fence | Our own screens, with no prompt; works with the tab closed | Not unsaved input, open dialogs or client state; a browser start |
| **The user shares the tab** (`getDisplayMedia`) | The exact pixels | A browser prompt each time; not on most phones |
| **The Desktop app** captures its own window | The exact pixels, no prompt | Desktop only |

- **Recommended**: `page` with `action: "screenshot"` (a ref or the visible part), which uses the Desktop app's capture
  when it is there, else the server's Chromium with the form values and dialogs of the page state put back. "Share this
  tab with Assist" is a button in the composer's attach menu, never something the agent starts. What the result shows
  (the user's tab or a fresh render) is said with the picture.
- The browser worker, `Page.captureScreenshot` and the test client's capture code exist. The new work is a session that is
  the user's and not a presenter profile's. `ai-opt-out` fields are covered in the page before the capture.
- The picture is shown in the step, so the user sees what the agent saw.
- When to look: text first. The prompt says to take a picture for layout, charts, maps, colors or a page whose text does
  not explain it, not at each step.

**In a room or a meeting**
- **The presenter** gets `screenshot` in its `browser` tool: the plan's old AP6
  ([Future-Plans](../Future-Plans.md#assist-presenter)), small once E is built.
- **Assist in a call** sees a shared screen when asked ("Pip, what is the error here?"): one frame of the share's track at
  the request, from the media node, never a running watch. The call shows that Assist looked, a host turns it on as for
  listening, and encrypted calls have none.
- **A chat room**: images sent to Assist in a message that names it, under the room's own rules.

**Elsewhere**, in the order of their worth against their cost:
1. Dev Assist checks its own work: a screenshot of a proposed screen's Preview, light, dark and 390 px, before it says it
   is done.
2. The screenshots a failed client spec leaves, read by Dev Assist (`run_specs` runs no client specs today).
3. Receipts, invoices and scanned documents to fields in the apps: `ec.llm.extract` with an image.
4. Drawings to designs: a photo of a whiteboard, or a mockup, to a Screen Outline (`hemp-outline`).
5. Descriptions of images in Files and Knowledge, for search and alt text.
6. Images in MCP tool results, and Agent Code's `preview_snapshot`, `device_screenshot` and `html_render`.

## Commits and checks

One commit for each numbered step, focused specs with each; the lints, `./moq test-framework` and the `dev-aide` specs at
the end of each part. Each part updates its guide (Assist, Dev-AIDE, Terminal, Ml-Helper, Attack-Surface-AI) in its own
commits. New conf settings get their default in `MoquiDefaultConf.xml`, the XSD and the conf schema. Live model checks and
the D7 set are opt-in agent evals, run when asked.

## Decisions

The user's, 2026-12-15:

- **D1** Scrollback stays at 5000 lines by default.
- **D2** Auto-approve judges every edit, specs and docs too.
- **D3** The always-ask list of auto-approve stays whole for now.
- **D4** Plan mode is for Dev Assist and for Assist, each with its own plan elements (C6). Auto-approve is for Dev Assist
  only.
- **D5** Writes from the user's own page stay manual (G).
- **D6** Live model checks run on Claude Sonnet; local vision is tested on llama.cpp with Qwen4 first, then on our engine.
- **D7** A frame of a shared screen in a call comes from the sharer's own page, not from a decoder in the media node.
- **D8** H's other uses of vision are built, but for descriptions of images in Files and Knowledge (item 5), which wait in
  [Future-Plans](../Future-Plans.md#assist-images-in-files-and-knowledge) (2026-12-16).
- **D9** A plan's approval waits 4 hours by default (a setting of its own), enough for a meeting. The plan outlives it:
  Dev Assist keeps every plan it presents as a file in the plan folder where there is one, so it shows in the git diff,
  and the next message's agent knows of a plan that was not decided. This replaces "a short plan needs no file" in C4.
- **D10** Plans made in plan mode are mostly transient, so they go in a folder of their own by default, by the same rule
  for the framework and every component: `plans/assist/` where there is a `plans/` folder, else `plan/assist/`, made when
  there is neither. A path the user names elsewhere in `plan/` or `plans/` is allowed.
- **D11** Dev Assist deletes the plan's file in the `assist` folder when the plan is complete, unless asked to keep it.
  The delete is a change like any other; the conversation keeps its copy.
- **D12** The evaluation of D7 informs and never blocks: any model configured as the judge may judge, at the user's or the
  administrator's discretion. The first-use dialog, the mode chip and the Models page say what is known of it (passed, did
  not pass, not tested). This replaces "a model that fails may not be bound".
- **D13** Acts in the user's page are an allow list: the framework's own controls on ordinary screens (menus, tabs, sort,
  page, find, plain form fields). What a custom screen's own code handles is pointed at and left to the user. Whiteboards,
  boards, calendars and the like get tools of their own later, which work on their data on the server (a tool that draws),
  with the usual approvals, and not clicks in the page.
