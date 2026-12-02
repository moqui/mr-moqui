# Chat commands

A user's direct room with the node takes each line as a command and answers in the room. It is a feature of Chat and
knows nothing of meshes: a line can come from the web, the apps, an XMPP client, or any bridged network whose adapter
proves who sent it. One command, one answer: nothing is interactive. The plan is
[Chat-Mesh §4.5](../../plans/Chat-Mesh.md#45-chat-commands); admin commands over a mesh (§4.6) build on it.

Contents: [the node's room](#the-nodes-room) · [registered commands](#registered-commands) ·
[the command line](#the-command-lines-commands) · [assist](#assist) · [sender verification](#sender-verification) ·
[answers](#answers-cutting-and-more) · [audit](#audit) · [code and tests](#code-and-tests)

## The node's room

- **The node** is the seed user `_NODE_` ("Node", username `_node_`, no password: nobody signs in as it). Its answers are
  its messages.
- **The room** is the user's direct room with the node: Chat's new-chat menu offers **Server commands** to a user with
  `CHAT_COMMAND` or `SSH_SHELL` (`ChatCommandServices.open#NodeRoom`, which finds or makes it; the `nodeRoom` transition
  of `BasicComms/Chat`). `CHAT_COMMAND` is granted to `ADMIN`; an app grants it to the groups whose people should have
  the registered commands.
- **How a line arrives.** `ChatCommand.secas.xml` calls `queue#NodeLine` after each `send#Message`, in the sender's own
  context (one indexed read of the node's membership). For a room of the node it decides there, where the sender's
  request is, whether the `moqui>` prompt's place rule is met (below), and has `handle#NodeLine` run once the message
  commits, with that answer. The handler reads the message, its sender, the room, its members and its origin from the
  database; the place is the one parameter it takes from `queue#NodeLine`, which no one else may call it with
  (`handle#NodeLine` is not remote and granted to nobody).
- **Ignored:** the node's own messages (no loop), any room that is not a direct room of the node, a forwarded message (a
  forward's text is another person's), a message an agent's run sent (a run never posts a command as its user), and a
  room of the node with more than one other member (logged, no answer to each message).

## Registered commands

The commands for ordinary users: a verb, a service behind it and a permission. A short argument, a short answer.

| Verb | Service | Permission | Answers |
| --- | --- | --- | --- |
| `help` | `run#Help` | `CHAT_COMMAND` | The commands the user may use here: the registered ones whose permission they hold, `more`, `assist` for a user of the agents, and the command line's when they are open to the user |
| `status` | `run#Status` | `CHAT_COMMAND` | The server's version and purpose, this instance and the user |
| `jobs [failed]` | `run#Jobs` | `ADMIN_OPERATION_VIEW` | The last 10 service job runs, or the last 10 that failed, each with its time in the user's zone and its first error |

**A component registers a command** with a seed row of `moqui.chat.ChatCommand` and a service that implements
`org.moqui.chat.ChatCommandServices.run#ChatCommand`:

```xml
<moqui.chat.ChatCommand verb="order" serviceName="mycomp.OrderCommands.run#OrderStatus" requiredPermission="ORDER_VIEW"
        description="an order's status" argsHint="&lt;orderId&gt;" sequenceNum="20"/>
```

```xml
<service verb="run" noun="OrderStatus" allow-remote="false">
    <implements service="org.moqui.chat.ChatCommandServices.run#ChatCommand"/>
    <actions>
        <entity-find-one entity-name="mycomp.Order" value-field="order"><field-map field-name="orderId" from="args"/></entity-find-one>
        <if condition="!order"><message error="true">No order ${args}</message><return/></if>
        <set field="text" value="Order ${order.orderId}: ${order.statusId}"/>
    </actions>
</service>
```

- **In:** `args` (the words after the verb), `chatRoomId`, `bridged` (the line came through a bridge: keep the answer
  short and leave out any sealed value, a key, a password or a token), `commandLine` (the command line's commands are
  open to the user here, for `help`). **Out:** `text`, plain text. An error message is the answer.
- **It runs as the user,** with authorization on, under the service's own authorization: the registration adds no right.
  A user calls the service as they would anywhere else, so the component's setup data grants it (the framework's own are
  granted to `ALL_USERS` and check their permission themselves). A refusal before the call (no grant of the service) is
  the vague answer.
- **Checked when read** (`find#ChatCommands`, as `find#MapAdapters` checks map adapters): a row naming a service that does
  not exist or does not take the interface's in-parameters, or naming no permission, is logged by name and left out; a
  disabled row (`disabled` Y) is left out. One bad row never takes the others with it.
- A registered verb comes before the command line's: a user without the registered `status`'s permission still has the
  prompt's `status` when the command line is open to them.

## The command line's commands

`service <name> [json]`, `entity <name> [json]`, `js <code>`, `cache clear [name]` and `status`, with the grammar of the
`moqui>` prompt ([Terminal](../ui/Terminal.md)), run by the host (`moqui-host` `command/chat.rs` through moqui-core's
`Extension::chat_command_line`):

- **The prompt's gates:** a build with the dev tools, `terminal@command-line` on (`dev` by default: a dev instance),
  `SSH_SHELL`, and the place rule of a command line session ([Terminal](../ui/Terminal.md#who-may-open-what-and-from-where):
  this machine, or `terminal@remote` with HTTPS and a sign-in within the hour, and the server's own origin), asked of the
  request the message was sent in (the host's `Extension::chat_command_place`). A message sent with no HTTP request (an
  XMPP client's app password, an API key, a scheduled send through `run#AsSender`) never meets it, nor does a request
  whose user is not the message's sender: from those, registered commands and `assist` only. From a bridge the command line waits for an unlocked admin session (below).
- **As at the prompt:** logged in as the user, `service`, `entity` and `js` inside the Tools app's root screen, so the
  user's authorization for it applies; `entity` finds at most 100 rows.
- **One line, one answer:** a multi-line `js` block is not offered, and nor are `sh`, `attach`, `apps`, `sessions`,
  `capture`, `send`, `wait` or the vault leases: such a command says it is not offered in chat.
- **What is checked for sealed values,** from any origin (an answer is kept in the room, synced to devices and shown
  again): an `entity` find of an entity with an encrypted field (`encrypt="true"`) is refused before it runs, and a JSON
  answer of `service`, `entity` or `js` with a field that names a secret (`moqui_core::context::secret_parameter`) or has
  the name of a field some entity encrypts (`configJson`) is withheld after; the command's one audit row says which.
  Nothing more: a plain value `js` gives (a string, a number) is not filtered for a local session. Its answer is private,
  as every answer of the node (below): no room snippet, push text or search document.
- **From a bridge,** even a verified one, they are refused until the admin session of
  [Chat-Mesh §4.6](../../plans/Chat-Mesh.md#46-admin-commands-over-a-mesh) is built: `chat_command::admin_open` is the
  check it plugs into. `js` stays refused from a bridge even then (the rule CM6 builds on): a plain value cannot be
  checked by field names.

## `assist`

`assist <instructions>` (the instructions may run over several lines) hands them to an Assist agent:

- **The agent** is the user's choice among the agents that serve chat (the preference `CHAT_ASSIST_AGENT`, an agent id),
  else `assist`, else the first agent that serves chat.
- **The run** is the user's, with the user's own authorization and no more (`AgentUse`, not an external user), on the
  chat surface, in the user's conversation of the room (`AgentServices.start#ChatCommandAssist`). The same line again
  starts no second run.
- **The answer** is the node's message in the room, cut as any answer. A run that takes more than 15 seconds says once
  that it is working, then answers when it ends. The run's approval and question cards are the node's messages too.
- **Approvals** are decided only from a browser session, as everywhere: the card in the room or the drawer. Over a mesh
  a write becomes §4.6's confirmation (CM6).
- **The model.** With the agents off or no model that can take a call, one line says no model is reachable. A model
  whose endpoint cannot be reached at call time (a connect error or a timeout, nothing answered) is tried once more on
  its binding's `fallback`, else on a model of an endpoint marked `local="true"` (the same tier first); the run records
  it (`AgentRun.fellBackFromModelId`, the event `model.fallback`) and keeps to the fallback, with its context window,
  for the rest of the run on that node. A 4xx or 5xx is the model's answer and is not tried elsewhere.
- **From a bridge** it is an admin command: refused until §4.6.

## Sender verification

Commands are taken only from a verified sender, and never from a room with more than the two of them.

| Line | Taken |
| --- | --- |
| From a local session: the web, the apps, an XMPP client of a local user | Yes |
| Through a bridge (its `ChatEventExternal` is `CeoInbound`), sent as a local user | When the bridge's adapter declares `sender_verified` ([Chat-Bridges](../interfaces/Chat-Bridges.md#the-adapter-contract)): a mesh radio does, for the lines of a registered address, on a link to the radio the server trusts (USB, a loopback address, or a network an administrator trusts), `!<command>` ([Chat-Mesh](../interfaces/Chat-Mesh.md#the-line)); SMS and GroupMe do not, nor does a bridge with no adapter in the build |
| From an external actor of a bridge (no local user) | No |
| In a room of more than the user and the node | No (no answer) |
| From a user who holds neither `CHAT_COMMAND` nor `SSH_SHELL` (a direct room anyone may make with the node) | No (told once in the room, then logged only) |
| From an account that may not sign in now | No |

A refusal, whatever the reason, is one vague line: "That is not available here." The audit row says why.

## Answers, cutting and `more`

- An answer goes back cut to fit its network: the bridge adapter's `text_max`, else 4,000 characters for a local
  session. A cut answer ends with what is left and the whole answer's size, `(more: 1200 of 5200 chars)`, at a line end
  where there is one.
- **`more`** gives the next part. The rest is kept per room (`moqui.chat.ChatCommandMore`) for 30 minutes, for the user
  whose answer it was, and the next answer replaces it; at most 262,144 characters of an answer are kept.
- The command line's answers are preformatted (`<pre>`, JSON keeps its indent); others are plain paragraphs.
- What a command read is shown in the room only: the node's answers are sent with `send#Message`'s `privateText`, so the
  room list and a device's push show "Command answer" instead of a snippet, and they get no search document, link
  preview or links list.

## Audit

Every command the node runs or refuses is a row of `moqui.terminal.TerminalSession` of kind `chat`, as the terminal's
command lines are (kept 90 days): the user, `commandLine` (the verb; for the command line's commands the prompt's audit
text, a service's or entity's name and `js sha256:<hex>`, never arguments or code), `clientIp` (`chat`, or
`chat bridge <id>`), `label` (`chat room <id>`), `remote` (Y from a bridge) and the exit status (0 ran, 1 failed or
unknown, 2 refused, with the reason in `commandLine`). One row a command: a command line answer withheld for a sealed
value is the host's one row, with the refusal.

## Code and tests

- moqui-core `service/chat_command.rs`: the handler, the sender rule (`verdict`), the line (`parse`, `route`), the cut,
  `more`, `help` and `status`, and the hook type `CommandLineFn`. `service/chat_bridge.rs`: `Capabilities`'
  `sender_verified` and `text_max`.
- moqui-host `command/chat.rs` (the hook, with the dev tools and the terminal client) over `command/shell.rs`
  (`run_here`, the audit) and `term/access.rs` (`check_chat`).
- moqui-llm `chat_command.rs` (`start#ChatCommandAssist`), `chat.rs` (answers as the node in its room, the working
  line), `registry.rs` and `run/step.rs` (the fallback of an unreachable endpoint).
- Framework: `ChatCommandServices.xml`, `ChatCommand.secas.xml`, `ChatEntities.xml` (`ChatCommand`,
  `ChatCommandMore`), `data/ChatCommandData.xml`.
- Tests: `cargo test -p moqui-core --lib chat_command`, `cargo test -p moqui-host --lib command::chat`,
  `cargo test -p moqui-llm --lib an_unreachable_endpoint`, and `./moq test framework --spec ChatCommands`.
