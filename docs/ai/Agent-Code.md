# Agent Code

Agent Code uses Moqui conversations, runs and approvals for coding work. It supports the native socket
and a subset of the T3 Code browser protocol. See the [NOTICE](../../runtime/components/base/agent-code/NOTICE)
and [design](../../plans/agent-code/README.md).

The code: the component [runtime/components/base/agent-code](../../runtime/components/base/agent-code/README.md), the
crate [crates/moqui-code](../../crates/moqui-code), and the socket in `crates/moqui-host/src/agentws.rs` (the host's
`code` feature, in every package).

## Turn it on

The `/agentws` endpoint of the webroot webapp is the one switch of Agent Code: while it is on, the socket and the
descriptor are mounted; while it is off, they are 404 and every `org.moqui.code` service a client can call refuses
("Agent Code is off on this instance"), so the REST resources and MCP tools built on those services are off too
(`moqui_code::switched_on`). It is read at each request, so a change holds as soon as the conf has it.

```xml
<webapp name="webroot">
    <endpoint path="/agentws" enabled="true"/>
</webapp>
```

| `enabled` | Effect |
|---|---|
| `dev` (default) | On only on a dev instance (`<instance purpose="dev"/>`) |
| `true` | On |
| `false` | Off; `/agentws` and the descriptor are 404, and the services refuse |
| anything else | An error in the log, and off |

Give each user a group:

| Group | Permissions | For |
|---|---|---|
| `AGENT_CODE_USERS` | `AgentCodeUse` | Own threads, settings and runs |
| `AGENT_CODE_HOSTS` | `AgentCodeUse`, `AgentCodeHost` | Run as the server's OS user (terminals, scripts, full access) |
| `AGENT_CODE_ADMINS` | `AgentCodeUse`, `AgentCodeAdmin` | Server settings and policy, read all runs and outputs |

`org.moqui.code.RunDatasetServices` records runs and their outputs. The signed-in creator owns the run. Only
that owner can update it or append outputs, and a linked conversation must be theirs. `AgentCodeAdmin` can also
list and read other users' runs and outputs. A project filter grants no access. Generic entity access is closed.
`record#AgentRun` accepts up to 256 outputs and 4 MiB per request and limits the stored outputs of a run to the
same bounds. Retrying an output with the same SHA-256 digest skips it. Build caches stay out of this dataset.

`ADMIN` has `AgentCodeUse` and `AgentCodeAdmin`. `AgentCodeHost` and `AgentCodeAdmin` are sealed: only a holder grants
them.

## Use a T3 Code browser build

The browser uses the same Moqui origin and session. Enable the Agent Code endpoint as described above.
The server package includes the protocol adapter. The operator supplies the browser bundle.

1. Prepare a dedicated T3 Code checkout at `0fb94661942672102b35eccca076c4c8a7573e51`.
2. Install its locked dependencies with the upstream build tools.
3. Run the [bundle helper](../../scripts/build-agent-web.sh) from the MR Moqui checkout.
4. Keep the output read-only and separate from all project workspaces.
5. Set `MOQUI_AGENT_WEB_DIST` to the absolute output directory before starting the host.
6. Sign in to Moqui with `AgentCodeUse`. Open `/agent-code/` on that origin.

```sh
scripts/build-agent-web.sh /srv/src/t3code /srv/bundles/agent-web
export MOQUI_AGENT_WEB_DIST=/srv/bundles/agent-web
./moq run
```

The output directory must be new. Its parent must exist. The helper sets the router and asset base paths.
It restores the source router on exit. Keep the upstream license and third-party notices with the output.
Only deploy trusted builds. Their scripts have access to the signed-in user's origin.
Unset the variable and restart to remove the browser mount. This leaves the API available under the endpoint switch.

| Route | Purpose |
|---|---|
| `/.well-known/t3/environment` | Public environment ID, compatibility version and capabilities |
| `/api/auth/session` | Check the signed Moqui session |
| `/api/auth/websocket-ticket/rpc` | Issue a session-bound ticket for one connection on this node within 30 seconds |
| `/api/projects`, `/api/orchestration/shell` | Read available projects and the user's active and archived threads |
| `/api/orchestration/threads/{id}` | Read detail, or append `/bounded` or `/transcript` |
| `/ws?orchestrationProtocol=2` | Effect JSON RPC with a same-origin session cookie and optional ticket |

