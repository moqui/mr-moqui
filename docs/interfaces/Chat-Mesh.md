# Chat Mesh

A mesh radio attached to the server carries chat where there is no other network, or none worth using: rooms mapped
to the mesh's channels, and people's own radios, which post as them and get the rooms they follow. It is a chat bridge
like the others ([Chat-Bridges](Chat-Bridges.md)); the plan is [Chat-Mesh](../../plans/Chat-Mesh.md) (§4.2, §4.3, CM3).
The first network is MeshCore. **Not yet checked with a radio**: it is built against MeshCore's companion protocol and
a fake radio (moqui-mesh's `fake`); the plan's CM3 exit check, the stock MeshCore app with the server's internet off,
is open.

Contents: [radios](#radios) · [rooms on the mesh](#rooms-on-the-mesh) · [a person's radio](#a-persons-radio) ·
[the line](#the-line) · [what goes out](#what-goes-out) · [delivery](#delivery) · [strangers](#strangers) ·
[code and tests](#code-and-tests)

## Radios

- **A radio is a bridge.** System › Chat Bridges, Mesh radios, Add a radio: a MeshCore companion on the server's USB
  port (a serial path: `/dev/ttyACM0`, `COM5`) or a Wi-Fi companion on the local network (a host, port 5000). It is a
  `ChatBridge` of type `CbtMeshCore` (adapter `meshcore`) with its `moqui.chat.MeshRadio` row; one radio a bridge.
- **TCP on the local network** is reached at the addresses it was checked at: each connect resolves the host, checks
  every address, and connects to those, so a name that answers otherwise in between is never reached.
- **TCP is local only.** A TCP companion has no password or encryption, and a new client takes the radio from the one
  connected (CM0): anyone on its network can use it. Its host is a loopback or private address, or a name on the local
  network (`.local`, `.lan`, `.home.arpa`, `.internal`, or one with no dot), checked when it is saved and, resolved,
  at each connect; `chat/mesh@tcp-public-hosts="true"` allows any ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).
- **What the section shows**, as the radio last said: its status, last error, last frame and battery; its name and key
  (the first 8 bytes, in groups of 4); its region preset (frequency, bandwidth, spreading factor, coding rate, power),
  which is never changed from here; what it hears (its latest contacts, with their hops, and the latest messages: a
  channel's text, only that a direct message came); a test send to a radio it hears or on its public channel, with the
  outcome. Answer strangers turns on the stranger's line (below); Trust this network, on a TCP radio away from this
  machine, lets its registered addresses send server commands (below).
- **One node holds each radio.** A coordinator thread on each node claims the mesh bridges' leases
  (`moqui.edge.EdgeSenderLock` rows `mesh:<bridge>`) and runs a worker for each it holds, as GroupMe's push channel
  does. The connection reconnects with backoff and asks the radio's battery after a quiet minute (a radio that does not answer is a lost link); a lost link marks the radio and
  the bridge not connected, and a radio that cannot be opened (no path, a public host) is written to its row and tried
  again each minute; the other radios go on. At connect the server sets the radio's clock (the radio refuses to go
  back), sets the channels, and adds every registered address as a favourite contact: a direct message from a key that
  is not a contact cannot be decrypted (CM0), and a full contact table keeps its favourites.

## Rooms on the mesh

- **A channel** is mapped to a room as any bridged room is (Room settings, Bridges, or `store#RoomBridge`), its
  external room `ch:<name>`: `ch:Public` the radio's public channel (slot 0), `ch:#name` a hashtag channel (its secret
  from its name: anyone who guesses the name reads it), `ch:Name` a private channel whose 16-byte secret is in the
  bridge's encrypted configuration, `{"channels": {"Name": "<32 hex digits>"}}`. The adapter sets them on the radio's
  slots at connect and when the mappings change.
- **In:** a channel's text is `name: text`, written by the sender's radio; the room gets the text from the name before
  the colon, an external person with no key behind it (`name:<name>`), shown as from the mesh and never verified.
- **Out:** `Sender: text`. The radio puts its own name first (`HQ: Ann: running late`), so the limit counts it: 160
  bytes in all. A person of another network is named with it (`Ana (XMPP): ...`); every sender's name, a local
  user's too, is cut to 20 characters on the mesh, here and in a follower's `tag sender: text`.
- **Relays** ([Chat-Bridges, Relays](Chat-Bridges.md#relays)): a room mapped to a channel and to other bridges relays
  between them. The mesh's label is `Mesh` (the `CbtMeshCore` type's `optionValue`), and the adapter declares
  `relay_marks`: a message relayed onto a channel carries its origin mark after its text (` §q7kab2.m3xdf5`), on each
  of its parts, with room left for it when it is fitted, so it is never cut; a channel's line comes in through
  `ingest#Event`, which reads the mark off and drops what this server relayed before or another mapping of the room
  brings directly. So two servers on one channel do not loop.

## A person's radio

- **Linking.** Settings › Chat › Mesh, Get a code: an 8-digit code, good once for 15 minutes, shown that once. The
  server keeps only its SHA-256, which keeps the code from being shown again, nothing more: 8 digits are found from
  their hash within the 15 minutes by anyone who reads the database. The person sends it from
  their radio as a direct message to the server's radio (`12345678`, or `link 12345678`); the key becomes a registered
  address of theirs (`moqui.chat.ChatAddress`: the full key, the radio's name, its fingerprint, when it was linked and
  last heard), and the server's radio keeps it as a favourite contact. A key linked to another account is refused until
  it is unlinked there. Five wrong codes from a key in an hour and no more of its codes are read that hour (silently);
  thirty wrong codes heard by one radio from any keys and no code it hears is read that hour, a key that sends one
  being told once to try again later.
- **From then on** its direct messages are lines of that user (below): a message it posts is the user's own, with a
  `ChatEventExternal` (`CeoInbound`) on the bridge, so the room and a chat command see where it came from. A closed
  account's lines are refused, and nothing more goes out to its radio: before each send the follow's address must still
  be linked to an open account, and its user still in the room, or the follow ends.
- **Unlinking** (Settings › Chat › Mesh, Unlink; or an administrator) is at once: the key's next message is a
  stranger's, and its follows end.
- **A radio linked to no one** may be put into a room by an administrator (the Mesh section, Put a radio it hears into
  a room: `add#ExternalMember`): it is then an external member of that room, unverified, and has the line for the
  rooms it was added to (no `to` and no `!`).

## The line

A direct message to the server's radio is a line:

| Line | What it does |
| --- | --- |
| `rooms` | The rooms followed on the mesh, each with its tag: `1 Ops, 2 Family` |
| `follow ops` | Follow a room you are in, by its name (exact, a word's start, or within the name; several: which one?). It gets the lowest free tag. Not an end-to-end encrypted room, nor one whose messages disappear |
| `1 running late` | Post to room 1. A line that starts with a number of up to 3 digits is read so |
| `running late` | A line that is none of these posts to the room used last |
| `to maria the gate is open` | Write to a person (a username, a full name, or a first name only one has), among the people you could find in the people search: no system account, no external user, no one an app refuses you, no one who blocked you. Their direct room with you, found or made and followed. A name that is several people's answers with at most 3 of them |
| `unfollow 2` | Stop room 2 |
| `quiet 2h`, `quiet 2 30m`, `quiet off` | A quiet period: what comes in it is not sent to the radio (all rooms, or room 2); at most a week |
| `more` | The rest of the last message that was cut, for an hour, and only while you are still in its room |
| `help` | The lines, in one message |
| `!status` | A chat command ([Chat-Commands](../tools/Chat-Commands.md)): it goes to your room with the node, tag 0 (as `0 status`), and the node's answer comes back as `0 <answer>` |
| `!more` | The rest of a command's answer the node cut (its `more`), which `more` alone does not give |

**Commands beside the line.** The node's room is a room like the others, followed as tag 0, so `!<command>` (short
for `0 <command>`) reaches CM5's command dispatch as a bridged sender. It is a verified one only where the link to the
radio is trusted, as the adapter's `sender_verified` says for each bridge: a radio on USB, or on TCP at a loopback
address (`127.0.0.1`, `::1`, written as such); a TCP radio on another host only when an administrator turns on Trust
this network for it (`MeshRadio.trustNetwork`, off by default), since anyone on that network can take the radio over
(CM0) and post as any of its registered users. Otherwise a command is refused, as from SMS. Only a registered
address's direct message posts as a local user; a channel's sender is never one. A user without
`CHAT_COMMAND` or `SSH_SHELL` gets the vague refusal. The command line's commands and `assist` are refused over the
mesh until the admin session of [Chat-Mesh §4.6](../../plans/Chat-Mesh.md#46-admin-commands-over-a-mesh) (CM6).

A person without a registered address reaches only what an external user may: the rooms they were added to.

## What goes out

- **To a follower:** only the rooms they follow, each message `tag sender: text` (`1 Bob Brown: the gate is open`;
  `0 <answer>` from the node). Never their own message. One taken out of a room gets nothing more of it, and the follow
  ends. A follow is a room mapping of its own (`follow:<key>#<chatRoomId>`, `memberChatActorId` the follower), so it
  goes through the bridge layer's durable queue; it gets messages only. The room shows it is carried on the mesh: one
  entry among its bridges for each radio bridge, with how many radios follow it and the mesh's encryption, which an
  administrator does not change or end there (the follower does, from the radio or Settings › Chat › Mesh); and a
  message's delete says that the radios following it already got it.
- **Fitting.** Cut at the network's limit on a character boundary: 158 bytes for a room's message to a follower (160
  less the 2 a fourth attempt takes, so every attempt sends the same parts), 160 for an answer, the radio name and `: `
  less for a channel. A longer message goes as up to 3 parts numbered `1/3 `,
  at a space where one is near; beyond that the last part ends with `… (more in the app)` and `more` gives the rest.
  A picture, a video, a voice note or a file goes as a stub (`[photo, 2.1 MB]`, `[file report.pdf, 230 KB]`), a
  location as `[location, Gate 3]`; edits, deletes and reactions are not sent (`Capabilities` says no).
- **Encryption.** `Transport`: the radios encrypt a direct message between them; a channel is shared with everyone
  who has its secret. A mesh room is never end-to-end encrypted on this server.

## Delivery

- **One delivery takes at most 20 seconds**, well within the bridge layer's 60-second lease (past which another
  node would take the row as lost in flight, and a mesh send cannot be told apart from one that never left). A full
  table of expected acknowledgements, or parts that take longer, answer Wait: tried again soon, the attempt not
  counted. A message's parts and how many were acknowledged are kept for its later attempts, which send the rest; a part
  whose acknowledgement the radio still awaits when a round ends is not sent again until the radio stops waiting.
- **A direct send** waits for the radio's acknowledgement up to its suggested timeout (2 to 15 s): acknowledged is accepted. No
  acknowledgement is tried again: the first attempt by the route the radio knows, the next ones by flood (the route
  reset). At most 8 direct sends wait for an acknowledgement at once, the size of the radio's own table (CM0). A
  message in parts sends, on a retry, the parts not yet acknowledged.
- **A channel send** is accepted when the radio takes it; a channel has no acknowledgement.
- **Not connected** (no radio on this node, and no other node holds it) is tried again with the bridge marked not
  connected; when another node holds the radio, this node leaves the send to it.
- **The schedule** is the mesh's own (`ChatBridgeAdapter::retry_schedule`): 1, 5 and 15 minutes, an hour, 3 hours, 6
  hours, then daily, 14 attempts (about a week), since a radio out of range comes back. The other adapters keep the
  default (5 s to an hour, 8 attempts). A message that comes in a follow's quiet period is taken and never sent to
  that radio.

## Strangers

A key linked to no one and added to nothing is a stranger. Each radio's setting (Answer strangers, `strangersEnabled`)
says whether the node answers one: off by default, so a site does not show itself or spend airtime. On, a stranger's
first message gets one line saying what the radio is and how to link, at most once a day for a key and at most 10 an
hour for the radio. A link code from a stranger is always read.

## Code and tests

- moqui-channels `src/mesh` (feature `mesh`, on in moqui-host's `channels`): `mod.rs` (the adapter, capabilities, the
  schedule, `deliver`), `coordinator.rs` (the node's leases and workers), `radio.rs` (the connection, its pump and the
  acknowledgement book, the session's events, the row and the heard list), `inbound.rs` (a direct message and a
  channel message), `line.rs` (the line), `fit.rs` (parts and stubs); `src/lease.rs` (the leases, GroupMe's too).
  moqui-mesh: the codec, the links and the fake radio ([its README](../../crates/moqui-mesh/README.md)); its
  `AddUpdateContact` command and `MeshCore::keep_contact` keep an address as a favourite.
- Framework: `ChatEntities.xml` (the Mesh block: `MeshRadio`, `ChatAddress`, `ChatAddressLinkCode`, `MeshFollow`;
  `CbtMeshCore`, `MnMeshCore`), `org.moqui.chat.MeshServices` (`MeshServices.xml`, `Mesh.js`), the setting
  `chat/mesh@tcp-public-hosts`. Screens: basic-comms `System/ChatBridges.xml` (Mesh radios) and
  `BasicComms/Settings/Chat.xml` (Mesh).
- Tests: `cargo test -p moqui-channels mesh` (fake radios on loopback: linking with a code, a line to a room, a room's
  message to a follower and quiet, a lost acknowledgement and no radio, a shared prefix refused, a stranger, a command
  to the node and the bridge verified only on a trusted link, `to` only to a person the sender could find, an unlinked
  radio in a room with neither `!` nor `to`, a channel line named as a local user posted as an outside name, a room on a channel and another bridge relaying
  both ways once with the mark, the
  line, fitting), `cargo test -p moqui-mesh --test fake_mesh a_kept_contact`,
  `cargo test -p moqui-core --lib chat_bridge::tests::an_adapters_retry`, and `./moq test basic-comms --spec
  BasicCommsMesh` (link and unlink through the services, another user refused and an administrator allowed, a follow
  stopped by its own user only, a public TCP host refused), with the
  Mesh sections' renders in `BasicComms` (Settings › Chat) and `BasicCommsBridges` (System › Chat Bridges).
- **Not checked live:** no radio. Open for one: the stock MeshCore app and a handheld against the node with the
  server's internet off (link, post to a room, get a room's message), real timeouts and hop counts, the channel name
  prefix as the firmware writes it, a full contact table, and the airtime budget (CM4).
