# iMessage

**Not yet tested with a Mac.** The adapter is built from BlueBubbles Server's source (v1.9.12; its documentation at
docs.bluebubbles.app is thin) and checked against a fake BlueBubbles only. Have it tested live with a Mac and an iPhone
before you rely on it. The facts this guide could not confirm are listed at the end.

Apple has no API for iMessage. An iMessage bridge brings one person's iMessage into Chat through **BlueBubbles Server**,
which runs on a Mac that stays on, signed in to that person's Apple ID:
- each iMessage chat, direct or group, is a room;
- text, photos and files go both ways;
- a tapback is a reaction, both ways;
- replies, edits and unsend go both ways when the Mac has BlueBubbles' Private API;
- delivered and read show on the messages sent from here.

iMessage is end to end encrypted between Apple devices, but the Mac decrypts every message, and the bridge reads it to
pass it on. The room's label says so: "Not end-to-end encrypted here. iMessage is end to end between its own devices,
but the bridge and this server read the messages they pass on."

Without a Mac, iPhone users still get texts (SMS and MMS) from the user's number, as before.

The design is [plans/archive/Comms-Messaging2.md](../../plans/archive/Comms-Messaging2.md) §5.

- **Rust:** `crates/moqui-channels/src/bluebubbles/` (adapter `bluebubbles`, the `imessage` build feature, in Maximal
  only): `mod.rs` (the settings, sends, file fetches, the webhook, `check#Server`), `api.rs` (BlueBubbles' REST API),
  `events.rs` (what comes in), `named.rs` (the messages the webhooks name), `sync.rs` (the node's coordinator, the
  leases, the health, the webhook's registration, the catch-up and the recheck).
- **Entities** (`ChatEntities.xml`):
  - the bridge type `CbtIMessage` (iMessage);
  - `ChatBridge.healthJson` (what the adapter last read of the Mac) and `ChatBridge.syncCursor` (the catch-up's mark);
  - `ChatBridge.ownerUserId` (the owner, kept plain).

  The lease of a bridge is a `moqui.server.NamedLock` row with scope `EdgeSender` and key `imessage:<chatBridgeId>`.
- **Services:** `org.moqui.chat.IMessageServices` (`IMessage.js`): `ensure#Room`, `receive#Tapback` and `check#Bridge`
  are internal; `check#Server` is the adapter's (Rust); `get#MyIMessage`, `connect#MyIMessage` and
  `disconnect#MyIMessage` are the user's own bridge.
- **Screens:** Settings, Chat, iMessage (the user's own), and System, Chat Bridges (an administrator's, with the Mac's
  health line).

## Connect

**On the Mac:**
1. A Mac that stays on (sleep off), signed in to Messages with the person's Apple ID.
2. BlueBubbles Server 1.9.10 or later (bluebubbles.app), with a password. Earlier servers are refused: 1.9.10 maps
   macOS 26's chat guids, checks the password in constant time, and has webhooks over REST.
3. An https address this server reaches: BlueBubbles' Cloudflare, ngrok or zrok proxy, or a reverse proxy in front of
   it. The password goes with every request, in its query (BlueBubbles has no header), so plain http is refused but for
   a Mac on this server's own network, which only an administrator adds (below).
4. For tapbacks, inline replies, edits, unsend and typing: BlueBubbles' **Private API**, which needs System Integrity
   Protection turned off on the Mac (BlueBubbles' guide). Without it, messages, files, read state and group chats work,
   and those do not (the room leaves their actions out).

**A user connects their own Mac** in Settings, Chat, iMessage: the server's https address, as BlueBubbles shows it, and
its password; Connect.
- The server checks the Mac first (`check#Server`: its `/server/info`) and refuses with the Mac's answer.
- A private address (a LAN IP, `.local`, `localhost`) is refused: "Ask an administrator to add a Mac on this server's
  network".
- A user has at most one iMessage bridge. Connect again replaces the address and password; an empty password keeps the
  one kept only for the same Mac (the same scheme, host and port): a new address needs the password typed again, so a
  kept password is never sent anywhere else, and it gets a new webhook secret.
- The password is write-only: kept encrypted in the bridge's `configJson`, never shown again, and sent only to the Mac
  it was given for.
- Connect needs a sign-in in the last five minutes; the page asks you to confirm who you are (`reauthRequired`).
- The section shows the bridge's status, the Mac's health line, and its last error as a code and its words
  (`passwordRefused`, `connectFailed`, `oldServer`, `noPassword`, `notHttps`, `disconnected`, `disabled`).
- **Disconnect** disables the bridge and forgets its password. Its rooms keep their history and no longer sync.
- A bridge in a build without the adapter shows "This server's build has no iMessage adapter: the bridge is kept and
  does not sync", with Disconnect only.

`chat@imessage-self-service` (`true` by default) turns this off when `false`: the section then shows only a bridge the
user already has, and Connect is refused (`selfServiceOff`). In a build without the `imessage` feature it is refused
(`notAvailable`).

**An administrator** can make an iMessage bridge in System, Chat Bridges: network iMessage, adapter `bluebubbles`, and
`configJson` with `serverUrl`, `password` and `ownerUserId`. With `lanHttp: true` the address may be http to the Mac's
private IP address written out (`http://192.168.1.20:1234`); a cloud's metadata address never; and the LAN client uses
no proxy named in the environment (`HTTP_PROXY`), which would see the password. `store#Bridge` checks
the Mac when the configuration is new or changed, makes the webhook's secret, and refuses a second bridge of one owner
(`oneBridge`) and a new owner for a bridge with rooms (`ownerFixed`).

**The webhook.** New messages come at once only when the Mac can post to this server: `channels@webhooks-enabled` true
and an https address (`channels@public-url`, or the bridge's `webhookUrl`; http only to a private address of a bridge with
`lanHttp`). Otherwise the catch-up alone brings them, every
`syncMinutes`, and the health line says "No webhook: new messages come every N minutes". On the Mac, a webhook to a
private address goes only with BlueBubbles' "Allow API webhooks to reach local network addresses" on.

## Which chats

iMessage chats on the Mac, direct and group. Texts the Mac passes on from the paired iPhone (`SMS;` and `RCS;` chats, a
person whose service is SMS) are left: they stay on the user's SMS bridge.

| Key | Default | What |
| --- | --- | --- |
| `serverUrl` | required | BlueBubbles Server's address: https, or http to a private address with `lanHttp` |
| `password` | required | Its password (kept encrypted, never returned) |
| `ownerUserId` | required | The local user whose Apple ID it is: the rooms' owner, and the only one whose messages go out |
| `webhookSecret` | made | The secret in the webhook's address (32 random bytes, base64url), made by `check#Bridge` and Connect |
| `webhookUrl` | none | The webhook's address when it is not `channels@public-url` and the bridge's path |
| `syncMinutes` | 5 | How often the catch-up and the Mac's health check run |
| `backfillDays` | 30 | How far back a new bridge's first catch-ups go |
| `maxRooms` | 200 | The most rooms the bridge makes |
| `sendsPerMinute` | 20 | The sends a node makes a minute (the bridge's own `sendsPerMinute` wins). Bridges on one account share the provider's limit |
| `maxInboundMediaBytes` | 50 MiB | The largest file fetched from the Mac (100 MB at most) |
| `readReceipts` | `false` | Mark a chat read on the Mac when the owner reads it here (Apple then sends their read receipt where their Apple ID does) |
| `lanHttp` | `false` | An administrator's: the Mac is on this server's network, over http to its private address |

## How it works

- **Rooms.** Each chat is a private room the owner owns: `dm:<address>` for a direct chat, `g:<chat identifier>` for a
  group, so a room holds across macOS 26's `any;` chat guids. The chat's full guid last seen is the mapping's
  `externalThreadId`, which a send uses; a direct room with no chat on the Mac yet sends to `iMessage;-;<address>`. A
  group's name is its own, else the others' addresses, and a new name on the Mac renames the room unless the owner
  renamed it. The owner may add others to a room: they read it, and their messages are not sent (`notBridgeOwner`).
- **People.** A person is their address (an E.164 number, or an email in lower case), named by it: BlueBubbles gives no
  contact names. A person's rooms come together with their other networks' by the number ([Comms](../tools/Comms.md#people-across-networks)).
- **New messages: the webhook.** The node that holds the bridge registers its own webhook on the Mac (new-message,
  updated-message, message-send-error, group-name-change) at `<address>?secret=<webhookSecret>`, and deletes the Mac's
  older webhooks of this bridge's path. A webhook only names a message and is answered at once: the bridge's own thread
  fetches the message by its guid on the adapter's connection, signed in with the password, and ingests what the Mac
  answers, never the webhook's body. So a forged webhook can at most make the adapter look, and the secret keeps
  strangers from that too. One event is fetched once, one message at a time for a bridge, so a slow Mac holds up only its
  owner; up to 500 of a bridge wait, and what comes past them the catch-up takes. Behind an edge node the edge
  checks only that the secret is there (`WebhookVerification::CoreQuery`) and queues the request without it (only its
  SHA-256, which the local node compares; the queue and the refused webhooks never hold the secret)
  ([Chat-Bridges](Chat-Bridges.md#the-adapter-contract)).
- **The catch-up.** BlueBubbles retries no webhook, so every `syncMinutes` the holder reads the Mac's messages from the
  bridge's mark (`syncCursor`, the Mac's message time up to which every message was taken), oldest first, in pages of
  1,000 (of 50 when a page would be over 8 MiB), at most 10 pages a round. The mark moves past a message only once it and every one before it was taken or left
  on purpose; a repeat is dropped by its ids. A message that fails in three rounds is logged as an error naming it and
  left, so the catch-up goes on past it. A new bridge's mark starts `backfillDays` ago, so its first rounds are the
  backfill. An hourly **recheck** reads the last day's messages again for the edits, unsends and receipts a lost
  webhook carried (the catch-up filters by a message's creation time).
- **One node** holds each bridge: each node runs one coordinator for all iMessage bridges, which claims the bridges'
  leases in one pass every 15 seconds (120-second leases) and runs a round for each bridge it holds when it is due. Only
  the holder registers the webhook, reads the Mac's health and catches up; every node reads `/server/info` once at start
  for the capabilities, and again in the background when its copy is over 10 minutes old.
- **Messages out.** The text (with its `tempGuid`, `mq-<delivery key>`), then each file as a message of its own. The
  text's guid, else the first file's, is the message's id; the other parts' guids are kept as its own too, so their
  echoes are known. Nothing is deduped once the Mac sent it, so a lost answer is uncertain, a 5xx tried again and a 4xx
  a failure; a failure after part of a message went is uncertain.
- **Our own messages.** The Mac's copy of a message sent from here usually comes before the send returns its guid. So a
  message of the owner's whose guid is not yet a send's is held, and the catch-up decides it once it is 3 minutes old:
  a send's guid is our echo, left; one matching a send whose answer was lost (its `tempGuid`, else its words in the same
  room within 3 minutes) is that message's echo; another was sent on the iPhone or the Mac, and is the owner's own
  message here.
- **Replies.** An inline reply on iMessage names the message it replies to. A reply from here goes inline through the
  Private API, and as a plain message without it.
- **Tapbacks.** ❤️ love, 👍 like, 👎 dislike, 😂 laugh, ‼️ emphasize, ❓ question, both ways (variation selectors and skin
  tones ignored); any other reaction is refused (`reactionNotCarried`). An iOS 18 emoji tapback comes in as its emoji.
  Each is taken once, by its own guid. A person's removal takes their latest reaction of that key. The owner's own
  tapback from their iPhone is theirs here; one the owner already has here (our send's echo) is left. Only a tapback
  sent from here is taken back from here.
- **Edits and unsend** (Private API, macOS 13 or later) both ways; iMessage refuses an unsend after 2 minutes and an
  edit after 15, and the change fails with the Mac's words (`networkRefused`). An edit or unsend the owner made on the
  iPhone or the Mac comes in as theirs, whether the message was sent there or from here; the edit or unsend sent from
  here does not come back a second time. A message unsent before it was ever brought in stays out.
- **Receipts.** Delivered and read of a message sent from here; a send the Mac could not make fails its delivery.
- **Typing** shows in the chat on the Mac through the Private API, and goes away 10 seconds after the last.
- **Files from the Mac** are fetched only from the bridge's own Mac, with the password, within `maxInboundMediaBytes`;
  BlueBubbles sends a HEIC as JPEG; a HEIC that does come as it is gets a JPEG rendition that the room shows, and the
  original downloads as it came. A link preview's payload is left.

## Status and limits

- **Connected** once the Mac answers `/server/info` with 1.9.10 or later. **Not connected** with the reason: the
  password refused, the Mac not reached (each round tries again), or an old server.
- **The health line** (System, Chat Bridges and Settings): "BlueBubbles 1.9.12 on macOS 15.5 · Private API on ·
  iMessage as jane@icloud.com · webhook on · checked 10:42", in the warning colour when the Private API is off, there is
  no webhook, or the check is three rounds old.
- **Apple's limits.** Apple may block an Apple ID that sends unusually many messages; keep `sendsPerMinute` low.
- **The Mac and this server read every message.**
- No typing comes in, and the Mac's own read state is the owner's, so neither is brought in.
- A lost update of a message older than a day (its edit, unsend or receipt) is not found again.
- BlueBubbles' socket.io API, for a server the Mac cannot reach, is not built: there the catch-up alone serves.

## Not confirmed

Read in BlueBubbles Server's source at v1.9.12 (2026-12-02). Not confirmed with a Mac:
- an emoji tapback's text ("Reacted 😀 to …", and "Removed … from" for its removal), and its numbers 2006 and 3006;
- macOS 26's `any;` chat guids;
- whether `message/query`'s `after` takes a message at that time exactly (the adapter works either way);
- the error an unsend or edit past iMessage's window answers;
- that a Private API refusal names the Private API in its message (the adapter marks the API off on one that does).

## Tests

`crates/moqui-channels/src/bluebubbles/tests.rs` (`cargo test -p moqui-channels --features imessage bluebubbles`),
against a fake BlueBubbles on loopback, with the rounds driven one at a time:
- the capabilities with the Private API off and on macOS 12, a tapback refused before the change, the health, an old
  server;
- a text and a photo each way, the photo fetched with the password and the Mac's copies left;
- a reply each way, inline and plain;
- a tapback each way and its removal, in a group by another person and by the owner on the iPhone, an emoji tapback in,
  each once;
- an edit twice and an unsend each once, the owner's edit and unsend out, and one refused past the window;
- a delivery then a read, and a send that failed on the Mac;
- our send's echo left when the webhook comes before the send returns, and the owner's own message from the iPhone;
- a webhook with a wrong secret refused, one naming a guid the Mac does not know, an SMS chat left, the event ids;
- no webhook without webhooks on and an address, the old one deleted, a new secret;
- the webhook registered only by the lease holder, and another node taking over;
- the catch-up's paging, a lost webhook, a failed page holding the mark, the 24-hour recheck;
- the address guard with and without `lanHttp`, and `check#Server`;
- the password never in an error or the settings' `Debug`;
- a user's own Mac (refused when private or plain http, the self-service switch, a recent sign-in, the kept password
  never sent to a changed address, never showing the password, disconnect) and an administrator's on the network;
- a message that keeps failing left after three rounds, the echo of an uncertain send not a second message, a proxy in
  the way of a LAN Mac, and `react#Message`'s `ownerEcho` ignored with authorization on;
- typing, read receipts and a group's new name.

`basic-comms/test/BasicCommsBridges.spec.js`: the seed row and the room's labels, `store#Bridge` refusing plain http to a
public host, `connect#MyIMessage` refusing a private address (`notAvailable` without the adapter), and the owner's
tapbacks through `receive#Tapback`.