Use a project with an active member or owner record. Configure its work root and an installed harness driver.
The model picker reads checked provider instances. It omits unchecked instances, private paths and credentials.
The server accepts launch, text turns, queue controls, runtime approvals and supported thread commands.
The launch transaction records the first message and effect together. Failed provider startup remains visible on the run.
A reconnect reads a fresh snapshot. The browser must acknowledge stream chunks to receive updates.

The adapter currently sends full snapshots. Each socket allows 64 streams. A stream snapshot must fit in 1 MiB.
Each browser asset must fit in 64 MiB. The server rejects symbolic links, source maps and hidden files.
Remote pairing, desktop integrations, attachments and structured output remain outside this browser interface.

## Use Assist from MR Code

1. Enable the Agent Code endpoint. Sign in with both `AgentCodeUse` and `AgentUse`.
2. Configure a model in System → LLM. Bind the `assist` feature to it.
3. Add `code` to the `assist` agent’s surfaces. Keep the other surfaces that you use.
4. Start a scratch thread in the browser. Select **Moqui Assist**, manual approval and the default interaction mode.
5. Send a text message. Reconnect to read the persisted messages and run state.

The browser uses Orchestration V2. The native provider selects the configured Assist agent.
It cannot set a different model endpoint, caller, tool grant or approval policy.
Code has no drawer context. Use an idle root thread. Native turns support cancellation.
The browser does not yet queue a second native turn or present interactive native tool approvals.
Harness threads keep their own queue, steering and approval commands.

`projects.ensureScratch` and `projects.createNew` store each user's projects below the runtime's `agent-projects` directory.
Opening an existing directory through `projects.mutate` requires `AgentCodeHost`. Only project creation is supported there.

## Delegated tasks

The framework owns `moqui.agent.AgentDelegatedTask`. Agent Code adds only `handoffJson` for checkpoint and path metadata.
Code channels use `mode=code`. Native Assist handles its own tasks, including older rows with no mode.
Only the owning executor can settle its task. The first terminal cause wins.
This development package starts with an empty database. It does not migrate older draft task records.

## Package a local installation

Use a Linux server with the code, LLM, embedded Postgres and HTTP features.
Build the framework browser libraries. Run `scripts/vault-wasm.sh`. Build a separately branded MR Code client. Preserve the browser license files.
Run [the packaging helper](../../scripts/package-agent-code.sh) with the server binary, browser directory and a new archive path.
The helper includes tracked runtime files and compiled browser assets. It omits live data and credentials.
Extract into a writable directory and run `./start`. Open `http://127.0.0.1:8181/Login` and create the first administrator.
The local package enables the code surface and binds HTTP to loopback. Keep its database and workspace directories private.
Unsupported calls fail. They do not route to a second server.

## Commands

A client changes state only through a command: `org.moqui.code.CommandServices.dispatch#Command`, or the method
`orchestration.dispatchCommand` on the socket. A command is a map with `type`, a `commandId` that the client makes
(1 to 40 letters, digits, `-`, `_` or `.`), and the fields of its type.

- The rows, the changes, the effects and a receipt are written in one transaction.
- The same `commandId` again answers the stored receipt (`replayed` true) and writes nothing.
- A refusal has an error code: `invalid_command`, `unknown_command`, `internal_only`, `not_found`, `conflict`,
  `forbidden` or `failed`.

The thread commands of P0: `thread.create`, `archive`, `unarchive`, `delete`, `settle`, `unsettle`, `snooze`,
`unsnooze`, `auto-settle.set`, `pin`, `unpin`, `pin.reorder`, `active.reorder`, `tag.set`, `visit`, `mark-unread`,
`notify.set`, `metadata.update`, `runtime-mode.set`, `interaction-mode.set` and `model-selection.set` (each is
`thread.<name>`). They act on Agent Code threads only: a conversation of Assist or of a room is `not_found`.

A thread's `modelSelection.options` are at most 4,000 characters of JSON, the names of a model, an effort and a branch 255
characters, and a user gives it at most 100 tags; more is `invalid_command`.

