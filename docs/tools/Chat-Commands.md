# Chat commands

A user's direct room with the node takes each line as a command and answers in the room. It is a feature of Chat and
knows nothing of meshes: a line can come from the web, the apps, an XMPP client, or any bridged network whose adapter
proves who sent it. One command, one answer: nothing is interactive. The plan is
[Chat-Mesh §4.5](../../plans/archive/Chat-Mesh.md#45-chat-commands); admin commands over a mesh (§4.6) build on it.

Contents: [the node's room](#the-nodes-room) · [registered commands](#registered-commands) ·
[the command line](#the-command-lines-commands) · [assist](#assist) · [sender verification](#sender-verification) ·
[admin over a mesh](#admin-over-a-mesh) · [answers](#answers-cutting-and-more) · [audit](#audit) ·
[code and tests](#code-and-tests)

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

A command that changes something says so with `changing="Y"`: over a mesh it then runs only once its confirmation number
comes back ([below](#admin-over-a-mesh)).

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
- **It runs as the user,** with authorization on, under the service's own authorization: the registration adds no right,
  and a line sent by a narrow credential (an app password, an access token) is run with what that credential may do.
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
  this machine, or `terminal@remote` with HTTPS and a sign-in within the hour, the server's own origin, and a command line
  this session opened after a sign-in in the last five minutes or such a sign-in now), asked of the
  request the message was sent in (the host's `Extension::chat_command_place`). A message sent with no HTTP request (an
  XMPP client's app password, an API key, a scheduled send through `run#AsSender`) never meets it, nor does a request
  whose user is not the message's sender: from those, registered commands and `assist` only. From a bridge an unlocked
  admin session of the address stands for the place rule ([below](#admin-over-a-mesh)); the other gates hold.
- **As at the prompt:** logged in as the user, `service`, `entity` and `js` inside the Tools app's root screen, so the
  user's authorization for it applies; `entity` finds at most 100 rows.
- **One line, one answer:** a multi-line `js` block is not offered, and nor are `sh`, `attach`, `apps`, `sessions`,
  `capture`, `send`, `wait` or the vault leases: such a command says it is not offered in chat.
- **What is checked for sealed values,** from any origin (an answer is kept in the room, synced to devices and shown
  again): an `entity` find of an entity with an encrypted field (`encrypt="true"`), or of a view that gives one under any
  name, is refused before it runs, and a JSON answer of `service`, `entity` or `js` with a field that names a secret
  (`moqui_core::context::secret_parameter`) or has the name of a field some entity encrypts or a view gives one under
  (`configJson`) is withheld after; the command's one audit row says which.
  Nothing more: a plain value `js` gives (a string, a number) is not filtered for a local session. Its answer is private,
  as every answer of the node (below): no room snippet, push text or search document.
- **From a bridge,** even a verified one, they run only inside an unlocked admin session of a registered address
  ([below](#admin-over-a-mesh)), `service`, `cache clear` and `js` once confirmed. `js` too, decided in CM6: the plan
  offers it there, and its answer is checked as far as it can be: a JSON answer as above, and a plain value that looks
  like a key or a token (a word of 24 or more characters of a key's alphabet, letters and digits both) is withheld. That
  last check is a heuristic: a script can always shape a secret so it passes, so the sealed-value rule rests on what a
  session may not do (below), not on this filter.

## `assist`

`assist <instructions>` (the instructions may run over several lines) hands them to an Assist agent:

- **The agent** is the user's choice among the agents that serve chat (the preference `CHAT_ASSIST_AGENT`, an agent id),
  else `assist`, else the first agent that serves chat.
- **The run** is the user's, with the user's own authorization and no more (`AgentUse`, which an external user
  and a [guarded account](../ai/Guarded-Accounts.md) never hold), on the
  chat surface, in the user's conversation of the room (`AgentServices.start#ChatCommandAssist`). The same line again
  starts no second run.
- **The answer** is the node's message in the room, cut as any answer. A run that takes more than 15 seconds says once
  that it is working, then answers when it ends. The run's approval and question cards are the node's messages too.
- **Approvals** are decided from a browser session, as everywhere: the card in the room or the drawer. A run started
  from an unlocked mesh admin session also asks its address `confirm <n>: <summary>` for each write
  ([below](#admin-over-a-mesh)), but for one by a tool of a screen or a landing, which is approved in Assist alone.
- **The model.** With the agents off or no model that can take a call, one line says no model is reachable. A model
  whose endpoint cannot be reached at call time (a connect error or a timeout, nothing answered) is tried once more on
  its binding's `fallback`, else on a model of an endpoint marked `local="true"` (the same tier first); the run records
  it ([Assist, On the server](../ai/Assist.md#on-the-server), A fallback is recorded) and keeps to the fallback, with its context window,
  for the rest of the run on that node. A 4xx or 5xx is the model's answer and is not tried elsewhere.
- **From a bridge** it is an admin command: only inside an unlocked admin session ([below](#admin-over-a-mesh)).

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

## Admin over a mesh

For emergency administration with no network but the mesh (plans/archive/Chat-Mesh.md §4.6, CM6): the command line's
commands and `assist` from a person's own radio, a registered address
([Chat-Mesh](../interfaces/Chat-Mesh.md#a-persons-radio)). Off by default everywhere. **Not checked with a radio yet:**
built against fake radios.

**The seven checks,** each the same vague refusal and each audited, all in `mesh_admin::gate`:

| # | Check | Where |
| --- | --- | --- |
| 1 | The instance allows it: `chat/mesh@admin-commands` `admin` (`registered`: the registered commands only; `off`, the default: no command from any bridged sender; any other value is `off`, logged as an error). A server at `admin` says so in its log at start | conf, `mesh_admin::level` |
| 2 | The user holds `MESH_ADMIN` (sealed, on `ADMIN_ADV`), and `SSH_SHELL` for the command line's commands | the gate; the host's gates hold too (`terminal@command-line`, the dev tools) |
| 3 | The user turned it on for this address: Settings › Chat › Mesh, Turn on, a dialog with the radio's key and what it opens, an optional end date (`enable#AddressAdmin`: their own address, a signed-in request over IP, a strong sign-in, a password and a second factor or SSO, in the last hour) | `ChatAddress.adminEnabled`, `adminThruDate` |
| 4 | An unlocked session of this address (below) | `MeshAdminSession` |
| 5 | A changing command is confirmed (below) | `MeshAdminConfirm` |
| 6 | No replays: a line seen before (the SHA-256 of address, timestamp and text, kept a day, and past the day while it is at the last accepted timestamp; on a network whose messages carry no time of the sender's, Meshtastic, of address, packet id and text, kept 30 days), one whose sender timestamp is earlier than the last accepted from the address (two in one second share one, CM0), and one whose app counter is not past the last are dropped with no answer, audited, and neither counted nor ending a session, so a recorded line sent again locks no one out; an app's MAC must be good (below) | the adapter's `accept#Line`, `MeshAdminLine` |
| 7 | A direct message over a trusted link: the bridge the line came through verifies its senders (`sender_verified`: a serial radio, a loopback TCP one, or a network an administrator trusts), for the command lines and for `unlock`, `lock` and `where` alike (a `lock` through an untrusted link is dropped silently); a channel never posts as a user and a prefix two contacts share is refused (CM3) | `accept#Line` with the receiving bridge (kept on `MeshAdminLine`), and the origin |

The adapter accepts a line before it posts it, under the event id it posts it as; the node finds the accepted line by
that id (`MeshAdminLine.externalEventId`). A line that came any other way, another bridge or a post that did not pass
`accept#Line`, has none and meets no check of 6.

**The session.** `unlock <code>`, with a code of the user's authenticator or one of their single-use codes
(`validate#UserAuthcFactorCode`, which takes it: a single-use code ends, a TOTP step is used). `unlock` alone opens one for
a user an administrator marked trusted, where the radio's messages carry its own time (MeshCore) or the address has a
command key: a radio running Meshtastic without one always needs a code, and is told so (System › Mesh Admin, `grant#AdminTrust`: by another holder of `MESH_ADMIN_TRUST`,
never oneself, with a reason and an optional end date; the dialog says what it trades away; the user sees it on their
radios in Settings; setting or ending it writes an audit row and tells the user and the administrators). A session is
that address's alone, for `chat/mesh@admin-session-minutes` (10), and ends on `lock`, at its time, and on any refusal,
`unlock` with no code and no mark among them. `unlock`, `lock` and `where` are answered by the adapter and never posted to
a room, so a code never stays in one: any line whose first word is `unlock`, after `!` or a room's number (`0 unlock
123 456`) too, is the adapter's, its code's words joined.

**What a session may do.** Within an unlocked session the command line has the user's own full authority, as the plan
intends for emergency administration: whatever the user may do at the `moqui>` prompt, and `js` can do what the server
can. What follows is defence in depth: it closes the known ways a session could widen its own access or outlast itself,
not every way a script with the server's power could. Its commands run marked as a command over a mesh
(`ExecutionContext::mesh_origin`, set by the node around the run and cleared by nothing a script can call), and the mark
goes with the work they hand on: another user's context, async calls, closures on the service and request workers, a
call the full queue stores as a job and the tx rules' outbox rows (`meshSession` in the stored call), and an agent run:
one an `assist` line started, or one started under the mark (`ec.llm.startRun`, a child run), keeps the mark on its
`MeshAdminRun` row for its whole life, so each step, tool call and resume runs marked (a mark that cannot be read
marks the run). A scheduled chat message is not made under the mark. `assist` from a local session keeps CM5's rule
(it is no command-line command, so it needs no place rule). Under
the mark, whatever a script does with authorization:

- the entity layer (`mesh_admin::guarded_write`) refuses every write of an entity of `use="configuration"` (what the
  server is set to do: screens' settings, templates, ETL mappings, report definitions, the agents and their triggers,
  tools and policies, enumerations, a user's preferences), and of the entities of `mesh_admin::GUARDED_ENTITIES` by
  name, of any other use: the mesh admin entities, `ChatAddress` (no new address, no end date or key taken off),
  `MeshRadio` and a run's mark; an account's sign-in and credentials (the account, second factors, login keys, app
  passwords and codes, SSH keys, password history, device credentials and the apps' and an edge node's pairing codes,
  delegated sessions, SSO hand-offs, MCP and XMPP tokens, a mailbox's OAuth tokens, a SIP device's verifier, chat
  devices and keys, API clients and MCP OAuth grants); links and shares that let someone in (guest shares, chat
  invite links, call links, an application's invitations of staff and outside contacts, a terminal session's, a
  calendar's and a contact book's shares, an edge node's and a managed instance's pairing, the leave for an outside
  pipeline run), but for an update that only ends an invitation, a link, a share or a grant (its end set or put sooner,
  or it is revoked; what deletes such a row or makes one is refused whole: deleting a calendar or a contact book that has
  shares, handing over one that is managed by a share, making a shared contact book or an organization's calendar, and
  merging two parties when the merged one has a contact grant to move), and the chat bridges; who holds what (groups, members, group permissions, permissions, capability bundles, artifact
  groups, grants and filters, entity filters, the terminal's OS accounts, the sign-in providers and their role maps);
  the keyring and sealed values, a vault's members, machine access and keys; work that runs later (service jobs, their
  parameters and users, the outbox, a scheduled chat message); and what holds code (a wiki space, the database
  resource rows, agent code policies, project scripts and webhooks, git rules, schedules and webhooks, report
  definition versions, email rules, system message hooks); and the nontransactional entities that grant access or run
  later (drives, their members and shares, wiki space users, git repositories, mirrors and leases, CI environments,
  runner pools, runners and secrets, deployments, external data sources, a managed instance's actions and its recovery
  and sealed shares, a deployed component's attestation and history). Other nontransactional entities are ordinary
  work (contact details, form responses, wiki pages, ETL runs, drive files' tags and trash) and are written as the user
  may. The framework's own writes of a few of them under the mark
  (its queueing, the resource facade's database files once their names passed, a run's mark) are scoped to those
  entities (`FrameworkWrites`). Business data, an order's status or a party, is written as the user may; an entity an
  application marks `configuration` that holds business data (mantle's `EmploymentSalary`, `RateAmount`,
  `ProductStoreProduct`, `GlAccount`, ...) is refused too;
- nothing on the server's disk is written, deleted or moved but under the runtime's `tmp` (a `file`, `runtime` or
  `component` location, as `scheme:` or `scheme://`, resolved to its path with its `..` and symlinks followed); no
  `git://` location (a commit a pipeline or a hook runs is code planted for later); on any storage no location with a
  `.` or `..` segment, and, in any segment of it (a trailing `/` or space a parser drops changes nothing), no `.env`, key
  or certificate (`.pem`, `.key`, `.crt`, `.p12`) and no file of a kind the server runs or
  compiles (the script runners' `.xml` and `.js`, the templates `.fancy`, `.html.fancy`, `.md.fancy`,
  `.fancy-locked`, and `.mjs`, `.ts`, `.groovy`, `.ftl`, `.qvue`, `.tui.json`, `.toml`, `.properties`, `.sh`,
  `.wasm`); a change set is checked in each change, both ends of a move, not by its root alone; no conf setting is
  changed and the conf is not reloaded;
- no SQL that changes the database runs (`run#Sql` with `allowChanges`, DDL), and no database job;
- `require#RecentAuth` is not passed for disabled authorization, and every `MeshAdminServices` write needs a signed-in
  request over IP;
- a `service` line runs as a generic call (as Tools' Service Run), so its entity-auto writes refuse the entities only
  their own services write;
- a service a row names runs only when the server lists it for that use, from any origin: a room member's `agentRef`
  only when `chat@agent-entry-services` names it (`deliver#AgentMessage`, else `notEntryService`), and a conversation's
  `startServiceName`, `cancelServiceName`, `inputServiceName` and `eventsServiceName` only when the service is the
  native one or declares it implements it.

**Not writable from a mesh.** The rule refuses business data that an application marks `configuration`; for these,
use the web. In mr-mantle: `ProductStoreProduct`, `ProductStorePromotion`,
`ProductStorePromoParameter`, `ProductStorePromoProduct`, `ProductStoreApprove`, `ProductPriceModify`,
`ProductPriceModifyParameter`, `StoreChannelConnector`, `EdiConnection`, `EdiProfile` and its documents and codes,
`GlAccount` and the ledger's configuration rows (`*GlAccount`, `GlAccountType*Default`, `InvoiceTypeTransType`,
`PartyAcctgPreference`), `FinancialAccountType`, the shipping gateway's configuration, `EmplPosition` and its classes,
`PayGrade`, `PayGradeSalary`, `RateAmount`, `EmploymentSalary`, `BenefitType`, the payroll adjustments, allowances and
localizations, `PartySettingType`, `ContactMechPurpose` and `TimePeriodType`; in the framework a user's own preferences
(`UserPreference`), enumerations and status items, a wiki space and its users, drives and their shares.

**Confirmations.** A changing command, the command line's `service`, `cache clear` and `js` and a registered command marked
`changing`, is answered `confirm 4821: service org.moqui.Foo.update#Bar ...` (the command and its target, never its
arguments' values) and runs only when the same address sends `4821` within `chat/mesh@confirm-seconds` (60) while its
session lasts; `no 4821` declines it. A wrong number is refused, a failure, and ends the session. `entity` (a find) and
`status` run at once. A bare number goes to the room with the node only while a confirmation waits for the address.

**An agent's writes.** `assist` runs inside a session; each write its run asks for, besides the card in the room, asks
the address `confirm <n>: <the approval's summary>` (cut to 120 characters), but for one by a tool of a screen or a
landing, which is approved in Assist alone. `<n>` approves and `no <n>` denies it through
`Decider::mesh` (moqui-llm: channel `mesh`, made only from the open session of the run's address while the instance is at
`admin` and the user holds `MESH_ADMIN`, never in an agent's context or a command over a mesh, lapsing with the session),
after the node checks the assist gate again (the trusted link among it). `decide#MeshApproval` takes only an approval
of a run a line of that session's address started (`MeshAdminLine.agentRunId`), and never a call with a request (Tools'
Service Run). Silence leaves it for the web.

**The app's command MAC.** An mr-moqui app's address gets a command key at linking, over IP (`create#CommandKey`: 32
random bytes, answered once, kept encrypted on the address, with a strong sign-in in the last hour; the desktop app calls
it, CM9). A kept key that does not read (it did not decrypt) refuses every command line of the address. The key ends with the
device whose app made it (its sign-out, or the device revoked), and admin is then off for the address until turned on again. Each command line from that
address, the `unlock` and a confirmation number included, then ends with ` ~<counter>.<mac>`: the counter in decimal,
greater than the last accepted; the MAC the first 8 bytes of HMAC-SHA256 under the key over `moqui-mesh-cmd`, a zero
byte, the counter as 4 bytes big-endian and the text before the suffix, in unpadded base64url (11 characters). It is
beside the unlock, not in place of it; the suffix is taken off before the line is posted.

**Around them.**

- **A radio's clock ahead:** a line whose sender timestamp is more than 10 minutes past the server's clock is not taken
  and not kept as the last (which would drop the radio's own later lines); the radio is told its clock is ahead. One that changes what the radio follows and is
  older than its last, with a timestamp more than an hour before the server's clock, is not taken either, and the radio is
  told once a day that its clock is behind.
- **A message without its id:** where the messages carry no time, a command line whose packet has no id either is not
  taken without a command key, and the radio is told; its other lines are posted, and `unlock` with a code works. A session that is open stays open.
- **Failures slow down, never lock out:** a wrong code, a bad or missing MAC, a wrong number: the wait before the next
  try doubles from 30 seconds to an hour for that address, and each tenth in a row tells the user and the administrators
  (`MeshAdminFailures`). A right code starts the count again. `unlock` with no code and no mark is refused, not counted;
  a replay (above) is dropped, not counted.
- **Notices:** each unlock goes to the user's devices and to `ADMIN` (`MeshAdminUnlock`), as notifications are sent:
  at once when a network is up, at the next sync otherwise.
- **`lock all`** from any registered address of the user, or `lock#AllAddresses` (the user in Settings, or a holder of
  `MESH_ADMIN_TRUST` for anyone in System › Mesh Admin), ends every session of the user and turns admin off for all their
  addresses until turned on again over IP. `lock` and `lock all` are taken whatever the address's wait or MAC, since they
  only take access away, but not through an untrusted link, nor when seen before or older than the last line.
- **`where`** (plans/archive/Chat-Mesh.md §4.8) from any registered address of an open account (its line accepted, as a
  command's), answers with the server's local addresses and port as the apps' LAN path publishes them
  (`client_lan`: `Here: 192.168.1.20:443`), or that none is published. Decided in CM6: a linked address alone, since the
  app checks the server's pin at the address and the radio's holder linked it over IP; no admin switch.
- **Audit:** every session (`unlock`, `lock`, its end and why) is a `TerminalSession` row of kind `mesh-session`, every
  refusal and confirmation asked of kind `mesh-command`, and each command the node's own `chat` row: names and targets,
  never arguments.
- **Not offered over a mesh:** `sh` and host sessions, anything that shows a sealed value, linking a new address,
  changing a second factor, the trusted mark, the command key, and these switches (each needs a signed-in request over
  IP).

## Answers, cutting and `more`

- An answer goes back cut to fit its network: the bridge adapter's `text_max`, else 4,000 characters for a local
  session. A cut answer ends with what is left and the whole answer's size, `(more: 1200 of 5200 chars)`, at a line end
  where there is one.
- **`more`** gives the next part. The rest is kept per room (`moqui.chat.ChatCommandMore`) for 30 minutes, for the user
  whose answer it was, and the next answer replaces it; at most 262,144 characters of an answer are kept. From a bridge it
  gives only what was asked from the same radio. Of the command line's commands it gives the rest only where one would
  run now: over a bridge inside an unlocked admin session, in a local session where the command line is open to the user.
- The command line's answers are preformatted (`<pre>`, JSON keeps its indent); others are plain paragraphs.
- **An answer goes where its line came from.** A command sent from the web or an app is answered in the room alone, and
  neither the line nor the answer goes to a radio that follows the room; one that came over a radio is answered on
  that radio, by its follow of the room, and shown in the room. So does what an `assist` run says, by the line that
  started it (`append#Event` `answersEventSeq`). The node's answers are sent
  with `send#Message`'s `privateText`, so the room list and a device's push show "Command answer" instead of a snippet, and they get no search document, link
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
  `more`, `help` and `status`, the confirmations, and the hook type `CommandLineFn`. `service/chat_bridge.rs`:
  `Capabilities`' `sender_verified` and `text_max`. `service/mesh_admin.rs`: admin over a mesh, the gate of the seven
  checks, the replay checks and the MAC, sessions, confirmations, `lock all`, `where` and the user's and the
  administration's services (`MeshAdminServices.xml`).
- moqui-channels `mesh/inbound.rs` and `mesh/line.rs`: `unlock`, `lock`, `where`, a confirmation number, and each command
  line accepted before it is posted.
- moqui-host `command/chat.rs` (the hook, with the dev tools and the terminal client) over `command/shell.rs`
  (`run_here`, the audit) and `term/access.rs` (`check_chat`).
- moqui-llm `chat_command.rs` (`start#ChatCommandAssist`), `chat.rs` (answers as the node in its room, the working
  line, an approval asked over a mesh, `decide#MeshApproval`), `approval/mod.rs` (`Decider::mesh`), `registry.rs` and
  `run/step.rs` (the fallback of an unreachable endpoint).
- Framework: `ChatCommandServices.xml`, `MeshAdminServices.xml`, `ChatCommand.secas.xml`, `ChatEntities.xml`
  (`ChatCommand`, `ChatCommandMore`; the Mesh admin block: `ChatAddress`'s switches, `MeshAdminTrust`,
  `MeshAdminSession`, `MeshAdminLine`, `MeshAdminConfirm`), `data/ChatCommandData.xml`. Screens: basic-comms
  `BasicComms/Settings/Chat.xml` (Mesh, Admin commands from your radios) and `System/MeshAdmin.xml`.
- Tests: `cargo test -p moqui-core --lib chat_command`, `cargo test -p moqui-core --lib mesh_admin` (each of the seven
  alone refuses; the MAC's bytes; the doubling wait), `cargo test -p moqui-channels mesh::tests::admin` (fake radios: the
  unlock by a code and by the mark, a read at once and a change once confirmed, replays, a line no adapter accepted,
  the MAC, `lock all`, the wait and the notice at ten, `where`), `cargo test -p moqui-host --lib command::chat`,
  `cargo test -p moqui-llm --lib approval::tests::a_mesh_decider`, `cargo test -p moqui-llm --lib
  an_unreachable_endpoint`, `./moq test framework --spec ChatCommands` and `./moq test basic-comms --spec BasicCommsMesh`
  (turning admin on needs a strong sign-in; the trusted mark is never one's own and needs `MESH_ADMIN_TRUST`).
- **Not checked with a radio:** the plan's CM6 exit check from a handheld (each check refused when missing, a confirmed
  `service` call and an `assist` write, a trusted user's unlock, the audit rows and notices) waits for the test radios,
  and so does whether the stock app's sender timestamps only rise.
