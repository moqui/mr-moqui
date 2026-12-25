# Agent Code

Agent Code runs coding agents on `AgentConversation` threads: MR Moqui's own engine, and later Codex, Claude and the
other harnesses. It is a port of T3 Code's features ([NOTICE](../../runtime/components/base/agent-code/NOTICE)). The
plan is [plans/agent-code](../../plans/agent-code/README.md); phase P0, the base, is built. The app screens come in
phase P1.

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
