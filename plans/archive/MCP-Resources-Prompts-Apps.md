# MCP prompts, resources and app panels

Status: built 2026-12-11 and archived. MP1 (prompts), MR1 and MR2 (resources: skills, the Constitution, wiki pages,
drive files, report definitions and panels), MA1 (the apps capability, `uiResourceUri`, `structuredContent`, the
report chart panel; the tools cache holds a tool's panel and `tools/list` adds it by the capability, so the cache needs
no key of it) and MA2 (the record card beside `screen`: the page as the text the model read, rather than its fields,
so it shows nothing the model did not and the render's `ai-opt-out` masking holds). Review changes: no
`_meta.ui.domain` (the panel reaches nothing, and a host may refuse a domain that differs from the URL typed), panels
only on read tools, the page exempt from `max-result-bytes`. What is left to check live (the `@`-mention of resources
and a Claude client's reads in Claude Code, the panels in claude.ai and Claude Desktop) is in
[Testing-Needed](../Testing-Needed.md); the server as built is [MCP](../../docs/ai/MCP.md). Before this plan the MCP
server answered `server/discover`, `tools/list` and `tools/call` only. This plan adds the three
other parts of the protocol Claude's clients use from a server: prompts (Claude Code's slash commands), resources
(Claude Code's `@`-mentions, and what MCP Apps are made of) and MCP Apps (`ui://` panels claude.ai and Claude Desktop
render beside a tool's answer). The connections are those of [Connect-Claude](../../docs/ai/Connect-Claude.md): a login
key or OAuth 2.1, each caller with their own permissions.

## 1. Where it starts

- **The server.** `crates/moqui-llm/src/mcp/server.rs` `serve` answers any method but `tools/list` and `tools/call`
  with 404 `-32601`; `discover` declares `capabilities: {"tools": {}}`. The header checks already take `resources/read`
  (`Mcp-Name` is its `uri`) and `prompts/get` (its `name`). There is no SSE and no `subscriptions/listen`.
- **The list cache.** `mcp/tools.rs` keeps each caller's built tool list (`Lists`, `cached`) for `tools-ttl-ms`, keyed
  by the user alone; a read-only OAuth grant's filter runs after the cache. `tools/list` answers `ttlMs` and
  `cacheScope: "private"` and takes no cursor.
- **Reads without a run.** `direct` runs a read tool under the read fence with no `AgentRun` and cuts its answer to
  `max-result-bytes`; `count_hit` counts every method against the `mcp:<method>` tarpit.
- **Skills.** `skills/mod.rs` resolves the skills an audience (user, agent, surface) sees: files, site rows and
  personal rows, a personal skill shadowing the site's unless it is locked, published rows only. Front matter has a
  `kind` (procedure, reference, guide), `sections` and the rest; nothing declares arguments.
- **Content with stable ids and access checks.** Wiki pages (`WikiPage`, `get#WikiPageAccess`,
  `get#PublishedWikiPageText`), drive files (`get#DriveAccess`, `get#Preview`: text, sheet rows, a PNG thumbnail),
  report definitions and panels (`definitions::read`, `list#Definitions`, `preview#Report` as CSV or PNG), the
  Constitution (`get#Constitution`, the `rule` tool). No `moqui://` URI names them; the apps use `moqui://` for deep
  links only.
- **HTML the browser can show alone.** The report print document (`moqui-report` `schedule.rs` `print_document`)
  inlines Vue, Chart.js and the data; `html-print` screens are static. The Assist Vue SFC sandbox (`/assist/sandbox`)
  has an opaque-origin frame, a strict CSP and a message bridge. Every screen answer says `frame-ancestors 'none'`, the
  session cookie is `SameSite=Lax`, and `/mcp` refuses other origins: a page in claude.ai cannot use either.

## 2. Decisions

- **D1 Prompts are procedure skills.** `prompts/list` offers the skills of kind `procedure` that the caller's audience
  sees on the `mcp` surface with the MCP agent; reference and guide skills are resources (D4). Suggested prompts
  (`AgentSuggestedPrompt`) are tied to a page and stay in Assist.
- **D2 Arguments in front matter.** A skill's `arguments` is a map of name to description; a name ending in `?` is
  optional. `prompts/get` fills `{{name}}` in the body and lists the given values the body does not use after it, as
  data.
- **D3 The `moqui://` scheme.** Resources are named `moqui://<kind>/...`, the scheme the desktop and mobile apps take
  for deep links, so one URI can be read by a client and opened by the app. Kinds: `skill`, `constitution`, `wiki`,
  `drive`, `report`. `ui://moqui/<name>` names the app panels, as MCP Apps require.
- **D4 What is listed.** `resources/list` names what a person would attach: the caller's visible skills, the
  Constitution, the 50 wiki pages last changed in spaces the caller may view, the caller's report definitions and the
  50 files of theirs last changed. Everything else is reached by the templates of `resources/templates/list`.
- **D5 One refusal.** A resource the caller may not read and one that is not there answer the same `-32602`. A read
  is cut to `max-result-bytes`; content is the preview a person would see (wiki Markdown, a file's preview, a panel's
  CSV or PNG), never raw stored bytes.
- **D6 Reads for everyone the tools serve.** Prompts and resources are reads: a read-only OAuth grant uses them, the
  tarpit counts them, and nothing writes. The AI opt-out is honoured where the content has one.
- **D7 Apps only for a client that says so.** A tool carries `_meta.ui.resourceUri` only when the request's client
  capabilities name the `io.modelcontextprotocol/ui` extension with `text/html;profile=mcp-app`, and every tool keeps
  its text answer. An admin chooses which exposed tools have a panel (`AgentToolExposure.uiResourceUri`).
- **D8 A panel never reaches the server itself.** Its data come inline in the HTML or in tool results the host relays;
  it calls only app-visible read tools through the host (`tools/call`, with the caller's OAuth, read-only and approval
  rules), opens links only to this server, and has no button that writes (SEC-AI-02). Its CSP names no connect,
  resource or frame domains; its `domain` is the Claude form (the first 32 hex digits of the SHA-256 of the server's
  URL, then `.claudemcpcontent.com`) when `public-url` is set.
- **D9 First panels.** The report chart (the `run#Query` frames as a line, bar or table, Refresh through the bridge)
  and the record card (a detail page's `tui` render as a card, Open in Moqui as a link).

## 3. Design

### 3.1 Shared

- New arms in `server.rs` `serve` for `prompts/list`, `prompts/get`, `resources/list`, `resources/templates/list` and
  `resources/read`, to `mcp/prompts.rs` and `mcp/resources.rs`; `discover` declares `prompts` and `resources` (no
  `listChanged`, no `subscribe`).
- The list cache made generic over what it lists and keyed by the user, the read-only flag and the apps capability.
- Lists page by an opaque cursor (an offset in base64); `ttlMs` from `tools-ttl-ms`, `cacheScope: "private"`.
- The server's instructions (`framework/prompt/mcp.md`) name prompts and resources.

### 3.2 Prompts

- `parse_skill` reads `arguments`; `front_matter_json` keeps it.
- `prompts/list`: each procedure skill as `{name, title, description, arguments: [{name, description, required}]}`.
- `prompts/get {name, arguments}`: one `user` message, a header naming the skill and its `versionNum`, then the body
  with its arguments filled (D2); an unknown name or a missing required argument is `-32602`. A learned skill is no
  prompt; the use is not recorded (`AgentSkillUse` is a run's).
- `completion/complete` is not built (MCP Not yet).

### 3.3 Resources

| Kind | URI template | Content | Check |
|---|---|---|---|
| Skill | `moqui://skill/{name}` (a section `moqui://skill/{name}/{slug}`: clients drop a fragment) | `text/markdown` | the caller's skill index |
| Constitution | `moqui://constitution`, `moqui://constitution/{ruleId}` | `text/markdown` | a signed-in user; an organization's document to its members |
| Wiki | `moqui://wiki/{spaceId}/{+pagePath}{?version}` | `text/markdown`, `lastModified` | `get#WikiPageAccess`, `restrictView`, the AI opt-out |
| Drive | `moqui://drive/{driveId}/{+path}{?version}` | the preview: text, sheet rows as CSV, an image or PDF thumbnail as a PNG blob | `get#DriveAccess`, the path held inside the drive |
| Report | `moqui://report/{definitionId}`, `moqui://report/{definitionId}/{panelId}{?format,from,thru}` | the panel list as Markdown; a panel as CSV or (`format=png`) a PNG blob | `definitions::read` |

`mcp/resources.rs` parses a URI (percent-decoding, no `..`, the kind's own path rules), dispatches to a module per kind
(`mcp/resources/{skill,constitution,wiki,drive,report}.rs`) run as the caller, and answers `{contents: [{uri,
mimeType, text | blob}]}` with annotations (`audience`, `lastModified`, `size`).

### 3.4 Apps

- `AgentToolExposure.uiResourceUri` (entity, System › LLM › Tools, `store#ToolExposure`); the seed sets
  `report_run_query` to `ui://moqui/report-chart`.
- `Listed::to_json` adds `_meta.ui.resourceUri` (D7); a tool result adds `structuredContent`, the service's answer as
  JSON.
- `resources/read` of `ui://moqui/<name>` answers `text/html;profile=mcp-app` with `_meta.ui` (`csp`, `domain`,
  `prefersBorder`), built from `framework/template/mcp-app/`: the panel's HTML, a small bridge runtime (`ui/initialize`,
  the `tool-input` and `tool-result` notifications, `size-changed`, `tools/call` to app-visible tools, `open-link`) and
  Chart.js inlined from `webroot/libs`. Data in the HTML is JSON with `<` escaped.
- The record card is the `screen` tool's panel: the page's `tui` JSON (already masking `ai-opt-out` fields) as a card
  with its title, form fields and the first rows of its lists; Open in Moqui links to the page.

## 4. Phases

| Phase | Work | Tests |
|---|---|---|
| MP1 | The shared work (§3.1) and prompts (§3.2); docs: MCP.md Prompts, the `arguments` key in Assist.md's skills, Connect-Claude.md (`/moqui:<skill>` in Claude Code), Attack-Surface-AI.md | `mcp/tests.rs`: procedure skills of the caller's audience only, a personal skill shadowing a site one, arguments filled, an unknown name and a missing argument refused, a read-only grant listing and getting; a skills parse test for `arguments`; the host it-test over HTTP with authorization on |
| MR1 | Resources' core, URI parsing and templates; skills, the Constitution and wiki pages (§3.3); docs: MCP.md Resources, Attack-Surface-AI.md | per kind; a refused read the same as a missing one; the byte cap; the URI parser (`..`, encoding); the host it-test |
| MR2 | Drive files and report panels (§3.3); the MCP conformance suite's resource scenarios, skipped before | per kind; a PNG blob; a path outside the drive refused; the host it-test |
| MA1 | The apps capability, `uiResourceUri`, `structuredContent`, the `ui://` resources, the bridge runtime and the report chart (§3.4); docs: MCP.md Apps, Connect-Claude.md, Attack-Surface-AI.md, a Testing-Needed row | `_meta.ui` only with the capability; the panel's MIME type, CSP and domain; `structuredContent`; the cache keyed by the capability; a browser test with a host harness page that frames the panel, plays the host's side of the bridge, sees the chart drawn and Refresh call the tool |
| MA2 | The record card (§3.4) | as MA1, and the card shows no `ai-opt-out` field |

Each phase: its focused tests, `cargo test -p moqui-llm --lib`, `cargo test -p moqui-host --test it -- mcp`, the specs
it touches, `cargo lint` and `cargo lint-min`; a fresh review of its commits until what is left is minor. At the end:
`cargo test --workspace --no-fail-fast` and `./moq test-framework`. Live: on a development server, `curl` and headless
Claude Code (`/mcp__moqui__<skill>`); the `@`-mention of resources by hand in Claude Code; the panels in claude.ai and
Claude Desktop with the other checks that need a public server ([Testing-Needed](../Testing-Needed.md#a-public-server-claudeai-and-claude-code-routines)).

## 5. Not in this plan

`subscriptions/listen`, `listChanged` and resource updates (Claude uses neither); `completion/complete` for prompt
arguments; resources and prompts of remote servers in the MCP client; screens and records as resources (the `screen`
and `data` tools read them); panels beyond the two of D9; Moqui as an MCP Apps host (Agent Code's
[06 §4](../agent-code/06-Terminal-Preview-Devices.md)).
