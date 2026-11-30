# LLM, A2A and Assist 2

Status 2026-11-28: the first batch, AS1 to AS11, is built ([§2](#2-phases)); the rest is open. The first plan,
[LLM-A2A-Assist](archive/LLM-A2A-Assist.md), is archived with phases 13.1 to 13.15 built. This one carries what it left
open, checked against the code on Nov 28 (§1). What the review pass should decide is in [§5](#5-for-the-review-pass).

The first plan built the agent runtime (`crates/moqui-llm`): providers and the model registry, durable runs with leases
and a stored event log, server-side screen sessions on the `tui` model, approvals bound to the user and an argument
hash, lazy service tools, skills, the OpenUI and Vue SFC canvases, window accounting and compaction, small-model
support and the evaluation harness, chat-room agent members, triggers and AI tasks, the A2A server and client, the MCP
server and client, the OpenAI-compatible gateway with embeddings, memory and lessons, the TUI pane, and the
Constitution with organization documents. Its design stays the reference for all of these; the guides are
[Assist](../docs/ai/Assist.md), [A2A](../docs/ai/A2A.md), [MCP](../docs/ai/MCP.md), [Gateway](../docs/ai/Gateway.md) and
[Constitution](../docs/ai/Constitution.md). Live and platform checks are in
[Testing-Needed](Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway).

Contents: [1 open items](#1-open-items) · [2 phases](#2-phases) · [3 the Constitution](#3-the-constitution) ·
[4 decisions](#4-decisions-that-wait-on-work) · [5 for the review pass](#5-for-the-review-pass)

## 1. Open items

Each item was checked in the code on Nov 28, 2026, not taken from the earlier lists. Size: small is under about 150
lines in one or two files with no new design; medium is more files or a client and server part; large is a design of
its own. Items an AS phase takes are marked with it.

### Drawer

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Record chips from the server: the drawer draws chips from a message's `chips` map (`segments`, `chipsToMarkdown` in `WebrootAssist.js`), but nothing on the server builds one, so a reference shows as its label | partial | medium | `assist/read.rs`, the core prompt |
| "Let Assist save it" on a hand-off: no call turns a hand-off back into an approval; the drawer offers Skip and waits for the user's Save | not built | medium | `assist/write.rs`, `approval/handoff.rs`, `WebrootAssist.js` |
| "Summarize earlier messages" beside the context meter (AS10) | built | | `assist/write.rs`, `run/step.rs`, `WebrootAssist.js` |
| Approval decisions from the terminal pane over `--server`: `Decider::from_request` takes only a browser request or a terminal render origin, so a key login gets 403 | not built | medium to large (a trusted terminal channel) | `moqui-core/src/screen/gate.rs`, `approval/mod.rs`, the TUI login |
| A language picker for Translate; the history's filters, rename, export and attach; the phone's "View page" pill; `m-rich-text` as the composer | not built | small to medium each | `WebrootAssist.js` ([Assist, the drawer](../docs/ai/Assist.md#the-drawer)) |
| The drawer's labels (`assist.labels` in `WebrootAssist.js`) are English constants that no language pack translates, unlike the chat card's and the Constitution view's (found with AS10) | not built | small | `WebrootAssist.js`, mr-l10n |

### Canvas

| Item | State | Size | Where |
| --- | --- | --- | --- |
| The Wide splitter, Page mode and the phone's Chat and Canvas tabs (the canvas takes the page beside the docked drawer) | not built | medium | `m-assist-canvas` in `WebrootAssist.js` |
| The worker renderer for `vue-sfc`; until it is built, `vue-sfc` stays off for an agent that reads untrusted content (self-navigation and WebRTC put back by a component's own code are only mitigated) | not built | large | `WebrootAssistSandbox.js`, a worker script, `WebrootAssistCanvas.js` |
| The canvas frame does not start in Debian 13's Chromium 156 (Chrome 158 passes): find what the opaque-origin frame refuses there, or name the oldest Chromium the canvases need | open | small to medium | `WebrootAssistSandbox.js` ([Remaining-Work](Remaining-Work.md#tests)) |

### Window, tools and models

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Did-you-mean when the `screen` tool gets a path that is not a screen; the `data` tool already suggests the nearest screens (AS5) | built | | `screen.rs` `check_screen_path`, `tools/screen.rs`, `tools/data.rs` `no_screen` |
| The context length a model server reports (llama.cpp, LM Studio) read by `probe#Model`; today only the configured window is used (AS6) | built | | `services.rs` `probe_model`, `registry.rs`, `System/Llm/Models` |
| An AgentDefinition editor: nothing creates or updates an agent outside seed data, so `canvasDialects` and `constitutionDomains` are set only there (AS4) | built | | `System/Llm/Agents`, `AgentAdminServices` |
| Retention of old runs and conversations: no `clean#AgentData`; only call content (`clean#LlmCallContent`) and push rows (the push thread) are cleaned, so `AgentRun`, `AgentRunEvent`, `AgentConversation` and `AgentRemoteTask` grow without bound | not built | medium | `AgentAdminServices.xml`, `services.rs`, a scheduled job |
| `allow-remote` on services is parsed nowhere; no remote path calls services by name, so it is documentation only (provider calls keep the sim-allow exception on the outbound client) | open | small | `moqui-core` service definition |

### Learning and chat agents

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Lessons proposed from a fail-then-succeed sequence and from repeated Adjust on a canvas; today a lesson comes from `remember` and from a rejection with feedback | not built | medium | `run/step.rs` or `memory.rs`, `assist/canvas.rs` |
| Agent cards in a room's view: `send#AssistCard` puts approvals, questions and replies on room messages, but neither room view (`BasicComms/Chat.qvue`, `Panel/ChatPanel.qvue`) drew them, and the chat's card was shadowed by the drawer's of the same name (AS11: now `m-chat-assist-card`) | built | | `Chat.qvue`, `ChatPanel.qvue` |
| Form questions answered in a room: a card with fields cannot be answered there (`canAnswer` is off when `hasFields`) (AS11; a form with a record field is still answered in Assist) | built | | `chat.rs`, `WebrootChat.js` |
| Feedback from reactions on an agent's message | not built | small to medium | `chat.rs` |
| Manager and worker agents with a shared budget (`AgentRun.parentRunId` is in the entity and read or written nowhere) | not built | large | `run/`, `tools/delegate.rs` |

### A2A server

| Item | State | Size | Where |
| --- | --- | --- | --- |
| An admin screen of A2A tasks, with their push configs and deliveries (AS8) | built | | `System/Llm` |
| CORS for `/a2a` (AS9) | built | | `moqui-host/src/llm/a2a.rs`, the `a2a` conf element |
| OIDC JWT authentication, and with it `openIdConnect` on the card | not built | large | `a2a/mod.rs`, `a2a/card.rs`, the JWKS code of `moqui-host/src/sso.rs` |
| Tenants in the HTTP+JSON paths | not built | medium | `a2a/` |

The `a2a` and `mcp` scopes of `LlmApiClient`, listed as open before, are built (`LlmEntities.xml` `scopes`,
`protocol_client` in `a2a/mod.rs` and `mcp/server.rs`).

### MCP server

| Item | State | Size | Where |
| --- | --- | --- | --- |
| OAuth 2.1 with Moqui as the authorization server (protected resource metadata, JWT validation) | not built | large | `mcp/mod.rs`, new host routes |
| `subscriptions/listen` and `listChanged`; resources and prompts; progress notifications; SSE answers | not built | medium each | `mcp/server.rs` |
| The legacy `initialize` protocol (2025-11-25 and earlier) for older clients | not built | medium | `mcp/server.rs` |
| An approval path for a client that cannot show a URL elicitation (such a client cannot have a write approved) | not built | needs a design | `mcp/tools.rs` |

### Remote clients

| Item | State | Size | Where |
| --- | --- | --- | --- |
| A long remote A2A task as a `RemoteTask` pause resumed by the remote's push (today a delegation waits within its timeout, then cancels) | not built | large | `tools/delegate.rs`, `a2a/client.rs`, a push receiver |
| Per-user OAuth sign-in for remote MCP servers (an admin sets each user's token as a row) | not built | large | `mcp/client.rs`, `remote.rs`, a sign-in screen |
| Form elicitations, a legacy server's in-stream requests, and remote resources and prompts | not built | medium to large | `mcp/client.rs`, `tools/mcp_client.rs` |

### Gateway

| Item | State | Size | Where |
| --- | --- | --- | --- |
| Making a login key for a client in the admin screen, shown once (AS7) | built | | `Gateway/ClientDetail.xml`, `AgentAdminServices` |
| Interrupting a whole call's blocking upstream request when its caller leaves: the call is canceled, but the request's own thread holds the endpoint slot until the model server answers | partial | medium | `provider/pump.rs` |
| Protocol translation (Chat Completions to a Responses or Anthropic Messages model, and back) | not built | large | `gateway.rs` |
| Cluster-wide requests per minute (counted per node in memory) | not built | needs a design | `usage.rs` |
| The legacy `/completions`, files, batches, images, audio and stored-response APIs | not built | medium each | `gateway.rs` |

### Apps

| Item | State | Size | Where |
| --- | --- | --- | --- |
| The skills that replace the Java prompt's Mantle rules (`contact-info`, `address-entry`, `approve-order`, `order-status`, and Marble's `place-sales-order`): mr-mantle and mr-marble have no `skill/` directory | not built | medium | mr-mantle, mr-marble |
| BOSS's design of the drawer, [design-drawers-commons](../runtime/components/addon/mr-boss/plan/design-drawers-commons.md) §1.3, still describes `screen_use` with its browser actions | stale | small | mr-boss |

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

## 3. The Constitution

Revised Nov 28, 2026 (archived plan [§7.10](archive/LLM-A2A-Assist.md#710-constitution)): four groups, the rules
renumbered once in group order, `hold` and `note`, and application notes by domain. What is left:

- The opt-in live-model evaluation of the rules: conflict identification, the two levels, the materiality test, the
  acknowledgement rules and the application notes, in en, es and zh.
- No shipped agent names the `sales` domain, so C11's note is used by no agent yet.
- A customized instance document or an organization's document copied before Nov 28 keeps the old numbering, and
  holds on every rule, until it is reset or edited.
- The Chinese title is 共同准则, where mr-l10n's [Voice](../runtime/components/addon/mr-l10n/docs/Voice.md) lists 宪章
  for Constitution.
- The prompt section grew by about a quarter; the 40-turn conversation at a 32k window now compacts three times, the
  test's ceiling, so the prefix has no room left to grow on a 32k model.
- The Grok anchors' publication and their embedding headers are deployment checks
  ([Testing-Needed](Testing-Needed.md)).

## 4. Decisions that wait on work

- **OAuth for MCP and A2A** (the first plan's question 10): Moqui as the authorization server, and JWTs from an
  external identity provider through the general JWT tooling SSO will need.
- **Vue SFC for agents that read untrusted content** (question 2): only after the worker renderer, with link and
  resource targets kept internal unless the user turns on external ones.
- **Cluster-wide gateway limits** need a shared store; the first plan chose none.

## 5. For the review pass

A proposed split, for the user to change. For the first release: AS1 to AS11; the retention of runs and
conversations; interrupting a blocked upstream call (it holds the slot of a one-slot local server); the canvas frame in
Chromium 156; record chips from the server; "Let Assist save it"; decisions from the terminal pane over `--server`; the
Mantle and Marble skills; BOSS's drawer design brought up to date. After it: the canvas's Wide, Page and phone modes;
the worker renderer; lessons from fail-then-succeed and repeated Adjust; reactions as feedback; manager and worker
agents; the remaining drawer extras; every open A2A, MCP, remote-client and gateway item but AS7 to AS9; and
`allow-remote`.
