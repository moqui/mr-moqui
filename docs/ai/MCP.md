# MCP: the tool server

Moqui serves its tools to AI agents and coding assistants over the Model Context Protocol, version 2026-07-28: the
read tools `screen`, `search`, `data`, `skill` and `discover`, and the services an admin exposes, each as the signed-in user with
that user's permissions. A read runs at once under the read fence; every write waits for its human owner, who approves
or rejects it in Moqui through a link the MCP client shows (a URL elicitation in a multi round-trip request, MRTR),
and the client's retry runs it once. The MCP client can never approve. The design is
[plans/archive/LLM-A2A-Assist.md](../../plans/archive/LLM-A2A-Assist.md) (4.16, D10, 4.3, 4.6, 4.8, 9 "Approvals"). As of Oct 22, 2026
(13.11 built; the client, [Calling remote MCP servers](#calling-remote-mcp-servers), 13.12).

The code: `crates/moqui-llm/src/mcp/` (`mod.rs` the codes, conf and identity, `server.rs` the transport, its checks,
`server/discover` and the public documents, `tools.rs` `tools/list` and `tools/call` over the tool registry and the run
model, `state.rs` the `requestState`, `oauth/` [OAuth](#oauth)) and the host adapter `crates/moqui-host/src/llm/mcp.rs`. Tests:
`crates/moqui-llm/src/mcp/tests.rs` (the state, the header checks, discover, the tool list, reads, a write through
its approval on the in-memory database) and `crates/moqui-host/tests/it/mcp.rs` (over HTTP on embedded Postgres, the
owner deciding in a browser session, and the official SDK's smoke script, below). The shapes were checked against the
published 2026-07-28 specification (transport, MRTR, discovery, tools, caching, elicitation and the schema reference)
and the `mcp` Python SDK 2.3.0 client.

## Turning it on

The server is off by default; while it is off `/mcp` and its documents answer 404.

```xml
<llm-facade>
    <mcp server-enabled="false" protocol-version="2026-07-28" tools-ttl-ms="300000" agent="mcp"
            public-url="" trust-forwarded-headers="false" request-state-key=""
            approval-wait-seconds="20" max-direct-tools="40" turn-minutes="30" turn-replies="3"/>
</llm-facade>
```

- `moqui_conf__llm_facade__mcp__server_enabled=true` turns it on. A caller needs the `McpServerUse` and `AgentUse`
  permissions, which the seed group `AGENT_MCP_USERS` grants ([Connect-Claude](Connect-Claude.md) for Claude's clients).
- `agent` names the `AgentDefinition` that bounds the tools: it must serve `mcp` and have `exposeMcp="Y"` (the seed's
  `mcp` agent does). Its `AgentToolPolicy` rows are the server's allowlist and its role group the MCP role group, kept
  apart from the assistant's; what a caller gets is their own authority ∩ that role group ∩ that policy (plan 4.3). The
  agent has no model: nothing is generated on the server.
- A service becomes a tool with an `AgentToolExposure` row whose `exposeMcp="Y"` (System › LLM › Tools); `exposeAssistant`
  is the drawer's, separately. The framework's seed exposes a starter set of chat and report reads
  ([Connect-Claude](Connect-Claude.md#turning-on-the-server)). The row's `title` and `description` are what MCP clients show and models read, so an
  admin renames a tool for local terms there; each edit moves `lockVersion` on, which `tools/list` gives as
  `_meta["org.moqui/lockVersion"]`.
- `request-state-key` (standard base64, 32 bytes or more) signs the `requestState` of a write waiting for its approval;
  without it a key derived from `webapp-list/webapp[webroot]/session-config@cookie-key` (which a cluster has, so every node checks every state), and on a
  single node without either a random key of the process (a waiting write must then be retried before a restart).
- `public-url` is the base URL of the approval links and the documents; without it the request's scheme and `Host`, and
  a believed proxy's forwarded headers only with `trust-forwarded-headers="true"`, as A2A takes them.
- `approval-wait-seconds` is how long a retry of a call whose approval is still pending waits for the decision; a
  write handed off with Edit in screen counts as pending until the user's own save (or its abandonment).
- `tools-ttl-ms` is the freshness hint of `tools/list` and `server/discover`, and how long the server keeps a caller's
  built tool list (what a call runs is checked again as it runs).
- `call-timeout-seconds` and `client-enabled` are the MCP client's (13.12).
- `turn-minutes` and `turn-replies` bound a remote chat member's turn ([Remote chat members](#remote-chat-members)), read
  on each call.

## Authentication

`Authorization: Bearer <login key>`, the `api_key` or `login_key` header, or HTTP Basic with an app password (or a
login key as the password); never the account password. Credentials are taken only over TLS, a believed proxy's https
or loopback (403 otherwise). Without valid credentials the answer is 401 with
`WWW-Authenticate: Bearer realm="mcp", Basic realm="mcp"` and the JSON-RPC code `-31401`; a user without the
permissions is 403 (`-31403`). When an `LlmApiClient` row with the `mcp` scope names the credential, one such row of the
user's must not be disabled and, limited to agents (`limitAgents`), name the MCP agent (`LlmApiClientAgent`) (403 otherwise); a credential no row with
the `mcp` scope names (none, or rows for the gateway or A2A only, as a developer's key with a gateway row) is
bounded by its user's permissions alone. A refused login counts for web protection. `server/discover` needs no
credentials. A refused Bearer token's 401 adds `error="invalid_token"` (RFC 6750), and with [OAuth](#oauth) on every
401 names `resource_metadata="<base>/.well-known/oauth-protected-resource/mcp"` (RFC 9728), which is how a client
such as claude.ai finds where to sign in.

## OAuth

With `oauth-enabled`, Moqui is the OAuth 2.1 authorization server of its own `/mcp`, so a client that signs each person
in (claude.ai's custom connectors, and so Claude Duet and Cowork; [Connect-Claude](Connect-Claude.md#claudeai-custom-connectors))
connects with that person's account and permissions. The code is `crates/moqui-llm/src/mcp/oauth/` (`clients.rs`, `consent.rs`, `token.rs`), tested in
`mcp/oauth/tests.rs` and over HTTP by the proof spec `framework/test/proofs/V10OAuth.spec.js`
([V10](../security/proofs/V10-OAuth-and-OIDC.md)).

```xml
<mcp server-enabled="true" oauth-enabled="false" oauth-access-minutes="60" oauth-refresh-days="30"
        oauth-code-seconds="60" oauth-registration="open" oauth-redirect-hosts="claude.ai"
        oauth-require-dpop="false" oauth-require-client-key="false"/>
```

- `oauth-enabled` (`moqui_conf__llm_facade__mcp__oauth_enabled=true`) serves it, read on each request; off, or with the
  server off, every route below answers 404.
- `oauth-access-minutes`: an access token's life. `oauth-refresh-days`: a grant's hard end, counted from the code's
  exchange and not moved by a refresh; the person connects again after it. `oauth-code-seconds`: how long a code waits
  for its exchange (at most 600).
- `oauth-registration`: `open` takes registered clients and Client ID Metadata Documents, `cimd-only` metadata documents
  alone, `off` no new client.
- `oauth-redirect-hosts`: the hosts, comma separated, a client's https redirect URI may name, `claude.ai` by default;
  empty for none. A redirect URI to loopback (`127.0.0.1`, `[::1]`, `localhost`, http or https: Claude Code and other
  clients on the person's own computer) is always taken.
- `oauth-require-dpop`: `true` gives and takes only tokens bound to a client's key; `oauth-require-client-key`: `true`
  takes only clients that sign their token requests ([Keys of a client](#keys-of-a-client)). Both are off, since a client
  that can do neither is then refused; any client may use them.
- The base of every URL below is `public-url`, else the request's, as for the documents. **Set `public-url` in
  production**: without it the issuer and the resource come from each request's `Host` (the documents then answer
  `Vary: Host`), and an error is logged as the agent runtime starts. A `public-url` with a path
  (`https://example.com/moqui`) turns OAuth off, logged once: its metadata would be at path-inserted well-known URLs
  (RFC 8414 §3.1, RFC 9728 §3.1) this server does not route.

The routes:

| Route | What |
| --- | --- |
| `GET /.well-known/oauth-protected-resource`, `.../mcp` | RFC 9728: `resource` `<base>/mcp`, `authorization_servers` `[<base>]`, `scopes_supported` `["mcp"]`, `bearer_methods_supported` `["header"]`, `dpop_signing_alg_values_supported`, and `dpop_bound_access_tokens_required` with `oauth-require-dpop` |
| `GET /.well-known/oauth-authorization-server` | RFC 8414: the issuer `<base>`, the endpoints, `response_types_supported` `["code"]`, the code and refresh grants, `code_challenge_methods_supported` `["S256"]`, `token_endpoint_auth_methods_supported` `["none", "private_key_jwt"]` (the second alone with `oauth-require-client-key`), `token_endpoint_auth_signing_alg_values_supported` and `dpop_signing_alg_values_supported` `["ES256", "EdDSA"]`, `client_id_metadata_document_supported` (not with registration off), `registration_endpoint` (with registration open), `authorization_response_iss_parameter_supported` |
| `POST /oauth/mcp/register` | RFC 7591: a public client (`token_endpoint_auth_method` `none`), or one with a key (`private_key_jwt`, with `jwks` or `jwks_uri`), with up to 10 exact redirect URIs, each to loopback or https to an allowed host, no user info or fragment; `client_name` cut to 100 characters. 201 with the `client_id`. Counted against the client address's tarpit (`oauth:mcp/register`, 20 an hour; refused when it cannot be counted) |
| `GET /oauth/mcp/authorize` | The consent page (the webroot screen `oauth/mcp`), below |
| `POST /oauth/mcp/token` | Form encoded, over TLS or loopback: `authorization_code` (`client_id`, `code`, `redirect_uri`, `code_verifier`, `resource`) or `refresh_token` (`client_id`, `refresh_token`); answers `{access_token, token_type: "Bearer" or "DPoP", expires_in, refresh_token, scope: "mcp"}`, `Cache-Control: no-store`, or an RFC 6749 error (`invalid_request`, `invalid_client`, `invalid_grant`, `unsupported_grant_type`, `invalid_target`, `invalid_scope`, `invalid_dpop_proof`) |

A `client_id` that is an https URL with a path is a Client ID Metadata Document: fetched with no redirect, 64 KiB and
5 seconds at most, to a public address only; its `client_id` must be its own URL, and its
authentication method and redirect URIs follow the rules above. It is fetched only for a signed-in person's authorization request, each fetch
counted against their tarpit (`oauth:mcp/metadata`, 20 an hour), and kept on one `AgentMcpOAuthClient` row, unique by
the hash of its URL (`clientKeyHash`), fetched again after a day.

**The flow.** The client reads the 401's `resource_metadata`, then the authorization server metadata, registers (or
names its metadata document), and opens `/oauth/mcp/authorize` with `response_type=code`, its `client_id`, an exact
`redirect_uri`, an S256 `code_challenge` (required), `state`, and `resource` (RFC 8707: when sent, the server's
`/mcp`). With nobody signed in, nothing is checked or fetched: the request is kept in the session and the browser goes
through `/Login` (its second factor and identity providers apply) and comes back. Then an unknown client or a
redirect URI it did not register is shown on the page and never redirected to; the other refusals go back to the
redirect URI with `error`, `state` and `iss` for a metadata document client, and are shown on the page for a
registered one, so no one registers a client to use the server as a redirector. The page, never framed, names the
client (a registered client's name is its own word, marked not verified; a metadata document client's host stands
behind it), the host the browser goes back to and the user, and offers the access level:

- **Ask before changes** (`AgoaAsk`, the default): the reads run; each write waits for the person's approval in Moqui,
  through a link in the chat ([Calls and approvals](#calls-and-approvals)).
- **Read only** (`AgoaRead`): no tool that may change data (a write service, `screen`, `present`) is listed, and one
  called by name is refused; past `max-direct-tools`, `run_tool` is listed and runs the read services, refusing a write
  by name.

Allow (a POST with the session's token) needs a sign-in in the last five minutes, as every lasting credential does
(`require#RecentAuth`'s rule): otherwise the page asks for the password, then, when the account has a second factor,
its code (an authenticator app's, or one the page's Send button sends to an email or SMS factor), as `/ReAuth` does;
an account with no password here gets a code mailed to its verified address, or signs out and back in through
`/Login` with the request kept. Then it stores an
`AgentMcpOAuthGrant` (its id random) with a single-use code, stored hashed, bound to the client, the challenge, the
redirect URI and the resource, and redirects with `code`, `state` and `iss`; Deny redirects with `error=access_denied`
(the person's own answer, on a page that named where it goes). A user without `McpServerUse` and `AgentUse` is told so
and cannot allow.

**Tokens.** The code, with its verifier, gives an access token, a `UserLoginKey` of the user with the scope `mcp`
(`user::make_mcp_key`), named `<client> (MCP)` in the user's devices, whose description names its grant
(`mcp-grant:<grantId>`), and a refresh token, `<grantId>.<random>`, stored hashed. A code used twice revokes its grant
and ends its access token. A refresh rotates the refresh token and ends the access token it replaces; any token of the
grant but its current one presented, or the current one used twice at once, revokes the grant. That is OAuth 2.1's
reuse rule, and it also ends the grant of a client that sends two refreshes at once or retries a refresh whose answer it
lost: the person then connects again. A refresh for an
account disabled for good or past its end revokes the grant too. Only the MCP server's login takes a
key of the `mcp` scope (A2A, the gateway, the REST API, the web and the sockets refuse it), and only while its grant is
live and OAuth is on; then the grant's access level goes with each call.

### Keys of a client

By default a client is public, and whoever copies its access token can use it until it ends. A client that has a key can
do better, in two ways that go together or alone. Signatures are ES256 (P-256) or EdDSA (Ed25519), no others.

- **Tokens bound to the key** (DPoP, RFC 9449). A token request with a `DPoP` header, a proof signed for a POST to
  `<base>/oauth/mcp/token`, gets `token_type` `DPoP`: the grant keeps the key's thumbprint (`dpopThumbprint`). `/mcp`
  then takes the access token only as `Authorization: DPoP <token>` with a new proof for a POST to `<base>/mcp` that names
  the token (`ath`), and a refresh needs a proof of the same key. Sent as a Bearer token, an `api_key` or a Basic
  password it is refused: a 401 with `WWW-Authenticate: DPoP error="invalid_dpop_proof"`. A proof's `iat` may be two
  minutes from the server's clock. `dpop_jkt` in the authorization request binds the code too. A client that has a grant
  with no key and sends a proof with a refresh has it bound from then on. No `DPoP-Nonce` is asked for.
- **Signed token requests** (`private_key_jwt`, RFC 7523). A client registered, or described by its metadata document,
  with `token_endpoint_auth_method` `private_key_jwt` and a `jwks` of public keys (10 at most) or the `jwks_uri` they are at
  sends a `client_assertion` with each token request: `iss` and `sub` its `client_id`, `aud` `<base>` or the token endpoint
  alone, a `jti`, and an `exp` at most ten minutes ahead. A set at a `jwks_uri` is fetched as a metadata document is, kept for
  a day, and read again for an assertion none of its keys signed once it is five minutes old. A kept set older than a day
  that cannot be read again is not used.

A proof and an assertion are each good once, on every member of a cluster (`moqui.security.SignatureReplay`), so a client
makes a new one for each request, a retry included. Each is for `<base>` alone, so it needs `public-url`: without it `<base>` is the `Host` the
request names, and another server the client signs for could send here what it was given. The grants and their keys are in System › LLM › MCP OAuth.

**Revocation.** A person ends a connection in their account's devices (`revoke#UserDeviceKey`): the grant the listed
key names (or the row's `grantId`) ends with every key of it, so the client cannot refresh, also when a refresh
replaced the listed key in the meantime. A live grant whose access token ran out between refreshes is still listed
there; an MCP key is not renewed as a device's (`renew#UserDeviceKey`), and no REST `key-scope` can name `mcp`. An admin lists the clients and grants in System › LLM › MCP OAuth (`AgentAdmin`), revokes a grant or deletes a
client with its grants. Whatever ends the account's login keys ends its grants with them: its own sign out everywhere
(`revoke#OwnAccess`), an administrator's `revoke#AccountAccess` (all of it, or the one key of a client), `revoke#AllAccess`,
and `revoke#UserAccessToken` for a client's token; an administrator's list of the account's credentials
(`get#AccountCredentials`) shows a live grant until its own end. A password change leaves it, as it leaves the other login
keys. The job `clean_McpOAuth_hourly` removes grants that ended a day ago, the `mcp` access tokens that
ended a day ago (a refresh or a revoke ends them; they are kept that long so a device list read before still names
their grant), and clients no grant uses a day after they were made or last used.

## The transport

Streamable HTTP at `POST /mcp`, one JSON-RPC request per POST, answered with one `application/json` object; there is no
session, no `initialize` and no stream (`GET` and `DELETE` are 405, as the spec has it for a server of this version
only). Before the request is used:

| Check | Refusal |
| --- | --- |
| `Origin`, when sent: this machine (`localhost`, `127.*`, `[::1]`, any scheme and port), the configured origin (`public-url`, else the webroot's URLs), a believed proxy's forwarded origin (`X-Forwarded-Proto`, `-Host` and `-Port`), or the webroot's `allow-origins`; never the request's own `Host`, which a DNS rebinding page sets to its name. Apart from this machine and a bare `allow-origins` domain, an origin's scheme, host and port must all match | 403 |
| `Content-Type: application/json` | 415 |
| `Accept`, when sent, takes `application/json` | 406 |
| one request object (no batch, no response); a notification is 202 with no body | 400 `-32700`/`-32600` |
| `MCP-Protocol-Version`, `Mcp-Method` and (for `tools/call`, `prompts/get` and `events/poll` the name, for `resources/read` the uri) `Mcp-Name` present and equal to the body (`Mcp-Name` may be `=?base64?…?=`) | 400 `-32020` HeaderMismatch |
| `_meta` names `io.modelcontextprotocol/protocolVersion` and `io.modelcontextprotocol/clientCapabilities` | 400 `-32602` |
| a version the server takes (`protocol-version`) | 400 `-32022` with `{supported, requested}` |
| a method it implements (`server/discover`, `tools/list`, `tools/call`, `prompts/list`, `prompts/get`, `resources/list`, `resources/templates/list`, `resources/read`, `events/list`, `events/poll`) | 404 `-32601` |

Every result has `resultType` and `_meta["io.modelcontextprotocol/serverInfo"]`. The CORS preflight allows the
`MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` headers; robots.txt disallows `/mcp`.

## Discovery and the tools

`server/discover` answers the supported versions, the capabilities (`{"tools": {}, "prompts": {}, "resources": {}}`, with the extension `io.modelcontextprotocol/events` while agents may watch) and the connect-time instructions
(`framework/prompt/mcp.md`: the order to discover in, an absent field is null, paging, dates, writes), with `ttlMs` and
`cacheScope: "public"`.

`tools/list` is the caller's, in one page, sorted by name, with `ttlMs` (`tools-ttl-ms`) and `cacheScope: "private"`:

- the read tools `data`, `discover`, `screen` (when the host has screen sessions), `search` and `skill`, as the registry has them
  for the `mcp` surface, whose one capability is `approval.link` (no `screen.follow`, no `write_ui`, no `ask`);
- `run_tool`, wherever `screen` is: it runs the [tools a screen defines](Assist.md#screen-tools) on the page its `screen`
  names (`/apps/...?id=1`), a read at once, while each write waits for approval, since an MCP call has no conversation to
  allow a document in;
- `watch`, while agents may watch (`llm-facade/agent-watch`) and the MCP agent's policy offers it, but not to a remote chat member:
  [Watching for changes](#watching-for-changes);
- on a dev instance with the dev-aide loaded, for a caller with a Dev AIDE permission (`DEV_AIDE_VIEW`,
  `DEV_AIDE_EXTEND` or `DEV_AIDE`), the dev tools a component registers for MCP (`ToolSpec.mcp`, the `dev.aide`
  capability): `artifact` (find, describe, refs of one reference type or prefix with `refType`, at, and `trace`: the
  HEMP trace from an exact id, HEMP reference or file toward requirements or implementation, as `moqui refs --hemp`
  prints it, each file by its location), `source` (a file's lines or an
  artifact's element, its outline and git status, a folder's entries, and `grep` in a file or folder) and `check` (the checks of a file or of proposed text, each problem
  with its rule and skill section; [Dev-AIDE](../tools/Dev-AIDE.md#the-command-line));
- each exposed service the MCP agent's policy and role group and the caller's own permissions let run, by its tool name
  made safe for MCP (characters outside `[A-Za-z0-9_.-]` become `_`); its schema is the exposure's override or the
  service's parameters; a write says it waits for approval. Past `max-direct-tools` services, `find_tools`,
  `describe_tools` and `run_tool` are listed instead, as the drawer has them;
- `annotations` (`readOnlyHint`, `destructiveHint`, `openWorldHint`) from the class, and `_meta["org.moqui/classification"]`.

The framework seeds one such service for both surfaces, `screen_help` (`org.moqui.ui.ShellServices.get#ScreenHelp`): the help
pages people read on a screen, by its path, as this server's own text, for a screen the caller may open. Each page is rendered
through the screen's own `screenDoc` transition as the caller, fenced, and its grant does not pass on to that render, so a screen
the caller may not open answers `found` false.

`artifact` and `check` take a `project`: the absolute directory, on the server's machine, of another Moqui project,
whose artifacts they answer about instead of the server's own runtime (the same parameter is on the `DevToolsServices`
artifact services, and `moqui check`, `refs` and `lsp` send it with `--server URL --project DIR`). Its layout is told
from marker paths: Java Moqui when it has `framework/src/main/java` or `framework/src/main/groovy` (or
`framework/build.gradle` with `.java` or `.groovy` files under `framework/src`) beside `runtime/`, else MR Moqui when
it has `runtime/components/base/framework` (a clone) or `components/base/framework` (a runtime); a relative path, a `.`
or `..` part, or a directory that is neither is refused with why. `projectLayout: "java"` reads it as a Java checkout
whatever its sources (`--java DIR` sends it). A production instance (`instance@purpose` production) reads no other
project: any `project` but its own runtime gets one error that does not say whether the path is there. The project is booted inside the server for its
artifacts only (no database, threads, properties or hooks of its own; a Java checkout with the server's framework conf)
and read into memory on the first call, which holds only that project; later calls look at its files at most every
500 ms and read a changed one again (a changed `component.xml`, `MoquiConf.xml`, runtime conf or set of components
boots it again), so an answer follows the files with no restart; when it does not boot again (a conf saved half-edited),
the error is logged and the index read before answers until it does. `dev-reload@projects` (3) projects are kept, the
least recently used dropped first. A file that does not parse is logged and left out. `describe` answers a service's
in and out parameters too, for the server's own services and a project's.

`present` is listed when the Assist presenter is on and a browser worker is connected to the node ([Assist, Presenter in
a call](Assist.md#presenter-in-a-call)): the browser the people in a call watch as a screen share. Its `action` is
`start` (`callSessionId`, `profileId`; only a host of the call), `look`, `go` (`path` or `url`), `find`, `do`, `size` or
`stop`; `session` names the presenter when the caller directs more than one. A `do` on a `ref` acts in that browser,
whose account only reads; a `do` with `press` (and `set`) presses a button of its screen as the caller, through the
screen tool (refused when the policy does not offer `screen`), so a write waits for its approval as `screen`'s do; its
card is also posted in the call's room, where only the caller decides it. The approved write runs only while the caller
still holds a live presenter: a press whose approval waits longer than `calls/presenter@mcp-hold-minutes` (5) loses its
hold, and its retry runs nothing and marks the approval failed. Only a press is a run; the other actions read with none.
The browser is worked from the session's node only: in a cluster, route an MCP client's requests to one node (sticky
sessions); on another node `present` answers so. Tested in `crates/moqui-llm/tests/mcp_present.rs` (the host's presenter
faked) and `crates/moqui-host/src/presenter/control_tests.rs` (who starts, directs and stops, on the call's rows).

`screen` takes a `session`: leave it out and the call opens a new screen session, whose id the result names (in its
text and as `_meta["org.moqui/session"]`); pass it to go on from that screen. A session is the caller's alone, and one
waiting for an approval is busy until it is decided.

## Pages edited together

Two exposed services let agents of other programs work on one wiki page with people and with each other, as Assist does
([Assist](Assist.md#pages-edited-together)): `page_read` and `page_edit`. `page` is the page's id, its space and path (`SPACE/Parent/Page`),
or its address among the [resources](#resources) (`moqui://wiki/SPACE/Parent/Page`).

- A plan that several agents work on goes like this: each has a connection of its own (a login key each), watches the page
  ([below](#watching-for-changes)), reads it, takes a section with `working_on`, makes small changes, and gives the section back
  with an empty `working_on`.
- `page_edit` is a write, so each call waits for the user's approval. An administrator may let the user's agents edit pages with
  no question each time by the exposure's [approval mode](#calls-and-approvals) `AgamPolicy`: that holds for every page the user may change.
  The approval names the page by its title and place.
- An agent is known to the others by the name its client gives and the user it works for. Two sessions of one program over one connection
  are one agent to them, and hold one section between them: the second to take one gives up the first's, and neither is warned of the
  other. They can still work on one page, in small changes, and watch it with `own`.

## Watching for changes

An agent that works with others on one document, or follows a record, need not read it again and again: it is told when it changes, what
and by whom, and never the content. Three ways stand on the same rows (`moqui.agent.AgentWatch`), as no one way reaches every
program. All are reads, so a read-only grant has them too. An agent that is not at work can be [woken](#being-woken). What may be watched, and what is told of it, is as
[Assist](Assist.md#watching-for-changes) has it for the server's own agents: a wiki `page` or board, a `sheet`, a screen `path`,
one record of a screen (`path` with `entity` and `id`), or a record by itself with the permission `AgentWatchAll`.

**The tool `watch`**:

| `action` | |
|---|---|
| `start` | Watches a target for `hours` (24) and answers a **position**, such as `100012.0`. The same target again answers the watch there is |
| `wait` | With the position as `since`: answers when something came after it, or that nothing did in `seconds` (45, and 50 at most, as clients end a call after a minute). It names what changed and the next position. Several positions with a space between wait for any of them |
| `list`, `stop` | What the connection watches; end one (`watch`) |

- **The client holds its place.** The server marks nothing as told, so an answer that was lost is asked for again with the same `since`,
  and each of several agents that share a connection hears of everything. The last 20 changes of a watch are kept one by one; who
  is further behind is told how many came before those.
- **A watch belongs to the connection**: the OAuth grant, the login key or the app password. Another connection of the same user has none
  of it. It ends with its time, with the connection, or when the user may not see its target any more; a wait answers that too, after
  what changed before it. The user (the drawer's Tasks) and an administrator can end it.
- **Bounds** are those of the other calls: the MCP agent's tool policy, and its role group for a page (`render#WikiPage`) and a sheet
  (`get#Definition`).
- **Titles, headings and names** are the words of others: they are in the text of an answer, marked as untrusted, and not in its
  `structuredContent`, which has the watch, the position, the number and time of the changes and the names of fields.
- **Changes over the same connection** are not told, as they are one's own. With `own` they are: several sessions of one coding agent on a
  machine share its connection, so agents that edit one document together start their watches with it.
- A wait holds no request worker. A user's agents may have 8 open at once and the server 64.

**The command** `moqui watch --server URL --page ID` (or `--sheet`, `--path`, `--entity` with `--id`; `moqui help watch`) waits and ends: 0
when something changed, 2 when its `--timeout` passed, 1 on an error. It prints what changed and the position, which goes in as
`--since` the next time. A coding agent starts it in the background and goes on when it ends, so it needs no open call of its own.
Give it the key the agent's MCP connection uses, in `MOQUI_LOGIN_KEY`: with another, such as the one `moqui tui --server` keeps for a
server, it is another connection, so it is told of the agent's own edits and knows none of the watches the agent started.

**Events**, for a client that asks by itself: the poll part of the MCP Events extension (`io.modelcontextprotocol/events`, SEP-3415,
in beta). `events/list` has the one event `moqui.changed`, whose arguments are the target and `own`. The first `events/poll`,
with no cursor, begins the watch and answers a cursor; the next ones answer what came after theirs, each change an event with
`watch`, `what`, `text`, `by`, `at`, `times`, `sections`, `removedSections`, `working`, `fields` and `gone`. `maxEvents` and `maxAgeMs` are taken. A cursor
whose watch is gone begins another and says so with `truncated`, as does an answer to one that is further behind than what is kept.
A watch that a poll began goes an hour after its last poll; one that was stopped is `-32024` until a poll with no cursor. An unknown event is
`-32023`, what may not be watched `-32024`, one watch too many `-32025`. There is no `events/stream` and none of the
extension's webhooks; what wakes an agent that is not at work is the next part.

The code is `crates/moqui-llm/src/mcp/watch.rs` and `crates/moqui-llm/src/agent_watch/outside.rs`, the command
`crates/moqui-host/src/watch_cli.rs`; tested in `mcp/watch_tests.rs` and over HTTP in `crates/moqui-host/tests/it/mcp.rs`.

### Being woken

An agent that is not at work asks for nothing: a Claude Code routine, or one behind a webhook. An administrator sets a **wake
endpoint** for its connection in System › LLM › Triggers › Wake Endpoints (`AgentAdmin`): the user, which of their connections
(an OAuth grant, a login key or an app password), the kind, the address and its token. The agent then starts its watch with
`wake`, and a change of it is posted there:

| Kind | The body | The token |
|---|---|---|
| Webhook | `{"watch": "100012", "position": "100012.3"}` | `X-A2A-Notification-Token` |
| Claude Code routine | `{"text": "Moqui watch 100012 changed. Position: 100012.3"}` | `Authorization: Bearer` |

- **It says which watch and from where**, and nothing of the change. `wait` with that position as `since` answers at once with all
  that came after it. It is the position before the news, as a new session remembers none.
- **The woken agent starts the watch itself**, with the credential that the endpoint names, as a position is of no use over
  another connection. A new login key or a new consent on the OAuth page is another connection, and needs an endpoint of its own.
- **It is woken at work too.** The server does not know what a session does between its calls, so a change is posted also while one of
  the connection's is at work, or waits with `wait` and is told of it there. A routine then has two sessions, which may work on the
  same thing. Have it read again right before it writes, make small changes, and end when it is done: the next change wakes it.
- `start` with `wake` is refused with `no_endpoint` where nothing would come: none is set, it is off or paused, or waking is turned
  off. With `own` it is refused too, as what the woken agent does would wake the next one. A later `start` of the same watch
  that does not name `wake` leaves it on, as other sessions may share the connection; `"wake": false` turns it off. Where such a
  watch has no endpoint that is on by now, `start` and `list` answer `"wake": false` and say why no change wakes the agent.
- **A watch that ran out wakes once**, for its agent to start it again, as does one whose target the user may not see any more. One
  that was stopped, or whose connection ended, does not.
- **A wake that fails is made good by the next.** It goes through the outbox of the A2A push notifications ([A2A](A2A.md#push-notifications)):
  the same checks of the address, no redirect, and later tries. The next wake has the position of the last that got
  through. A watch that ran out meanwhile is kept for its last wake for 30 days, as long as its connection has an endpoint; after
  a longer pause a routine must be run once by hand to start its watch again. One exception: a routine is not fired again when it
  may have begun (no answer after the request went out, a 502 or a 504), as that could start two sessions. That wake counts as
  told, so if the routine had not begun, it hears of this change only when it reads the thing again.
- **Limits**, for each endpoint: `wakes-per-hour` (6) and `wakes-per-day` (24) of `llm-facade/agent-watch`
  ([Run-Deploy](../Run-Deploy.md)); one wake of a watch waits at a time. What a limit held back is sent later, as one.
- **In a cluster** edits that follow each other are one wake only when they are made on one server: one on each of two servers may
  wake the agent twice, though it reads both the first time. The first changes after a watch began may be told up to two minutes late
  when they are made on another server than the one it was started on.
- **A pause.** After three wakes in a row that failed for good, or at once when the answer is 401, 403, 404 or 410, nothing more is sent, and
  the user's notifications say so. The screen shows why. Saving the endpoint ends the pause. The screen says too when
  waking is turned off for the whole server: `agent-watch` is off, or one of the two limits is 0.
- Before each try it is asked again whether the connection stands and may watch, the watch is on and the endpoint is as it was, and that no other wake
  has told of the same meanwhile.

The rows are `moqui.agent.AgentWakeEndpoint`, the code `crates/moqui-llm/src/agent_watch/endpoint.rs`, tested in
`mcp/wake_tests.rs`. A routine's setup is in [Connect-Claude](Connect-Claude.md#a-claude-code-routine-woken-by-a-watch).

## Calls and approvals

A read (`data`, `search`, `skill`, a READ service) runs as the caller under the read fence, with no run: a service
mislabeled as a read that tries to write fails and changes nothing. Its result is text (`isError` for a tool's error).

A call that may write (a write service, `run_tool`, `screen`) is a run of the `mcp` surface: a conversation (for
`screen`, its session's), one tool call and no model, so it has events and its approval is an `AgentApproval` like any
other, with the card's summary, current and proposed values and Preview effects. A write answers:

```json
{"resultType": "input_required",
 "inputRequests": {"approval": {"method": "elicitation/create",
   "params": {"mode": "url", "url": "https://erp.example.com/qapps?assist=100230",
              "message": "Change an enumeration type: update MCP_TYPE: this waits for your approval in Moqui. …"}}},
 "requestState": "eyJ2IjoxLCJhaWQiOi….3q2-…",
 "_meta": {"org.moqui/approval": {"type": "moqui.approval", "approvalId": "…", "url": "…", "expiresAt": "…",
   "summary": "…", "status": "pending"}}}
```

The link opens the Assist drawer on the call's conversation, which shows the approval card; only its owner, signed in
to Moqui in a browser (or the terminal), may decide it (`Decider::from_request`: a header login, the MCP client's
included, never can). A client that declares no `elicitation.url` capability cannot write: the call is 400 `-32021`
with `requiredCapabilities: {"elicitation": {"url": {}}}`, and nothing is asked, for a write service and for
`run_tool` naming one alike (for `screen`, whose press is known to write only once held, the held write's run is
canceled, which expires its approval).

The `requestState` is `base64url(json{v, aid, sub, cid, tool, dig, exp, n})` `.` `base64url(HMAC-SHA256)`: the approval,
the principal (the user's id), the run, the tool, a digest of the call (`{method, name, arguments}` as RFC 8785
canonical JSON), the approval's expiry and a nonce. On the retry (the same name and arguments, `requestState`, and
`inputResponses`) the MAC is checked first, then the version, the expiry, the principal and the request; any failure is
`-32602` and nothing runs. Then the approval:

- **pending**: the retry waits up to `approval-wait-seconds` for the decision and answers `input_required` again with the same
  state and no new elicitation (the SDK retries such an answer at once); `inputResponses.approval.action` `decline` or
  `cancel` is an error result instead, the approval left pending until it expires.
- **approved**: the run goes on here, once: Approved moves to Executing conditionally, the arguments are hashed again
  against the approved ones, the record is compared for a conflict, and the service runs as the caller, unfenced. The
  result is the answer, stored on the run.
- **rejected, expired, a conflict**: an error result saying why (a rejection with the owner's feedback).
- **executed** (the run ended): the stored answer again; nothing runs twice. Another user, or other arguments, with the
  same state are refused.

A decision does not run the write by itself: the run engine never steps an MCP run (one taken over after its node
stopped fails as `mcp_interrupted`), so an approved write the client never retries expires with its run's pause. Each
authenticated request counts against the AT_LLM tarpit before anything is built (`mcp:tools/list`, and
`mcp:tools/call` for every call whatever tool it names; 120 a minute by default); a caller over it gets 429 with
`Retry-After` and `-31429`. A retry's wait counts with the user's A2A waits and streams (16 at once).

An exposure's `mcpApprovalModeEnumId` (`AgentApprovalMode`) sets how its MCP writes are approved. Empty or `AgamAsk`
is the flow above. With `AgamPolicy` a write runs at once as the caller: no link, and the client needs no URL
elicitation. It is still a run of the `mcp` surface, and its approval is recorded as approved by the policy
`AgentToolExposure <toolName>`. With `AgamNever` the tool is not offered over MCP. The other checks stay: `exposeMcp`,
the caller's permissions, the MCP role group, the agent's classification ceiling and `allowDestructive`.

## Prompts

The server offers the caller's procedure skills as prompts, which Claude Code shows as slash commands
(`/moqui:<skill>`, or `/mcp__moqui__<skill>` with its arguments): the skills of kind `procedure` that the caller sees
with the MCP agent on the `mcp` surface, as the `skill` tool resolves them (a personal skill shadows the site's unless
that one is locked; published rows only; an agent's or surface's own skills only for it). Reference and guide skills
are not prompts, and neither is a learned skill (`save_skill`, model-written text): a prompt reaches the model as the
user's own message, where a learned skill's text is only ever given wrapped as untrusted.

- `prompts/list` gives each as `{name, title, description, arguments}`, 100 to a page (`nextCursor`), with `ttlMs`
  (`tools-ttl-ms`) and `cacheScope: "private"`. A skill's `arguments` come from its front matter
  ([skill authoring, Front matter](../../runtime/components/base/framework/skill/skill-authoring.md#front-matter)): a map of name to what it is, a name ending in `?` optional.
- `prompts/get {name, arguments}` reads the skill again (never the list's cache) and answers one `user` message:
  `Moqui procedure <name> (version <n>): <title>`, then the body with each `{{name}}` filled by its argument in one
  linear pass (a value that holds `{{other}}` stays as it is), then `With:` and the arguments the body did not use.
  Each argument is a string of at most 16 KB; the filling stops at `max-result-bytes`, so a value placed many times
  never makes more. An unknown prompt, arguments that are not an object, a value that is not a string or is too long,
  or a required argument missing or empty is `-32602`. A skill's `requires` are not loaded with it.
- Prompts are reads: a read-only OAuth grant uses them, and the tarpit counts them (`mcp:prompts/list`,
  `mcp:prompts/get`). Their use is not recorded as a skill's use (`AgentSkillUse` is a run's).
- Built in `crates/moqui-llm/src/mcp/prompts.rs` (the cache and paging in `mcp/lists.rs`); tested in
  `mcp/tests.rs` and over HTTP in `crates/moqui-host/tests/it/mcp.rs`; planned in
  [MCP-Resources-Prompts-Apps](../../plans/archive/MCP-Resources-Prompts-Apps.md).

## Resources

Resources are what a person attaches as context (Claude Code's `@moqui:<uri>`), named `moqui://<kind>/...`, the scheme
the desktop and mobile apps take for deep links, and read as the caller:

| Kind | URI | Content | Who may read it |
| --- | --- | --- | --- |
| Skill | `moqui://skill/{name}`, a section `moqui://skill/{name}/{section}` | `text/markdown`; a learned skill wrapped as untrusted, as the `skill` tool gives it | the skills the caller sees with the MCP agent on the `mcp` surface |
| Constitution | `moqui://constitution`, a rule `moqui://constitution/{ruleId}` | `text/markdown`: the document that applies to the caller (their active organization's, else the global one) with the MCP agent's domain notes, in the caller's locale | every signed-in user |
| Wiki page | `moqui://wiki/{spaceId}/{+pagePath}{?version}`, a space's root page `moqui://wiki/{spaceId}` | the page's own text, `text/markdown` for an md page (`text/html`, `text/plain` for other types), by `WikiServices.render#WikiPage` with `textOnly` (nothing rendered, no script page run) | the space's and the page's `restrictView` (`get#WikiPageAccess`); a chat room's space (its boards) by the agent rule of chat reads (no encrypted room, no room with outside members, a remote member only its open turns' rooms); a remote member no other space. A moved page read by its old address is asked about in the space it is in now |
| Drive file | `moqui://drive/{driveId}/{+path}` | the file's preview by `FileServices.get#Preview`: up to 4000 characters of text, including DOCX, ODT, PPTX, ODP, RTF and EPUB previews, up to 50000 of a mail message (EML) or of a mailbox's subjects (MBOX), a spreadsheet's or SQLite table's first 100 rows and the names and sizes in an archive as `text/csv`, an image's or a PDF's first page as a PNG blob, a video's poster as a JPEG blob (from the thumbnail kept under `media@variant-location`), a file with no preview made described in text; never the stored bytes | the drive's members and shares (`get#Preview` checks `get#DriveAccess`, `.trash` its owner's), the path held inside the drive; a remote member no drive |
| Report | `moqui://report/{definitionId}{?format,from,thru}`, a dashboard's panel `moqui://report/{definitionId}/{panelId}{?format,from,thru}` | the definition and its panels as Markdown, and with `format=csv` (or `png`) its data (several tables come as one zip; another format is not found); a panel's data as `text/csv`, or `format=png` its chart as a PNG blob (`preview#Report`) | those the Dashboards app lets read reports (its `ReportServices` grant) and the definition's own read rule; a remote member none |

- `resources/list` names the caller's skills (a learned one's title and description marked as not reviewed), the Constitution, the 50 wiki pages last changed
  (`WikiPageHistory.changeDateTime`) that the caller may view, the 50 files (not folders) of the caller's drives changed
  last within the year (`find#Resources`), each with the type a read gives, and the dashboards, reports and
  calculation grids the caller may read (`list#Definitions`), 100 to a page, with `ttlMs` (`tools-ttl-ms`) and
  `cacheScope: "private"`; `resources/templates/list` gives each kind's URI template (`cacheScope: "public"`).
- `resources/read {uri}` answers `{contents: [{uri, mimeType, text | blob, annotations}]}`, cut to
  `max-result-bytes` (a blob by its base64 size), `ttlMs: 0`. A URI is taken apart strictly (percent-decoded segments; no empty, `.` or `..`
  segment, no encoded `/`, no control character, no fragment), and a resource the caller may not read answers as one
  that is not there: `-32602` `Resource not found: <uri>`.
- Resources are reads: a read-only OAuth grant uses them; the tarpit counts them (`mcp:resources/list`,
  `mcp:resources/templates/list`, `mcp:resources/read`). They run under the MCP agent's origin, as `tools/call` does
  (`ec.user.agentId`, so the agent rules of chat hold), and a kind read through a service is bounded by the MCP
  agent's role group for that service's own action, as an exposed service is. The wiki and drive services they read through are granted to
  `AGENT_MCP_USERS` (artifact group `AgentMcpResourceServices`), each checking the caller's own access; the report
  services are not: a report is read only by those the Dashboards app's grant lets read reports.
- Built in `crates/moqui-llm/src/mcp/resources/` (a module per kind); tested in `mcp/resources/tests.rs`,
  `mcp/tests.rs` and over HTTP in `crates/moqui-host/tests/it/mcp.rs`.

## Apps

A client that renders MCP Apps (the `io.modelcontextprotocol/ui` extension: claude.ai and Claude Desktop) shows a
panel beside a tool's answer: an HTML page it frames in a sandbox and talks to over `postMessage`.

- A client says it renders them in its capabilities, in each request's `_meta`:
  `extensions["io.modelcontextprotocol/ui"].mimeTypes` naming `text/html;profile=mcp-app`. Only then does a tool with
  a panel carry `_meta.ui {resourceUri}` in `tools/list`, and its results `structuredContent` (a service's
  `{ok, tool, result}` with `tool` its MCP name, when it is within `max-result-bytes`; `screen`'s page, below). Every
  result keeps its text, for the model and for every other client.
- Which tool has a panel is its exposure's `uiResourceUri` (System › LLM › Tools, **MCP App Panel**). The seed gives
  `report_run_query` the report chart, and BOSS its `insights_operations_query`, whose answer carries its rows again as one
  frame. A panel goes only on a tool that reads (its Refresh calls the tool again), and
  only one this server serves: either refused when saved, and a row that names one anyway is listed without it.
  `screen` has the record card of its own.
- A panel is a `ui://moqui/<name>` resource of `text/html;profile=mcp-app`, read by `resources/read` (`ttlMs` of
  `tools-ttl-ms`, `cacheScope: "public"`: the same page for everyone). It is made from
  `framework/template/mcp-app/<name>.html` with its scripts put in (the library from webroot's `libs`, then
  `bridge.js` and the panel's own script, any case of `</script` and `<!--` escaped), so it loads nothing. Its
  `_meta.ui` has a CSP that names no domain (`connectDomains`, `resourceDomains` and `frameDomains` empty) and
  `prefersBorder`; no `domain`, since the panel reaches nothing and a host may refuse one that differs from the URL a
  person typed. The page is the server's own code (about 215 KB with Chart.js), so `max-result-bytes` does not apply to
  it. A library that is missing is logged and left out, and the panel draws without it.
- The panel reads only what the host sends it (`ui/notifications/tool-input`, `tool-result`,
  `host-context-changed`; it answers the host's `ping` and `ui/resource-teardown`, and refuses any other request). It
  asks the host for two things only: `tools/call` of its own read tool again (its Refresh
  button), which goes through `tools/call` with the person's grant and approvals like any call, and `ui/open-link` to
  a page of this server. It never reaches the server itself, holds no button that writes, and puts the server's
  values into its script as escaped JSON.

| Panel | URI | Tool | Shows |
|---|---|---|---|
| Report chart | `ui://moqui/report-chart` | `report_run_query` | the query's frames: a line over time, bars by a text field, or a table (its buttons switch), the range and the notices; Refresh runs the query again; it follows the host's light or dark theme |
| Record card | `ui://moqui/record-card` | `screen` | the page the session stands on: its title and path, the screen as text exactly as the model read it (so the render's `ai-opt-out` masking holds), the outcome, and Open in Moqui to the page on this server; `structuredContent` `{ok, title, path, parameters, url, text}`. Read only: a press stays in the `screen` tool and its approvals |

- Built in `crates/moqui-llm/src/mcp/apps.rs` with the templates in `runtime/components/base/framework/template/mcp-app/`;
  tested in `mcp/apps.rs`, `mcp/tests.rs`, over HTTP in `crates/moqui-host/tests/it/mcp.rs`, and in a browser by
  `framework/test/client/McpAppPanel.spec.js`, whose harness page frames the panel and plays the host. claude.ai and
  Claude Desktop themselves wait for a public server ([Testing-Needed, A public
  server](../../plans/Testing-Needed.md#a-public-server-claudeai-and-claude-code-routines)).

## Remote chat members

A caller that is the chat user of an agent with a remote endpoint is a remote chat member ([Assist, Remote
members](Assist.md#remote-members)): its wake names a turn and its token, and these things change for it.

- **Its writes are off unless its agent allows them** (`AgentRemoteEndpoint.allowWrites`, the **Allow writes** of the
  agent's Remote member box). Off, `tools/list` gives it what a read-only grant gets, and `chat_reply`: no `chat_post`,
  `present` or exposed write, `run_tool` for a read service only, and `screen` to read with (a press that would save is
  refused before any approval or card is made: the MCP agent's write rule is not offered to it); a call of any other tool is `-32602`
  saying an administrator turns writes on. On, a write waits for a card in its turn's room (below), and an exposure's
  `mcpApprovalModeEnumId="AgamPolicy"` does not apply to it: its writes never run at once. A member whose endpoint is
  disabled or removed has none.

- **Its chat reads** (`chat_get_timeline`, `chat_search`) answer only for the rooms of its open turns, and
  `chat_find_rooms` shows no message text of its other rooms. Its resources, `page_read` and `page_edit` keep to the same rule:
  a wiki space only of a room of its open turns, no drive and no report; its other reads follow its own grants.
- **`chat_reply`** is listed for it, and for no one else: `{turn, text, threadRootEventSeq?}` posts `text` as the
  caller in the turn's room, in the turn's thread unless `threadRootEventSeq` names another message of the room, plain
  text escaped as `chat_post` is (`send#TextMessage`, which refuses an encrypted room and a room with an outside member).
  It is the member's own speech in a room it belongs to, so it is no run and asks no approval: a dedicated kind of
  listed tool (`Runs::Reply` in `tools.rs`), not a registry tool, so no policy or exposure offers it to anyone else. It
  checks the token's hash, that the turn has not expired or closed, and that its agent's chat user is the caller; each
  post counts toward `turn-replies` (taken before the post, given back when the post fails), and the last closes the
  turn. Its answer says how many newer messages the sender wrote in the thread since the wake. A refusal is an `isError` result saying why. A read-only OAuth grant has no `chat_reply`.
- **A call in the turn**: a `tools/call` whose `params._meta` has `"org.moqui/turn": "<token>"` must name a live turn
  of the caller's (else `-32602`). With no token, a member's first call is bound to its newest open turn when all its open turns are
  in one room and thread (a client whose model cannot set `_meta`), so a write's card goes to that room whatever room
  the write is about; when they are in more than one room or thread a write must name one (`-32602` says so), and with
  none it is an ordinary call (a client without URL elicitations cannot write). A write it makes has its run's conversation tied to the turn's room and thread
  (`AgentConversation.remoteTurnId`), so its approval is a card in the room, posted by the member, which only a
  moderator or owner of the room decides, under the rules of a chat agent's card otherwise ([Assist, Chat agent
  members](Assist.md#chat-agent-members)); the card says so, beside its buttons. The member itself never decides one, nor does any agent's chat user. It needs no URL elicitation: it answers
  `input_required` with its `requestState`, no `inputRequests`, and `_meta["org.moqui/approval"]` with the room
  (`chatRoomId`, `threadRootEventSeq`) and a message; the retry with that state (the token need not go with it) waits
  and runs it once decided, as any write's. Another MCP run's card in a room (a `present` press) stays its requester's
  alone.

## The documents

All public, cacheable for an hour, readable from any origin, 404 while the server is off:

- `GET /mcp/server-card`: the Server Card (the MCP Server Card extension, SEP-2127): `name` `org.moqui/moqui`, the
  version, and the one remote, `{type: "streamable-http", url: <base>/mcp, headers: [Authorization], supportedProtocolVersions}`.
- `GET /.well-known/mcp.json`: the same card, at the name the plan used (the card is the published form of that
  manifest).
- `GET /.well-known/ai-catalog.json`: the AI Catalog that names the card, for domain-level discovery.
- `GET /mcp/setup`: the setup prompt for coding agents (Markdown): the endpoint, the auth, the approval flow and a
  client configuration to paste.

## The SDK smoke script

`crates/moqui-host/tests/fixtures/mcp/smoke_mcp_sdk.py` runs the official MCP Python SDK's client against a server: the
connection in mode `auto` (it must find 2026-07-28 by `server/discover`), the tool list, a read, and a write whose URL
elicitation the script answers as the user would, by approving the card of the link's conversation in the owner's
browser session; the SDK's retry with the `requestState` runs it. A client with no URL elicitation is refused the
write. The host test runs it when `MCP_SDK_PYTHON` names a python with the SDK, and says SKIPPED otherwise:

```sh
python3 -m venv /tmp/mcp-venv && /tmp/mcp-venv/bin/pip install 'mcp==2.3.0'
MCP_SDK_PYTHON=/tmp/mcp-venv/bin/python LANG=en_US.UTF-8 cargo test -p moqui-host --test it mcp
```

## The conformance suite

The published suite, `@modelcontextprotocol/conformance` (0.2.0-alpha.12; `list --requirements 2026-07-28` names 37
server scenarios), tests a server by its reference server's own diagnostic tools, resources and prompts for most of
them. The host test runs the scenarios that hold for any server, `server-stateless`, `tools-list`,
`dns-rebinding-protection` and `caching`, through a loopback proxy that adds the Bearer key (the suite sends no
credentials), and passes when every check passes but the ones that need those diagnostic tools (35 checks passed on
Dec 11, 2026, the caching hints of `prompts/list`, `resources/list`, `resources/templates/list` and `resources/read`
among them; the suite's resource and prompt scenarios read its reference server's own and do not apply). It runs when `MCP_CONFORMANCE` names the suite's CLI, with Node 24 on the PATH:

```sh
mkdir /tmp/conformance && cd /tmp/conformance && npm install @modelcontextprotocol/conformance@0.2.0-alpha.12
MCP_CONFORMANCE=/tmp/conformance/node_modules/.bin/conformance LANG=en_US.UTF-8 \
    cargo test -p moqui-host --test it mcp::the_published_conformance_suite_where_it_applies -- --nocapture
```

## Calling remote MCP servers

The other direction: an agent here calls the tools of remote MCP servers as tools `mcp__<server>__<tool>`. A server is
an `AgentMcpServer` row and each tool an agent may call an `AgentMcpServerTool` row (System > LLM > Remote > MCP
Servers, where List Tools Now shows what the server lists, with Allow for each; `org.moqui.agent.RemoteAgentServices`).
The code is `crates/moqui-llm/src/mcp/client.rs` (the client), `crates/moqui-llm/src/tools/mcp_client.rs`
(the tools) and `crates/moqui-llm/src/remote.rs` (addresses, credentials, SSRF limits, shared with the A2A client).

- **Which tools**: only those a row allows, of servers with a row for the agent (`AgentMcpServerAgent`; `allAgents` for all), and only
  when the server lists them. They are in the lazy catalog (`find_tools`, `describe_tools`, `run_tool`); the agent's
  tool policy applies to the names (`mcp__files__*` patterns work).
- **Names** are the server id and the tool name made plain (letters, digits, `-`, `_`; no `__` inside a part), joined
  by `__`. A part that had to change, a name over 64 characters, or one another remote took ends in `_` and a hash of
  the parts as they were, so `get.user` and `get_user`, or two servers' `search`, never collide.
- **Classification**: EXTERNAL unless the row says otherwise, so each call asks for the user's approval (its arguments
  whole on the card, one with a secret's name as `(hidden)`, no sim preview) and runs once approved. An admin may mark a tool READ (or WRITE or DESTRUCTIVE, which a
  policy treats as such).
- **A READ remote tool** runs at once with no approval. It is still an outbound effect, and the fence decides it this
  way: it runs under the read fence with a permit for its own server's origin only
  (`crate::entity::fence::enter_remote`), so its one call goes out while every local write, resource write,
  notification and other remote call stays refused; a sim refuses it as well, and so does a read fence with no permit
  (a screen render, the MCP server's own reads, any other READ tool). READ is the admin's claim about the remote, which
  the fence cannot check on the other side: the model's arguments still leave this server, so mark READ only what the
  remote documents as having no effects. An agent capped at READ keeps its READ remote tools.
- **Untrusted text**: the server's description of a tool (unless the row gives one), every result and every error
  message of the server are wrapped as untrusted (`<untrusted from="mcp:<server>">`, markers elided inside). The input
  schema is rebuilt from an allowlist: properties with plain identifier names (others are dropped and cannot be sent),
  each with only its type, description (markers elided, cut at 200), enum and default values (cleaned, cut at 80, 20
  values at most), a plain format, numeric bounds and nested `items` or `properties`; `describe_tools` shows the
  parameter lines of a remote tool wrapped as untrusted. Labels and approval summaries use the admin's names (the
  allowed tool name, the row's server name), never the title the server chose. A result's images (`image` items,
  and embedded resources that are images) go with it to a model that sees, at most 10, and are shown in the step: they
  are decoded within the server's limits and made again before they are kept, and one that is no image the server reads
  is named with the reason. Their base64 may be 8 MB in all, over the `max-result-bytes` of the rest. An error's images,
  audio and other resources are named, never fetched; a result past `max-result-bytes` is refused. A picture's text is as
  untrusted as the rest. This server's own MCP endpoint names the images of a tool's result and does not send them.
- **Protocol**: `server/discover` at 2026-07-28 (stateless, `_meta` with the version, the client's capabilities, URL
  elicitations, and its info; the `MCP-Protocol-Version`, `Mcp-Method` and `Mcp-Name` headers), else the legacy
  protocol: `initialize` at 2025-11-25, `notifications/initialized`, the `Mcp-Session-Id` on later requests (made again
  once when the server forgets it). Answers may be JSON or event streams. `tools/list` is read page by page (4 MB for
  all the pages) and kept for its `ttlMs` (else `tools-ttl-ms`, and at least 10 s) per server, address and credential; a server that fails is not asked again for a
  minute, and its tools alone are left out of the catalog (logged).
- **MRTR**: an `input_required` with a URL elicitation pauses the local run AuthRequired with the server's link (https,
  or http only to an internal host of a private row; its host on a line of its own, and whether it is the server's own or another site's) and Done or Cancel; Done goes on
  only to the origin the call waits on (a row moved meanwhile sends nothing); Done retries the call with its `requestState` and the elicitation accepted (the server's own approval
  may still wait: the run waits again with the same link), Cancel ends it. Against a Moqui server this is its approval
  link: the remote's owner approves there, then Done here runs the call once.
- **Addresses and credentials**: as for remote agents in [A2A](A2A.md#delegating-to-remote-agents): admin URLs only,
  https and no internal address unless `allowPrivateNetwork` (and http only to an internal host), internal addresses refused at connect time, no redirects,
  the row's `timeoutSeconds` (else `call-timeout-seconds`); `authJson` encrypted and never shown. With `perUserAuth` each user
  calls with their own token (`AgentMcpUserToken.tokenJson`, the same shapes), and a user without one gets no tools of
  that server.
- **Conf**: `<mcp client-enabled="true" call-timeout-seconds="60" tools-ttl-ms="300000" max-result-bytes="1000000"/>`.

Tested in `crates/moqui-llm/src/tools/remote_tests.rs` against fixture servers on loopback (a 2026-07-28 server, a
legacy one with sessions and event streams, the fence and sim refusals, the SSRF limits) and in
`crates/moqui-host/tests/it/agent_remote.rs` against this server's own MCP server on a second server over loopback
(a READ tool, and a write through both servers' approvals).

## Not yet

- JWT access tokens and tokens of another authorization server (an access token is a Moqui login key of the `mcp`
  scope), more access levels than read only and ask before changes, and a `public-url` with a path for OAuth.
- `subscriptions/listen`, `listChanged` and resource updates (the TTL is the freshness hint), `completion/complete`
  for a prompt's arguments, progress notifications and SSE answers.
- The legacy `initialize` protocol (2025-11-25 and earlier) for older clients; such a client gets 400 HeaderMismatch or
  UnsupportedProtocolVersion and does not connect.
- A client that cannot show a URL elicitation has no other way to have a write approved, unless it is a remote chat
  member writing in its turn.
- In the client: OAuth sign-in for `perUserAuth` (each user's token is set as a row for now), form elicitations, a
  legacy server's requests in its streams (such a call fails), resources and prompts of remote servers.
- The conformance scenarios that need the suite's reference tools (`tools-call-*`, `input-required-result-*`,
  resources, prompts, completion, SSE) do not apply to this server's tools and were not run.
