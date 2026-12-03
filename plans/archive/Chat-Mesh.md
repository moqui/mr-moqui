# Chat Mesh

> Archived 2026-12-03: CM0 to CM11 and CM13 to CM16 built without radios (Dec 1 to 2), against MeshCore's companion
> protocol and firmware v1.18.0 with a fake radio, and a radio running Meshtastic through mr-gpl-helper against a fake
> helper; the CM12 spike run, and Reticulum not pursued (§4.10). Finished before archiving (Dec 3): the local addresses
> entered for a routed network, from the apps' account menu (§4.8); the Android app's multicast lock for its DNS-SD
> browse (§4.8); a gauge of the radios each radio heard (§4.12); and the acceptance walk of the Mesh screens,
> `MeshWalk` in basic-comms (§5), which found the Settings › Chat sections that read a form-list's list blank in the
> browser (fixed in the server-static actions package, `screen/statics.rs`). §4.5's fallback to a local model when the
> usual one cannot be reached, which the text below calls not built, was built in CM5 (moqui-llm's
> `Registry::unreachable_fallback`). What it left is in [Future-Plans](../Future-Plans.md#comms) (Mesh) and the checks
> on radios in [Testing-Needed](../Testing-Needed.md#chat-mesh-on-radios). Guides
> [Chat-Mesh](../../docs/interfaces/Chat-Mesh.md), [Chat-Commands](../../docs/tools/Chat-Commands.md),
> [Mesh-Helper](../../docs/interfaces/Mesh-Helper.md).

Status 2026-12-02: CM0 to CM10 built without radios (Dec 1 to 2), against the companion protocol's document and
MeshCore's firmware v1.18.0 (MIT) with a fake radio, each phase reviewed; every check that needs a radio is open, in
[Testing-Needed, Chat Mesh on radios](../Testing-Needed.md#chat-mesh-on-radios). The second pass (CM11 Meshtastic
through mr-gpl-helper, CM13 to CM16) is built too, the same way, reviewed, its radio checks open; Reticulum and
LXMF are not pursued (§4.10, decided Dec 2). Its decisions are in §8 and, from the build, in the sections they belong to; the facts it rests on
are checked on a radio (CM0, results on paper in §6).

Mesh is an extension of Chat: rooms and direct messages carried over a radio mesh when there is no IP network, or
none worth using. A server, a desktop app or a phone attaches a mesh radio over USB, local TCP or Bluetooth, and Chat
treats the mesh as one more network beside SMS, XMPP and GroupMe. A headless server with a radio is the comms hub of a
site: people reach it from the mr-moqui apps and from the mesh's own apps and handhelds, post to rooms through it, and
those allowed run commands on it. Two uses drive it:

- **Business:** a remote site with no commercial network, or none that is practical beside a radio system.
- **Home and small business:** another way to reach your own server and each other when the internet is down, for an
  hour or for weeks.

The first network is MeshCore (MIT). Meshtastic follows through a helper that keeps its GPL code out of this
repository (§4.9). Reticulum with LXMF was planned after that and is not pursued (§4.10). The name is **Mesh**, a feature of Chat ("Mesh" in
Settings › Chat, a room's "Mesh" mapping), not "MeshChat": Reticulum MeshChat is an existing LXMF client, and
"Meshtastic" may not be part of a product or feature name (§4.9).

**Federation is separate.** XMPP federation (C3b) and the Matrix client API, federation and appservice (C6a, C6b, C6c)
are planned in [Future-Plans, Comms](../Future-Plans.md#comms), designed in
[Comms-Framework §4.3](Comms-Framework.md#43-proposals) and, for their edge node split, in
[Edge-Node §5.4](Edge-Node.md#54-comms-on-the-edge-node) ([Edge-Node2](../Edge-Node2.md) lists them as later
items). They are built from those plans, not from this one. This plan meets them in one place: a room that relays
between several networks (§4.13).

Contents: [1 terms](#1-terms-and-limits) · [2 what exists](#2-what-this-builds-on) · [3 shape](#3-shape) ·
[4 design](#4-design) · [5 tests](#5-tests) · [6 phases](#6-phases) · [7 left out](#7-left-out) ·
[8 decisions](#8-decisions) · [9 sources](#9-sources)

## 1. Terms and limits

From MeshCore's documents (§9), which say of themselves that they are still in development. Everything marked
*(check)* is checked on a radio in CM0 before anything depends on it.

- **Companion.** The firmware a phone or computer talks to, over USB serial, Bluetooth LE or TCP on Wi-Fi. It sends
  and receives for its app and does not repeat others' packets. **The server attaches a companion radio; it is not
  itself a mesh node.** USB, Bluetooth and Wi-Fi companions are separate firmware builds *(check)*, so a radio someone
  already carries is almost always the Bluetooth build.
- **Repeater.** Forwards packets toward their destination. A site that wants clients to route through it puts a
  repeater beside the server's companion radio.
- **Room server.** A third firmware role, a small bulletin board that pushes the last 32 unseen posts to a client that
  logs in. The mr-moqui server takes that part itself (§4.3); it does not use a room server, though a room may be
  mapped to one later (§7).
- **Identity.** A radio has a 32-byte public key; a contact is a public key with a name and a path. A received message
  names its sender by a 6-byte prefix of that key.
- **Direct message.** Encrypted between two keys by the radios. A send answers with an expected acknowledgement and a
  suggested timeout, and the acknowledgement comes later as a push. Its text limit *(check)*.
- **Channel.** A shared 16-byte secret (a "hashtag" channel derives it from its name). Anyone with the secret reads
  and writes; the sender's name is part of the text. About 133 characters of text, or a 165-byte data datagram with a
  16-bit application type. A radio has 1, 8 or 40 channel slots by build.
- **Frame.** At most 176 bytes between app and radio (CM0). Over serial and TCP a frame is `<` or `>`, a 2-byte length and
  the payload; over Bluetooth one characteristic write or notification is one frame.
- **Waiting messages.** The radio keeps received messages until its app asks for them; how many, and for how long
  while no app is connected *(check)*.
- **Not known:** forward secrecy and replay protection for direct messages are not documented, and the companion
  protocol can export a radio's private key. §4.6 assumes neither protection.

What follows from the limits: a mesh message is one or two short lines of text or a compact record. No files, no
reactions, no typing, no read receipts, and a long message is split or cut (§4.3). Airtime is shared and, in some
regions, limited by law (in the EU's 863–870 MHz band from 0.1% to 10% by sub-band, 10% at 869.4–869.65 MHz where
MeshCore's EU preset sits; ETSI EN 300 220-2), so every send is budgeted (§4.4), by default at half the limit and
never above 1% of the time (CM4 review).

## 2. What this builds on

| Piece | Where | What Mesh uses |
|---|---|---|
| The bridge contract | `ChatBridgeAdapter` in `crates/moqui-core/src/service/chat_bridge.rs` ([Chat-Bridges](../../docs/interfaces/Chat-Bridges.md)) | A mesh network is an adapter: the durable delivery queue, idempotency keys, deduped inbound, "not connected, keep the messages" |
| Room mappings | `ChatBridge`, `ChatRoomBridge` (with `directionEnumId`), `ChatExternalUser`, `ChatEventExternal` in `ChatEntities.xml` | A channel or a contact mapped to a room; a radio's key as an external user |
| Capabilities | `Capabilities` (`sends_per_minute`, `encryption`, `media_max_bytes`) | The airtime budget's first limit; the room's encryption label |
| People across networks | [Comms](../../docs/tools/Comms.md), `BasicCommsPeople` | A person's mesh address beside their other addresses |
| The command line | The `moqui>` prompt's `service`, `entity`, `js`, `cache clear`, `status` ([Terminal](../../docs/ui/Terminal.md)), `SSH_SHELL`, `terminal@command-line` | The commands of §4.5, and the model for their gate and audit |
| Second factors | `moqui.security.UserAuthcFactor` (`UafTotp`, `UafHotp`, `UafSingleUse`) | The unlock of §4.6 |
| The client's store and outbox | `crates/moqui-client` ([Desktop-Client](../../docs/ui/Desktop-Client.md#the-outbox-and-drafts), [Mobile-Client](../../docs/ui/Mobile-Client.md)) | A second path for `chat-send`, deduped by `clientRef` |
| Node pairing | The edge link's pinned key fingerprints ([Run-Deploy](../../docs/Run-Deploy.md)) | Finding and trusting the paired server on a LAN (§4.8) |
| Live location | `LocationLatest`, `LocationShare` in `MapLocationEntities.xml` ([Maps](../../docs/tools/Maps.md)), offline map packages | Positions from the mesh (§4.11) |
| Sealed keys | [Sealed-Secrets](../Sealed-Secrets.md) | Custody of a radio's private key (§4.12) |
| Monitoring | [Monitoring](../../docs/tools/Monitoring.md) | A radio's health (§4.12) |

Nothing in the workspace reads a serial port, a USB device or a Bluetooth radio today, and nothing finds a server on a
LAN. Both are new here.

## 3. Shape

```
 phone or desktop app ── USB / BLE / TCP ── companion radio ┐
 MeshCore app or handheld (no mr-moqui software) ───────────┤   mesh (repeaters)
                                                            │
 mr-moqui server ── USB / TCP ── companion radio ───────────┘
   CbtMeshCore adapter → rooms, direct rooms, commands
```

- **`moqui-mesh`**, a new crate: the codec for each network with no I/O of its own, the connections (serial, TCP), the
  fake radio for tests. The server, the desktop app and the Android app all use it.
- **The server's adapter** `CbtMeshCore` in `moqui-channels`, behind a cargo feature `mesh`, on in the server builds
  that carry the other bridges (`channels`) and in the default desktop and phone apps (§8). A phone asks for its USB
  and Bluetooth permissions only when a radio is added.
- **Chat commands**, a feature of Chat that does not know about meshes: a direct room with the node takes commands
  and answers in the room, from any network whose sender is verified.
- **The client's mesh path**: the app's outbox sends a text over its own radio when the server cannot be reached
  over IP.
- **LAN-only operation**: the app finds its paired server on the local network without the internet. It needs no
  radio and is built first (§6).

## 4. Design

### 4.1 `moqui-mesh`

- **Codec without I/O.** `meshcore::Codec` takes bytes and gives frames and events, and takes commands and gives bytes;
  it holds no socket and reads no clock (time is passed in). The server drives it from Tokio, the desktop app the same
  way, and the Android app feeds it bytes from Kotlin's USB and Bluetooth APIs.
- **Our own codec, written against the companion protocol's document**, with `meshcore-rs` (MIT, a port of the Python
  client) read as a reference and not linked: it is young (0.1 to 0.2), it brings its own Tokio connection layer that
  Android cannot use, and the protocol is small (§8).
- **One trait for a network**, `MeshNetwork`: identity (our key, name), contacts, `send_direct`, `send_channel`,
  `send_data`, events (message, acknowledgement, advert, path, waiting), radio state (battery, neighbours, airtime) and
  radio settings (name, clock, region preset). MeshCore implements it directly; the Meshtastic helper (§4.9) and LXMF
  (§4.10) implement it later.
- **Connections.** `serial` (a device path, `/dev/ttyACM0`, `COM5`) and `tcp` (host and port), both with reconnect
  and the same framing. The serial crate is MPL-2.0 *(check)*: a named exception in `deny.toml` with its row in
  [License-Review](License-Review.md), as `minidom` and `jid` have (§8).
- **Bluetooth** is the client apps' (§4.7): on Android through the platform's API in the shell, passing frames to the
  codec. The server and the desktop app do not get Bluetooth in the first version (§7).

### 4.2 Radios

- **A registered radio** is a row, `moqui.chat.MeshRadio`: its name, network (`MnMeshCore`), connection (serial path,
  or host and port), public key, region preset, the bridge it serves, status and last error. System › Chat Bridges
  gets a Mesh section: add a radio, see what it hears, send a test.
- **Region.** A radio joins the local mesh only with that mesh's frequency, bandwidth and spreading factor. The setup
  shows the radio's preset and never changes it without being asked.
- **TCP is local only.** The companion's TCP link is treated as unauthenticated and unencrypted *(check)*: a radio's
  host must be loopback or a private address unless a conf setting says otherwise, and the setup says that anyone on
  that network can use the radio. Decided 2026-12-01 (CM3 review): a radio's senders count as verified (§4.5) only
  over a trusted link, a serial radio or a TCP radio on loopback; a TCP radio on another host counts only when an
  admin turns on that radio's "trust this network", off by default, with the warning that anyone on that network can
  take the radio over and post as any registered address.
- **Several radios** on one server: one per bridge. Two radios on one mesh for one bridge is not supported.
- **The clock.** A node with no internet has no NTP. The server sets its radio's clock at connect; where the server's
  own clock is unsure (no NTP since start) the Mesh section says so, and nothing in §4.6 depends on two clocks agreeing
  closely. Built (CM15): the clock counts as synchronized when systemd says so (its timesync file, else timedatectl's
  NTPSynchronized), else unknown; a radio's clock is not set from a clock known to be unsynchronized unless an
  administrator turns on "set it anyway" for that radio, an unknown state still sets it as before, and a radio that
  keeps its own clock (Meshtastic) is never set.

### 4.3 The server's adapter

- **Channel ↔ room.** A `ChatRoomBridge` maps a room to a channel (its secret kept as the bridge's other secrets
  are). Out: `Name: text`, since a channel message carries its sender only as text. In: the sender is the name before
  the colon, an external actor of the bridge with no key behind it, shown as unverified.
- **Direct message ↔ direct room.** A message to the server's radio from a key is from a `ChatExternalUser` whose
  external id is the full public key. The radio gives a 6-byte prefix: the adapter resolves it through the radio's
  contacts to one full key and refuses a prefix that matches two.
- **A registered address** is a mesh radio's key, and only that in the first version; its record names its network,
  so an address on another sender-verified network can be added later without a new design (§8). A user links a key
  to their account ("this radio is mine"): Settings › Chat › Mesh shows a
  one-time code, the person sends it from the radio, and the key becomes an address of that user. From then on their
  mesh messages post as them. Unlinking is immediate. An address has a name, its fingerprint, when it was linked and
  last heard, and its switches (§4.6).
- **Talking to rooms from a radio.** A direct message to the node is a line:
  - `rooms` lists the rooms the person follows on the mesh, each with a short tag (`1 Ops`, `2 Family`);
  - `1 running late` posts to room 1; a bare line posts to the last room used;
  - `to maria the gate is open` writes to a person;
  - `follow ops`, `unfollow 2`, `quiet 2h`, `more`, `help`.
  A person without a registered address reaches only what an external user may: the rooms they were added to.
- **Strangers.** A radio's setting says whether the node answers a key that is linked to no one and was added to
  nothing: silent by default, so a site does not show itself or spend airtime; turned on, the node answers such a
  key's first message with one line saying what it is and how to link, at most once a day for a key and within a
  small share of the budget.
- **What goes out to a person.** Only rooms they follow on the mesh, by the mapping's policy (§4.4). Each message is
  `tag sender: text`.
- **Fitting a message.** Text is cut at the network's limit on a character boundary. A longer message goes as up to 3
  numbered parts (`1/3`), and beyond that ends with `… (more in the app)`. A file, a picture, a location or a poll goes
  as a stub (`[photo, 2.1 MB]`); edits, deletes and reactions are not sent (`Capabilities` says no), and a redaction is
  sent as a line only when the mapping asks.
- **Delivery.** `deliver` sends and waits for the radio's acknowledgement up to its suggested timeout: acknowledged is
  `Accepted`, no acknowledgement is `Retry` (first by the known path, then by flood), a radio that is not connected is
  `Retry{not_connected}`, and after the queue's attempts the room shows the message as not delivered. Channel sends
  have no acknowledgement and are `Accepted` when the radio takes them. The queue's schedule for a mesh bridge is
  longer than the default (hours, then daily for a week), since a radio out of range comes back.
- **Encryption label.** A mesh room is never end-to-end encrypted on this server, as no bridged room is: `Transport`
  for direct messages, and a channel is labelled as shared with everyone who has its secret.

### 4.4 Outbound policy and airtime

A busy room would drown a channel that carries one short message every few seconds. Each mapping has a policy, and
each radio a budget.

- **Per mapping** (`ChatRoomBridge`): the direction (exists); a filter (`all`, `mentions` of someone reachable only by
  mesh, `tagged` with a mark the sender adds, `none` with a digest); a digest interval (`3 new in Ops`); a priority
  (commands and their answers, direct messages, tagged, the rest); a quiet period a follower sets.
- **Per radio**: an airtime budget as a share of time (default well under the region's legal limit) and a queue cap.
  When the budget is short, low priorities wait or collapse into a digest and the oldest of the lowest are dropped
  with a count. The adapter measures airtime from the radio's own figures where it gives them, else estimates it from
  the preset and the bytes sent.
- **Shown.** The Mesh section shows each radio's airtime used, queue depth and what was dropped; a room shows that its
  mesh side is limited or behind.

### 4.5 Chat commands

A feature of Chat, built without a radio and usable from any chat client.

- **The node's room.** Every user allowed commands has a direct room with the node's service user (agents are local
  service users already). A line there is a command; the answer is a message in the room.
- **Two kinds of command:**
  - **Registered commands.** A component registers a verb with a service behind it and a permission
    (`status`, `jobs`, `restart job X`, `order 1234`, `clock in`): short arguments, a short answer. These are the
    commands for ordinary users, and each is checked by its service's authz as that user.
  - **The command line's commands**, `service`, `entity`, `js`, `cache clear`, `status`, with the grammar of the
    `moqui>` prompt: admin commands, gated by §4.6. A service call and a JS expression are both offered over a mesh.
    From a local session they keep the terminal's own gates, its place rule included (this machine, or
    `terminal@remote` with HTTPS and a recent sign-in), decided when the line is sent (decided 2026-12-01, CM5
    review): a line with no request behind it (an XMPP client on an app password, an API key, a scheduled send) gets
    the registered commands and `assist` only. An answer that would show a sealed value is refused from any origin,
    and the node's answers are not indexed or shown in a push preview.
  - **`assist <instructions>`** hands the line to an Assist agent, which runs as the user and answers in the room
    (below).
- **One command, one answer.** Nothing here is interactive: no shell (`sh` and host sessions are not offered over
  chat), no prompt that waits for more, no session of a program. A command that would need one says so.
- **Answers** are cut to fit the network they go back on: on a mesh, the first lines and `more` for the next part; a
  large result says its size and offers a count or a filter instead. An answer never carries a sealed value (a key, a
  password, a token): a command that would show one is refused on a mesh.
- **`assist`.** A run of the agent named for this (the user's choice among those they may use, else the instance's),
  started as chat's triggered agents are ([LLM-A2A-Assist2](LLM-A2A-Assist2.md)), with the user's own authz and no
  more. Its answer is a message like any other and is cut the same way; a run that takes long says it is working and
  answers when it ends. Over a mesh it is an admin command (§4.6).
  - **Approvals.** An approval is decided today only from a browser session ([Assist](../../docs/ai/Assist.md)), on
    purpose. From the web the card shows in the drawer as now. Over a mesh, a write the agent asks for becomes §4.6's
    confirmation (`confirm 4821: update Order 1234 status`): a second, deliberate way to decide, open only inside an
    unlocked admin session of a registered address. Decided 2026-12-01: a mesh decider (a `Channel` of its own) is made
    only from an unlocked admin session, naming its user, address and session, and lapses with the session. Its one
    line is `confirm <n>: <the approval's summary>`, cut to fit the network; `<n>` within the confirmation window
    approves, `no <n>` denies, and silence leaves the approval pending for the web.
  - **The model.** The server must reach a model. With the internet down that is a local one (an endpoint the
    [Gateway](../../docs/ai/Gateway.md) already speaks to: llama.cpp, Ollama, LM Studio); routing to a local model when
    the usual one cannot be reached is not built and is part of this. With none, `assist` says so in one line.
  - **Untrusted data stays untrusted.** The instruction is the verified sender's; what the agent then reads (a
    record, a page, another room's messages) reaches the model as data, as it does everywhere.
- **Sender verification is the adapter's to declare.** A new capability, `sender_verified`: true for a signed-in local
  user (web, the apps, XMPP), true for a mesh direct message from a registered key, false for SMS, GroupMe and any
  channel. Commands are taken only from a verified sender, and never from a room with more than the two of you.

### 4.6 Admin commands over a mesh

Decided 2026-11-30: allowed in production for those with the authz who turned it on for a registered address, for
emergency administration, with the sender verified. It is off by default everywhere and each of these must hold:

1. **The instance allows it.** A conf setting on `chat/mesh` (names settled in CM0), `admin-commands`: `off` (default),
   `registered` (registered commands only) or `admin`. A server with `admin` says so in its log at start, as a dev
   server with the remote terminal does.
2. **The user may.** A sealed permission of its own (`MESH_ADMIN`, on `ADMIN_ADV`), beside `SSH_SHELL`, which the
   command line's commands still need.
3. **The user turned it on for this address**, from a signed-in session over IP with a sign-in and a second factor
   within the last hour. The dialog shows the address's fingerprint and what it opens. It can carry an end date.
4. **The session is unlocked.** By default `unlock <code>` with a code from the user's authenticator or one of their
   single-use codes (`UserAuthcFactor`); a code is good once. The session is that address's alone, lasts a set time
   (default 10 minutes) and ends on `lock`, on idle and on any refusal.
   - **Without a second factor, by an admin's word.** The code is the default, not a rule with no way round: an
     admin may mark a user as trusted for Mesh admin, and that user's registered addresses then open a session with
     `unlock` alone. It is per user, set by an admin other than that user (who holds a sealed permission to grant
     it), recorded with who granted it and why, shown on the user's addresses, and may carry an end date. A user
     cannot give it to themselves. It is a standing mark, until it is removed or its end date passes; a vouch for
     one session by another admin was looked at and left out (§8).
   - Everything else in this list holds for a trusted user as for any other.
5. **Each changing command is confirmed.** The node answers `confirm 4821: service update#X …` and runs it only when
   the same address sends `4821` within a minute. The answer is encrypted to the sender's key, so the echo shows the
   holder of the key is there now; it also catches a wrong command before it runs.
6. **No replays.** Each message's sender timestamp must be later than the last one accepted from that address, and a
   message seen before (by its hash) is dropped *(check that the companion gives the timestamp)*.
7. **Never from a channel**, and never from an address whose 6-byte prefix is ambiguous.

Around those:

- **Failures slow down, they do not lock out.** A wrong code doubles the wait before the next try (from 30 seconds to
  an hour) for that address; an emergency path must not be closed for good by someone else's guesses. Ten failures
  tell the admins.
- **Audit.** Every session, command (its name and target, not its arguments' values where they are marked sensitive),
  confirmation and refusal is a row, kept as the terminal's sessions are. The user's other devices and the admins get
  a notice of each unlock, at once when a network is up and when it comes back otherwise.
- **A way to stop it.** `lock all` from any registered address of the user ends their sessions and turns admin off
  for all their addresses until it is turned on again over IP; an admin can do the same for anyone.
- **Refusals are vague.** One answer for "not allowed", whatever the reason, as the terminal gives.
- **The app adds a check.** A registered address that is an mr-moqui app (§4.7) gets a command key at linking, over
  IP; the app adds a counter and a short MAC under that key to each command, and the node requires it for that
  address. It is beside the unlock, not in place of it. Decided 2026-12-01: the key is 32 random bytes, kept sealed on
  the server and in the app's secret store; a command ends with ` ~<counter>.<mac>`, the counter in decimal and
  greater than the last one accepted from that address, the MAC the first 8 bytes of HMAC-SHA256 under the key over
  `moqui-mesh-cmd`, a zero byte, the counter as 4 bytes big-endian and the text before the suffix, in unpadded
  base64url (11 characters).
- **Not offered:** `sh` and host sessions (§4.5), anything that shows a sealed value, linking a new address,
  changing a second factor, granting the trusted mark, changing this section's switches. Decided 2026-12-02 (CM6
  review): a command run from a mesh carries an origin mark a script cannot clear, and under it the writes these
  would need are refused whatever the command (the mesh admin records, an address's admin fields and key,
  credentials and second factors, sealed groups' members, these settings); otherwise an unlocked session has the
  user's full admin power, as emergency administration needs.

**What it defends, and what it does not:**

| Threat | Answer |
|---|---|
| A replayed message | Single-use unlock codes, the timestamp rule, the confirmation echo |
| A stolen or copied radio (its key can be exported) | The unlock needs the person's second factor; `lock all`; notices. For a user an admin marked trusted, only `lock all` and the notices: the mark trades this defence for access, and the dialog that grants it says so |
| A forged sender | Direct messages are authenticated by the radios; ambiguous prefixes refused; channels never trusted |
| Someone on the radio's TCP network | Local addresses only by default (§4.2); the server's radio is in its trust boundary, and the setup says so |
| Someone reading the traffic later with a captured key | Not defended (no forward secrecy is documented): answers carry no sealed values, and a command's arguments should not either |
| Jamming or flooding | Not defended; the budget keeps our own sends polite and commands have the first priority |
| A flaw in the mesh's own cryptography or its closed apps | The unlock and the app's MAC do not rest on it; registered-address identity does |

### 4.7 The apps' own radio

The desktop app (USB, TCP) and the Android app (USB host, Bluetooth, TCP) attach a radio and use it when the server
cannot be reached over IP.

- **Linking** is §4.3's, done once while online: the app's radio becomes a registered address of its user, and the app
  learns the server radio's key and the user's room tags. The code goes from the app's own radio, as from a handheld,
  so linking needs the server's radio in range once (decided 2026-12-02, CM9): linking a key named over IP would let
  anyone claim another's radio, since a radio's key is in every advert it sends.
- **Sending.** The outbox's `chat-send` (text only) goes over the radio as a direct message to the server's radio,
  with a short form of its `clientRef`. The server posts it as the user and answers with the event's sequence. When
  the IP path comes back the same operation is sent again as always and is dropped as a duplicate by its `clientRef`.
- **Receiving.** What the server sends that address (§4.3) is put in the app's store as messages of their rooms,
  marked "by mesh", and replaced by the full events at the next sync.
- **What does not go.** Encrypted rooms (no bridged room is encrypted, and the app says the room is not carried on
  the mesh), files, edits, reactions, read state, mail. The composer shows the mesh's character limit while it is
  the path.
- **Shown.** A status in the shell: connected over IP, over the LAN, or by mesh (with the radio's battery and the
  last time the server was heard).
- **Android.** USB through the platform's USB host API and Bluetooth through its BLE API, both in the shell (Kotlin)
  with the codec in Rust; a foreground service keeps the radio while the app is in the background, optional and off by
  default. The permissions are asked when a radio is added.
- **Two apps and no server** (decided 2026-12-01). At sync the server gives the app the registered mesh keys of the
  people it shares direct rooms with. With no IP and no acknowledgement from the server's radio, a message in a
  direct room goes to the other person's key; both apps keep it as "by mesh, not filed", and when IP returns each
  files it into the room with its original time through a service that dedupes by sender key, sender timestamp and
  the text's hash, so it is filed once when both sides file it. A receiver's filing is the filer's report of the
  other's message ("Bob reports Alice's mesh message"), never posted as the other, until the sender files their own
  copy, which replaces it (CM9 review). Only people who turned on radio-to-radio messages have their radio keys given
  to the apps of those they share direct rooms with.
- **Polling in the background** (decided 2026-12-01). The desktop app asks its radio for waiting messages on a timer
  while it runs (a client setting, on by default). On Android only the optional foreground service polls; without it
  the radio is read while the app is in the foreground.

### 4.8 LAN-only operation

The commonest outage is the provider down with the local network up. It needs no radio and carries everything.

- **Finding the server.** A server (and a desktop node) answers DNS-SD on its LAN (`_moqui._tcp`, off by default in
  production, a conf setting) with its name and a fingerprint; the apps also remember the last local addresses that
  worked. An app tries, in order: its configured address, the remembered local ones, discovery.
- **Trusting it.** The app connects only to a server whose key matches the one pinned for the account, as the edge
  link pins its ends; the public certificate's name will not match a local address, so the pin is what is checked.
  Decided 2026-12-01:
  - On a local address the server presents its edge link key (`edge@link-key`), chosen by its own ALPN,
    `moqui-lan/1`, on the same listener, as the edge link's `moqui-edge/1` is. The pin is the SHA-256 of that key's
    SPKI, the form the edge link already pins.
  - The app learns the pin, and the server's local addresses, from a signed-in call over the public name, which
    WebPKI checks: at sign-in, and at the next online sync for an account added before this was built. An account
    with no pin yet never uses a local address.
  - The browser has no part: a page cannot pin, and the PWA stays on its name.
- **Behind an edge node.** The apps normally reach the local node through the edge node. On the LAN they reach the
  local node directly. Decided 2026-12-01: the local node applies its own sign-in throttle and rate limits to
  `moqui-lan/1` connections, as it does to any connection that reaches it, so nothing rests on the edge node there;
  the sign-in pages are the local node's own.
- **Wider networks that are not the internet.** A site's network across buildings, a point-to-point or HaLow link
  between sites, a community network: routed, often with no multicast, so DNS-SD does not cross them. "LAN-only" here
  means any path to the paired server that is not its public name, not one subnet: an account keeps a list of local
  addresses (entered, or learned as below) beside the remembered ones, and the pin is what makes any of them safe.
- **The mesh as the locator.** A radio reaches where discovery does not. A server with a radio answers `where` from a
  registered address with its current local addresses and port, a few dozen bytes, and sends the same unasked when
  they change. The app then connects over the wider network and checks the pin as always: the mesh carries the
  pointer and the network carries the data. The app also learns from the mesh that the server is up when the network
  path to it is not, and says which of the two is down.
- **Shown** as §4.7's status.
- **Built (CM15):** the server sends its changed local addresses unasked to the app radios linked through a radio (an
  address an app linked, or one with a command key): only on a real change, at most once in 10 minutes an address,
  over a trusted link, within the airtime budget; the app takes them only for an account with a pin. With IP failing,
  the app says the network is down when it heard the server's radio in the last 10 minutes, else the server.

### 4.9 Meshtastic

Meshtastic's firmware, its protobuf definitions and its client libraries are GPL-3.0, and the device's client API is
those protobufs. No GPL code enters this repository or a binary built from it.

- **A helper process**, a small program in a repository of its own under GPL-3.0, that speaks the client API to a
  radio (USB serial or TCP) and JSON lines to mr-moqui over standard input and output or a local socket. mr-moqui
  starts it when it is installed and a radio names it; it is not bundled in the default packages, as decided for
  `signal-cli`. Its JSON is the `MeshNetwork` trait's events and commands, so the adapter above it is the same.
- **Looked at and left:** the firmware's serial text mode (it needs dedicated pins, not the USB port, and only
  broadcasts on the default channel); JSON over MQTT (reported removed from the firmware in 2.8); writing our own
  encoder for the GPL protobufs' wire format (not without legal advice).
- **Naming.** "Meshtastic" names what a radio runs ("a radio running Meshtastic"), never a product, feature, crate,
  component or domain of ours; the bridge type is `CbtMeshtastic` in data only, and the helper's repository takes a
  neutral name.
- **Differences to carry:** its nodes flood, its limits and acknowledgements differ, its channels are keyed
  differently. The policy of §4.4 matters more there.
- **Before CM11 starts, look again at a built-in alternative.** The helper is the choice for now, for the licence
  alone. How much to put into Meshtastic depends on what is learned by then: whether it proves technically better
  than MeshCore for our uses, and whether its wider reach matters to someone using Mesh. If either holds, weigh the
  ways to carry it without a helper (legal advice on our own encoder for the wire format, a change in the project's
  licensing of its protobufs, an ask to its maintainers) against the helper's cost to operators, and record the
  outcome here.
- **Decided 2026-12-02: the helper, built now.**
  - **Where:** `mr-gpl-helper` (github.com/moqui/mr-gpl-helper, GPL-3.0), the home for every GPL or similarly
    licensed dependency kept out of mr-moqui's binaries: one Rust binary with a subcommand per helper, `meshtastic`
    first.
  - **Install:** never in mr-moqui's packages, archives or images, as for `signal-cli`; a server installed from a
    package gets it by `cargo install --git`, or by copying the binary beside `moqui`. *Decided later on 2026-12-02:*
    a mr-moqui checkout builds it as part of `./moq build`:
    - The clone lives at `helpers/mr-gpl-helper`, ignored by mr-moqui's git, a repository of its own that
      `./moq git pull` keeps in lockstep. The build clones it when missing; a worktree clones from the main
      checkout's copy instead of GitHub.
    - Every build that includes the mesh (all but lite) builds it with cargo, as a separate program. Its
      `moqui-mesh` (CC0) is pinned by git to a mr-moqui revision so it builds on its own, and the build patches it
      to the checkout's `crates/moqui-mesh` so both sides speak the same protocol. The binary goes beside `moqui`.
    - A failure to clone or build it is a warning, and the build goes on. `--no-gpl-helper` (or
      `MOQ_GPL_HELPER=0`) leaves the GPL code untouched; CI's release build and the container images use it.
    - The server looks for `mr-gpl-helper` beside its own executable first, then on the `PATH`; a configured
      `chat/mesh@helper-command` is used as it is.
  - **The protocol is ours.** It is mr-moqui's (CC0): `moqui-mesh`'s `helper::proto` and
    [Mesh-Helper](../../docs/interfaces/Mesh-Helper.md). The helper depends on that module, so the types have one
    source. mr-moqui's tests use its own fake helper; the helper repository has its own fake device.
  - **Trust:** a Meshtastic direct message is a verified sender (§4.5) only when it came PKC-encrypted (firmware
    2.5+) from a registered key over a trusted link; a node number is never an identity.
- **Built 2026-12-02 (CM11b), not yet run against the real helper or a radio** ([Chat-Mesh,
  a radio running Meshtastic](../../docs/interfaces/Chat-Mesh.md#a-radio-running-meshtastic)): moqui-mesh's
  `helper::network` starts and watches the helper; the driver `drivers/meshtastic.rs` (bridge type `CbtMeshtastic`,
  network `MnMeshtastic`), tested against a fake helper of mr-moqui's own. Decided as it was built:
  - **A registered address is the node's public key**, and a direct message has a sender only by PKC; one without
    PKC is from no one, heard and not taken.
  - **A channel's sender** is shown as the node's long name as the radio heard it with its node number
    (`Ann (!a1b2c3d4)`), unverified, since a channel message names its node in its header and not in its text.
  - **Relayed is accepted**, logged as relayed: the mesh took it, and sending it again would most likely double a
    message the recipient has. Not delivered is tried again, unless its reason will not change (too large, a bad
    request, not authorised: failed); the radio's queue full is a wait.
  - **Positions are not filed for users**: a Meshtastic position is broadcast unsigned, so anyone could claim a
    registered radio's. The nodes heard with a position are on the Mesh radios map layer only (a registered one never).
  - **Airtime by the radio's own share of the last hour** (`air_util_tx`), standing for the budget's window and
    compared with its share, with the sends since the read before estimated on top; the region gives the legal limit by
    its frequency where known (EU_868's sub-band, 10%), else the 1% default.
  - **Not offered:** key custody (the radio keeps its key), the radio's own position and clock from here, datagrams.

### 4.10 Reticulum and LXMF

Lower priority. LXMF is a store-and-forward message format on Reticulum, which runs over LoRa, serial, TCP and more,
so one adapter reaches several carriers.

- **Library.** With MPL, LGPL and EPL accepted for libraries (§8), FreeTAKTeam's `LXMF-rs` (EPL-2.0, with an embedded
  core) joins Beechat's `Reticulum-rs` (MIT) as a candidate; Leviculum and rsReticulum are AGPL and are not used. The
  Python reference is under a licence with use restrictions and is run only as a test peer.
- **Decided 2026-12-02: the LXMF-rs stack.**
  - **The stack:** FreeTAKTeam's LXMF-rs, now "Fabric": the crates `lxmf` and `reticulum-rs`; on crates.io that name
    is FreeTAKTeam's. It carries its own Reticulum core. Beechat's crate (`reticulum`) is an alternative stack, not a
    layer under LXMF, and has no LXMF.
  - **Licence:** EPL-2.0 OR GPL-2.0-or-later, taken under EPL-2.0 as named exceptions.
  - **Scope:** the server and the apps (desktop and Android) both carry LXMF.
  - **Trust:** an LXMF message is signed by its sender's identity, so a verified sender (§4.5) rests on the signature
    from a registered identity, not on the radio link.
  - **Linking from our apps:** an app links its identity over IP by signing the server's challenge, so the server's
    radio need not be in range.
- **First step** is a spike: one of the two crates against the Python reference in a container, sending and receiving
  an LXMF message both ways, with its licence row.
- **Risks recorded:** the network is small (some hundreds of visible nodes), its founder has stepped back, there is no
  formal specification and no external audit.
- **Decided later on 2026-12-02: not pursued; LXMF-rs is not a dependency.**
  - **Why.** Reticulum's author asserts that AI-assisted reimplementations of Reticulum infringe his rights.
    LXMF-rs's own README answers that assertion, and its transport cites Python `Transport.py` line numbers in 11
    places, which reads as a close port of code now under the Reticulum License; that licence bars use in
    harm-capable systems and for AI training data. Getting involved in that dispute is not worth it for a
    lower-priority network. The moqui/LXMF-rs fork made for it (bzip2 0.6 on its pure-Rust backend) was removed.
  - **What the spike (CM12a) found, kept for a later look.** It is not merged; the local branch `lxmf-spike-shelved`
    holds it.
    - Rust and the Python reference (RNS 1.5.2, LXMF 0.9.6 in a container) exchanged a message each way, signed and
      with delivery proofs, and it built for Android.
    - It used only `lxmf`'s wire crate and `reticulum-rs-transport` with storage off, under our own router layer of
      about 450 lines.
    - The transport linked bzip2-sys (C), which the fork removed.
    - A review asked, before any use: bounded event and seen-message memory, a check that a message's destination is
      ours, a path request for unknown senders, ratchets, and the licence question above.
  - **Not chosen instead.** Beechat's `reticulum` (MIT) has no LXMF, and its crates.io release lags its repository;
    Leviculum and rsReticulum are AGPL.
  - **To take it up again:** a Reticulum stack whose provenance is clear, or a resolution of the dispute.

### 4.11 Positions

- A MeshCore advert can carry its radio's position. For a registered address whose user shares their location, the
  server files it as that user's `LocationLatest` under the same sharing rules as any other source, marked as from
  the mesh and with its age.
- Other radios heard (repeaters, unlinked contacts) are a map layer, "Mesh radios", for those who may see the bridge.
- The apps already hold offline map packages, so the map works where the mesh is the only network.
- A user's position is sent *out* on the mesh only if they turn that on for the radio; the radio's own advert
  position is set in its setup and is public to the mesh. Built (CM16) for the apps' radios: off by default, entered
  on the desktop or from the location share on Android; turning it off clears only a position this app set, never
  another app's, and cannot erase copies other radios already hold. A Meshtastic radio's positions are never filed
  for users (they are broadcast unsigned); heard nodes show on the map layer only.

### 4.12 Radio custody and health

- **The key.** A radio's identity is its private key, and a dead radio otherwise means new addresses everywhere. At
  setup the server reads the key from its own radio and keeps it sealed in the keyring (a purpose of its own); a
  replacement radio is given the key back. The apps do the same in their own secret store. Reading it is offered,
  not forced, and the screen says what the key is.
- **Health** in Monitoring, per radio: connected, the last frame, battery, radios heard and the last time each was
  heard, airtime used, the queue's depth and oldest item, sends not acknowledged. A radio that stops answering is
  reconnected with backoff, raises a check, and the rooms mapped to it say they are waiting.
- **The room says so.** A bridge that is not connected already keeps its messages and tells the room; a mesh room
  adds how old its newest message from the mesh is.

### 4.13 Rooms across several networks

A room mapped to several networks is a simple relay: what one brings in goes out to the others.

- The bridge layer maps a room to more than one bridge, drops an adapter's own echoes and gives each mapping a
  direction. **To check first** (CM7): that an event that came in from one bridge is delivered to the room's other
  mappings, once each, with its sender named, and that two servers relaying the same pair of networks do not loop (a
  relayed message carries a mark of its origin, and a message with our own mark is not relayed again).
- A relayed message names its sender and network (`Ana (XMPP): …`), shortened for a mesh.
- §4.4's policy is per mapping, so the mesh side of a busy federated room can be mentions and a digest while the rest
  flows whole.
- A person's addresses (their user, a JID, a Matrix id, a number, a radio's key) are one person in People; a direct
  message goes by the best network that reaches them now, and the mesh is the last choice while another is up.
- With C3b and C6b built from their own plans, a federated room is one more source here and nothing in this plan
  changes for it.
- **Built (CM14):** People takes a JID from the viewer's own federation conversation, never merged automatically.
  A mesh way is listed only where one of the person's radios follows the viewer's direct room with them or they
  turned on radio-to-radio; any other radio is never mentioned, nothing makes a follow on someone else's radio, and
  a radio key is never in People. A way counts as up only by what the viewer can already see (a bridge's or
  federation's status), never by presence or devices, so a local user's mesh way is listed last and never marked
  Best.

### 4.14 Two servers

Two mr-moqui servers, each with a radio, that map a room to the same channel already relay that room between them by
§4.3 and §4.13: that is the first version, and it is plain text among everyone who has the channel's secret.

Later (§7): a link between two data-holding nodes that carries sealed, signed items addressed to a node's key over
whatever exists (the gRPC link when IP is up, a mesh's data datagrams or direct messages when it is not), built on
the edge link's queue. The planned sealing of queued items and QUIC for the link
([Future-Plans](../Future-Plans.md#edge-node)) point the same way.

## 5. Tests

- **A fake radio** in `moqui-mesh`'s test support: a TCP listener that speaks the companion protocol, with scripted
  contacts, deliveries, losses, delays and waiting messages, and a small mesh of several fakes that pass messages
  between them. Every regression test uses it; no test needs hardware.
- **Rust**: the codec against recorded frames (taken from a radio in CM0), the framing on split and joined reads, the
  message fitting, the budget, the timestamp and confirmation rules.
- **Regression specs** (within each component's budget): link an address; a line posts to a room; a room message
  reaches a follower; a command and its answer; an admin command refused without each of §4.6's seven, one at a time;
  replay refused; `lock all`.
- **Acceptance**: the walk of the Mesh settings and the Mesh section; a relay room across two bridges; the app's
  outbox over a fake radio and its dedupe on reconnect.
- **By hand**, in [Testing-Needed](../Testing-Needed.md) when built: each real radio and firmware build, range and
  repeaters, a phone over USB and Bluetooth, the stock MeshCore app and a handheld against the node, a week offline.

## 6. Phases

| Phase | What | Exit check |
|---|---|---|
| **CM0** | Facts on a radio: every *(check)* of §1, §4.1, §4.2 and §4.6; frames recorded for the tests; the serial crate chosen and its licence row; one reference radio named for each of USB, Bluetooth and TCP | A page of results in this plan; the open decisions of §8 settled |
| **CM1** | LAN-only operation (§4.8), after its design: discovery, the pin, the list of local addresses for wider networks | An app with the internet cut reaches its paired server on the LAN and on a routed network with no multicast, and refuses one with another key |
| **CM2** | `moqui-mesh`: the MeshCore codec, serial and TCP connections, the fake radio | `cargo test -p moqui-mesh`; a command-line check that lists a real radio's contacts and sends a message |
| **CM3** | The server's adapter (§4.2, §4.3): radios, the Mesh section, channel and direct mappings, registered addresses, the line grammar, fitting, delivery | From the stock MeshCore app: link, post to a room, get a room's message, with the server's internet off |
| **CM4** | Outbound policy and airtime (§4.4) | A flood of room messages stays within the radio's budget and arrives as a digest |
| **CM5** | Chat commands (§4.5), without a mesh: the node's room, registered commands, the command line's commands, `assist` with a local model as the fallback, `sender_verified` | A registered command, a `service` call, a `js` line and an `assist` instruction from the web and from an XMPP client |
| **CM6** | Admin commands over a mesh (§4.6): the unlock and the trusted mark, confirmations, an agent's approval as a confirmation, the `where` answer of §4.8 | Each of the seven refused when missing; a confirmed `service` call and an `assist` write from a handheld; a trusted user's unlock; the audit rows and notices |
| **CM7** | Rooms across several networks (§4.13) | A room with the mesh and one other bridge relays both ways, once, without a loop |
| **CM8** | Custody and health (§4.12), positions (§4.11) | A replaced radio keeps its address; a radio unplugged raises a check; a shared position shows on the map |
| **CM9** | The desktop app's radio (§4.7) | A message sent with no IP arrives, and is not doubled when IP returns |
| **CM10** | The Android app's radio: USB, then Bluetooth | The same from a phone, over each |
| **CM11** | Meshtastic (§4.9): first the second look at a built-in alternative, then the helper or what replaced it | CM3's check against a radio running it, with no GPL crate in `cargo deny` |
| **CM12** | The Reticulum and LXMF spike (§4.10). Spike run 2026-12-02 (a go on the code), then Reticulum not pursued over the LXMF-rs licence dispute (§4.10); CM12b and CM12c are not built | A message each way with the Python reference; a go or no-go |
| **CM13** | The network-neutral mesh layer: the server adapter and the client over `MeshNetwork` and its traits, a driver per network | Every MeshCore test unchanged |
| **CM14** | People across networks (§4.13): mesh and XMPP addresses in People, the mesh the last way while another is up | The ranking rule |
| **CM15** | The server's addresses sent unasked (§4.8); the app says whether the server or the network is down; the server's clock unsure (§4.2) | The address change reaching a linked app; the path rule |
| **CM16** | An app radio's own position out (§4.11); a channel room's label; poll stubs; per-radio gauges | Each rule |

**Built (first pass, Dec 2026), each with its radio check open:** CM0 on paper (§6, below); CM1 LAN-only operation;
CM2 `moqui-mesh`; CM3 the server's adapter; CM4 policy and airtime; CM5 chat commands; CM6 admin commands over a mesh,
with a mesh origin mark that refuses what a session must never widen; CM7 relays with origin marks; CM8 custody,
health and positions; CM9 the desktop's radio; CM10 the Android app's radio over USB, Bluetooth and Wi-Fi.

**Built (second pass, Dec 2026), each with its radio check open:** CM11 Meshtastic (CM11a the `meshtastic` helper in
mr-gpl-helper, CM11b the server's driver and the helper network); CM12 the spike only (Reticulum not pursued, §4.10);
CM13 the network-neutral mesh layer; CM14 People across networks; CM15 the server's addresses unasked, which path is
down and the clock; CM16 positions out, a channel's label, poll stubs and per-radio gauges.

CM1 and CM5 need no radio and can start at once. CM2 to CM4 are the first usable Mesh. Each phase's commit runs its
own tests; the full framework run is once at the end of a batch.

### CM0 results on paper (2026-12-01)

From companion firmware v1.18.0 (`MyMesh.cpp`, `BaseChatMesh.cpp`, the serial, Wi-Fi and multi interfaces,
`platformio.ini`), meshcore_py and the protocol document; no radio yet. Each fixture in `moqui-mesh` names its source,
and each is to be checked against frames recorded on a radio.

- **Settled on paper.**
  - **Framing.** `<` (app to radio) or `>` (radio to app), a 2-byte length low byte first, the payload. The same over
    USB and TCP. The largest frame is 176 bytes. Bluetooth is one frame per write or notification on the Nordic UART
    UUIDs, and a whole frame needs an MTU of 179.
  - **Direct text.** 160 bytes (158 from the fourth attempt), counted in bytes; the radio may cut inside a UTF-8
    character, so the adapter cuts first.
  - **Channel text.** The radio sends `name: text` within 160 bytes and silently cuts the rest; "133 characters" is an
    app's convention. A datagram is at most 165 bytes; slots are 1, 8 or 40 (device info byte 3).
  - **Waiting messages.** In RAM only, lost on reboot, no time limit. 16 by default, 256 in the Bluetooth and Wi-Fi
    builds of Heltec V3/V4 and RAK. When full, the oldest channel message goes; with none, **the new message is
    dropped, direct messages included**.
  - **Sender timestamp.** A direct message carries the sender's 4-byte timestamp, set by the sending app. Two messages
    in one second can share one, so §4.6 item 6 is "not earlier than the last accepted, and not seen before by its
    hash".
  - **TCP.** Port 5000, no authentication, no TLS. A new client takes the radio from the one connected. The link can
    run the radio's CLI (Wi-Fi password, PIN, reboot, factory reset), and the device query returns the Bluetooth PIN.
    §4.2's local-only rule and the setup's warning are needed; a takeover is seen as a lost link.
  - **Airtime.** The radio gives its own transmit and receive airtime (stats, protocol v8+), and the preset
    (frequency, bandwidth, spreading factor, coding rate, power) is in its self info.
  - **The serial crate.** `serialport` 4.10 (MPL-2.0) with default features off (no libudev): a named exception.
- **Partly settled.**
  - **Builds.** v1.18.0 can build one image with Bluetooth, Wi-Fi, USB and Ethernet, but the released builds are
    still separate (`_usb`, `_ble`, `_wifi`); ESP32 Bluetooth builds also start Wi-Fi once an SSID is set; RAK4631 has
    an Ethernet companion build.
  - **The clock.** Setting the time refuses one earlier than the radio's; a radio whose clock runs ahead cannot be put
    back through the companion protocol. At boot it takes its clock from its contacts' timestamps.
- **What it changes for CM3 and CM6.**
  - A direct message from a key that is not in the radio's contacts cannot be decrypted and is dropped: the server's
    radio holds every registered address as a contact (marked a favourite so a full table does not evict it), and a
    stranger reaches the node only if the radio added them from their advert.
  - The radio's table of expected acknowledgements holds 8: the adapter keeps at most 8 direct sends in flight.
  - Suggested timeouts: flood 500 + 16 × airtime ms; direct 500 + (6 × airtime + 250) × (hops + 1).
  - Key export and import are in the default builds; others answer "disabled".
  - The document is wrong in two places: a channel send is answered OK, not "sent", and the send-confirmed push
    carries a 4-byte code and a 4-byte round trip.
- **Open for a radio.** Whether opening the serial port resets ESP32 boards (DTR/RTS); Bluetooth's MTU in practice;
  real timeouts and hop counts; whether the stock app's timestamps only rise; the clock across a reboot without an
  RTC; the mesh's own replay table; every fixture against recorded frames.
- **Reference radios.**
  - **USB, for the server:** RAK WisBlock RAK4631 (`RAK_4631_companion_radio_usb`). It is nRF52, so opening the port
    does not reset it, and it also has an Ethernet build.
  - **Bluetooth, what people carry:** Seeed SenseCAP T1000-E (`t1000e_companion_radio_ble`).
  - **TCP over Wi-Fi:** Heltec WiFi LoRa 32 V3 or V4 (`Heltec_v3_companion_radio_wifi`).

## 7. Left out

- **A native mesh node on Linux** (a LoRa board on a Raspberry Pi's SPI, no microcontroller), and the server as a
  repeater or room server itself.
- **Bluetooth on the server and the desktop app.**
- **A room mapped to a MeshCore room server**, and reading one's history.
- **The node link over alternate carriers** (§4.14), and any replication over a mesh.
- **End-to-end encrypted rooms over a mesh**: the key exchange does not fit the messages, and bridged rooms are not
  encrypted.
- **Files in pieces**, voice, and anything else that spends airtime in bulk.
- **Remote administration of repeaters** from mr-moqui.
- **Licensed amateur bands.** Encryption is not allowed there in the US and elsewhere; Mesh is for the unlicensed
  bands the mesh firmware uses, and the setup says so.

## 8. Decisions

**Decided (2026-11-30):**

| Decision | Choice |
|---|---|
| The first network | MeshCore, for its MIT licence; then Meshtastic with no GPL dependency; Reticulum and LXMF as a lower priority (not pursued since 2026-12-02: the LXMF-rs licence dispute, §4.10) |
| Connections | USB and TCP for the server, the desktop app and the phone, and Bluetooth on Android (the radio a person already carries is the Bluetooth build); a headless server with a radio is a first-class use, as the comms hub |
| The codec | Our own, with `meshcore-rs` as a reference and not a dependency (§4.1) |
| LAN-only operation | In this plan and first (CM1), for wider private networks too, with the mesh as the locator (§4.8) |
| Commands | The server's command set over chat as an extension of Chat: `service` and `js` included, over a mesh too; `assist` hands instructions to an Assist agent; no `sh`, and nothing interactive (§4.5) |
| Admin commands in production | Allowed for those with the authz who turned it on for a registered address, with the sender verified, for emergency administration (§4.6) |
| The unlock | A second factor by default, not required: an admin may mark a user trusted, and that user unlocks without one (§4.6) |
| Meshtastic | A separate helper for now, for the licence; a built-in alternative is looked at again before its phase starts, by what was learned of its merits and reach (§4.9) |
| Federation | XMPP and Matrix federation are built separately from their own plans; this plan only relays between a room's networks |
| Licences | MPL, LGPL, EPL and the like are acceptable for libraries not likely to be modified for business needs, each as a named exception; GPL is not. The serial crate's MPL is accepted here |
| The name | Mesh, a feature of Chat |
| The trusted mark | A standing mark on a user, set by another admin, with an optional end date. Not a vouch for one session |
| Registered addresses | Mesh keys only in the first version; the record names its network so others can follow |
| Builds | `mesh` wherever the other bridges are built on the server, and in the default desktop and phone apps |
| Strangers | A setting on each radio, silent by default; turned on, one rate-limited line of help |
| The admin session | 10 minutes, one address, ends on any refusal |
| Meshtastic helper | Not bundled; the operator installs it, as decided for `signal-cli` |
| DNS-SD in production | Off by default, a conf setting |
| The settings | On a `chat/mesh` element, each with its XSD attribute and conf schema entry; the names are settled in CM0 |

**Nothing is open** as of 2026-11-30. CM0's checks on a radio may reopen what rests on a fact marked *(check)*.

## 9. Sources

Read 2026-11-30.

- MeshCore: [companion protocol](https://docs.meshcore.io/companion_protocol/) (Companion Firmware v1.12.0+, "still in
  development"), [FAQ](https://docs.meshcore.io/faq/), [`meshcore-rs`](https://docs.rs/meshcore-rs),
  [the map passing 30,000 nodes](https://meshamerica.com/2026/04/30/the-meshcore-network-map-now-shows-over-30000-nodes-worldwide/),
  [repeater id collisions](https://github.com/meshcore-dev/MeshCore/discussions/1613).
- Meshtastic: [protobufs](https://github.com/meshtastic/protobufs) (GPL-3.0),
  [Serial Module](https://meshtastic.org/docs/configuration/module/serial/),
  [SDK](https://github.com/meshtastic/meshtastic-sdk), [licensing and trademark](https://meshtastic.org/docs/legal/licensing).
- Reticulum: [the founder's notice](https://github.com/markqvist/Reticulum/blob/master/MIRROR.md),
  [the Rust implementations compared](https://gaggl.com/blogs/2026-09-01-one-protocol-many-engines/),
  [the licence change](https://gaggl.com/blogs/2026-09-05-enclosure-by-good-intentions/), [the node map](https://rmap.world/).
