# LLM, A2A and Assist 2

Status 2026-12-02: the first batch, AS1 to AS12, is built; the second, AS13 to AS21, is built but for AS21, closed
(kept as a marker); the third, AS22 to AS32, the internal pass before archiving, is built ([§2](#2-phases)). A2A, MCP,
remote clients and the gateway moved to [Future-Plans](../Future-Plans.md#agents-a2a-mcp-remote-clients-and-the-gateway); the rest is after the first release ([§5](#5-for-the-review-pass)). The first plan,
[LLM-A2A-Assist](LLM-A2A-Assist.md), is archived with phases 13.1 to 13.15 built. This one carries what it left
open, checked against the code on Nov 28 (§1). What the review pass should decide is in [§5](#5-for-the-review-pass).

The first plan built the agent runtime (`crates/moqui-llm`): providers and the model registry, durable runs with leases
and a stored event log, server-side screen sessions on the `tui` model, approvals bound to the user and an argument
hash, lazy service tools, skills, the OpenUI and Vue SFC canvases, window accounting and compaction, small-model
support and the evaluation harness, chat-room agent members, triggers and AI tasks, the A2A server and client, the MCP
server and client, the OpenAI-compatible gateway with embeddings, memory and lessons, the TUI pane, and the
Constitution with organization documents. Its design stays the reference for all of these; the guides are
[Assist](../../docs/ai/Assist.md), [A2A](../../docs/ai/A2A.md), [MCP](../../docs/ai/MCP.md), [Gateway](../../docs/ai/Gateway.md) and
[Constitution](../../docs/ai/Constitution.md). Live and platform checks are in
[Testing-Needed](../Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway).

Contents: [1 open items](#1-open-items) · [2 phases](#2-phases) · [3 the Constitution](#3-the-constitution) ·
[4 decisions](#4-decisions-that-wait-on-work) · [5 for the review pass](#5-for-the-review-pass)

## 1. Open items

Each item was checked in the code on Nov 28, 2026, not taken from the earlier lists. Size: small is under about 150
lines in one or two files with no new design; medium is more files or a client and server part; large is a design of
its own. Items an AS phase takes are marked with it.

### Drawer

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Record chips from the server: the drawer draws chips from a message's `chips` map (`segments`, `chipsToMarkdown` in `WebrootAssist.js`), but nothing on the server builds one, so a reference shows as its label (AS16, built) | built | medium | `assist/read.rs`, the core prompt |
| "Let Assist save it" on a hand-off: no call turns a hand-off back into an approval; the drawer offers Skip and waits for the user's Save (AS17, built) | built | medium | `assist/write.rs`, `approval/handoff.rs`, `WebrootAssist.js` |
| "Summarize earlier messages" beside the context meter (AS10) | built | | `assist/write.rs`, `run/step.rs`, `WebrootAssist.js` |
| Approval decisions from the terminal pane over `--server`: `Decider::from_request` takes only a browser request or a terminal render origin, so a key login gets 403 (AS18, built) | built | medium to large (a trusted terminal channel) | `moqui-core/src/screen/gate.rs`, `approval/mod.rs`, the TUI login |
| A language picker for Translate (AS23); the history's filters, rename, export and attach (AS24); the phone's "View page" pill (AS25); `m-rich-text` as the composer (closed Dec 2: the textarea stays, since the agent reads plain text and Markdown) | built | small to medium each | `WebrootAssist.js` ([Assist, the drawer](../../docs/ai/Assist.md#the-drawer)) |
| The drawer's labels (`assist.labels` in `WebrootAssist.js`) are English constants that no language pack translates, unlike the chat card's and the Constitution view's (found with AS10; AS22) | built | small | `WebrootAssist.js`, mr-l10n |

### Canvas

| Item | State | Size | Where |
| --- | --- | --- | --- |
| The Wide splitter, Page mode and the phone's Chat and Canvas tabs (the canvas takes the page beside the docked drawer; AS26: tabs, Page and a Wide border, no swap of sides) | built | medium | `m-assist-canvas` in `WebrootAssist.js` |
| The worker renderer for `vue-sfc`; until it is built, `vue-sfc` stays off for an agent that reads untrusted content (self-navigation and WebRTC put back by a component's own code are only mitigated) (closed Dec 2: `vue-sfc` stays off for an agent that reads untrusted content, refused at save by AS27; the sandboxHost frame keeps navigations on the site) | closed | large | `WebrootAssistSandbox.js`, a worker script, `WebrootAssistCanvas.js` |
| The canvas frame does not start in Debian 13's Chromium 156 (Chrome 158 passes): find what the opaque-origin frame refuses there, or name the oldest Chromium the canvases need (AS15, fixed: the origin check refused its `Origin: null` script loads) | built | small to medium | `moqui-core/src/web/mod.rs` |

### Window, tools and models

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Did-you-mean when the `screen` tool gets a path that is not a screen; the `data` tool already suggests the nearest screens (AS5) | built | | `screen.rs` `check_screen_path`, `tools/screen.rs`, `tools/data.rs` `no_screen` |
| The context length a model server reports (llama.cpp, LM Studio) read by `probe#Model`; today only the configured window is used (AS6) | built | | `services.rs` `probe_model`, `registry.rs`, `System/Llm/Models` |
| An AgentDefinition editor: nothing creates or updates an agent outside seed data, so `canvasDialects` and `constitutionDomains` are set only there (AS4) | built | | `System/Llm/Agents`, `AgentAdminServices` |
| Retention of old runs and conversations: no `clean#AgentData`; only call content (`clean#LlmCallContent`) and push rows (the push thread) are cleaned, so `AgentRun`, `AgentRunEvent`, `AgentConversation` and `AgentRemoteTask` grow without bound (AS13, built) | built | medium | `AgentAdminServices.xml`, `services.rs`, a scheduled job |
| `allow-remote` on services is parsed nowhere; no remote path calls services by name, so it is documentation only (provider calls keep the sim-allow exception on the outbound client) (AS21: kept as a marker) | closed (marker) | small | `moqui-core` service definition |

### Learning and chat agents

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Lessons proposed from a fail-then-succeed sequence and from repeated Adjust on a canvas; today a lesson comes from `remember` and from a rejection with feedback (AS28) | built | medium | `run/step.rs` or `memory.rs`, `assist/canvas.rs` |
| Agent cards in a room's view: `send#AssistCard` puts approvals, questions and replies on room messages, but neither room view (`BasicComms/Chat.qvue`, `Panel/ChatPanel.qvue`) drew them, and the chat's card was shadowed by the drawer's of the same name (AS11: now `m-chat-assist-card`) | built | | `Chat.qvue`, `ChatPanel.qvue` |
| Form questions answered in a room: a card with fields cannot be answered there (`canAnswer` is off when `hasFields`) (AS11; a form with a record field is still answered in Assist) | built | | `chat.rs`, `WebrootChat.js` |
| Feedback from reactions on an agent's message (AS29) | built | small to medium | `chat.rs` |
| Manager and worker agents with a shared budget (`AgentRun.parentRunId` is in the entity and read or written nowhere) (AS30) | built | large | `run/`, `tools/delegate.rs` |

### A2A server, MCP server, remote clients and the gateway

Built here: the A2A tasks screen (AS8), CORS for `/a2a` (AS9), a gateway client's key shown once (AS7) and the
interrupt of a blocked upstream call (AS14). What is open moved to
[Future-Plans](../Future-Plans.md#agents-a2a-mcp-remote-clients-and-the-gateway) on Dec 2, 2026.

### Apps

| Item | State | Size | Where |
| --- | --- | --- | --- |
| The skills that replace the Java prompt's Mantle rules (`contact-info`, `address-entry`, `approve-order`, `order-status`, and Marble's `place-sales-order`): mr-mantle and mr-marble have no `skill/` directory (AS19, built as `contact-info`, `address-entry`, `approve-placed-order`, `change-order-status` and `place-sales-order`) | built | medium | mr-mantle, mr-marble |
| BOSS's design of the drawer, [design-drawers-commons](../../runtime/components/addon/mr-boss/plan/design-drawers-commons.md) §1.3, still describes `screen_use` with its browser actions (AS20, brought up to date) | done | small | mr-boss |

Built since the first plan listed them: Mantle's active-organization user-facts provider
(`mantle.party.UserFactServices.get#OrganizationFacts`, Nov 13), BOSS's skills, alias list and tool exposures, and
the Constitution's organization provider and BOSS Admin screen (Nov 7).

## 2. Phases

The first batch, chosen Nov 28, 2026. Each phase is its own commit in each repository it touches.

| Phase | What | Repositories | State |
| --- | --- | --- | --- |
| AS1 | The Constitution's reading views show groups and levels | mr-moqui, mr-boss, mr-l10n | built Nov 28 |
| AS2 | System › Constitution › Edit edits groups, levels and application notes | mr-moqui, mr-l10n | built Nov 28 |
| AS3 | BOSS Admin › Settings › Constitution edits them too | mr-boss | built Nov 28 |
| AS4 | System › LLM › Agents, the AgentDefinition editor | mr-moqui, mr-boss, mr-l10n | built Nov 28 |
| AS5 | Did-you-mean for a screen path that is not a screen | mr-moqui | built Nov 28 |
| AS6 | `probe#Model` reads the context length the server reports | mr-moqui, mr-l10n | built Nov 28 |
| AS7 | A gateway client's login key made in the admin screen, shown once | mr-moqui, mr-boss, mr-l10n | built Nov 28 |
| AS8 | System › LLM › A2A Tasks | mr-moqui, mr-boss, mr-l10n | built Nov 28 |
| AS9 | CORS for `/a2a` | mr-moqui | built Nov 28 |
| AS10 | Summarize earlier messages, on the next run | mr-moqui | built Nov 28 |
| AS11 | Agent cards in rooms, and form questions answered there | mr-moqui, mr-l10n | built Nov 28 |
| AS12 | Agent security granularity: the Settings dialog and terminal overlay turn tools, permissions and authorizations off for agents (drawer and terminal runs narrowed); `discover`; prompts and refusals that say what is off or what would grant it | mr-moqui | built Nov 30 |
| AS13 | Retention of runs and conversations (`clean#AgentData`) | mr-moqui | built Dec 1 |
| AS14 | Interrupting a blocked upstream call: the connection closed on cancel, so the endpoint slot is freed | mr-moqui | built Dec 2 |
| AS15 | The canvas frame in Chromium 156: fixed, or the oldest Chromium named | mr-moqui | built Dec 2 |
| AS16 | Record chips from the server | mr-moqui | built Dec 1 |
| AS17 | "Let Assist save it" on a hand-off | mr-moqui | built Dec 1 |
| AS18 | Decisions from the terminal pane over `--server`, with a sign-in ticket | mr-moqui | built Dec 1 |
| AS19 | The Mantle and Marble skills | mr-mantle, mr-marble | built Dec 2 |
| AS20 | BOSS's drawer design brought up to date | mr-boss | built Dec 2 |
| AS21 | `allow-remote`: kept as a compatibility marker that nothing reads | mr-moqui | closed Dec 1 |
| AS22 | The drawer's labels in the l10n catalog, with es and zh | mr-moqui, mr-l10n | built Dec 2 |
| AS23 | A language picker for Translate | mr-moqui | built Dec 2 |
| AS24 | The history: filters, rename, export and attach | mr-moqui | built Dec 2 |
| AS25 | The phone's "View page" pill | mr-moqui | built Dec 2 |
| AS26 | The canvas's phone tabs, Page mode and the Wide border | mr-moqui | built Dec 2 |
| AS27 | `vue-sfc` refused for an agent that reads untrusted content | mr-moqui | built Dec 2 |
| AS28 | Lessons from fail-then-succeed and from a repeated Adjust | mr-moqui | built Dec 2 |
| AS29 | Reactions as feedback (`AgentScore`) | mr-moqui | built Dec 2 |
| AS30 | Manager and worker agents with a shared budget | mr-moqui | built Dec 2 |
| AS31 | The Constitution's sales notes from the app's screens | mr-moqui, mr-marble, mr-boss | built Dec 2 |
| AS32 | A compact Constitution for small windows, and the `rule` tool | mr-moqui, mr-l10n | built Dec 2 |

The second batch, AS13 to AS21, was chosen Dec 1, 2026: §5's first-release list and `allow-remote`. AS13, AS14,
AS15, AS19, AS20 and AS21 touch separate files; AS16, AS17 and AS18 share the drawer, its guide and `approval/mod.rs`,
so they go in that order.

The third batch, AS22 to AS32, was chosen Dec 2, 2026: the internal parts left before archiving this plan (the drawer,
the canvas, learning and the Constitution); the protocol items moved to Future-Plans. AS22, AS24, AS25 and AS26 share
`WebrootAssist.js`; AS28 and AS30 share `run/step.rs`; AS27 and AS30 share `agent_admin.rs`; AS31 and AS32 share the
Constitution's code: each pair goes in order. AS23 and AS29 stand alone.

As built, where it differs from the phase text below: AS4's run-as and chat users other than the caller need
`ADMIN_LOGIN_AS` and an account holding nothing the caller lacks (a trigger may run as any agent's service user), and
`instructionsLocation` is a component's Markdown file only; AS7's key for another account follows the same rule
(`moqui_core::user::get_scoped_key_for`) and needs a recent sign-in; AS9's preflight from an unlisted origin is 403;
AS10's summary keeps the last three user turns and does nothing for a shorter conversation; AS11 found the chat card
shadowed by the drawer's `m-assist-card` and renamed it `m-chat-assist-card`. AS10's `summarize` call was not in `CALLS`
nor `assist.xml` until AS12 (it was unreachable). AS12 also found and fixed two older holes: the canvas read proxy and
mutations, and the drawer's app prompts, ran inside the authorization-disabled `call#Drawer` without checking the
user's authorization; its Settings labels are English constants like the rest of the drawer's. The live round on Claude
Haiku (Nov 30) kept an authorization turned off as that one grant (the user's decision: the System screens a BOSS admin
app mounts still open under its own grant; `discover` says so on a ready line, and Settings and the drawer prompt say
what off means), named the user's groups in the summary, mapped a person's words for a change to the verbs names use,
and led to fixes outside AS12: search's phrase aliases, `data`'s `_from`/`_thru` bounds, the screen tool's unchanged
press and its find retry, the saved values of an edited approval, Dev Assist's site component, and a bounded check of
untrusted text (`moqui_core::script::untrusted`) for the dev tools. Not checked in a browser: the new
screens, the drawer's Summarize, the room card and its form (Testing-Needed).

**AS1 Reading views.** The reading service (`reading_view`, `constitution/services.rs`) returns the groups and each
rule's group and level (`hold` when the rule names none). `m-constitution-view` (`WebrootConstitution.js`), which
System › Constitution › Rules, the drawer's Rules pane and BOSS's screen share, draws a heading where the group changes
and a Hold or Note badge with its meaning; the Rules screen's tui and text modes write the same.

**AS2 System edit forms.** New edits in `constitution/edit.rs`, which both editors reach through
`edit#ConstitutionDocument`: `setRuleOptions` (a rule's group and level; empty removes the key), `setApplication` and
`removeApplication` (a domain's note in a locale; the whole note), `addGroup`, `setGroupTitle`, `moveGroup` and
`removeGroup` (a new group takes the next unused `G01`; a removed group is cleared from its rules). Moving a group
reorders the list only: headings follow rule order.

**AS3 BOSS edit forms.** The same forms in mr-boss `screen/Admin/Settings/Constitution.xml`, for an organization's
document.

**AS4 Agents editor.** `System/Llm/Agents` (list and detail) over a new `AgentAdminServices.store#AgentDefinition`
(`AgentAdmin`), which checks what the runtime parses: surfaces, tier, reasoning level, canvas dialects, Constitution
domains, the role group and users, budgets, `a2aSkillsJson`. Naming `vue-sfc` saves with a warning that the worker
renderer is not built. A system agent can be edited (a seed reload restores it); an agent is disabled, not deleted.
BOSS's Agents home links the screens.

**AS5 Did-you-mean for screen paths.** The `screen` tool answers a path that is not a screen with the nearest screens of
the user's menus, as the `data` tool does.

**AS6 Reported context length.** `probe#Model` asks an OpenAI-compatible server for the context it runs with; Models
shows it beside the configured window, warns when the configured one is larger, and can store it on the model.

**AS7 Gateway client key.** Make a key on a client's screen, returned once. A login key signs in as its user anywhere,
so the service makes one for the caller's own user, or for another user only with user administration as well as
`AgentAdmin`.

**AS8 A2A tasks.** The runs of the `a2a` surface as tasks, with their push configs and deliveries, linking to the run
and its cancel; content shown under `get#AgentAuditView`'s rules.

**AS9 CORS for `/a2a`.** A new `a2a@allow-origins` (exact `https` origins, empty by default): a preflight is answered
and a listed origin gets `Access-Control-Allow-Origin` with `Vary: Origin` and no credentials header. The public card
allows any origin.

**AS10 Summarize earlier messages.** The drawer's button sets a flag on the conversation; the next run compacts before
its first call whatever the watermark, so a compaction stays inside a run (its lease, budget and call log). The drawer
says so, with Undo.

**AS11 Agent cards in rooms, and form questions.** The room views draw `m-assist-card` for a message with a card, so a
room shows an agent's approvals, questions and replies; then a question's fields are drawn for the person who asked
and posted through the room's answer path, validated as the drawer's are, a secret field never in a room.

**AS13 Retention.** `AgentAdminServices.clean#AgentData`, run daily by `clean_AgentData_daily`, with
`llm-facade/retention` `run-days="90"` and `conversation-days="365"` (0 keeps). It deletes a conversation whose last
message is older than its days and whose active run has ended, with its runs, their steps, events, inputs, tool calls,
approvals, questions, hand-offs, push rows, remote tasks and artifacts, and its messages and their files, one
conversation a transaction (a failed one is logged and the rest go on), within `maxSeconds`. Runs with no conversation
go the same way after their own days. Kept: the audit log, lessons, memory, skill uses, `LlmCall` and usage, and runs
an evaluation cites; their references to a deleted run stay as they are.

**AS14 Interrupting a blocked upstream call.** The provider's request goes out on an abortable open in `moqui-lib`
(the async client, raced against the call's cancel token), so a cancel closes the connection: the model server stops
the task and the endpoint slot is freed at once rather than when the server answers.

**AS15 The canvas frame in Chromium 156.** Reproduced in the `localhost/moqui-build` image, then either fixed or the
oldest Chromium the canvases need named in the guide, with the canvas saying so in place of its render timeout.

**AS16 Record chips.** `search` writes a hit of a palette source that names its record as `[[record:Entity:id|title]]
→ /apps/...`. The model is told to write a record a tool wrote that way; the reply's chips (`{"Entity:id": {label,
url}}`) are built only for records a tool result in the window named with a path, stored in the message's metadata,
returned by the conversation read and sent live as `answer.chips`. A `data` list names no entity (the `tui` form-list
carries none), so its rows stay links; naming it would need the entity in the `tui` render.

**AS17 Let Assist save it.** A drawer call `returnHandoff` turns a watched hand-off back into its approval (approval
Handed Off → Approved, watch → Returned) for the user it was handed to, and the run resumes and saves what the agent
proposed under the stored hash. The card says that edits made in the page are not used.

**AS18 Terminal decisions over `--server`.** A key-signed terminal asks for the password (and code) once and gets a
ten-minute ticket bound to the user and that key; a decision or Skip that carries it is the terminal's (`Tui`).
Without it, or with another user's or key's, a key login stays a program's.

**AS21 `allow-remote`.** Proposed: an explicit `allow-remote="false"` refused by a REST resource and by an agent tool
exposure. Checked first (Dec 1): 4175 services say `false`, as Java's habit marks a service not for its JSON-RPC and
XML-RPC dispatchers (Java's REST never read it); 15 REST resources (mr-mantle's prices, `moqui.rest.xml`'s
`send#Email`, `create#UserAccount`, `update#Password` and the dev tools' artifacts) and 21 of BOSS's seeded agent tool
exposures (`get#MyBalances`, `find#Opportunities`, Insights' queries) name one, so enforcing it would break them. The user
decided (Dec 1) to keep it as a marker: nothing reads it, as `Attack-Surface-Web.md` and the XSD say, and each remote
path (a REST file, an agent tool exposure, a transition) is its own control.

**AS22 The drawer's labels.** `start()` localizes `assist.labels` once through the l10n catalog (`moqui.l10n.localize`,
as the chat card's `localizeTree`), keeping the English in `assist.labelsEn`; the strings go into mr-l10n's es and zh
webroot data with their `{placeholders}` kept.

**AS23 Translate's language.** The proposal of a Translate (`m-rich-text`'s text action) has a language select (the
user's language first, then the languages `prompt::language_name` names) and Translate again; `text_action` takes only
a code from that list.

**AS24 The history.** Filter chips (All, This record, Running, Waiting) and paging over `read::conversations`; drawer
calls `renameConversation` (the title), `exportConversation` (a Markdown transcript of the redacted lines the audit
view uses: turns, answers, approvals and decisions, no reasoning) and `attachConversation` (the page's record), each
for the conversation's own user.

**AS25 View page.** Below 600 px, a hand-off or an applied navigation folds the drawer into a bottom bar with the
status, and for a hand-off Let Assist save it and Skip; a tap opens it again.

**AS26 Canvas modes.** The canvas is never moved between parents (its frame would reload): below 600 px Chat and
Canvas tabs switch with `v-show`; Open in page collapses the drawer to a header strip; a draggable border between the
canvas and the drawer sets the drawer's width. No swap of sides.

**AS27 `vue-sfc` and untrusted content.** Saving an agent that names `vue-sfc` while its tools reach external content
(remote A2A and MCP tools, inbound mail, web reads) is refused, where it was warned; seed data so made is logged at
load. This replaces the worker renderer; the guide's residual risks are rewritten for the sandboxHost frame.

**AS28 Lessons from what happened.** A write that fails, then succeeds on the same anchor in the same turn, proposes a
lesson worded by a template from the error and the changed arguments. Each canvas Adjust is kept in its message's
metadata; a similar correction by the same user on a second canvas proposes a lesson on the canvas's skill or screen.
Both under the memory gate, as `AglProposed`; a lesson's `useCount` counts its uses.

**AS29 Reactions.** A 👍 or 👎 on an agent's reply in a room, by any member, is one `AgentScore` per user and run (1 or
0, scorer `user-feedback`); removing it removes the score; the drawer's thumbs write the same.

**AS30 Workers.** `AgentDefinition.allowedWorkers` names the agents a manager may call, each a lazy tool
`agent__<id>`. The call starts a child run (`parentRunId`, the parent's conversation, no messages in its thread) and
pauses the parent until the child ends; the child's caps are the parent's remaining ones within its own agent's, and
its spend is charged to the parent; it runs as the requester narrowed by its agent's role group, and its approvals and
questions are decided in the parent's conversation. One level only; canceling the parent cancels the child.

**AS31 The sales notes.** `AgentScreenDomain` maps a screen path prefix to a Constitution domain (Marble's and BOSS's
order and customer screens to `sales`); a conversation stores its domains at its start, its agent's and its screen's,
and its prefix carries those notes.

**AS32 A compact Constitution.** Below `llm-facade/constitution@compact-below-tokens` the prefix carries each rule's id,
title and level with the instructions, and the core tool `rule` reads a rule's text and notes from the run's snapshot;
the 40-turn 32k test keeps a set headroom.

As built for the third batch, where it differs: AS27 checks seed data where a run starts, not at load (a run of an
agent that names `vue-sfc` and reads others' content gets no Vue SFC canvases, with an error naming the agent once);
AS30's worker tool is a READ that may pause, and a worker's catalog still lists `agent__` tools, refused when called
("a worker's run calls no workers"); its approvals and questions are cards of the manager's conversation through `GET
conversation` and `worker.waiting`; AS32's `rule` is a lazy tool (`run_tool`), so it costs no tool-list tokens, and the
compact section is about a third of the whole. AS22 to AS26 were looked at in a browser only where no model was needed
(the history's chips, the pill and the Canvas tab's bar at 375 px); the canvas's Page and Wide need a canvas
([Testing-Needed](../Testing-Needed.md)).

As built, where it differs: AS16's `data` lists name no entity (the `tui` form-list has none), so only `search` hits
give chips; AS17 and AS18 are one commit (they share the decider and the call list); a decider ticket is held in the
node's memory, so a client sent to another node confirms again. AS14 sends on the async client from a `moqui-lib`
runtime thread, the caller checking a `moqui_lib::sync::Abort` every 100 ms (the call's cancel, or the step thread no
longer listening); an installed `HttpSender` and the fixtures answer whole and ignore it. AS15 was not the frame's CSP
or sandbox: Chromium 156 sends `Origin: null` with the opaque frame's script, style and font loads, which the origin
check refused (Chrome 158 sends none); a `no-cors` GET or HEAD from `null` now goes on with no CORS headers
(`web::opaque_no_cors_read`), so no oldest Chromium is named. AS19's Mantle skills are named `approve-placed-order` and
`change-order-status`, with `aliases.json` and a retrieval set in each repository. AS20 left §20's decided row of the
BOSS design, which still has the canvas rendered in the drawer, as it was.

## 3. The Constitution

Revised Nov 28, 2026 (archived plan [§7.10](LLM-A2A-Assist.md#710-constitution)): four groups, the rules
renumbered once in group order, `hold` and `note`, and application notes by domain. What is left:

- The opt-in live-model evaluation of the rules: conflict identification, the two levels, the materiality test, the
  acknowledgement rules and the application notes, in en, es and zh.
- No shipped agent names the `sales` domain, so C11's note is used by no agent yet: AS31 takes it from the app's
  screens.
- A customized instance document or an organization's document copied before Nov 28 keeps the old numbering, and
  holds on every rule, until it is reset or edited: decided Dec 2 to document it only (the Constitution guide and the
  upgrade notes).
- The Chinese title is 共同准则, where mr-l10n's [Voice](../../runtime/components/addon/mr-l10n/docs/Voice.md) lists 宪章
  for Constitution: decided Dec 2 to keep it (rules people share, not a legal charter); Voice names it (AS32) and a
  native reader checks it ([Testing-Needed](../Testing-Needed.md)).
- The prompt section grew by about a quarter; the 40-turn conversation at a 32k window now compacts three times, the
  test's ceiling, so the prefix has no room left to grow on a 32k model: AS32.
- The Grok anchors' publication and their embedding headers are deployment checks
  ([Testing-Needed](../Testing-Needed.md)).

## 4. Decisions that wait on work

- **Vue SFC for agents that read untrusted content** (question 2): decided Dec 2, never; the worker renderer is not
  built, and saving such an agent is refused (AS27). Link and resource targets stay internal unless the user turns on
  external ones, as built.
- OAuth for MCP and A2A and cluster-wide gateway limits moved to
  [Future-Plans](../Future-Plans.md#agents-a2a-mcp-remote-clients-and-the-gateway).

## 5. For the review pass

Decided Dec 1, 2026: the first release takes AS1 to AS21 ([§2](#2-phases)). Decisions from the terminal pane use a
sign-in ticket; retention keeps runs with no conversation 90 days and conversations 365.

Decided Dec 2, 2026: the internal pass AS22 to AS32 before this plan is archived. The language picker is a select in
the Translate proposal; the history's attach binds a conversation to the page's record; the pill folds by itself; the
composer stays a textarea; the canvas modes are tabs, Page and a Wide border; the worker renderer is replaced by a
refusal; a lesson comes from a failed then successful write in one turn (template-worded) and from a similar Adjust on
a second canvas; any member's 👍/👎 is an `AgentScore`; workers are child runs that pause their manager, with the
remaining caps charged back, the requester narrowed, and approvals in the manager's conversation; the sales notes come
from the app's screens; a small window gets a compact Constitution. The A2A, MCP, remote-client and gateway items are
in [Future-Plans](../Future-Plans.md#agents-a2a-mcp-remote-clients-and-the-gateway).
