# XMPP for local users

The people of a Moqui server can use an XMPP app with their chat: Conversations and Monal on phones, Dino and Gajim on
desktops, a web client over WebSocket. Moqui is the XMPP server for its own users (C3a), and federates with other
servers while `xmpp-server@s2s-enabled` is true (C3b, [Federation](#federation)): direct conversations with files, the
roster and presence with people on other servers, and rooms their owners open to them. The XMPP view is of the same rooms, messages and presence the web has: there is no second store.

- The protocol is `crates/moqui-xmpp`, on Tokio: the stream reader and writer (`framing.rs`), SCRAM (`scram.rs`), FAST
  (`fast.rs`), the session (`session/`: sign-in, stream management, the iq handlers, chat, the archive, PEP, push),
  the session registry (`registry.rs`) and the connections (`conn.rs`). It knows no ExecutionContext: what it reads
  and writes it asks of a backend by service name.
- The host's side is `crates/moqui-host/src/xmpp/`: the node (the listeners, the certificates, the backend, each call
  on a request worker, and the subscription to the notification bus), `/xmpp-websocket` (`ws.rs`) and `/xmpp-upload/`
  (`upload.rs`); the listener registry starts and stops it (`listeners/xmpp.rs`).
- The services are `org.moqui.chat.XmppServices`, with `framework/entity/XmppEntities.xml`; chat is
  `org.moqui.chat.ChatServices`, called as the signed-in user.
- The design is [plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md) §4.3 "XMPP server (C3)", §6.5 and D-C3.

## Settings

The `xmpp` feature is in the Maximal, Enterprise and Debug packages.
Everything is off until `xmpp-server@enabled` is true, for `xmpp-server@domain` (switched on with no domain it fails
and says so on System Home); each client listener is closed while its port is written empty. A node whose clients
come only through an edge node's ports and the WebSocket writes both empty (`<xmpp-server port="" tls-port=""/>`).

| Property | Default | |
| --- | --- | --- |
| `xmpp-server@enabled` | `false` | XMPP's switch |
| `xmpp-server@domain` | empty | The domain of the users' JIDs, `user@<domain>` |
| `xmpp-server@rooms-domain`, `xmpp-server@upload-domain` | `rooms.<domain>`, `upload.<domain>` | The MUC service and the upload service |
| `xmpp-server@port`, `xmpp-server@host` | `5222`, `0.0.0.0` | STARTTLS |
| `xmpp-server@tls-port`, `xmpp-server@tls-host` | `5223`, `xmpp-server@host` | Direct TLS with ALPN `xmpp-client` (XEP-0368) |
| `xmpp-server@websocket-enabled` | `false` | `/xmpp-websocket` (RFC 7395) on the web listeners, read on each request |
| `xmpp-server/upload@url` | `https://<domain>` (and `webapp-list/webapp[webroot]@https-port`) | The base of upload URLs |
| `xmpp-server/upload@max-bytes` | 20971520 | The largest upload |
| `xmpp-server/upload@secret` | generated | Derives the URLs of chat files sent to XMPP clients |
| `xmpp-server@resume-seconds` | 300 | How long a dropped session waits for resumption |
| `xmpp-server@fast-token-days` | 14 | How long a FAST token lasts |
| `xmpp-server/upload@seconds` | 300 | The longest a PUT to an upload slot may take |
| `xmpp-server/upload@unattached-hours` | 24 | An upload no message was given is deleted this long after its PUT (by the daily `clean#Uploads`; 0 keeps it) |
| `xmpp-server@pep-max-bytes` | 20971520 | A user's PEP items in all, in bytes |
| `xmpp-server@block-max-jids` | 1000 | The JIDs a user blocks |
| `xmpp-server@push-max-registrations` | 50 | A user's push registrations (XEP-0357) |
| `xmpp-server@turn-enabled` | `false` | External services (XEP-0215) hand out TURN credentials ([Calls](#calls)) |
| `xmpp-server@turn-per-hour` | 30 | TURN credentials a user gets an hour |
| `xmpp-server@scram-decoy-key` | generated | Derives the SCRAM salts of unknown users, the same across restarts and nodes |
| `xmpp-server@s2s-enabled` | `false` | Federation's switch ([Federation](#federation)) |
| `xmpp-server@s2s-port`, `xmpp-server@s2s-host` | `5269`, `xmpp-server@host` | Other servers' streams (STARTTLS); empty leaves the port closed, outbound streams still go |
| `xmpp-server@dialback-secret` | generated | The key of dialback keys (XEP-0185), the same on every node of the domain |
| `xmpp-server@s2s-rate`, `xmpp-server@s2s-burst` | 50, 500 | Stanzas a remote domain sends a second, and at once ([Federation](#federation), Limits) |
| `xmpp-server@s2s-max-domains` | 1000 | Remote domains with an outbound stream at once |
| `xmpp-server@s2s-idle-seconds` | 600 | A stream idle this long is closed |
| `xmpp-server@s2s-require-valid-certs` | `false` | Federate only with servers whose certificate proves their domain: no dialback |
| `xmpp-server@s2s-ca-file` | empty | PEM CA certificates peers are checked against besides the public roots |
| `xmpp-server@s2s-allow-internal` | `false` | Outbound streams may go to internal addresses (never link-local or cloud metadata) |
| `xmpp-server@s2s-hosts` | empty | `domain=host:port`, comma separated: a domain's server before its SRV records |

**While the server runs** ([plans/archive/Runtime-Config.md](../../plans/archive/Runtime-Config.md) RC8). XMPP is a live listener: a
conf reload, a setting set from System › Conf or the listener services, or SIGHUP turns it on and off without a restart,
and its row on System Home (and Protocols › Server configuration, "While it runs") follows. Each start is a node with its
own sessions, and what it is started for is fixed for its life:

- `enabled` starts and stops it. A change of `domain`, `rooms-domain`, `upload-domain`, `port`, `host`, `tls-port`,
  `tls-host` or any `s2s-*` setting or `dialback-secret` stops the node and starts another (the new one first when its ports are not the old one's). A stopped
  node's client ports close at once, `/xmpp-websocket`, the uploads and an edge node's tunnels stop reaching it, and its
  sessions (TCP, direct TLS, WebSocket, tunneled) are told `system-shutdown` after 5 seconds, or at once with "End
  connections now"; a connection still in its TLS handshake, still naming its domain on an all-in-one node, or piped to
  a paired node ends with them, so no idle connection holds the stop open. Clients reconnect to the new node, and a
  source blocked for failed sign-ins stays blocked across it. Turned on with no domain it is a Failed row naming
  `xmpp-server@domain`, and setting the domain starts it. A client port that is not a port is left closed and named on
  the row (Failed only when no port that is set is one); one that does not bind is named on the row while the other
  serves, and the registry's retry (every 30 s) opens it on the same node, its sessions undisturbed. At the start it is
  left out (Skipped) only when every port it sets is busy.
- At the process stop each session ends at once, and the last session of each user calls `DISCONNECT` (the user's
  presence goes offline) as it ends; the stop waits for those calls, which wait for a request worker, within the stop's
  own wait.
- A new `domain` is a new server for its users: their JIDs become `username@<new domain>` and their apps must be set up
  with it, rooms move to the new `rooms.` domain, and JIDs kept with the old domain (block lists, PEP and roster items a
  client stored) no longer match. Its certificate must be in `runtime/cert`, and behind an edge node the wizard's Apply
  must run again so the edge node routes the new domain. Readers of the domain that read the conf at each use follow it
  at once (the edge claims and setup, ACME's names on System › Certificates), and the services' room JIDs and upload
  URLs follow the new node as it starts.
- `resume-seconds`, `fast-token-days`, `turn-enabled`, `routed-rate`, `routed-burst`, `scram-decoy-key`,
  `upload@url` and `upload@max-bytes` apply to the next session; an open session keeps what it started with. The
  `pep-max-bytes`, `block-max-jids`, `push-max-registrations` and `turn-per-hour` caps and the other `upload` settings are
  read at each call.
- `websocket-enabled` is read on each request of `/xmpp-websocket` (Runtime-Config RC9): the route is always mounted
  and answers as a path the server does not know (404) while the switch or XMPP is off, and turned off it ends the
  WebSocket sessions at once. `/xmpp-upload/` is always mounted and answers 404 while XMPP is off, an upload's `OPTIONS`
  too.

**DNS and certificates.** `_xmpp-client._tcp.<domain>` (5222) and `_xmpps-client._tcp.<domain>` (5223) name the host.
The TLS listeners use `runtime/cert` by the name a client asks for (the domain, `rooms.<domain>`, `upload.<domain>`,
else `default`; [Run-Deploy](../Run-Deploy.md)). The WebSocket and uploads are on the HTTPS listener and its
certificate. In dev an empty `runtime/cert` gets a self-signed `localhost` certificate, which clients will not trust.

## Behind an edge node

A local server behind an edge node ([Run-Deploy](../Run-Deploy.md), [plans/archive/Edge-Node.md](../../plans/archive/Edge-Node.md)
§5.4) keeps its XMPP server; the edge node starts none, and its tunnel ports pipe clients down the link.

- On the edge node, `edge@xmpp-port` (STARTTLS, 5222) and `edge@xmpp-tls-port` (direct TLS, 5223) on
  `edge@xmpp-host`, one pair of ports for every local node's domain ([plans/archive/Edge-Node2.md](../../plans/archive/Edge-Node2.md)
  §4.1, E16), each opened, closed and moved while the server runs (its "Edge tunnels" row, plans/archive/Runtime-Config.md
  RC8), and offered to local nodes while it runs: each connection goes to the local node whose XMPP domain it names, by the TLS server name (SNI) on the
  direct TLS port and by the `to` of the stream header the client sends in the clear on the STARTTLS port. The edge
  node reads only that (at most 16 KB, within 10 seconds), passes the bytes it read on first, and sees no stanza. A
  local node's domain is the one its Configure named (the wizard's Apply sends `xmpp-server@domain`). While one local node
  is paired, a connection that names no domain or one of no node goes to it (refused while it is away); with several
  paired it is refused, whichever are linked, as is a domain two nodes name. The domains are the host table's, which
  Configure, pairing and revoking load again, so a connection reads no database. A pair of ports of one local node's own is an option: `EdgePort` rows of kind `xmpp` and
  `xmpps` (System › Edge Clients › Ports, `org.moqui.edge.EdgeServices.add#EdgePort`), which go to that node whatever the
  connection names. At most 256 tunneled XMPP connections at once on the shared pair, and as many on each row's port.
- The local node serves each as a connection from the client's address: its blocks for failed sign-ins and its
  limits per source apply. So the edge node must see the clients' own addresses: behind a TCP load balancer that
  sends no PROXY header, every client would share one address, one per-source limit (20) and one sign-in block. The TLS ends there, with its certificates for the domain, so SCRAM-SHA-256-PLUS and FAST
  bound to the TLS session work as on its own ports. It needs no XMPP port of its own for the tunnel; Chat apps shows
  its own `xmpp-server@port` and `xmpp-server@tls-port`, so give them the edge node's numbers.
- The SRV records name the edge node in public DNS, the local node in the office's.
- **A front node** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.7, E19) has the tunnel ports too, and takes a domain from
  a node paired with it as its front pairing (the wizard sends the XMPP domain to the front when there is one). Before
  an edge cluster of `front_edge` members the members' own tunnel ports take the domains, with SRV records naming each
  member; with `edge` members, which bind none, each local node's front pairing gives the front its domain.
- `/xmpp-websocket` and uploads (`xmpp-server/upload@url`, `https://<domain>`) ride on web access: the XMPP domain must be
  one of the node's host names on the edge node. In terminate mode the WebSocket has no exporter, so clients sign in
  with SCRAM-SHA-256 there.
- The Edge Node wizard on the local node sets this up: Discover offers XMPP when the edge node has a tunnel port and
  this node runs XMPP (`xmpp-server@enabled`, for its `xmpp-server@domain`), and adds the domain to the passthrough names; Apply sends the domain to the edge node
  and checks `_xmpp-client._tcp` and `_xmpps-client._tcp` against the edge node's name and ports; Test opens a client
  connection through each tunnel port, whose TLS must be this node's own certificate, sending no credentials.
- While the link is down clients cannot connect; they retry, and what was sent to them waits in the archive.
- On an all-in-one node ([Run-Deploy](../Run-Deploy.md#an-all-in-one-node)) the server's own XMPP server keeps
  `xmpp-server@port` and `xmpp-server@tls-port`, and they take the local nodes' domains too: a connection that names a paired
  node's domain goes down its link, the rest are the server's own. The offer gives a local node these ports when no
  tunnel ports are set. Tunnel ports of their own are an option, and they too take the server's own domain; one the
  same as the server's is not opened again.
- Federation goes through the edge node too: [Federation behind an edge node](#federation-behind-an-edge-node).

## Federation

Server to server (C3b, [plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md) §4.2, J2a and J2b): `crates/moqui-xmpp/src/s2s/` (the
streams, dialback, the certificate checks, the pool and the limits) and the host's `src/xmpp/s2s.rs` (the settings, the
s2s port, SRV lookups, the guarded connections, the router and the link).

- **Streams.** Another server connects on `xmpp-server@s2s-port` with STARTTLS; TLS is required before anything else.
  It is authenticated by SASL EXTERNAL when its certificate chains to the public roots (or `s2s-ca-file`'s) and names its
  domain, else by dialback (XEP-0220, keys by XEP-0185 under `dialback-secret`), asking its domain's server back. Each
  stanza must come from a domain authenticated on the stream and go to one of ours (the domain, `rooms.`, `upload.`), or
  the stream ends (RFC 6120). Outbound, one stream a remote domain: its servers by `_xmpps-server._tcp` then
  `_xmpp-server._tcp` (or `s2s-hosts`), then the domain on 5269, at public addresses only; our certificate for the domain
  from `runtime/cert` is presented, EXTERNAL tried and dialback after. With `s2s-require-valid-certs` neither way takes
  dialback, and no stream goes to a server whose certificate does not prove the domain dialed.
- **Limits.** `s2s-rate` and `s2s-burst` a remote domain, 4 times them for the domains under one parent domain and for
  those at one source address (a trusted load balancer's own address is not counted as one: the streams through one with
  no server authenticated yet have half of the places, and their dialback checks three quarters of those of all, and a
  server with its subdomains has 20 authenticated streams through them at once), 20
  times for all: past any the stream is read no faster than that, so its server's stanzas
  wait with it, and one whose turn is more than 10 seconds off is dropped. Stanza size and depth as the client streams',
  and on both a stanza has at most 8192 parts (elements, attributes and texts), and at most 16 KiB until its sender is
  authenticated. Stanzas of other servers use at most a quarter of the request workers (at least 2) at once: past that the
  streams are not read until there is room, so nothing is lost and web requests keep the rest. `s2s-max-domains`
  outbound streams, of which the domains under one parent have at most a quarter: past either, the stream unused the
  longest closes for the new one and opens again when needed. A stream opened only to verify a dialback key closes 30
  seconds after its last answer; those have a quarter of the places, a source address or parent domain an eighth of
  that. An idle stream closes. What waits for a remote domain's stream is at most 2048 stanzas and about 16 MiB, about
  128 MiB for all of them, the last eighth of it only for a domain with little waiting; past it a stanza is refused, and a chat message is tried again by its delivery. A stanza that
  cannot go within 30 seconds comes back to its sender as `remote-server-timeout`, those of one server one after another
  with the other servers' stanzas. A user sends other servers at most 10 times `routed-burst` at once and `routed-rate` a
  second (a server with no stream yet counts for 8), past it refused `resource-constraint`; with every stream's place
  taken, one user's stanzas take the place of another's stream only while they had less than a quarter of them started.
- **The server's own.** Its iqs (XEP-0199 ping, XEP-0030 disco#info), push notifications to app servers
  ([Push](#push)), and stanzas the code below the host sends through `moqui_core::comms::XmppLink` (the JMP bridge).
- **People on other servers** (J2c, `XmppFederation.js`). A conversation of a user and a remote JID is a room of type
  `CrtExternal` named for the JID, mapped to the bridge `XMPP_FEDERATION` (type `CbtXmpp`, adapter `xmpp`, the host's,
  made when federation starts) by `externalRoomId` `<the user's bare JID>/<the remote bare JID>`, as an SMS pair room
  is. What the remote sends goes through `XmppServices.receive#RemoteStanza` to `ingest#Event` (the sender a member, as
  a `ChatExternalUser`, from its first message); what the user writes there, from the web or an XMPP app, goes out
  through the bridge's delivery as a `chat` message from the user's bare JID asking for a receipt (XEP-0184), and the
  remote's `<received>`, from that JID, marks the delivery `delivered`. The user's XMPP apps see the room as a one-to-one chat with
  the JID. Chat states, markers and Jingle messages to or from a remote JID pass as they are, not kept.
- **Files.** A remote's file link (XEP-0066 `jabber:x:oob`; a body that is only the link is no text, as XMPP apps send
  a file) is fetched by the federation bridge's adapter into the message, which is posted once
  its files are here or a minute passed (threads of their own, [Chat bridges](Chat-Bridges.md)): public addresses over HTTPS only (unless
  `s2s-allow-internal`), at most the bridge media size, its name from the link, a content type outside the safe list
  kept as `application/octet-stream`. A file the user sends goes after the text as its own message whose body and link
  are the file's signed URL on `/xmpp-upload/` (`get#BridgeAttachmentUrls`, the URL XMPP apps get for it); a
  view-once photo has none and does not go.
- **Rooms** (J2d). An owner opens a room to other servers in its settings, "Open to people on other XMPP servers"
  (`ChatServices.update#Room` `federationEnabled`; never an encrypted room, a room with disappearing messages, or an
  external one, and a federated room takes no timer). Someone of another server joins it at
  `<chatRoomId>@rooms.<domain>/<nick>` by presence (XEP-0045): refused `registration-required` while it is closed,
  `forbidden` when a moderator took them out, `conflict` for a nickname another occupant has or that is a member's
  username or shown name (case, letter width, spaces and characters that show nothing do not tell two names apart),
  `service-unavailable` while the room has 1000 people of other servers, or 500 of theirs, or 2000 apps of them all, or
  1000 of theirs. A person has at most 10 apps in a room: past that, or in a room with no place for one more, the one of
  theirs that joined longest ago is out. The members see an occupant as `<nick> (<server>)`. A
  joiner is a `moqui.xmpp.XmppRemoteOccupant`
  and gets the other remote occupants' presence, its own (status 110) and the subject; the room is mapped to the
  federation bridge by its own JID. They are an outside member of the room (a `ChatExternalUser`) from joining, before they
  write: the members see them, and agents do not act in the room. An occupant's groupchat message is stored as theirs
  and reflected to every occupant from its nickname, with its text (at most 20,000 characters) and links, what it replies
  to, corrects, takes back or reacts to (its own messages only; so is a one to one message's), its receipts and marks and its link previews (each at most about 8 KiB), and nothing else;
  a correction or a retraction once it was taken here. One whose message is not here yet waits for it ten minutes, and
  longer while that message's files are still fetched, and is passed on to the occupants when it is applied. At most
  5 of a person's, 20 of a server's people's (its subdomains' with them) and 100 in all wait, and one is refused past those (logged for a server every five
  minutes at most); a correction is taken within `chat@edit-window-minutes` of its message, as a local one is, a
  retraction at any time, and neither makes someone a member again who left;
  what the room's people write goes to each occupant from the
  writer's name, text and files, except those of a domain an administrator blocked. Unavailable leaves (they stay an
  outside member). Taken out by a moderator (`ChatServices.remove#Member`), they are out on every app of theirs, are
  told (unavailable, status 301) and join again only after a moderator's or owner's invitation from an XMPP app or
  with Invite back under the members in the web chat (`get#Room` `removedList` names who was taken out;
  `invite#RemoteMember`, sent to them by the room; any member may invite someone who was not taken out). Closing the
  room takes everyone on other servers out (status 322); they may join if it opens again.
- **Who may write.** A user's choice in Settings, Chat, "Messages from other XMPP servers" (`CHAT_XMPP_REMOTE`):
  contacts (the default: a JID they added or accepted, or one they already have a conversation with), anyone, or
  nobody. A request to see the user's presence makes no contact until the user accepts it or adds the JID; at most 200
  wait for a user, 50 from one server, and a declined one is deleted. Never
  a JID or domain the user blocked (XEP-0191), nor a domain an administrator blocked. A
  [guarded account](../ai/Guarded-Accounts.md#people) has the conversations it has and starts none, whatever it chose. A message not taken is
  dropped, not answered, so a stranger learns nothing.
- **Blocking a server.** An administrator blocks a domain, and its subdomains with it, with a comment in System, Mail
  and protocols, XMPP servers (`org.moqui.admin.ConfigurationServices.store#XmppBlock`, `ADMIN_CONNECTION_MANAGE`),
  which lists each server blocked now or before (`moqui.xmpp.XmppRemoteDomain`, blocked while it has a `blockedDate`).
  It holds both ways: at once nothing from it reaches a user or a room, and its people are out of every room (not
  told, as nothing goes to it); within 10 seconds, on each node of a cluster, its streams close, none opens, and the
  calls federation carries with it end. What a user writes in a conversation with someone there fails as
  `domainBlocked`. Lift ends the block and keeps the server listed: its people may join the rooms again, by each
  room's rules. Behind an edge node the local node's list goes to the edge node, which refuses the server for that
  node's domains alone ([Federation behind an edge node](#federation-behind-an-edge-node)); a block in the edge node's
  own list holds for every paired node.
- **Roster and presence** (RFC 6121). Outside JIDs are `moqui.xmpp.XmppRosterItem` rows with their subscription: a
  roster set adds one, a subscription the user sends or receives moves it (`note#RosterSubscription` and
  `receive#RemoteStanza`). A remote contact's presence reaches the user only once the user subscribed to it; the user's
  presence goes to the contacts subscribed to the user, from each session as it changes; a probe is answered only for
  one of them; a subscription request from a JID already allowed is answered at once, else passed to the user's apps.
- **Not yet.** A remote user's iq to a local user's app is answered `service-unavailable`; receipts for remote
  messages are not sent (the user's app does not see the request); edits, deletes and reactions with remote users are
  refused (the bridge carries messages and files); MAM `with` a remote JID. In a federated room: the local occupants'
  presence to remote ones and theirs to local XMPP sessions, the room's history and MAM for a remote occupant, a remote
  occupant's iqs and private messages, and the occupants of a server that went away (they stay until they leave or the
  room is closed).
- **DNS.** `_xmpp-server._tcp.<domain>` names this server's host and `s2s-port`. Behind an edge node federation is to
  be the edge node's (J4); a local node behind one keeps `s2s-enabled` off.
- **Cluster.** Each node of a domain runs its own streams; `dialback-secret` is generated once in the seal's store, so
  every node verifies the others' keys. Without it each process makes its own and warns. Every node that runs the chat
  bridges' worker has to federate (`s2s-enabled`): a correction or retraction that waited for its message is passed on
  to a room's other servers by the node that applies it, and one with no streams of its own tells nobody.


### Federation behind an edge node

J4 ([plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md) §4.4; host `src/xmpp/wire.rs`, `src/xmpp/edge_s2s.rs`,
`src/listeners/xmpp_s2s.rs`): the edge node keeps one s2s identity for its paired nodes' domains, answers other
servers whether a local node is up or away, and the stanzas cross the link on the edge queue.

- **The local node** sets `xmpp-server@s2s-through-edge` (with `s2s-enabled`): it opens no s2s port and no stream. Its
  stanzas for other servers (messages, presence, receipts, push, the JMP bridge's texts) go up as `xmppOut` items, keyed
  by the remote bare JID, and what other servers send it comes down as `xmppIn` items, keyed by its own bare JID, which
  `XmppServices.receive#QueuedStanza` routes as its own streams' (the conversations, rooms and JMP numbers), in order and
  once. An iq's answer does not come back through the queue, so `XmppLink::request` is refused there.
- **The edge node** listens on `edge@xmpp-s2s-port` (5269; on `edge@xmpp-s2s-host`) for every pairing's domain, its
  `rooms.` and `upload.` (each pairing's last Configure), with its own certificates (`runtime/cert`, ACME on System,
  Certificates) and the `xmpp-server` stream settings (`dialback-secret`, `s2s-rate`, `s2s-ca-file`, `s2s-hosts` and the
  rest); its row is "XMPP federation (edge)". At most 64 stanzas wait to be queued; past that the streams are not read
  until there is room. While a pairing's waiting items pass half of `edge@queue-max-megabytes`, a message for it comes
  back to its sender as `resource-constraint` (to try again) and presence is dropped, so mail and the pairing's other
  work keep the rest. It answers the domains' ping and disco#info itself. Each paired node
  replicates its users, its rooms open to other servers and its JMP numbers (set `xmppJids`), so a stanza to anyone else
  goes no further than the edge node, up or away: to a room or number that is not there it is answered
  `item-not-found`, and to a username that is not there it is dropped with no answer, as a message its user does not
  take is. While the node is away: messages and subscriptions wait on the queue and
  arrive in order, once; an iq to a JID and a room join are refused `recipient-unavailable`; other presence is not kept.
  Nothing is sent out, as the local node is the source. `send#QueuedStanza` sends a node's `xmppOut` only from that
  pairing's domains.
- **Blocked servers.** Each paired node replicates its block list (set `xmppBlocks`), kept apart from the others': the
  edge node refuses a blocked server's streams, dialback and stanzas to that node's domains, and sends it nothing from
  them, while the server may still speak with the other paired nodes. A stream open when the block arrives closes when
  every domain it was used for blocks the server; on one that other nodes' domains share, only what names the blocking
  node's is dropped. The list holds while the node is away, as the copy stays.
- **DNS.** `_xmpp-server._tcp.<domain>` and `_xmpp-server._tcp.rooms.<domain>` name the edge node and its s2s port; the
  Edge Node wizard's Apply checks them once the edge node offers the port.
- **An all-in-one node** serves its paired nodes' domains on its own `xmpp-server@s2s-port`, beside its own.
## Addresses

- A user is `username@<domain>`, in lower case. The characters a localpart cannot hold are escaped as XEP-0106 has
  them: `jane@example.com` is `jane\40example.com@<domain>`.
- A localpart beginning with `+` is a phone number's, `+15551234567@<domain>` ([plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md)
  D-J3), never a user's: a new or changed username beginning with `+` is refused (`moqui_core::user::canonical::claim`),
  an account that already has one keeps it but has no XMPP address (System's Protocols readiness names them), and a
  stanza to a number's JID is answered `item-not-found`, from a session or another server, until the number's JMP
  bridge (J3) takes it.
- A room is `<chatRoomId>@rooms.<domain>` when the id is already a lower-case localpart, else `x-` and the id's
  bytes in hex.
- A room occupant's nickname is the member's username. A client that asks for another nickname gets this one (status
  210).

## Sign-in

A client signs in with an **app password**, as DAV and SFTP clients do. Settings, Chat apps (basic-comms,
`XmppServices.get#ClientSettings`) shows what to enter (the JID, the server and its ports, the WebSocket) and the user's
app passwords XMPP takes (made for `xmpp`, or before app passwords had a scope), with New app password for XMPP, which
makes one only XMPP takes. The account password
is never taken: a failure would count toward the account's lockout, and it cannot carry a second factor. An account
with a second factor signs in with an app password, which is made after it.

- **SCRAM-SHA-256-PLUS** (tls-exporter channel binding, RFC 9266, XEP-0440) where the connection has its own TLS
  session (TLS 1.3): the STARTTLS and direct TLS listeners, and the WebSocket over this process's own HTTPS. Behind a
  proxy that ends TLS there is no binding, and **SCRAM-SHA-256** is offered. A client that says it could bind but the
  server could not (`y`), where the server binds, is refused as a downgrade.
- The server keeps no password. `create#UserAppPassword` stores SCRAM verifiers with the password
  (`UserAppPassword.scram*`): salted, 10,000 iterations, one for the password as shown and one without its dashes. A
  user's app passwords share one salt, so one challenge fits each.
- **Unknown users** go through the SCRAM exchange with a salt derived from their name and `xmpp-server@scram-decoy-key`
  (is-secret, generated when unset), and fail at its end as a wrong password does: the salt is the same across
  restarts and nodes, and for every spelling of the name the account lookup takes as one (without case, XEP-0106
  escaped), so it does not tell a name that is no user's apart.
- **STARTTLS is required** on `xmpp-server@port`: before it, anything but `<starttls/>` (a SASL `<auth>` included) ends the
  stream, so a client whose STARTTLS offer was stripped on the way cannot be led to sign in in the clear.
- **PLAIN** only over TLS, as a fallback for a client without SCRAM.
- **SASL2** (XEP-0388) with **Bind 2** (XEP-0386): one round trip binds a resource from the client's tag and turns on
  carbons, stream management and client state. RFC 6120 SASL and resource binding work too.
- **FAST** (XEP-0484): a client asks for a token at a SASL2 sign-in and comes back with one round trip,
  `HT-SHA-256-EXPR` (bound to the TLS session) or `HT-SHA-256-NONE` (whose count must grow each time). A token is kept
  per user and client (the client's user-agent id), encrypted (the HMAC needs it), and expires. A token stands for the
  app password the client signed in with when it asked: revoking that app password refuses the token.
- **Revocation.** A session remembers its app password and checks every minute (`check#Credential`) that it is not
  revoked and the account may still sign in; when either fails the session ends (`not-authorized`).
- **Scope.** Each service a session calls runs as the user with the scope of an app password for XMPP, and so does the
  work it starts: a line to the node, a command, or an agent's run has no sealed permission
  ([sealed permissions](../security/Attack-Surface-Admin.md#privileged-groups-and-sealed-permissions)), whatever the
  user holds in the browser.
- **Failures** count against the source address, as the SIP engine counts failed digests (moqui-lib
  `source_guard.rs`): 5 in 10 minutes block the address (an IPv6 /64) for an hour. The account is never locked.
  A sign-in started and never finished (the client starts another, or the connection ends in the middle) counts apart: 50
  in 10 minutes block the address as well.

## Limits

- A stanza (or a stream header) is at most 256 KiB, nested at most 32 deep (`framing.rs` `MAX_DEPTH`; minidom works
  on elements recursively, so a deeper one would overflow a thread's stack); past either the stream ends
  (`policy-violation`). A WebSocket frame is at most 256 KiB, and parsed with the same depth limit.
- A connection must sign in and bind a resource within a minute (closed at the next 30-second tick), and one with
  nothing from the client for 10 minutes is closed.
- At most 20 connections from one source (an IPv4 address or an IPv6 /64; over WebSocket, the client a trusted proxy
  names; a trusted proxy's own TCP connections, a load balancer's, are not held to it) and 10,000 in all, TCP and
  WebSocket counted together. Failed sign-ins are counted per address, as above.
- Stream management keeps at most 1,000 unacknowledged stanzas; past that the oldest go and the session cannot be
  resumed. A user has at most 10 sessions waiting for resumption.
- A stanza acts on at most 20 reactions, invitations or linked uploads; a session asks a client about at most 4
  capability hashes at a time.
- MAM pages are at most 250 messages, a room join's history 100. PEP: 200 nodes a user, 256 items a node, 256 KiB an
  item, `xmpp-server@pep-max-bytes` (20 MiB) a user in all. A user blocks at most `xmpp-server@block-max-jids` (1,000) JIDs and has at
  most `xmpp-server@push-max-registrations` (50) push registrations. Past one of these three the request is refused with
  `resource-constraint` and nothing is kept. Uploads: 60 slots a user an hour, asking for at most ten times
  `xmpp-server/upload@max-bytes` in all; a slot takes its PUT within an hour, and an upload no message of a room was given
  is deleted `xmpp-server/upload@unattached-hours` (24) after it was put, by the daily job (so a file shared only inside an
  OMEMO-encrypted message, whose URL the server cannot see, is gone a day or two later).

## Chat

Each stanza becomes a service call as the signed-in user, with the user's authorization (`XmppClientServices`), so
the chat rules are the web's.

- **Direct messages.** A message to `user@<domain>` goes to the direct room with that user, made on first use. The
  roster is the people of the user's direct rooms; adding a local user opens a direct room with them.
- **Rooms** are MUC rooms (XEP-0045) on `rooms.<domain>`: a room the user is a member of, or a public one, which a join
  joins in Moqui. The members are the occupants, with an affiliation from their role (owner, admin, member). A join
  gets the last 20 messages (or what `<history>` asks) and the topic as the subject. Invitations (XEP-0249 and
  mediated) add the invitee; the invitee's apps get a direct invitation. Self-ping (XEP-0410) answers whether the
  session is still joined. Room configuration and private messages in a room are not offered.
- **Messages** in, through ChatServices: a body is `send#Message` (the client's message id is its clientRef, so the
  reflection carries the client's id), a correction (XEP-0308) `edit#Message`, a retraction (XEP-0424)
  `redact#Message`, reactions (XEP-0444) `react#Message` for each one added or taken back, a reply (XEP-0461)
  `replyToEventSeq` with the fallback quote taken out, a displayed marker (XEP-0333) `mark#Read`, a chat state
  (XEP-0085) `signal#Typing`. A message to a user that carries none of these (Jingle Message Initiation) goes to their
  sessions as it is; so does an iq to a full JID (Jingle).
- **Messages** out: the chat pushes the web client gets (`chatRoom:`, `chatUser:`, `userStatus`) reach every XMPP
  session of their users through the session registry, which subscribes to the notification bus as `/notws` does. A
  direct room's message comes from the other user; the user's own messages from elsewhere come as carbons (XEP-0280).
  A room's messages go to the sessions that joined it, from `room/username`. Each has its stanza-id (XEP-0359): the
  eventSeq in a room, `<room>:<seq>` in the user's own archive.
- **History** (XEP-0313): a room's archive, and the user's own (the direct rooms; `with` one person), paged with RSM,
  by time with `start` and `end`. Edits come applied under the message's id; deleted messages are left out; reactions
  are not in the archive.
- **Presence** is the user's Moqui status: available, away and dnd set it, the session refreshes it each minute
  (`heartbeat#UserStatus`), and the last session to go marks the user offline. The presence of the people of the
  user's rooms comes from the `userStatus` pushes. Client state (XEP-0352): while inactive, presence waits (the latest
  per person) and chat states are dropped.
- **Blocking** (XEP-0191): a blocked JID's messages and presence do not reach the user's XMPP sessions. The list is
  the one chat keeps: a JID of this server's user is that person's chat block (`ChatUserBlock`, with what a block in
  chat does), and the people blocked in chat are on it; only other servers' JIDs and domains are kept apart
  (`XmppBlockedJid`). A change of the people blocked is pushed to the user's sessions, which read the list again.
- **Sessions** are per node: in a cluster every node gets the chat pushes, but a stanza between two XMPP sessions
  (Jingle, a PEP notification) reaches only one on the same node.

## OMEMO and encrypted rooms

- **OMEMO** (XEP-0384) is between XMPP clients. A message encrypted with it (either namespace) is kept as it came
  (`store#EncryptedMessage`, content `xmppEncrypted`), delivered and archived as it came, and marked unreadable: the web
  shows "Encrypted message (OMEMO)", and it has no text in snippets, search, notifications or agents. A room with a
  bridge refuses it, as its networks could not read it.
- PEP serves both namespaces' device lists and bundles (`eu.siacs.conversations.axolotl.devicelist`,
  `...bundles:<id>`, `urn:xmpp:omemo:2:devices`, `urn:xmpp:omemo:2:bundles`), open to read by default.
- **A Moqui room that is end-to-end encrypted** (C7, Megolm) is not served: the XMPP server could neither read nor
  write its messages. Joining it, or a message to it, is refused with that reason.
- **A room with disappearing messages** (plans/archive/Comms-Messaging.md §18.3 phase 16) is not served either, with its own
  reason: an XMPP client keeps what it gets, and Moqui could not delete it there. A view-once photo in a room that is
  served reaches an XMPP client as the text "View-once photo: open it in MR Moqui", with no upload URL.

## PEP

PEP (XEP-0163) keeps each user's nodes with their items (`XmppPepNode`, `XmppPepItem`): avatars (XEP-0084), bookmarks
(XEP-0402) and the OMEMO nodes. A node is made on first publish with the publish-options the client gives
(`pubsub#access_model`, `pubsub#max_items`); a later publish whose options differ is refused (`precondition-not-met`),
and the owner can configure the node or delete it. Access: `open` is any user of this server, `presence` the people
the owner shares a room with, `whitelist` the owner alone. A publish notifies the sessions of the users who may read
the node and asked for it (`<node>+notify` in the capabilities, XEP-0115, which the server resolves by asking the
client). The bookmarks node lists the user's rooms too, with autojoin, so an app shows them. User location is no PEP
node ([below](#user-location)): every generic request of it is `forbidden` (`REFUSED_NODES` in `session/pep.rs`, and
the services' `get#PepNodeRefused`, which `publish#PepItem`, `get#PepItems`, `retract#PepItem`, `configure#PepNode` and
`delete#PepNode` ask, both comparing the name with ASCII whitespace trimmed and in any ASCII case; a node the services
refuse is `forbidden` too).

## User location

User location (XEP-0080, `http://jabber.org/protocol/geoloc`) is mapped onto Moqui's live location shares
(`session/geoloc.rs`). Who sees a share, the opt-in and what an XMPP contact gets beside the web's audience are in the
guide, [Maps, Live location](../tools/Maps.md#live-location) (its Over XMPP); this is the protocol's side. It is never
kept as a PEP item: an items fetch, a retract, its configuration, a delete and a subscription are `forbidden`, and a
location kept before is not served.

- **A publish from the user's own client** feeds only a share whose owner turned on "Also use my XMPP app's location
  (sent to my XMPP contacts only)" for it in Moqui (`takeXmppLocation`; turning it on raises the share's
  `audienceVersion`, so a phone that sends the share pauses until its person confirms). A share the phone sends takes
  it too, so its XMPP contacts may see the marker alternate between the phone and the XMPP app while those are
  different devices. It is `LocationServices.report#XmppPosition`, taken by each of the user's active shares with the
  opt-in and an XMPP contact, with each share's rules (the rate, the values, staleness, approximate rounding) against
  that share's XMPP latest (`LocationXmppLatest`: its times, and for an approximate share the cell it holds; no
  coordinates for an exact one). Such a position goes to the share's XMPP contacts only: it is never the share's latest
  position or trail, and never reaches its users, groups or guest link, which see the page's or the phone's. With no
  such share the publish is refused `not-allowed` (as is one for a share that ended meanwhile), so a client's setting
  alone never starts a share or feeds one. The first position a share takes tells the owner's XMPP sessions by a
  headline ("Your XMPP app's location is shared with jane@… until 15:30"). Of the payload `lat`, `lon`, `accuracy`
  (metres) and `timestamp` are read, checked (in range, numbers, a time) before the service is called, and the rest
  (altitude, bearing, speed, the street) are left out; a bad one is `bad-request` (`invalid-payload`); one too soon
  after the last (the share's rate) or older than it is answered as taken, with nothing new kept, so a client that
  publishes on every move sees no error; a timestamp more than a minute ahead is taken as now.
- **An empty `geoloc`** (the XEP's "stopped") is answered and is no report: it ends no share. A share's start and end
  are the owner's acts in Moqui, where every active share shows (the app bar's chip, Maps, the phone's notification),
  and another source (a page, the phone) may still be sending it; a client sends the empty item on its own setting, at
  a sign-out or a restart, and that setting neither starts a share nor ends one. The share goes stale, and its audience
  sees the position's age, until the owner stops it or it ends.
- **Out.** Each position a share takes (from the owner's XMPP app, a browser page or the phone) goes to its XMPP
  contacts only, never to the owner's room co-members: the services push it on `locationShareXmpp:<shareId>` to those
  contacts' users (each `LsaXmpp` entry keeps its contact's userId; the same users' browsers, whose notification socket
  follows every topic, get the push too, as theirs), and the session sends a `geoloc` event (a headline `<message>` with
  the pubsub event, from the owner's bare JID, item id `share-<shareId>`) to each of their sessions that asked for it
  (`geoloc+notify`, the one interest in a refused node that is kept) and has not blocked the owner. It carries `lat`,
  `lon`, `accuracy` and `timestamp` as the share's audience sees them: an approximate share's cell of about 1 km and
  1000 m, its time to the minute. An ended, stopped or revoked share (or a contact taken out of it) sends them an empty
  `geoloc` item; so does a share whose time ends, from the session at its next tick (each push carries the share's end,
  and an extension sends the new one), not at the services' hourly clean. A contact added later is told
  (`LocationSharedXmpp`: who shares with their XMPP app, until when), gets only positions received after it was added
  (the push goes at the report), and adding one raises the share's `audienceVersion`, as any add does. The push goes
  through the notification bus, so in a cluster it reaches a contact's sessions on every node.
- **Local users only.** Federation (C3b) carries no location shares: a share's XMPP contacts are people of this server, the owner's roster contacts (`username@xmpp-server@domain`,
  the other people of the owner's direct rooms), as `create#Share` checks.
- No position is logged: stanzas are not logged, a refused service call is logged by its errors, which name no value,
  and `report#XmppPosition` remembers no parameters.

## Files

An upload slot (XEP-0363, `upload.<domain>`) is a URL under `/xmpp-upload/` that takes one PUT of the size asked
for, within an hour, then serves the file. A PUT is checked (the token, an open slot, a declared length and type that
are the slot's) before any of its body is read; a second PUT of a slot while one is coming to this node is 409 at
once. The body is spooled as it arrives (`runtime/tmp/upload`, so a slow client holds no request worker, database
connection or memory), never past the slot's size (a longer one is 413, a shorter one 400), within
`xmpp-server/upload@seconds` (408 after); then stored with the slot's row locked for update in the transaction that marks it
done, so of PUTs to two nodes one writes and the other gets 409. A PUT that fails leaves no file and the slot open. A message that links it gets it as a chat file of the room (`attach#Upload`), so the web
shows it. A chat file sent to an XMPP client gets such a URL too, derived from the file and `xmpp-server/upload@secret`. The
URL is the capability, as XEP-0363 has it: anyone it is passed to can read the file.

## Calls

External services (XEP-0215) hand an XMPP client the embedded TURN server (and `media-server/turn-server@external-urls`) with a credential
keyed to the user, for its own Jingle calls. Such a credential may relay to public addresses only ([TURN](TURN.md)).
This is off unless `xmpp-server@turn-enabled` is true: while off, the feature is not advertised (service discovery's list goes
through `features::offered`) and a request is answered with an empty list. Even on, an external user (`EXTERNAL_USER`)
gets none, nor a user past `xmpp-server@turn-per-hour` credentials in the hour; each is the same empty list. Moqui's own calls
stay WebRTC in the browser.

A JMP number's Jingle calls through its gateway (a Jingle iq or XEP-0353 message to a number's address) go to the SIP
engine, which carries them as phone legs ([SIP, Calls by Jingle](SIP.md#calls-by-jingle-jmp-not-yet-verified)).

## Push

A client registers its app server (XEP-0357, `XmppPushRegistration`, the server's secret encrypted). When its session
is detached (the phone suspended the app) and a message comes, the server sends a notification with the message
count only, at most once a minute. The app servers are other XMPP servers, so the notification goes by federation
([Federation](#federation)) while `xmpp-server@s2s-enabled` is on; off, it is logged (debug) as not sent.

## What is served

Service discovery answers one list (`moqui-xmpp` `features.rs`), and `session::tests::every_advertised_feature_answers`
sends a request for each advertised feature and checks it is served. A query for the server's software version (XEP-0092)
is answered `service-unavailable`: any user of a federated server may ask.

| | Served |
| --- | --- |
| Streams | RFC 6120 c2s (STARTTLS, SASL, binding), RFC 7395 WebSocket, XEP-0368 direct TLS, XEP-0198 stream management with resumption |
| Sign-in | SCRAM-SHA-256(-PLUS), PLAIN over TLS, XEP-0388 SASL2, XEP-0386 Bind 2, XEP-0484 FAST, XEP-0440 tls-exporter |
| IM | RFC 6121 (roster of direct rooms, presence), XEP-0030, XEP-0115 (resolved for PEP notifications), XEP-0199, XEP-0280, XEP-0191, XEP-0054 (read only: the name) |
| Rooms | XEP-0045 (members-only and public rooms, no configuration or private messages), XEP-0249, XEP-0410 |
| History | XEP-0313 (rooms and the user's archive, RSM, `start` and `end`) |
| Messages | XEP-0308, XEP-0424, XEP-0444, XEP-0461, XEP-0333 (displayed), XEP-0085, XEP-0359, XEP-0066 links to uploads |
| PEP | XEP-0163 with publish-options, owner configure and delete; XEP-0084, XEP-0402, both OMEMO namespaces; XEP-0080 mapped onto location shares ([User location](#user-location)) |
| Mobile | XEP-0352, XEP-0357 (registration and the notification, delivered with federation on) |
| Federation | RFC 6120 server to server with STARTTLS and SASL EXTERNAL, XEP-0220 with XEP-0185 keys, XEP-0368 SRV order |
| Files and calls | XEP-0363, XEP-0215 (with `xmpp-server@turn-enabled`) |

**XEP-0479 levels claimed: none.** Every suite builds on the Core suite, whose server requirements include RFC 6120
server-to-server, served since C3b's streams, and XEP-0114 components, which are not; IM Core also needs vCard
updates (XEP-0054 set), and IM Advanced XEP-0398, XEP-0153, XEP-0048, XEP-0049 and XEP-0223, which are not served.
The rows above are what the session answers, each checked by a test; the suites' compliance tester was not run.

Not served: XEP-0114 components; remote users' messages, presence and room joins (J2c, J2d); XEP-0054 updates, XEP-0153 and XEP-0398 (avatars are XEP-0084 only);
XEP-0048, XEP-0049 and XEP-0223 (bookmarks are XEP-0402); MUC configuration, moderation and private messages; offline
message delivery outside the archive; reactions in the archive; receipts (XEP-0184) generated by the server.

## Tests

- `cargo test -p moqui-xmpp` (34, under a second): the stream reader (stanzas split across reads, entities refused,
  the size limit, a deep stanza and a long stream header refused, WebSocket frames), SCRAM (RFC 7677's example, the binding to the exporter, a downgrade refused, an
  unknown user like a wrong password), FAST (bound to its TLS session, its count), and sessions on recorded stanzas
  against an in-memory backend: STARTTLS first, and SASL before it refused; SASL2 with SCRAM-PLUS, Bind 2 and a FAST token, then FAST, and the
  token refused from another TLS session; a revoked app password ending its session and refusing its token; failed
  sign-ins blocking the source and not the account, then RFC 6120
  PLAIN and binding; a room message reflected with its id and reaching the other member, a correction, a reaction and
  the archive paged; a direct message, a carbon, and the roster; OMEMO kept as it came, refused in a bridged room, and
  an encrypted Moqui room refused; PEP for both OMEMO namespaces with notifications to who asked and a
  precondition refused; user location: a publish with no share refused, one with a share taken as a report (its four
  fields, the rest left out), out to the share's contacts' sessions that asked only, a stop no report, bad values,
  too soon and stale answered as taken, an ended share, a gone one and another device's not-allowed, an approximate
  share's cell sent and not the fix, an end and a revoke an empty item, an end by time sent at the session's tick and
  moved by an extension, a contact who blocked the owner reached by nothing, the owner's headline, and generic PEP on
  the node (items, retract, configure, delete, subscribe) forbidden with no service called; every advertised feature answering (TURN on); TURN off by default, neither advertised nor
  issued; an unknown user's salt the same from a server with the same decoy key; stream management counts and resumption inside SASL2; a
  detached session's text-free push; at most 10 detached sessions a user, and no resumption once unacknowledged
  stanzas were let go.
- `./moq test framework --spec LocationShares`, its XMPP feature: an XMPP position refused without the opt-in; the
  opt-in raising the version once and audited; with it, pushed to the XMPP contact alone, never the share's latest,
  trail, users, group or link, and the owner told once and shown the source; the rate, a clock ahead taken as now; a
  page's report reaching the contact too; two shares that take it, the approximate one as its cell; a contact added
  later told, the version raised, the end carried; a stop and a revoke as an empty item.
- `cargo test -p moqui-host --test it edge_xmpp` (about 4 s, two servers): outside clients through an edge node's
  tunnel ports, tokio-xmpp over direct TLS and a raw SASL2 client over STARTTLS, both with SCRAM-SHA-256-PLUS on the
  local node's TLS, trading direct messages; refused with the link down; no XMPP server on the edge node.
- `cargo test -p moqui-host --test it edge_domains_comms` (about 5 s, two servers, two pairings): each pairing's
  domain on the one pair of ports, by SNI and by the stream's `to`; another pairing's domain and a domain of no one
  refused; a port row of one pairing reaching only it; a removed row's port closed.
- `cargo test -p moqui-host --test it -- xmpp::` (about 6 s, two servers): an upload PUT answered before its body for
  an unknown token and a wrong length, a body over the slot's size 413, one past `xmpp-server/upload@seconds` 408, and two PUTs
  at once, the second waiting on the row and then 409; and a real server with tokio-xmpp as one client
  (SCRAM-SHA-256-PLUS over tls-exporter on direct TLS; a room joined, its message read on the web side and the web's
  answer back; the room's archive paged; an upload put and fetched over HTTP; an OMEMO device list published), and a
  raw SASL2 client for the other (SCRAM-PLUS with Bind 2, stream management and a FAST token; the device list read over
  PEP; the connection dropped, a message while away, FAST and resumption inside SASL2 with the message replayed).
- `./moq test framework --spec XmppServices` (10): TURN off by default, and on, an external user and a user past the
  hour's rate refused with the parameters an allowed user has; user location refused by the PEP services (publish,
  items, retract, configure, delete) in any spelling; an app password's verifiers sharing the user's salt, PLAIN taking
  app passwords only, a FAST token and the session check refused once the app password is revoked, and the archive, an event by clientRef, an OMEMO message, PEP by access model and an upload's
  attachment, each refused to another user with the same parameters; the calls with authorization on, as the session
  makes them.
- `cargo test -p moqui-rtc turn`: an XMPP user's TURN credential relays to public addresses only.
- `cargo test -p moqui-xmpp s2s` (15, under a second): EXTERNAL for a certificate that proves its domain, dialback for
  one that does not, piggybacking for the rooms domain, a wrong key, a stanza from a domain not authenticated or to one
  not ours, an oversized stanza, the rate, a blocked domain, the pool's returns, SRV order, and valid certificates
  required both ways.
- `cargo test -p moqui-host --lib xmpp::s2s`: the s2s settings, a setting that is not what it should be, and an iq's
  answer going to the request that asked.
- `cargo test -p moqui-host --test it xmpp_s2s` (about 4 to 10 s): a remote server built of `moqui_xmpp::s2s` and the
  host federate both ways, the remote in by EXTERNAL against `s2s-ca-file`, the host out by dialback; the host answers
  a ping, and a request through `XmppLink` gets the remote's answer; a stranger's message is not taken, a contact's
  lands in Ann's conversation, her answer from the web goes out asking for a receipt, and the receipt marks it.
- `cargo test -p moqui-xmpp session` (the federation cases): a message to a remote JID kept in its conversation and a
  chat state sent as it is, the answer from the JID, a remote JID refused with federation off, the roster's outside
  JIDs, a subscription from the bare JID, presence to the contacts subscribed, an iq passed on.
- `./moq test framework --spec XmppFederation`: who may write (contacts, anyone, nobody), a blocked JID and domain, one
  conversation a pair, the receipt on a delivery, RFC 6121 subscriptions and probes, `get#RemoteRoom`'s refusals, and a
  federated room: the owner's switch and its refusals, joins and nicknames, an occupant's message, a leave.
- `it xmpp_s2s` also takes a remote file into a conversation and sends Ann's out as a link, and runs a federated room:
  the join's presence and subject, her message to the occupant, and its message reflected and kept.
- `./moq test basic-comms --spec BasicComms`: Chat apps in qvt and tui, marking an app password made before XMPP
  sign-in, and saying XMPP is not set up while `xmpp-server@enabled` is false.

**Not checked live:** Conversations, Monal, Dino and Gajim against a deployment, the XEP-0479 compliance tester, a
web client over `/xmpp-websocket` with channel binding behind this process's HTTPS, federation with a public server
(Prosody, ejabberd) and the acceptance walk against Prosody in a container, and push notifications reaching an app
server.
