# Chat Mesh

A mesh radio attached to the server carries chat where there is no other network, or none worth using: rooms mapped
to the mesh's channels, and people's own radios, which post as them and get the rooms they follow. It is a chat bridge
like the others ([Chat-Bridges](Chat-Bridges.md)); the plan is [Chat-Mesh](../../plans/archive/Chat-Mesh.md) (§4.2,
§4.3, CM3; §4.4, CM4; §4.11, §4.12, CM8; §4.7, CM9).
The first network is MeshCore; a radio running Meshtastic is the second, through a helper process the operator
installs ([below](#a-radio-running-meshtastic), §4.9, CM11b). **Not yet checked with a radio**: it is built against
MeshCore's companion protocol and a fake radio (moqui-mesh's `fake`), and against the helper protocol and a fake
helper; the plan's CM3 and CM11 exit checks are open.

Contents: [radios](#radios) · [rooms on the mesh](#rooms-on-the-mesh) · [a person's radio](#a-persons-radio) ·
[the line](#the-line) · [what goes out](#what-goes-out) · [delivery](#delivery) · [airtime](#airtime) ·
[strangers](#strangers) · [custody](#custody) · [health](#health) · [positions](#positions) ·
[an app's radio](#an-apps-radio) · [a radio running Meshtastic](#a-radio-running-meshtastic) ·
[code and tests](#code-and-tests)

## Radios

- **A radio is a bridge.** System › Chat Bridges, Mesh radios, Add a radio: a MeshCore companion on the server's USB
  port (a serial path: `/dev/ttyACM0`, `COM5`) or a Wi-Fi companion on the local network (a host, port 5000). It is a
  `ChatBridge` of type `CbtMeshCore` (adapter `meshcore`) with its `moqui.chat.MeshRadio` row; one radio a bridge.
  What the node holding it reads of it as it runs (status, last error, frames, battery, what it hears, airtime, queue,
  health, the helper's report, a test send) is its `MeshRadioState`, so the driver never writes the radio's own row.
- **TCP on the local network** is reached at the addresses it was checked at: each connect resolves the host, checks
  every address, and connects to those, so a name that answers otherwise in between is never reached.
- **TCP is local only.** A TCP companion has no password or encryption (CM0), so it is only as safe as the network it is
  on. Its host is a loopback or private address, or a name on the local
  network (`.local`, `.lan`, `.home.arpa`, `.internal`, or one with no dot), checked when it is saved and, resolved,
  at each connect; `chat/mesh@tcp-public-hosts="true"` allows any ([Run-Deploy](../Run-Deploy.md#settings-and-the-environment)).
- **What the section shows**, as the radio last said: its status, last error, last frame and battery; its name and key
  (the first 8 bytes, in groups of 4); its region preset (frequency, bandwidth, spreading factor, coding rate, power),
  which is never changed from here; what it hears (its latest contacts, with their hops, and the latest messages: a
  channel's text, only that a direct message came); a test send to a radio it hears or on its public channel, with the
  outcome. Answer strangers turns on the stranger's line (below); Trust this network, on a TCP radio away from this
  machine, lets its registered addresses send server commands (below). Its airtime: spent in the window of what its
  budget allows, the deliveries waiting and dropped, and the budget's settings ([Airtime](#airtime)).
- **One node holds each radio.** A coordinator thread on each node claims the mesh bridges' leases
  (`moqui.server.NamedLock` rows with scope `EdgeSender` and keys `mesh:<bridge>`) and runs a worker for each it holds, as GroupMe's push channel
  does. The connection reconnects with backoff and asks the radio's battery after a quiet minute (a radio that does not answer is a lost link); a lost link marks the radio and
  the bridge not connected, and a radio that cannot be opened (no path, a public host) is written to its row and tried
  again each minute; the other radios go on. At connect the server sets the radio's clock (the radio refuses to go
  back), sets the channels, and adds every registered address as a favourite contact: a direct message from a key that
  is not a contact cannot be decrypted (CM0), and a full contact table keeps its favourites.
- **The clock** (CM15). A radio's clock is set from the server's only while that is sure: on Linux systemd-timesyncd's
  mark (`/run/systemd/timesync/synchronized`) says it is synchronized, else `timedatectl show -p NTPSynchronized
  --value` (`yes` or `no`, which chrony and ntpd answer too; read at most once a minute, with a two-second limit); where
  neither says, or on another platform, it is set as before. A server with no NTP since it started does not set it, at
  connect or later, until its clock is synchronized (then within a minute), or an administrator turns on Set the radio's
  clock anyway for that radio (`MeshRadio.clockAnyway`, `MeshClockServices.store#RadioClock`, kept in its audit log).
  The Mesh section says so, and the readiness provider `chat.meshClock` (`check#ClockReadiness`) warns `CLOCK_UNSURE`
  while a radio is attached. A radio running Meshtastic keeps its own clock (its driver's `takes_clock` is false):
  nothing is set from here, and the note and the check leave it out.

## Rooms on the mesh

- **A channel** is mapped to a room as any bridged room is (Room settings, Bridges, or `store#RoomBridge`), its
  external room `ch:<name>`: `ch:Public` the radio's public channel (slot 0), `ch:#name` a hashtag channel (its secret
  from its name: anyone who guesses the name reads it), `ch:Name` a private channel whose 16-byte secret is in the
  bridge's encrypted configuration, `{"channels": {"Name": "<32 hex digits>"}}`. The adapter sets them on the radio's
  slots at connect and when the mappings change; each channel keeps its slot while it is mapped, also over a restart, and
  nothing is sent on a channel while they are set. One the radio did not take is tried again after two minutes, then
  after longer waits up to an hour. A mapping that ended leaves its slot empty, also one that ended while the server was
  down; a channel on the radio that was never this bridge's stays. A new channel goes on an empty slot, or on that of a
  channel of this bridge that ended; with none left the bridge's row says so (`lastError`) until one is free.
- **In:** a channel's text is `name: text`, written by the sender's radio; the room gets the text from the name before
  the colon, an external person with no key behind it (`name:<name>`), shown as from the mesh and never verified. At most
  50 names new to a bridge become people of their own in a day; past that a new name's lines are those of one person,
  "Others on the mesh", with the name before the text (`Zoe: on my way`). Whoever takes that person out of a room
  silences there every name past the day's 50, until they are let in again.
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

- **Linking.** Settings › Chat › Mesh, Get a code (asks to confirm who you are when you did not sign in within five
  minutes, as for an app password): an 8-digit code, good once for 15 minutes, shown that once. The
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
  stranger's, and its follows and its command key end. A link has no end date, so it ends too with the account's other
  lasting credentials: at "Sign out everywhere and end my keys and app passwords" (`revoke#OwnAccess`), at an
  administrator's `revoke#AccountAccess` or `revoke#AllAccess`, and at a password change that ends the keys and app
  passwords (chosen there; always after a mailed reset password or an administrator's change). An ordinary sign-out or
  password change leaves the radio linked.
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
| `running late` | A line that is none of these posts to the room used last. To an agent it is no question: the agent answers that it does not act on it, and `!assist` asks one ([Chat-Commands, Admin over a mesh](../tools/Chat-Commands.md#admin-over-a-mesh)) |
| `to maria the gate is open` | Write to a person (a username, a full name, or a first name only one has), among the people you could find in the people search: no system account, no external user, no one an app refuses you, no one who blocked you. Their direct room with you, found or made and followed. A name that is several people's answers with at most 3 of them |
| `unfollow 2` | Stop room 2 |
| `quiet 2h`, `quiet 2 30m`, `quiet off` | A quiet period: what comes in it is not sent to the radio (all rooms, or room 2); at most a week |
| `more` | The rest of the last message that was cut, for an hour, and only while you are still in its room |
| `help` | The lines, in one message |
| `!status` | A chat command ([Chat-Commands](../tools/Chat-Commands.md)): it goes to your room with the node, tag 0 (as `0 status`), and the node's answer comes back as `0 <answer>` |
| `!more` | The rest of a command's answer the node cut (its `more`), which `more` alone does not give; only of a command sent from this radio |
| `unlock 123456`, `unlock` | An admin session of this radio, with a code of your second factor, or alone when an administrator marked you trusted (not from a radio running Meshtastic without a command key: its messages carry no time) ([Chat-Commands, Admin over a mesh](../tools/Chat-Commands.md#admin-over-a-mesh)); answered here, never posted |
| `lock`, `lock all` | End this radio's admin session; or every session of yours, with admin turned off for all your radios until you turn it on again in Settings |
| `4821`, `no 4821` | Confirm or decline the command the node asked about (`confirm 4821: ...`), while one waits for this radio |
| `where` | The server's local addresses and port (§4.8), for an app to reach it on the network when the internet is down |

**Commands beside the line.** The node's room is a room like the others, followed as tag 0, so `!<command>` (short
for `0 <command>`) reaches CM5's command dispatch as a bridged sender. It is a verified one only where the link to the
radio is trusted, as the adapter's `sender_verified` says for each bridge: a radio on USB, or on TCP at a loopback
address (`127.0.0.1`, `::1`, written as such); a TCP radio on another host only when an administrator turns on Trust
this network for it (`MeshRadio.trustNetwork`, off by default; turning it on takes the sealed `MESH_ADMIN_TRUST` and a
sign-in within 5 minutes), since such a radio is only as safe as its network (CM0). Otherwise a command is refused,
as from SMS. Only a registered
address's direct message posts as a local user; a channel's sender is never one. A user without
`CHAT_COMMAND` or `SSH_SHELL` gets the vague refusal. Every command over the mesh waits on `chat/mesh@admin-commands`
(`off` by default; `registered` for the registered commands), and the command line's commands and `assist` on an
unlocked admin session of the radio (`admin`; [Chat-Commands, Admin over a mesh](../tools/Chat-Commands.md#admin-over-a-mesh)).
Each command line from a registered address passes the replay checks before it is posted (its sender timestamp, or its
packet's id where the network's messages carry no time, its hash, an app's ` ~<counter>.<mac>`, the wait after failures: `MeshAdminServices.accept#Line`) and is posted under the
event id it was accepted with, by which the node finds it. `follow`, `unfollow` and `quiet` are taken once and in order by
the same time or id (`accept#Line` `followOnly`), from a radio linked to no one too: one heard again changes nothing, and a
radio whose clock is more than 10 minutes ahead is told so, or more than an hour behind (once a day). They need no trusted link, MAC or wait.

**One message, once.** A message is known by its sender's key and what its own packet carries, never by when it was
heard: the sender's timestamp (MeshCore), or the packet's id (Meshtastic, whose messages carry no time; it shows as sent
when it was heard). The same packet heard again later is the message already posted, though the radio used another room
since, for as long as the event is kept; the same words sent again are another packet, so another message, and a radio
that begins its ids anew says other words under one. A channel's packet that two of the server's radios hear, both
carrying that channel to one room, is posted once. A message whose packet has no id goes by when it was heard.

**What the switch does not cover.** It is about commands and positions only. The other lines of a radio on TCP are taken
as its users' whether or not its network is trusted, so such a radio is only as safe as the network it is on. Keep it on a
network of its own, or attach it by USB.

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
  less for a channel. A longer message goes as up to 3 parts numbered `1/3 `, at a space where one is near; beyond that
  the last part ends with `… (more in the app)` and `more` gives the rest. A picture, a video, a voice note or a file
  goes as a stub (`[photo, 2.1 MB]`, `[file report.pdf, 230 KB]`), a location as `[location, Gate 3]`, a poll as its
  question and the count of its options cut to fit one part beside its sender (`[poll: Lunch? (3 options)]`, CM16: the
  delivery's `poll`, filled where a poll is delivered; the other networks send its question as before; a message whose
  poll is gone, its `ChatPoll` row deleted, goes as its text); edits, deletes and reactions are not sent (`Capabilities`
  says no).
- **Encryption.** `Transport`: the radios encrypt a direct message between them; a channel is shared with everyone
  who has its secret. A mesh room is never end-to-end encrypted on this server. A room's bridges say so for a channel
  (CM16: `get#RoomBridges` `meshChannel`, `public`, `hashtag` or `private`): "Shared with everyone who has the
  channel's secret" (a hashtag channel's secret is its name; the public channel's is known to all), in the room's
  Bridges and in the terminal's room line.

## Delivery

- **One delivery takes at most 20 seconds**, well within the bridge layer's 60-second lease (past which another
  node would take the row as lost in flight, and a mesh send cannot be told apart from one that never left). A full
  table of expected acknowledgements, or parts that take longer, answer Wait: tried again soon, the attempt not
  counted. A message's parts and how many were acknowledged are kept for its later attempts, which send the rest; a part
  whose acknowledgement the radio still awaits when a round ends is not sent again until the radio stops waiting.
- **A direct send** waits for the radio's acknowledgement up to its suggested timeout (2 to 15 s): acknowledged is accepted. No
  acknowledgement is tried again: the first attempt by the route the radio knows, the next ones by flood (the route
  reset). At most 8 direct sends wait for an acknowledgement at once, the size of the radio's own table
  (CM0; the network's window in its traits), one more answering Wait. A
  message in parts sends, on a retry, the parts not yet acknowledged.
- **A channel send** is accepted when the radio takes it; a channel has no acknowledgement.
- **Not connected** (no radio on this node, and no other node holds it) is tried again with the bridge marked not
  connected; when another node holds the radio, this node leaves the send to it.
- **The schedule** is the mesh's own (`ChatBridgeAdapter::retry_schedule`): 1, 5 and 15 minutes, an hour, 3 hours, 6
  hours, then daily, 14 attempts (about a week), since a radio out of range comes back. The other adapters keep the
  default (5 s to an hour, 8 attempts). A message that comes in a follow's quiet period is taken and never sent to
  that radio.

## Airtime

A busy room would drown a channel that carries one short message every few seconds, and in some regions a radio's
airtime is limited by law. Each mapping has a policy and each radio a budget (plan §4.4, CM4); before the first part of
a delivery goes, it passes both (`policy.rs`, `budget.rs`).

- **A mapping's policy** ([Chat-Bridges](Chat-Bridges.md#a-mappings-policy), generic fields of `ChatRoomBridge`): a
  filter, `all` (the default), `mentions` (of someone this radio reaches: a user with a mesh address linked through it
  or following a room on it, or an outside person of this bridge, a channel's sender or a radio added to a room),
  `tagged` (a message that starts with `@mesh`) or `none`; a
  digest interval; a priority. A command's answer and a direct room's message always pass the filter, and a tagged one
  passes `mentions` too. What the filter keeps out is counted into the digest when the mapping has one (a `none`
  filter's is hourly unless set), else not sent. An administrator sets a channel's in the room's settings (Bridges,
  Change); a follower sets their own follow's filter and digest in Settings › Chat › Mesh, never its priority.
- **The mark.** `@mesh` at the start of a message (any case, then a space, `:` or `,`) tags it for the mesh: it passes a
  `tagged` filter and goes at a tagged message's priority, and the mark is cut off before it goes. Other networks of a
  relayed room get the text as written.
- **Priority**, highest first: a command's answer (the node's room, tag 0, or a message of the node's user), a direct
  room's message, a tagged message, the rest. A mapping's own priority (`CrpDirect`, `CrpTagged`) raises its messages to
  it, never lowers them.
- **The region's limit** (`airtimeLegalPct`, `budget::legal_limit_pct`): in the EU's 862 to 870 MHz the duty cycle of
  the sub-band the radio's whole channel (its centre ± half its bandwidth, from its preset) lies in, from
  [ETSI EN 300 220-2 V3.3.1 (2025-03)](https://www.etsi.org/deliver/etsi_en/300200_300299/30022002/03.03.01_60/en_30022002v030301p.pdf)
  Table 1 (checked 2026-12-02); a channel across two sub-bands, or partly outside 862 to 870 MHz, takes the lowest it
  touches. The alarm bands are 0: a radio whose channel touches one sends nothing (its deliveries wait, its answers and
  tests are not sent) and the Mesh radios section says so, until its preset is changed on the radio. Wholly outside
  862 to 870 MHz no limit is known (none applies in the Americas' 902 to 928 MHz, but the airtime is every node's). The
  adapter writes the limit with the preset when the radio connects.

  | Band | MHz | Duty cycle |
  | --- | --- | --- |
  | K0, K | 862 to 865 | 0.1% |
  | L, M | 865 to 868.6 | 1% |
  | alarms | 868.6 to 868.7 | not allowed (0) |
  | N | 868.7 to 869.2 | 0.1% |
  | alarms | 869.2 to 869.4 | not allowed (0) |
  | O (MeshCore's EU and UK presets, 869.525 and 869.618) | 869.4 to 869.65 | 10% (500 mW) |
  | alarms | 869.65 to 869.7 | not allowed (0) |
  | Q | 869.7 to 870 | 1% (25 mW; band P at 5 mW has none) |

- **The budget**: a share of time over a rolling window of at most an hour (as a duty cycle is measured over any
  hour; by default the hour), by default half the region's limit and at most 1%, since a flood is sent again by every
  repeater that hears it (1% in band O, 0.5% in L and M, 0.05% in K and N), 1% where no limit is known, and never above
  the limit: a larger share is refused when saved (`overLegal`; before the radio has reported its channel it is kept
  with a warning) and cut to the limit by the adapter. A direct message may fill the budget, a tagged one 90% of it,
  the rest 75%, so the last quarter is kept for the higher ones. A send that fits reserves its airtime at once, so two
  threads cannot both take the last of it. The queue cap is 50 deliveries waiting on the radio. All three are set in
  System › Chat Bridges, Mesh radios (`airtimeBudgetPct`, `airtimeWindowMinutes`, `queueCap` on `MeshRadio`), and the
  node holding the radio takes them within a minute.
- **Answers**: a command's answer and the radio's own reply to a line (`rooms`, `help`, a link) go ahead of the
  budget's order, up to twice the budget and never past the region's limit, and at most 20 an hour to one key and from
  one room with the node. Past either, the busy line goes once in the answer's place (`Busy: this radio's airtime for
  answers is used up. Try again later.`), then nothing until the hour is over: a command's answer fails with
  `airtimeBusy`. So nobody scripting commands from the web or a radio can push the radio past its budget.
- **When the budget is short**, a delivery waits until enough of the window's airtime has aged out (a `Wait`, not
  counted as an attempt, looked at again within 10 minutes), and the mapping's later messages wait behind it, in
  order. The rest of a mapping with a digest is counted into the digest instead (accepted, `digest:<id>`), and so is
  one of the rest that has waited an hour (into an hourly digest where the mapping has none), so none waits for ever.
  While more deliveries wait on the radio than its cap, a delivery is dropped when no other delivery waiting on the
  radio has a lower priority or one not known yet: each delivery's priority is kept on its row when it is first tried
  (`ChatBridgeDelivery.priorityEnumId`), and the queue is counted in one query (indexed on the bridge and the status),
  so the lowest go first, each mapping's oldest first. It fails with `airtimeQueueFull`, and the radio counts it
  (`droppedCount`).
- **The digest** goes as one line, `3 new in Ops` on a channel (after the radio's name) and `1 3 new in Ops` to a
  follower, once its interval has passed since the first message it counts and the budget has room for a tagged
  message; the session looks every 10 seconds. It counts as sent once the radio takes it: the session does not wait
  for its acknowledgement nor send it again. A follower's quiet period holds it too. The count is on the mapping
  (`digestCount`), changed only by `ChatBridgeServices.add#DigestCount` and `take#DigestCount` with the row locked,
  so a restart keeps it and two counts do not lose one.
- **Measured or estimated.** Each send is counted at once from an estimate; every minute the radio's own count of its
  transmit seconds (stats, protocol v8 and later) replaces the estimates since the last read, so its own
  acknowledgements, adverts and path returns count too. The count is in whole seconds, so a minute may show up to a
  second less until the next read. A radio without stats is estimated only. Each session of the radio (a restart, a
  reconnect, the radio moving to another node) takes the larger of its own count and what the row says was spent
  (`airtimeUsedMs` at `airtimeDate`).
- **The estimate** (moqui-mesh `airtime.rs`) is Semtech's time-on-air formula (SX1276/77/78/79 datasheet §4.1.1.7,
  AN1200.13): a symbol is `2^SF / BW`, the preamble `n + 4.25` symbols, the payload
  `8 + max(ceil((8·PL − 4·SF + 28 + 16·CRC − 20·IH) / (4·(SF − 2·DE))) · (CR + 4), 0)` symbols, with MeshCore's
  16-symbol preamble, an explicit header, a CRC, and low data rate optimisation from a 16 ms symbol (RadioLib's rule:
  SF11 and SF12 at 125 kHz, SF10 and up at 62.5 kHz). The preset is the radio's own (its self info); before it has said
  one, SF11 at 250 kHz and 4/5. The bytes (`PL`) are MeshCore's packet: a header and a path length byte, the path (a
  byte a hop, taken as 2 for a direct send; none for a flood from its sender), the destination and source hashes (a
  channel's one hash), a 2-byte MAC, and the AES-128 ciphertext of a 4-byte timestamp, a flags byte and the text
  padded to 16-byte blocks: 8 bytes and the padding for a direct message, 7 for a channel's, whose text is the radio's
  name, `: ` and the message. At MeshCore's EU narrow preset (SF8, 62.5 kHz, 4/8) a full direct message is 1.66 s on
  air; a short one at 4/5 about 0.34 s.
- **Shown.** The Mesh radios section shows each radio's airtime spent in the window of what its budget allows
  (counted by the radio or estimated), the deliveries waiting and dropped, what its channel allows, and "Its airtime is
  short" while it held
  something back in the last 10 minutes. A room's bridges show a mesh mapping's policy, and for each mesh bridge
  whether its airtime is short and how many of the room's messages wait for it (`get#RoomBridges` `meshLimited`,
  `waitingCount`).

## Strangers

A key linked to no one and added to nothing is a stranger. Each radio's setting (Answer strangers, `strangersEnabled`)
says whether the node answers one: off by default, so a site does not show itself or spend airtime. On, a stranger's
first message gets one line saying what the radio is and how to link, at most once a day for a key and at most 10 an
hour for the radio. A link code from a stranger is always read.

## Custody

A radio's identity is its private key: every person's radio knows the server's radio by its key, so a dead radio
otherwise means a new address to all of them.

- **Keeping it** is offered, never done by itself: Keep its key in the Mesh radios section (`MeshRadioServices
  keep#RadioKey`: `ChatBridgeAdmin`, the sealed `MESH_RADIO_KEY` on `ADMIN_ADV`, and a sign-in within 5 minutes, for
  keep, give and delete alike), whose screen says what the key is (whoever has it can be this radio on the mesh,
  read what is sent to it and post as it). The node holding the radio reads it (MeshCore's key export, in the default
  firmware builds; another build answers "disabled", and the section says the firmware does not give its key), seals it
  under the keyring's `mesh-radio-key` purpose (an encryption purpose of its own, bound to the radio's id: a copy into
  another radio's row does not open; [Sealed-Secrets](../../plans/archive/Sealed-Secrets.md) §3.1, §3.11) and keeps it on the
  radio's row (`MeshRadio.keySealed`, with the public key it belongs to). A server with no keyring (not sealed) keeps
  none, and says so.
- **Only over a link no other machine can read.** The key crosses the link to the radio in the clear, so it is read
  or given only for a radio on USB or on TCP at a loopback address literal (`127.0.0.1`, `::1`); a TCP radio on another
  host, or named by a host name, is refused whatever its Trust this network, by the service and again by the node
  (from the row as it is now and from the link the node's session holds, so a row just changed to USB is not served
  over the old TCP link), and the section says why. Without a recent sign-in the screen asks the administrator to
  confirm who they are (`X-Moqui-Reauth`) and sends again. A request stands two minutes and names the radio the administrator saw (its key as the row
  said): one the node reaches later, or with another radio attached meanwhile, is refused, not done. A kept key of
  another radio (the one this replaced) is never overwritten by keeping this one's: it is given, or deleted first.
  Deleting the kept key withdraws a request not yet done, whose outcome is then never written over the delete. The
  key's bytes are zeroed in memory once used: the key itself, the import command and the frame written to the radio.
- **A rotation** of `mesh-radio-key` leaves it under the version before, which still decrypts, and the
  node seals it again under the active one within a minute; a reset of the purpose is refused while a key is kept.
- **A replacement** is attached where the old radio was (the same serial path, or the row changed to its host); Give
  the kept key to this radio (`give#RadioKey`) imports it, and the radio is the old one again: its row's key, every
  registered address kept as its favourite contact, every line still posting as its user. The replacement's own key is
  gone. Delete the kept key (`forget#RadioKey`) deletes it.
- **Never shown.** The key is only ever in moqui-mesh's `SecretKey` (whose `Debug` prints nothing) and the sealed field:
  no screen, log, answer or outcome names it. Each request is audited (`keyRequestJson`, with who asked; `keyKeptDate`,
  `keyGivenDate`); the outcome is `keyResultText`.
- **The apps' own radios** (CM9, CM10) keep their keys in the app's secret store.

## Health

- **On the radio's row**, each minute, by the node holding it: its status, last frame, battery, airtime and queue
  (CM3, CM4) and the direct sends waiting for their acknowledgement (`unackedCount`) and when the oldest delivery
  waiting on it was made (`queueOldestDate`). What it hears (`heardJson`) is its 30 latest contacts, each with when it
  was last heard and the position it advertised, and the 20 latest messages.
- **The check.** System › Operations › Health has a check for each radio (provider `chat.meshRadios`,
  `check#RadioReadiness`, read from the rows): failed when it has not been connected for 2 minutes (unplugged, not
  answering: the connection reconnects with backoff, 1 s doubling to a minute, and asks the battery after a quiet minute,
  so a radio that does not answer is a lost link) or when its row has not moved for 3 (the node holding it may have
  stopped). A radio that keeps dropping is down from when it first lost its link (`downSinceDate`, cleared once it has
  stayed connected two minutes, or at once when it comes back after one outage of five minutes or more), not
  connecting again each time, and while connected it warns `RADIO_UNSTABLE` once
  that is five minutes old. A warning while it connects, with a low battery, a full queue, a delivery waiting an hour, or its airtime
  short; ready as soon as it is back ([Monitoring](../tools/Monitoring.md#what-is-recorded), with the gauges: a
  series for each radio a node holds, by its `meshRadioId`, CM16). The gauges count the radios it heard in the last
  hour (`moqui.mesh.radio.heard`, by its own clock, from all its contacts as read every 10 minutes); which radios, and
  when each was last heard, are the heard list above, as a series for each heard radio would have no bound.
- **The room says so.** A room's bridges show a mesh radio that is down as waiting ("Its radio is not answering:
  messages wait for it", `get#RoomBridges` `radioWaiting`), and how old the room's newest message from the mesh is
  (`newestInboundDate`).

## Positions

- **In.** A MeshCore advert can carry its radio's position. Over a trusted link only (as a verified sender's command:
  a serial radio, a loopback TCP address, or Trust this network), since a radio on TCP is only as safe as its network.
  An advert from a registered address goes to
  `LocationServices.report#MeshPosition` as its user, and is filed only by a share of theirs that takes it ("Also use my
  mesh radio's position", `LocationShare.takeMeshLocation`, off by default), under the same rules as any position, to
  the share's whole audience, marked as from the mesh with the advert's age
  ([Maps, From a mesh radio](../tools/Maps.md#from-a-mesh-radio)).
- **Other radios heard** (repeaters, room servers, sensors, radios linked to no one) with a position are the Mesh radios
  map layer, for bridge administrators only; a radio linked to a user is never on it, and what the radio hears keeps no
  position of one.
- **Out.** A person's position goes out on the mesh only when they turn it on: a switch on each radio linked to them
  (Settings › Chat › Mesh, Your position on the mesh: `ChatAddress.sendPosition`, `store#AddressPosition`, off by
  default; only its own user turns it on, and an administrator may only turn it off). With it on for one of their radios, a place they post goes on every server radio with its coordinates
  (`[location, Gate 3, 45.12345,-111.45678]`); off, as its label or `[location]`. A person of another network, or a
  user with no radio, sends no coordinates.
- **The server radio's own position** is set in its setup (Set its advert's position, `set#RadioPosition`), put on the
  radio by the node holding it within a minute and sent with the radio's own adverts: it is public, to every radio that
  hears it.

## An app's radio

The desktop and Android apps attach a radio of their own and use it when the server cannot be reached over IP (plan
§4.7, CM9 and CM10; the app's side is [Desktop-Client, The mesh radio](../ui/Desktop-Client.md#the-mesh-radio), and on the
phone, over USB and Bluetooth too, [Mobile-Client, The mesh radio](../ui/Mobile-Client.md#the-mesh-radio)). The app's radio is a registered
address linked as any other (a code from `/qapps/meshLinkCode`, sent from the radio), and the server answers the app
in forms a person does not type.

- **The app's line.** `<room>~<ref> text`: `<room>` a follow's tag (up to 3 digits) or `#<chatRoomId>`, which is
  followed first (`store#Follow`: a room the user is in, not end-to-end encrypted, with no disappearing timer, at most
  20); `<ref>` the first 10 lower-case hex digits of SHA-256 of the app's `clientRef` (its outbox operation's). Only a
  registered address's; from a key linked to no one it is refused. The message is posted as the user through
  `post#Line` with the `clientRef` `mesh.<ref>`.
- **The answer.** `~<ref> <eventSeq> <tag>` when it was posted, or posted before (the app's retry with another sender
  timestamp is a duplicate by its `clientRef`); `~<ref> no <reasonCode>` otherwise (`noTag`, `notFound`,
  `encryptedRoom`, `timerOn`, `tooMany`, `notMember`, `accountClosed`, `empty`, `refused`). It is an answer, within
  the answers' limit ([Airtime](#airtime)).
- **Sent again over IP.** `ChatServices.send#Message` with a `clientRef` X that the sender has not used in the room
  looks for their message there with `mesh.` and the first 10 hex digits of SHA-256 of X: found, it answers that
  message as a duplicate and gives it X, so the app's pending copy matches. The app's operation stays in its outbox
  until then and is sent as always. The other way too: a line whose message the app sent over IP first (its answer
  cut off) is answered with that message, found among the sender's 200 latest messages of the room by the short form
  of its `clientRef`.
- **The server's addresses, unasked** (§4.8, CM15). Each minute the node holding a radio reads the local addresses
  the apps' LAN path announces (the `where` answer's text) and, when they changed, sends `Here: <host:port>, ...`
  (the whole addresses that fit a direct message) to each app's radio linked through that radio: an address an app
  linked (`ChatAddress.appLinkedDate`, set when it asks for its command key at linking, given or not, with the
  addresses it learned over IP then as `whereSentText`) or one that holds a command key. At most once in 10 minutes
  an address (`whereSentDate`), only on a real change, at a command answer's priority within the radio's airtime
  budget, over a trusted link only (as `where`); one held back goes at a later minute. The app keeps them as the
  server's announced addresses, for an account with a pin, and its next request scans them at once; the pin is
  checked on use, so a false line leads nowhere.
- **Its own position** (§4.11, CM16). The app's radio advertises this device's position only when its user turns that on
  for it (Send my position as this radio's advert, `RadioSetting.positionOut`, off by default): on a phone the location
  share's fixes while it sends one, on the desktop a position entered in the Mesh radio dialog. It goes on the radio
  (`set_position`) with a flood advert the first time and then after a move of about 110 m once five minutes have
  passed; while it is off, only a position this app set is cleared: the app keeps the position it last set (in the
  account's store, across a restart), and while the radio's advert still carries it the position is cleared and a flood
  advert says so, tried again each minute; a position another app set is left alone, and clearing cannot erase the
  copies other radios already keep of an earlier advert. An advert from a registered address is filed by the server as
  its user's position only under §4.11's rules ([Positions](#positions)).
- **Commands.** A line to tag 0 (the room with the node) is a command and passes the replay checks before it is posted,
  as `!<command>` does; an app that holds a command key ends it with ` ~<counter>.<mac>`, the MAC over the line
  before the suffix (`0~<ref> status`): [Chat-Commands](../tools/Chat-Commands.md#admin-over-a-mesh), "The app's command MAC".
- **What the app learns.** The client config (`/qapps/clientConfig`) gives a device key's request
  `server.features.mesh` (`MeshServices.get#ClientMesh`), where the server has a radio or the user an address: the
  server's radios (`radios`: key and name), the user's addresses (`addresses`: `chatAddressId`, key, name,
  `hasCommandKey`), their follows (`follows`: the address's key, `tag`, `chatRoomId`, `roomName`, so a follow line's
  tag names its room), the people of the user's direct rooms whose registered keys allow radio to radio (`allowPeer`) (`peers`: `chatRoomId`,
  `userId`, `name`, `encrypted`, `keys`, their keys only, at most 200 rooms, none whose messages disappear), `directMax` (160) and `refLength` (10). A
  command key is `/qapps/meshCommandKey` (`create#CommandKey`, with a strong sign-in in the last hour, else
  `reasonCode` `reauthRequired`), and a link code `/qapps/meshLinkCode` (a sign-in in the last five minutes, else the
  same). The command key ends with the device whose app made it: when the app signs out or the device is revoked, the
  key goes and admin commands are off for the radio until its user turns them on again.
- **Whose line it is.** The app asks its radio which contact sent a direct message, as the server does: one that two
  contacts could have sent is left out, never taken for the server's or a peer's. The radio's status in the app has when
  one was last left out (`sharedPrefixMs`), and why its contacts are not read (`contactsError`), as the server's radio has
  in its last error.
- **Two apps and no server.** With no IP and no answer from the server's radio, an app writes a direct room's message
  to the other person's key, radio to radio (`~<ref> text`, the ref of its `clientRef`), and both keep it. Only to a
  radio whose owner allowed it: the client config gives a peer's keys only for the addresses whose user turned on
  radio to radio (`ChatAddress.allowPeer`, Settings › Chat › Mesh, `store#AddressPeer`; off by default). Once IP returns
  each files it (`/qapps/meshFile`, `MeshServices.file#DirectMessages`: the room, the sender's key, the sender radio's
  timestamp, the text, the reference and the sender's own `clientRef`), and it is filed once by the room, the key, the
  timestamp and SHA-256 of the text, or by the room, the key and the reference (`moqui.chat.MeshDirectFiled`). The
  filer is a member of the room, a direct room of two, not archived, not encrypted and with no timer; the key is a
  registered address of one of the two (a third person's is `notMemberKey`); the timestamp at most 10 minutes ahead and
  30 days back; the text at most 160 bytes, what a radio carries; at most 50 at once, each on its own.
- **Forgery.** The radios authenticate a message to the radio that received it, not to the server: an app could claim
  the other person sent anything. So only the sender's own filing is their message, posted as them with `content.mesh`
  (`get#Timeline` `mesh`: `senderKey`, `sentDate` by the sender radio's clock, `verified` true). The receiver's filing
  is a report, posted as the receiver and never as the other member: its text "Reports Ann's mesh message: “…”", the
  reported text on one line and quoted (so a
  snippet, a push, a reply's quote, a forward and the terminal's timeline all say who reports whom, and a forward never
  names the other member as its sender), `content.mesh` `reportedFrom`, `reportedFromName`, `verified` false; at most
  50 a day from one user in one room (`tooMany`). When the sender's app files the same message (the same text: by its
  key, timestamp and text, or by its key and the reference, which the sender's filing takes from its own `clientRef`
  only), theirs is posted and, once that is kept, the report is redacted on its own ("Confirmed by its sender", marked
  as redacted by the sender, `confirmed`); a redaction that is refused is logged and leaves the sender's message filed.
  A sender's filing whose text is not the report's is a message of its own, and the report stays. A report of what the
  sender filed is a duplicate. The room's row is locked for each filing, so the day's count and the look for a message
  filed before hold against filings at once. Only the two members of a direct room can file in it, and only under their
  two keys.

## A radio running Meshtastic

Meshtastic® is a registered trademark of Meshtastic LLC. Meshtastic software components are released under various
licenses, see GitHub for details. No warranty is provided - use at your own risk.

- **Through a helper.** Meshtastic's client API is GPL-3.0 protobufs, so mr-moqui links none of it: a radio running
  Meshtastic is driven by `moqui-gpl-helper meshtastic`, a separate program under the GPL-3.0
  (github.com/moqui/mr-gpl-helper). `./moq build` builds it beside `moqui`
  ([Build-Test](../Build-Test.md#the-gpl-helper)), and the archives and the desktop app carry it beside `moqui` with
  its source offer; one packaged with `--no-gpl-helper`, or a container image, gets it from the operator
  (`cargo install --git https://github.com/moqui/mr-gpl-helper`, or the binary copied beside `moqui`). mr-moqui starts it as a process,
  with the radio's link on its command line (`--serial <path>`, a path that reads as an option refused, or `--tcp
  <address:port>`, port 4403 when the row has
  none; the TCP host resolved and checked local as a MeshCore radio's is at each start, and the helper given the
  address checked), and speaks the helper protocol to it ([Mesh-Helper](Mesh-Helper.md)). The program is
  `chat/mesh@helper-command`: by default `moqui-gpl-helper` beside the server's own executable, else on the `PATH`; any
  other value is used as it is, a name on the `PATH` or a path (a program alone, no arguments;
  [Run-Deploy](../Run-Deploy.md#settings-and-the-environment)). It gets the server's `PATH`, `HOME`, `LANG`, `LC_*` and
  `RUST_LOG` only, none of the rest of its environment.
- **A radio is a bridge** of type `CbtMeshtastic` (adapter `meshtastic`; "Meshtastic" names only what the radio runs,
  in data, never a product, crate or feature of ours), its `MeshRadio` of network `MnMeshtastic`. Add a radio, It runs:
  Meshtastic. Not installed, the radio's row says `needs moqui-gpl-helper installed` and the section says how to install
  it; the other radios go on, and the helper is looked for again with the backoff. Found, the section shows the helper
  and its version (`helperVersion`), the radio's firmware, its region and preset by name (`US LONG_FAST`) and its
  channel and transmit utilisation.
- **The helper's process** is watched: its hello first (a version this side does not speak, or another network, is
  refused and said on the row), each command answered by its id within its time, its standard error kept as the
  radio's log (at most 50 lines of 400 bytes, and to the server's log), and when it ends the radio is not connected
  and the helper started again with backoff. One that stops answering (3 commands in a row with no answer in their
  time, its input not read, or no answer to its hello) is killed and started again, the row saying why. Its input is
  written by a thread of its own through a bounded queue, so a helper that does not read never holds up a caller. It
  is stopped by closing its standard input, then its process group killed after 3 seconds. At most 1,024 nodes are
  kept, the least recently heard going first; a key the node list puts on two nodes is refused until a PKC message
  from one settles it (a PKC message's key always wins); a node reported with a new key is no longer found by the one
  before, so a person whose radio has a new key links it again; events before the hello are dropped.
- **Who a sender is (trust).** A registered address is a node's public key (`ChatAddress.externalKey`, its 32 bytes
  in hex), never its node number. A direct message names its sender by that key only when it came encrypted to our
  radio's key by the sender's (Meshtastic's PKC, firmware 2.5 and later): the helper marks it `pkc` with the key the
  radio decrypted it with. Only such a message links a radio by its code (the code proves possession of the key), posts
  as a registered user, or carries a command; a direct message without PKC from the same node number is from no one,
  heard and not taken, and never answered. As for MeshCore, the bridge declares `sender_verified` only over a trusted
  link to the radio (serial, TCP on a loopback address literal, or a network an administrator trusts), and admin over
  a mesh needs that and its seven checks. A channel's message is never verified.
- **Limits** are the helper's: 200 bytes of text in a direct message and on a channel, 8 sends awaiting their
  acknowledgement at once (a ninth is a wait), and an acknowledgement within the helper's 120 seconds (150 waited
  here; a delivery waits across rounds). An app's composer gets its server's radios' limit from their rows
  (`directTextMax`).
- **Delivery**: acknowledged by the recipient is accepted; relayed (a neighbour passed it on and the recipient's
  acknowledgement did not come) is accepted too, logged as relayed, since sending it again would most likely double a
  message the recipient has; not delivered is tried again on the mesh's schedule, unless its reason will not change
  (`TOO_LARGE`, `BAD_REQUEST`, `NOT_AUTHORIZED`: failed); a radio with its queue full is a wait, not an attempt. A
  direct message names the public key it is for ([Mesh-Helper](Mesh-Helper.md#answers-and-events)); one to a node whose
  key is another, or not known, is refused and tried again.
- **Channels** are the radio's, set up in its own app: mr-moqui never sets one or handles its key. A mapping's
  `ch:<name>` is the radio's channel of that name, `ch:<index>` by its index, and `ch:Public` the primary (index 0)
  unless one is named so; one not on the radio is logged and left out. A channel message names its sending node, shown
  as the node's long name as the radio heard it with its node number (`Ann (!a1b2c3d4)`), an outside person, unverified.
- **Airtime** by the radio's own share of the last hour it spent sending (`air_util_tx`): it stands for the budget's
  window and is compared with the budget's share; sends since the read before are estimated on top from the preset
  (its spreading factor, bandwidth and coding rate by name). The region gives the legal limit where its frequency is
  known (EU_868 is the 869.4 to 869.65 MHz sub-band, 10%); elsewhere none is known and the default share is 1%.
- **Not offered:** key custody (the radio keeps its key; a replacement is a new address, linked again), positions
  filed for users (a Meshtastic position is broadcast unsigned, so anyone could claim a registered radio's: the nodes
  heard with a position are on the Mesh radios map layer only, a registered one never), the radio's own position and
  clock from here, datagrams, and a direct message without PKC.
- **Not checked live:** no radio, and not the real helper. Open for one: the helper against a radio on serial and TCP
  (its hello, the link up, a PKC message's key against the sender's, an acknowledgement, a relayed and a failed one),
  the region's frequency and the preset's figures, the utilisation figures' freshness, and linking from the stock
  Meshtastic app.

## Code and tests

- moqui-channels `src/mesh` (feature `mesh`, on in moqui-host's `channels`): `mod.rs` (the adapter, capabilities, the
  schedule, `deliver`), `drivers/` (CM13: the adapter works through moqui-mesh's `MeshNetwork` and its
  `NetworkTraits`; a driver per network gives the adapter's name, bridge type and address network and opens a radio,
  and holds what is its network's own: `drivers/meshcore.rs`, the channel slots and their secrets, the airtime estimate
  and the radio's own count, the advert position and a node's heard one; `drivers/meshtastic.rs`, a radio running
  Meshtastic through its helper: the helper's arguments, channels by name or index, the preset and region by name, the
  delivery reasons that are final, the node's label),
  `coordinator.rs` (the node's leases and workers), `radio.rs` (the connection, its pump and the acknowledgement book, the session's events, the row and the heard list), `inbound.rs` (a direct message and a
  channel message), `line.rs` (the line), `fit.rs` (parts and stubs), `policy.rs` (a mapping's filter, priority and
  digest, and what a short budget does), `budget.rs` (a radio's budget and meter), `custody.rs` (the key kept and
  given, the advert's position), `health.rs` (the health fields and the gauges), `positions.rs` (an address's advert
  filed for its user, a place's coordinates only when allowed); `src/lease.rs` (the leases,
  GroupMe's too). moqui-mesh: the codec, the links and the fake radio ([its README](../../crates/moqui-mesh/README.md));
  its `AddUpdateContact` command and `MeshCore::keep_contact` keep an address as a favourite; `airtime.rs` (the time on
  air and a MeshCore text packet's bytes); `helper/network.rs` (feature `helper`: the `MeshNetwork` over a helper
  process, started, watched and restarted) and `fake/helper.rs` (a fake helper of our own over in-memory pipes).
- Framework: `ChatEntities.xml` (the Mesh block: `MeshRadio`, `MeshRadioState`, `ChatAddress`, `ChatAddressLinkCode`, `MeshFollow`;
  `CbtMeshCore`, `MnMeshCore`; the outbound policy and airtime block: `ChatRoomBridge`'s policy, `MeshRadio`'s budget,
  `ChatBridgeFilter`, `ChatBridgePriority`; the Mesh admin block of CM6; the custody, health and positions block:
  `MeshRadio`'s kept key, advert position and health, `ChatAddress.sendPosition`), `org.moqui.chat.MeshServices`
  (`MeshServices.xml`, `Mesh.js`), `org.moqui.chat.MeshAdminServices` (moqui-core `service/mesh_admin.rs`),
  `org.moqui.chat.MeshRadioServices` (`MeshRadioServices.xml`, `MeshRadio.js`: custody, the readiness check, the map
  layer, the person's switch), `LocationServices.report#MeshPosition`, the keyring purpose `mesh-radio-key`, the
  readiness provider `chat.meshRadios` and the map layer `MESH_RADIOS`, `ChatBridgeServices.store#RoomBridgePolicy`,
  the settings `chat/mesh@tcp-public-hosts`, `@admin-commands`, `@admin-session-minutes`, `@confirm-seconds` and
  `@helper-command`; the block of a radio running Meshtastic: `MeshRadio`'s helper, region, preset, utilisation and
  `directTextMax`, `CbtMeshtastic`, `MnMeshtastic`.
  Screens: basic-comms `System/ChatBridges.xml` (Mesh radios), `BasicComms/Settings/Chat.xml` (Mesh) and
  `BasicComms/Chat.qvue` (a room's bridges).
- The server's addresses and its clock (CM15): `whereabouts.rs` (the watch, who is due, the line), `clock.rs` (the
  radio's clock set only from a sure clock), moqui-core `service/clock_sync.rs` (`org.moqui.chat.MeshClockServices`, the
  reading's rule) and moqui-host `clock_sync.rs` (Linux: timesyncd's mark, `timedatectl`); tests
  `mesh::whereabouts::tests` (the rule and the line), `mesh::tests::whereabouts` (a change reaching a linked app's radio
  once in ten minutes, a handheld never told; a radio's clock held back from an unsure clock until set anyway or
  synchronized) and `cargo test -p moqui-core --lib clock_sync`.
- CM16: `fit.rs` (`poll_stub`; tests `mesh::tests::a_poll_stub_is_cut_to_fit_its_room_down_to_the_count_alone`),
  moqui-core `chat_bridge.rs` (`DeliveryRequest.poll`, `PollSummary`), `health.rs` (the per-radio series, `series` and
  its cap; `mesh::health::tests`), `ChatServices.get#RoomBridges` (`meshChannel`; `mesh::tests::labels`), moqui-client
  `mesh/position.rs` (`own_position`, `due`; `mesh::position::tests`) and `device_position` (the phone's fixes,
  moqui-mobile `native.rs` `report_location`).
- An app's radio (CM9): `line.rs` (`Line::AppPost`), `inbound.rs` (`app_post`), `Mesh.js` (`clientMesh`,
  `fileDirect`; `postLine`'s `clientRef`), `ChatServices.send#Message` (the `mesh.` duplicate, `meshOrigin`),
  `ChatEntities.xml` (`MeshDirectFiled`, `ChatAddress.allowPeer`), `store#AddressPeer` (Settings › Chat › Mesh),
  `redact#Message`'s `senderUserId`, webroot `qapps.xml` (`clientConfig`'s `mesh`, `meshLinkCode`, `meshCommandKey` to
  a device key alone, `meshFile`). Tests: `mesh::tests::app` (the app's line and its acknowledgement, the send over IP
  a duplicate that takes the full `clientRef`, a line for a message sent over IP first answered with it, a room by its
  id, an encrypted room, a key linked to no one, the parse; filing: a non-member, a third person's key, a time ahead and
  more than 160 bytes refused, a report posted as its reporter until its sender files the message and it is redacted,
  the two orders filed once, one reference filed once, the daily cap of reports; a peer's radio given only when its
  owner allows it) and `mesh::tests::admin` (an app's command line in its own form with its MAC).
- Tests: `cargo test -p moqui-channels mesh` (fake radios on loopback: linking with a code, a line to a room, a room's
  message to a follower and quiet, a lost acknowledgement and no radio, a shared prefix refused, a stranger, a command
  to the node and the bridge verified only on a trusted link, `to` only to a person the sender could find, an unlinked
  radio in a room with neither `!` nor `to`, a channel line named as a local user posted as an outside name, a room on a channel and another bridge relaying
  both ways once with the mark, the
  line, fitting; `mesh::tests::admin`, admin over the mesh: the unlock, confirmations, replays, the app's MAC,
  `lock all`, the wait after failures, `where`, a session that cannot widen its access; and in `tests/airtime.rs` a flood within the budget whose rest comes as a digest when the budget has
  room, a command's answer going while the room's messages wait, the oldest over the queue cap dropped and counted, a
  tagged filter with its mark stripped, a burst of commands stopped at the answers' limit with one busy line; the
  region's sub-bands, the budget's window, ceilings, the answers' limit, the radio's own count and the session's seed,
  the filter, the priority order and the mark in `budget_tests.rs` and `policy_tests.rs`; and in `tests/care.rs` the key
  kept with no keyring refused, then kept sealed and bound to its radio, a dead radio replaced and given it, its address
  still posting as its user; a radio unplugged failing its check, a room on it waiting, the check passing once it is
  back, and a stopped node's row failing it; an address's advert filed by a share that takes it and not by another; the
  Mesh radios layer for an administrator only, without a linked radio, and the radio's advert position set; the key's
  refusals: no `MESH_RADIO_KEY`, no recent sign-in, a link by host name, an expired request, another radio attached,
  a kept key of another radio; a radio that keeps dropping, down from its first drop and unstable until it stays up;
  no position from an untrusted link, none kept of a linked radio, and a person's coordinates turned on by them only),
  `cargo test -p moqui-core --lib seal::keyring` (a sealed value refused with other associated data, another label, a
  changed ciphertext or an unknown key id, and a lost `mesh-radio-key` refused while a radio's key is kept), `cargo
  test -p moqui-mesh --lib airtime`
  (the time on air against The Things Network's published values for SF7 and SF12 at 125 kHz, and the packet's bytes),
  `cargo test -p moqui-mesh --test fake_mesh a_kept_contact`,
  `cargo test -p moqui-core --lib chat_bridge::tests::an_adapters_retry`, and `./moq test basic-comms --spec
  BasicCommsMesh` (link and unlink through the services, another user refused and an administrator allowed, a follow
  stopped by its own user only, a public TCP host refused, admin turned on only with a strong sign-in, the trusted
  mark never one's own, a radio running Meshtastic saved with its bridge and port and saying it needs moqui-gpl-helper);
  a radio running Meshtastic: `cargo test -p moqui-mesh --lib helper::network` (the hello, the key only from PKC, each
  delivery outcome, a version or network refused, not installed, restarted after it ends, a link that comes up later,
  a hung helper killed and started again, one not reading its input holding up no caller nor close, the nodes and the
  sends awaited bounded, a key on two nodes refused until a PKC message, the process group killed, the environment
  cut),
  `cargo test -p moqui-channels mesh::tests::meshtastic` (linking by a PKC code, a line without PKC from the same node
  posting as no one, a channel's line as its node unverified, a channel not on the radio left out, each delivery
  outcome, not installed on one radio while another goes on, restarted, another version refused, the airtime by the
  radio's share) and `mesh::drivers::meshtastic` (the arguments, presets, regions, channels and final reasons), with the
  Mesh sections' renders in `BasicComms` (Settings › Chat) and `BasicCommsBridges` (System › Chat Bridges).
- **Not checked live:** no radio. Open for one: the stock MeshCore app and a handheld against the node with the
  server's internet off (link, post to a room, get a room's message), real timeouts and hop counts, the channel name
  prefix as the firmware writes it, a full contact table, and for the airtime budget (CM4) MeshCore's preamble and the
  radio's own count against the estimate; CM6's admin commands from a handheld (each check refused when missing, a
  confirmed `service` call and an `assist` write, a trusted user's unlock, the audit rows and notices), and whether
  the stock app's sender timestamps only rise. For CM8: key export and import on a real radio (that the firmware takes
  an imported key at once, and a build that answers "disabled"), a real replacement keeping its address with the stock
  app and a handheld, a radio pulled from USB and plugged back raising and clearing the check, and a handheld's advert
  position (its GPS, its advert interval) filed on a map.