Work that must not run in the transaction (a title from a model, later a git push) is an effect: a row the effect worker
runs after the commit. The worker runs each minute (`run_AgentCodeEffects_frequent`) and when a command commits. A
failed effect tries again after 5 seconds, doubled each time, up to 8 tries; the row of one that failed for good is kept
30 days. An effect is queued only when the server has a handler for it: no model writes titles yet, so
`metadata.update` with `regenerateTitle` is `invalid_command`.

`thread.create` takes a `threadId` of the client's own, so that it can go on before the answer: a UUID or another plain id
of at most 40 characters, but no number, which is what the server gives itself.

## The socket

`GET /agentws?protocol=1` is a WebSocket of JSON text frames. Sign in with the session cookie or a full-account
`login_key` header. The first frame is the hello:

```json
{"hello": {"environmentId": "...", "protocol": 1, "serverVersion": "...", "label": "...", "platform": {"os": "linux", "arch": "x64", "machine": "server"}, "capabilities": {...}, "user": {"userId": "..."}}}
```

| From | Frame |
|---|---|
| client | `{"id":7,"m":"<method>","p":{...}}`; with `"s":true` it opens a stream |
| server | `{"id":7,"r":{...}}` answer, or `{"id":7,"e":{"code","message","requiredScope","requiredPermission"}}` |
| server | `{"id":8,"i":{...}}` stream item, `{"id":8,"end":true}` stream end |
| client | `{"id":8,"cancel":true}` ends a stream |
| both | `{"ping":n}`, `{"pong":n}` |

Methods: `server.getConfig`, `server.getDescriptor`, `orchestration.dispatchCommand`,
`orchestration.getShellSnapshot`, `orchestration.subscribeShell` (a stream), `settings.getClient`,
`settings.updateClient`, `settings.getServer`, `settings.updateServer` and `settings.getSchema`.

`orchestration.subscribeShell` sends a snapshot item (`{"kind":"snapshot"}`) and then a `{"kind":"change"}` item for each
change. With `afterSequence` it sends only the changes after that number. A commit on this node sends its changes at
once; another node's arrive with the next ping (25 seconds at most). A backlog comes in passes of about 5,000 changes or 4 MiB,
the next one at the next commit or ping.

Limits: a frame is at most 1 MiB, a socket holds at most 64 streams, and a socket silent for 60 seconds is closed. The
server sends a ping each 25 seconds. A user holds at most 16 sockets on a node (the next upgrade is 429), and sends at
most 600 frames a minute on a socket and 1,200 over all their sockets; a frame over that is answered with the error
`rate_limited` and does not run. A socket is closed with a reason: 1008 for a refusal (a user without `AgentCodeUse`, a sign-in that ended),
1011 for a server error (a check that could not run: try again), 1001 as the server stops.

`GET /.well-known/moqui/agent-code` answers the environment descriptor: the environment id, label, the machine kind
(`agent-code@machine-kind`: server, cloud, desktop or laptop), the server's major.minor version, the protocol and the
capabilities. Anyone can read it, so it has no user data and does not name the host, its OS or arch, or the exact
version; the hello and `server.getConfig` carry those to a signed-in user.

## Settings

`org.moqui.code.SettingsServices.get#Settings` and `update#Settings`, with `kind`:

| `kind` | Stored in | Needs |
|---|---|---|
| `client` | `UserPreference` `code.<name>` (device settings stay on the device) | `AgentCodeUse` |
| `server` | `InstancePreference` rows `code.server.<name>` (registered by `InstanceSetting`) | `AgentCodeAdmin` to change |
| `policy` | `InstancePreference` rows `code.policy.<name>` | `AgentCodeAdmin` |
| `schema` (read only) | `settings-schema.json` | `AgentCodeUse` |

An unknown name or a value of the wrong type is refused before anything is stored. A null value restores the default.

A change of a `server` or `policy` setting asks for a sign-in of the last five minutes, as every setting of the instance
does ([Recent-Auth](../security/Recent-Auth.md#administrators-tools)). A frame of the socket carries no such sign-in, so
`settings.updateServer` answers `reauth_required`: a client changes a server setting by `update#Settings` with the user's
session. The user's own settings (`client`) are not asked about.

## Test

`./moq test agent-code` runs the regression specs; `cargo test -p moqui-code` runs the unit tests.
