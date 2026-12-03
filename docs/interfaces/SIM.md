# SIM texts

**Not yet tested with a phone.** The server side is built and checked with specs; the phone side (the phone APK's
`sim-sms` plugin) is checked statically only. Have it tested on a phone before you rely on it
([Testing-Needed](../../plans/Testing-Needed.md#comms-on-a-phone)).

The phone APK (the Android app built with `sim-sms`) can be Android's default texting app for the phone's own SIM. Its
texts stay on the phone. A user may also sync them to the server, with "Texts on the server" on the phone:
- each SIM thread, a person or a group, is a room, which shows on the desktop and the web;
- texts and pictures (SMS and MMS) go both ways: a text written on the desktop is sent by the phone, on its SIM;
- a text written on the phone in a synced thread goes out on the SIM at once and reaches the server as the user's own.

The carrier reads every text. The room's label says the network has no end-to-end encryption.

The server keeps nothing of the phone's texts while the sync is off. With it on, the switch tells the user that their
texts and pictures will be stored on the server.

The design is [plans/Comms-Messaging2.md](../../plans/Comms-Messaging2.md) §2.

- **Rust:** `crates/moqui-channels/src/sim.rs` (adapter `sim`, in every build with `channels`): sends wait for the
  phone, which is pushed to take them; the phone's files are read from the server's own store.
- **Entities** (`ChatEntities.xml`):
  - the bridge type `CbtSim` (SIM texts, label SIM);
  - `ChatBridge.deviceInstallId` (the phone install, unique with `ownerUserId`) and `ChatBridge.deviceLoginKey` (the
    stored hash of the device key that last posted from the phone);
  - `ChatRoomBridge.metadataJson`: a group's keys and the SIM the thread last used.
- **Services:** `org.moqui.chat.SimServices` (`Sim.js`): `store#SimBridge`, `receive#SimItems`, `get#SimOutbox`,
  `get#SimFile` and `finish#SimSend` are the phone's own (`/qapps`); `ensure#Room` and `check#SimPhone` are internal.
- **Push:** `send#WebPush` kind `simSend` (`fcm.rs`, `web_push.rs`); `chat_push.rs` leaves the phone out of its own
  rooms' message pushes and sends it their clears.
- **Settings:** `chat@sim-sync` (`true`) and `chat@sim-send-wait-hours` (`72`) ([Run-Deploy](../Run-Deploy.md)).

## Connect

There is no setting on the server. The phone's "Texts on the server" row, in an account the user picks when several are
signed in, turns the sync on:
- it says "Your texts and pictures on this phone's SIM will be stored on the server, so they show on your other
  devices";
- the phone posts `simBridge` with its install id, its name and its SIM lines, and starts the import;
- the phone posts `simBridge` again at each start, as a check-in.

One bridge is one phone install of one user, found by its install id: a random 128-bit id the phone makes once and keeps
across sign-outs and key renewals. An uninstall or cleared data makes a new one, and so a new bridge.

Every post sets the bridge's `deviceLoginKey` to the device key it came with. A renewed key, or a sign-out and sign-in,
needs nothing more: the next post keeps the new key, and the bridge and its rooms stay.

Turning it off disables the bridge. The user chooses whether to keep the synced rooms or delete them. Deleted rooms are
left by their owner, archived, unmapped, and their texts removed by retention within a day.

`chat@sim-sync` false refuses the check-in and every post (`syncOff`), and the client config's `features.simSync` is
false, so the phone offers nothing.

## Which threads

Every thread of the phone's SIMs, once the sync is on: the import posts them all, a thread whole before the next, and
then each new text as it comes. A room is made by a thread's first text.

A room is a `CrtExternal` room the user owns, so the apps name it from the phone's contacts, as an SMS pair room is. Its
`externalRoomId` is:
- the other number, in E.164, for a thread of one (`+18015550142`);
- `x:` and the sender's own text, in lower case, for a sender that is no number (a short code `x:72345`, a named sender
  `x:amazon`); a named sender takes no reply (`noReply`);
- `g:` and the first 32 hex digits of the SHA-256 of the other members' keys, sorted and joined by `,`, for a group. The
  group's first text names its members (`members`); they are kept in the mapping (`metadataJson`, `externalRoomName`).

A bridge has at most 2000 rooms.

## How it works

All the phone's calls are `POST`s to `/qapps`, signed in by the phone's device key (`login_key`), each with `installId`.
Anything else is refused:
- 401 without a user;
- 403 for a request not signed in by a device key (`deviceKeyRequired`), or another user's or another install's
  (`notThisPhone`);
- 200 with `reasonCode` `syncOff` or `bridgeDisabled`, which the phone reads;
- 400 with `reasonCode` for a post that is not the phone's shape; 404 for a delivery or file not the bridge's.

Each answer is JSON; a refusal is `{reasonCode, reason}`.

| Call | Parameters | Answer |
|---|---|---|
| `simBridge` | `installId`, `phoneName`, `lines` (JSON `[{subId, number, carrier, countryIso}]`, at most 4), `importDone`; `sync` false and `deleteRooms` to turn it off | `{chatBridgeId, created, importDone}` |
| `simIn` | multipart: `installId`, `items` (JSON array, at most 50), `importDone`, the files `file0` to `file19`; or a JSON body with no files | `{chatBridgeId, outcomeList: [{externalEventId, outcome, reasonCode}]}` |
| `simOutbox` | `installId` | `{chatBridgeId, deliveryList: [{chatBridgeDeliveryId, externalRoomId, numbers, subId, text, files: [{index, contentType, size}]}]}` |
| `simFile` | `installId`, `chatBridgeDeliveryId`, `index` | the file's bytes |
| `simSent` | `installId`, `chatBridgeDeliveryId`, `status` (`sent`, `failed`, `uncertain`, `delivered`), `externalEventId`, `errorCode` | `{outcome}` |

### In

An item of `simIn` has these fields and no others; any other field refuses the whole post (`unknownField`):

| Field | |
|---|---|
| `type` | `message` |
| `externalRoomId` | The room's key (above) |
| `externalEventId` | `s:<_id>:<date>` for an SMS, `m:<_id>:<date>` for an MMS, of the provider's row (an id the provider reuses after a delete is another text); `m:<_id>:<date>:2` for the rest of an MMS of more than 10 files |
| `externalUserId` | The sender's key; in a thread of one, the room's. Empty for `ownerEcho` |
| `text` | The text |
| `originDate` | When it was sent or received, epoch milliseconds |
| `subId` | The SIM |
| `ownerEcho` | `true`: the user sent it on the phone |
| `files` | Its files, as indexes of the post's files, at most 10 |
| `members` | A group's keys, needed by its first text |

- A file is kept by the server, and the item's file is `sim:upload/<id>`, which the adapter reads once from the server's
  store. A file address from the phone is never taken (`media` is no item field).
- An item seen before is a `duplicate`; the provider row of a text the phone sent for the server is an `echo`.
- The rooms are made, then the items go to `ingest#Event` under the bridge's own mark (`transportVerified`), so
  `ownerEcho` is stored as the user's own.
- A text older than 10 minutes when it comes (the import's, or one the phone held while offline) is `backfill`: kept at
  its `originDate` as the message's `sentDate`, and it notifies nobody. A newer one is kept at the time it came.
- Every post sets the bridge connected, last seen now (`lastStatusDate`).

### Out

A text written on the desktop or the web in a synced room is a delivery to the bridge. The adapter has no network:
- each try answers "Waiting for your phone", again in 10 minutes, and counts no attempt;
- it pushes the phone a `simSend`, at most once a bridge in 5 minutes on a node, and only to a live `deviceLoginKey`;
- the phone takes `simOutbox` (and each file by `simFile`), sends on its SIM, and answers `simSent`.

The push is `send#WebPush` with `kind` `simSend` and the bridge's device key in `loginKeyList`. By FCM it is a data
message `{kind: simSend, pushId, chatBridgeId}`, sealed to the device's keys as a notification is, high priority, 10
minutes to live, one collapse key a bridge (`simSend:<chatBridgeId>`); by UnifiedPush the same, encrypted. No browser
gets it. Without a push service the phone takes at its start, when it comes to the front, and every 15 minutes.

`simSent`:
- `sent` (with `externalEventId`): the delivery is accepted with that id, and its text is kept as outbound, so the
  provider row never comes back as the phone's;
- `failed` (with `errorCode`, Android's result): failed `simFailed`, which the user may send again;
- `uncertain`: the phone cannot tell whether it went (after a restart); never sent again by itself;
- `delivered`: the delivery's receipt.

A delivery older than `chat@sim-send-wait-hours` (72) fails `phoneUnreachable` ("Your phone did not send it"); the user
may send it again. A late `sent` from the phone still accepts it.

### The phone's notifications

The phone notifies of its own texts. So the push worker leaves the bridge's phone (its `deviceLoginKey`) out of the
message pushes of its own SIM rooms, and sends it the room's clear when its user reads the room elsewhere. The phone's
SIM texts do not take that clear yet: it is an ordinary chat clear (`kind` clear, the server's room id), which the app
reads and the SIM texts never see, so the thread's notification stays until the thread is read on the phone.

### On the phone

The phone APK's `sim-sms` plugin (`crates/tauri-plugin-sim-sms`) is the default SMS app's side:
- the role: the app's warning that RCS chats on this SIM fall back to SMS and MMS, then Android's role dialog;
- the store is Android's Telephony provider: each text received or sent is written there, and the phone's pages read
  it (`sim_threads`, `sim_thread`); a received text is notified (not one from a number on a Blocked list), with Reply
  and Mark read;
- SMS through the SIM's `SmsManager`, MMS through `sendMultimediaMessage` and `downloadMultimediaMessage`, with the
  PDUs made and read in the plugin's Rust;
- with the sync on: the check-in (`simBridge`) at each start; each text, live or imported, queued for the server, at
  most 5 `sim-in` operations waiting in the outbox at a time; the take of `simOutbox` (a `simSend` push, the start,
  the front, every 15 minutes) with each delivery written as sending before it is sent, and answered by `sim-sent`.

The room keys are made on the phone as the server checks them: Android's E.164 of a number with the SIM's country,
`x:` and the sender's text kept to `[a-z0-9 ._&'+-]` (at most 50), and a group's `g:` key of its other members, the
SIM's own numbers left out. A group's first item in each `sim-in` names its `members`. The user's own text names the
SIM's number as its sender, or a key of the room's when the SIM reports none.

## Status and limits

- The bridge is connected after each post from the phone. A text waiting more than 2 minutes marks it not connected,
  "Waiting for your phone", and the room's line reads "Waiting for your phone · last seen 10:42" (`lastStatusDate`).
- A phone whose device key is gone or past its time is pushed nothing: the bridge and each waiting text say "Your phone
  is signed out of this account".
- No edits, deletes or reactions. A group text has at most 20 others (the phone checks its carrier's own limit).
- A post: at most 50 items and 20 files, each file at most 25 MB, 10 files a text.

## Not confirmed

The phone side, its pushes and its sends are checked only statically and with host tests. Testing-Needed lists the
checks on a phone: the role, a text and an MMS each way, a group MMS, the sync's rooms on the desktop, a text sent from
the desktop through the phone, and the notifications.

## Tests

`cargo test -p moqui-channels sim`: a send waits and pushes once a bridge in 5 minutes; none to a signed-out phone; not
connected after 2 minutes, once; `phoneUnreachable` past the wait; a posted file read once and no address fetched.

`cargo test -p moqui-core --lib chat_push`: the phone left out of its room's message pushes and sent the clear; the
`simSend` push's fields, priority, time to live and collapse key.

`basic-comms/test/BasicCommsSim.spec.js`: `simBridge` (a device key's alone, the same bridge after a new key,
`chat@sim-sync` false, off); `simIn` (another install and a password session refused, an unknown field and a file
address refused, a pair, sender and group room, an old text at its own time, the owner's echo, no repeat, a picture
kept by the server); a desktop text waiting, in the outbox with its file, then accepted, its echo, delivered, failed and
uncertain; `phoneUnreachable` and its late correction; a signed-out key refused.

`cargo test -p tauri-plugin-sim-sms` (in `crates/moqui-mobile`): the MMS PDUs from fixed bytes and read back (an
m-send-req of a text, a picture and a group with its SMIL; m-notification-ind, m-retrieve-conf related and mixed, a
Retrieve-Status not OK, text-form part headers and Content-Disposition, UTF-8 and UTF-16, m-send-conf, m-delivery-ind,
m-read-orig-ind, m-notifyresp-ind, m-acknowledge-ind; every truncation, a bad uintvar, too large, too deep); the room
keys; a provider row to items, an MMS of 15 files as two; the queue's feed of at most 5 and its order and limits; the
import's cursor across a restart and its `importDone`; a delivery sent once, `uncertain` after a restart, its row never
posted back; the page's answers.

`cargo test -p moqui-client --test android_settings`: the plugin's role components and their system permissions, the
role asked only after the RCS warning, and the classes its Rust names kept.
