# SIM texts

**Not yet tested with a phone.** The server side is built and checked with specs; the phone side (the phone APK's
`sim-sms` plugin) is checked on the emulator's own network for SMS and the sync (`scripts/android-phone.sh`), not with a
carrier, MMS or two SIMs. Have it tested on a phone before you rely on it
([Testing-Needed](../../plans/Testing-Needed.md#comms-on-a-phone)).

The phone APK (the Android app built with `sim-sms`) can be Android's default texting app for the phone's own SIM. Its
texts stay on the phone. A user may also sync them to the server, with "Texts on the server" on the phone:
- each SIM thread, a person or a group, is a room, which shows on the desktop and the web;
- texts and pictures (SMS and MMS) go both ways: a text written on the desktop is sent by the phone, on its SIM;
- a text written on the phone in a synced thread goes out on the SIM at once and reaches the server as the user's own.

The carrier reads every text. The room's label says the network has no end-to-end encryption.

The server keeps nothing of the phone's texts while the sync is off. With it on, the switch tells the user that their
texts and pictures will be stored on the server.

The design is [plans/archive/Comms-Messaging2.md](../../plans/archive/Comms-Messaging2.md) §2.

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
  rooms' message pushes and sends it their clears, each naming the room's key (`simRoom`) and the newest SIM text read
  (`simReadDate`).
- **Settings:** `chat@sim-sync` (`true`) and `chat@sim-send-wait-hours` (`72`) ([Run-Deploy](../Run-Deploy.md)).

## Connect

There is no setting on the server. The phone's "Texts on the server" row, in an account the user picks when several are
signed in, turns the sync on:
- it says "Your texts and pictures on this phone's SIM will be stored on the server, so they show on your other
  devices";
- a SIM that does not say its own number is asked for it once; the phone keeps the number with that SIM, names it as
  the SIM's in the check-in, and leaves it out of a group's key;
- the phone posts `simBridge` with its install id, its name, its SIM lines and whether it has a push service, and
  starts the import;
- the phone posts `simBridge` again at each start, as a check-in, and when its push registration with that server comes
  or goes (so `pushService` follows).

The row's Import again posts every thread again from the start: what the server has already is a duplicate it drops.

One bridge is one phone install of one user, found by its install id: a random 128-bit id the phone makes once and keeps
across sign-outs and key renewals. An uninstall or cleared data makes a new one, and so a new bridge.

Every post sets the bridge's `deviceLoginKey` to the device key it came with. A renewed key, or a sign-out and sign-in,
needs nothing more: the next post keeps the new key, and the bridge and its rooms stay.

Turning it off disables the bridge. The user chooses whether to keep the synced rooms or delete them. Deleted rooms are
left by their owner, archived, unmapped, and their texts removed by retention within a day.

`chat@sim-sync` false refuses the check-in and every post (`syncOff`), and the client config's `features.simSync` is
false, so the phone offers nothing.

While an administrator keeps a user's SIM bridge disabled (System, Chat Bridges), its phone's check-in and that of a new
install of the user's answer `syncOff`, and the phone's posts `bridgeDisabled`.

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

A bridge has at most 2000 rooms. Only the bridge's own services make them: `store#RoomBridge` refuses to map a room to
a bridge that is one person's own (`personalBridge`: a SIM, iMessage, GroupMe or JMP bridge), and the outbox hands the
phone only a mapping whose key is one of the forms above.

A room made by an old text (the import's) is dated by it, and each old text dates its room only up to itself, so an
import's rooms keep their own order below the newer rooms; an old text is read for the user who had read every text
before it, so an import adds nothing unread.

## How it works

All the phone's calls are `POST`s to `/qapps`, signed in by the phone's device key (`login_key`), each with `installId`.
Anything else is refused:
- 401 without a user;
- 403 for a request not signed in by a device key (`deviceKeyRequired`), or another user's or another install's
  (`notThisPhone`);
- 200 with `reasonCode` `syncOff` (also for a phone whose bridge an administrator disabled) or `bridgeDisabled`, which the
  phone reads;
- 400 with `reasonCode` for a post malformed as a whole (`simIn`: `items` not a list, `tooMany`); 404 for a delivery
  or file not the bridge's, or no longer pending.

Each answer is JSON; a refusal is `{reasonCode, reason}`.

| Call | Parameters | Answer |
|---|---|---|
| `simBridge` | `installId`, `phoneName`, `lines` (JSON `[{subId, number, carrier, countryIso}]`, at most 4), `pushService` (false: the phone has no push service), `importDone`; `sync` false and `deleteRooms` to turn it off | `{chatBridgeId, created, importDone}` |
| `simIn` | multipart: `installId`, `items` (JSON array, at most 50), `importDone`, the files `file0` to `file19`; or a JSON body with no files | `{chatBridgeId, outcomeList: [{externalEventId, outcome, reasonCode}]}` |
| `simOutbox` | `installId` | `{chatBridgeId, deliveryList: [{chatBridgeDeliveryId, externalRoomId, numbers, subId, text, files: [{index, contentType, size}]}]}` |
| `simFile` | `installId`, `chatBridgeDeliveryId`, `index` | the file's bytes |
| `simSent` | `installId`, `chatBridgeDeliveryId`, `status` (`sent`, `failed`, `uncertain`, `delivered`), `externalEventId`, `errorCode` | `{outcome}` |

### In

An item of `simIn` has these fields and no others. Each item is checked on its own: one that breaks a rule is
`rejected` in `outcomeList` with its `reasonCode`, and the others are taken (the phone keeps the post as done and logs the
rejected ones; its outbox checks the same rules when it queues them, `moqui-client` `outbox.rs`):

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

The rules, the same in `Sim.js` and the phone's outbox:

| Rule | `reasonCode` |
|---|---|
| no field but those above | `unknownField` |
| `type` is `message` | `malformed` |
| a room key: `+` and 5 to 15 digits, the first not 0; `x:` and 1 to 50 of `a-z 0-9` space `. _ & ' + -`, starting with a letter or digit; `g:` and 32 lower-case hex digits | `badRoom` |
| `externalEventId`: `s:` or `m:`, 1 to 19 digits, `:`, 1 to 15 digits, and optionally `:` and 1 or 2 digits | `badEvent` |
| `externalUserId`: a person's key (a number or `x:`); in a thread of one, the room's; empty only with `ownerEcho` | `badSender` |
| `text` at most 65536 characters; `subId` an integer; `ownerEcho` a boolean | `malformed` |
| `originDate` a number above 0 (one ahead of the server's clock is taken as now) | `badDate` |
| `members` only on a `g:` room, 2 to 20 person keys; on a group's first text their key must be the room's | `badMembers`, `noMembers`, `badRoom` |
| `files` at most 10 indexes of the post's files | `badFiles` |
| a file is one item's (no index twice, nor one an earlier item took) | `fileReused` |
| a file at most `chat@attachment-max-bytes` (25 MB) | `fileTooLarge` |
| a text or a file | `empty` |

- A file is kept by the server, and the item's file is `sim:upload/<id>`, which the adapter reads once from the server's
  store. A file address from the phone is never taken (`media` is no item field). A stored file no message took is
  removed, however the post ends.
- An item seen before is a `duplicate`; the provider row of a text the phone sent for the server is an `echo`.
- The rooms are made, then the items go to `ingest#Event` under the bridge's own mark (`transportVerified`), so
  `ownerEcho` is stored as the user's own.
- A text older than 10 minutes when it comes (the import's, or one the phone held while offline) is `backfill`: kept at
  its `originDate` as the message's `sentDate`, and it notifies nobody. A newer one is kept at the time it came.
- Every post sets the bridge connected, last seen now (`lastStatusDate`).

### Out

A text written on the desktop or the web in a synced room is a delivery to the bridge. The adapter has no network:
- each try answers "Waiting for your phone" and counts no attempt; it is tried again when the delivery is 2 minutes
  old (when the bridge says not connected), then every 10 minutes;
- it pushes the phone a `simSend`, at most once a bridge in 5 minutes on a node, and only to a live `deviceLoginKey`;
- the phone takes `simOutbox` (and each file by `simFile`), sends on its SIM, and answers `simSent`.

The push is `send#WebPush` with `kind` `simSend` and the bridge's device key in `loginKeyList`. By FCM it is a data
message `{kind: simSend, pushId, chatBridgeId}`, sealed to the device's keys as a notification is, high priority, 10
minutes to live, one collapse key a bridge (a digest, made for the device); by UnifiedPush the same, encrypted. No browser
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
message pushes of its own SIM rooms, and sends it the room's clear when its user reads the room elsewhere. That clear
(`kind` clear, the server's room id) also names, in its sealed part, the room's key on the phone's bridge (`simRoom`)
and the origin date of the newest SIM text read (`simReadDate`, epoch ms, the date of its `s:`/`m:<_id>:<date>` id).
The app hands it to its SIM texts (`moqui-mobile` `push.rs`, a `simClear`), which mark the phone's thread of that key
read up to that date, and cancel its notification only when nothing newer is unread: a clear comes at normal priority,
maybe minutes late, and a text that came meanwhile (a code) stays unread and notified. A fetched MMS is dated by when
it came to the phone (its PDU's Date is its `date_sent`), so one sent before the read but fetched after it stays
unread. A room with no SIM text read gets no such clear. The cutoff is a date, so a text the phone posted late (held
while offline, or by the import) that is older than one already read is marked read with it.

A text with a one-time code (a word of one and 4 to 8 digits) is hidden on a secure lock screen, and its notification
has Copy code, which puts the code on the clipboard marked sensitive.

### On the phone

The phone APK's `sim-sms` plugin (`crates/tauri-plugin-sim-sms`) is the default SMS app's side:
- the role: the app's warning that RCS chats on this SIM fall back to SMS and MMS, then Android's role dialog;
- the store is Android's Telephony provider: each text received or sent is written there, and the phone's pages read
  it (`sim_threads`, `sim_thread`); a received text is notified (not one from a number on a Blocked list), with Reply
  and Mark read;
- SMS through the SIM's `SmsManager`, MMS through `sendMultimediaMessage` and `downloadMultimediaMessage`, with the
  PDUs made and read in the plugin's Rust;
- a received MMS downloads by itself; on mobile data it waits for Download when the phone check's "Picture messages on
  mobile data" is off (on by default, kept in the plugin's state; the MMSC is told it is deferred). One that does not
  download stays as failed, with Retry, and the MMSC is told it is deferred. A Download or Retry fetches it again and
  answers with an m-acknowledge-ind of the fetched message's own Transaction-ID (none when it has none);
- the phone APK's first start beside the default APK says to remove that one, so notifications do not come twice; the
  phone check says so until it has gone. The last sign-out while MR Moqui is still the texting app (or the phone app)
  says so, with Change, which opens Android's default apps settings: no app can give a role back by itself;
- with the sync on: the check-in (`simBridge`) at each start; each text, live or imported, queued for the server, at
  most 5 `sim-in` operations waiting in the outbox at a time; the take of `simOutbox` (a `simSend` push, the start,
  the front, every 15 minutes) with each delivery written as sending before it is sent, and answered by `sim-sent`.

The room keys are made on the phone as the server checks them: Android's E.164 of a number with the SIM's country,
`x:` and the sender's text kept to `[a-z0-9 ._&'+-]` (at most 50), and a group's `g:` key of its other members, the
SIM's own numbers left out. Each group item names its `members`. The user's own text names the SIM's number as its
sender, or none when the SIM reports none.

## Status and limits

- The bridge is connected after each post from the phone. A text waiting more than 2 minutes marks it not connected,
  "Waiting for your phone", and the room's line reads "Waiting for your phone · last seen 10:42" (`lastStatusDate`).
  A phone with no push service (its check-in's `pushService` false) takes only at its start, at the front and every
  15 minutes, and the room's line says "Your phone checks every 15 minutes".
- A phone whose device key is gone or past its time is pushed nothing: the bridge and each waiting text say "Your phone
  is signed out of this account".
- No edits, deletes or reactions. A group text has at most 20 others (the phone checks its carrier's own limit).
- A post: at most 50 items and 20 files, each file at most `chat@attachment-max-bytes` (25 MB), 10 files a text, each
  file one text's.

## In Chat

`get#RoomBridges` gives a SIM bridge's entry `phone: {lastSeenDate, signedOut, pushService}`, never its error text. In Chat
(`Chat.qvue`, `WebrootChat.js` `moqui.chat.sim`):
- a synced room has the SIM's icon and label ("Not end-to-end encrypted. Texts (SMS and MMS) go through your phone's SIM
  and the carrier, and this server keeps a copy"). While its phone waits, its line reads "Waiting for your phone · last
  seen 10:42", or "Your phone is signed out of this account"; a phone with no push service, "Your phone checks every 15
  minutes";
- a waiting text says "Waiting for your phone" (or that the phone is signed out), and a failed one "Your phone did not
  send it" (`phoneUnreachable`) or "Your phone could not send it";
- a person's synced SIM thread of one number is their `tel:` address, a way of its own beside an SMS room of the same
  number (`ChatPeople.js`); a sender's (`x:`) and a group's (`g:`) are no person.

On the phone APK, with the app the default texting app, Chat lists the SIM's threads among the rooms, by their last
message, as rooms `sim:<threadId>`. They are read from the phone and never sent to the server. A thread is left out when
a synced room of its key is in the list, so with the sync on the server's rooms replace the threads the import has
reached. A thread of a number on a Blocked list is under Spam and blocked. A phone room of one number shows its
contact's photo from the phone (`contactPhotos`). A person's card on the phone offers "Text from this phone's SIM" for a
number with no synced SIM room: their thread, or a new one. The page calls the app's `window.moquiDesktop.sim`
(`bridge.js`, the `sim_*` commands); each answers `{unavailable: true}` in a build without SIM texts, and the page then
shows none:

| Call | Argument | Answer |
|---|---|---|
| `state({refreshScreening})` | `refreshScreening` true right after a block or unblock made on the phone: the Blocked list's copy fetched again first | `{sms: {built, held, syncAccount, lost, otherAppInstalled, mmsMobileData, noNumber}, dialer: {built, held}}`; threads show only with `sms.built` and `sms.held`; `noNumber` the SIMs (`subId`) whose number the sync asks for |
| `roleRequest(role, {settings})` | `role` sms or dialer; `settings` true opens Android's default apps settings | `{state}`: held, refused, cancelled or settings |
| `syncSet({on, account, numbers, deleteRooms})` | `account` the one picked; `numbers` `{subId: number}` typed for SIMs that say none | `{state: on \| off \| unavailable \| refused, reason}` |
| `importAgain()` | | `{state: started, threads}` or `{state: off}` |
| `lines()` | | `{simList: [{subId, slot, carrier, number, countryIso}]}`, `number` empty for a SIM that says none and was given none |
| `threads({limit})` | `limit` 200 | `{threads: [{threadId, key, numbers, snippet, date, unreadCount, subId, outgoing, blocked}]}`: `key` the room key above, `numbers` the other members' keys, `date` epoch ms, `outgoing` the last message is the user's, `blocked` a number on a Blocked list |
| `thread({threadId, before, limit})`, or `thread({shared})` | `before` epoch ms or null, `limit` 50; `shared` the ids of files shared into a compose | `{shared: [{id, name, contentType, thumb}]}` for `shared`, else `{messages: [{id, date, text, outgoing, status, sender, subId, files: [{contentType, name, dataUrl}]}], more}`: `status` received, sending, sent, delivered or failed, or for an MMS not fetched downloading, notDownloaded (Download) or downloadFailed (Retry); `sender` a group member's key; `subId` its SIM, which a dual-SIM phone shows; a picture only as a `data:image/...;base64,` URL |
| `send({threadId, numbers, text, subId, files})` | `threadId` null for a new thread; `subId` the composer's pick on a dual-SIM phone; `files` at most 10, `[{file, name, contentType}]` kept first in the app's store (`drafts.saveFile`) or `[{shared}]` shared from Android, sent as an MMS, and removed only once the send is taken (a refusal leaves them) | `{id, threadId}`, or `{reasonCode}` (`mediaTooLarge`, `noFile`, ...) |
| `read({threadId})` | also `{threadId, download: "m:<id>"}` (Download, Retry) and `{mmsMobileData}` | anything |
| `remove({threadId})` | | `{deleted: true}` |

The app tells the page `moqui.sim.told(what, json)`: `threads`, `thread` or `simChanged` reads the threads again (a
word it does not know goes only to `moqui.sim.on(what, fn)` listeners). The page also reads them when it comes to the
front.

A compose from Android (an `sms:` link, Share) opens `<root>/Chat?simTo=<numbers, by commas>&simText=<text>`: the SIM
thread of those numbers with the text in its composer; a synced room of them with the text as its draft (never sent by
itself); else a new thread, `sim:new`, which its first send makes on the phone. Pictures and videos shared into it
(`SEND` with `EXTRA_STREAM`) are copied by the plugin on a thread of its own, under a small "Getting what you shared"
card with Cancel, given up after 60 seconds (said plainly; at most 5, 10 MB in all; only another app's `content:`
address, never one the app reads by its own rights: an authority with a user id, the app's own providers, a provider
whose read permission the app holds, or the SMS, MMS, contacts and call log providers) and named by `simFiles` (its
ids), in the composer of that
thread, each picture by its thumbnail (`thread({shared})`), or, shared with no number, of the SIM thread the user opens
next. A conversation kept on the server (the sync on) does not take them: the page says the picture was not attached.
The plugin keeps them a day at most, 30 MB in all (a new share removes the oldest to make room, even one still in a
composer's draft, which then cannot be sent and says so), removes one once its
send is taken, and refuses a second send of one while the first goes (`sending`). A file the page kept in the app's
store for a send goes after the send, taken or refused (the page saves it again for another try).

## Not confirmed

The phone side, its pushes and its sends are checked only statically and with host tests. Testing-Needed lists the
checks on a phone: the role, a text and an MMS each way, a group MMS, the sync's rooms on the desktop, a text sent from
the desktop through the phone, and the notifications.

## Tests

`cargo test -p moqui-channels sim`: a send waits and pushes once a bridge in 5 minutes; none to a signed-out phone; the
first wait ends past 2 minutes; not connected after 2 minutes, once; `phoneUnreachable` past the wait; a posted file read
once and no address fetched.

`cargo test -p moqui-client outbox sim`: the outbox's `sim-in` rules (the server's: keys, ids, senders, `members`, a file
one item's, a text or a file), and a post whose items were partly rejected kept as done.

`cargo test -p moqui-core --lib chat_push`: the phone left out of its room's message pushes and sent the clear, which
names the room's key and the newest SIM text read (not one past the read); the
`simSend` push's fields, priority, time to live and collapse key.

`basic-comms/test/BasicCommsSim.spec.js`: `simBridge` (a device key's alone, the same bridge after a new key,
`chat@sim-sync` false, off); `simIn` (another install, another user's key and a password session refused, a post over
its limits refused whole, an item with another field or a file address rejected alone and the rest taken, a date ahead
taken as now, a pair, sender and group room, an import's room dated by its texts, below a newer room and with nothing
unread, the owner's echo, no repeat, a picture kept by the server, a file shared by two items, over 10 files or over
the size rejected alone); `simFile` of another bridge's or a delivery no longer pending refused; `store#RoomBridge` to
the SIM bridge refused; a desktop text waiting, in the outbox with its file, then accepted, its echo, delivered, failed and
uncertain; `phoneUnreachable` and its late correction; a signed-out key refused; the room's bridge with its phone's last
seen, signed out and push service.

`basic-comms/test/BasicCommsPeople.spec.js`: a SIM thread of one number is that number's person beside its SMS room, a
sender's none.

`webroot/test/client/pages/WebrootChat.page.js` (`moqui test-client webroot --spec WebrootChat`): the label, network and
icon; the room's line and its waiting texts; the phone's threads listed only from a build and a default texting app that
has them, by their last message, but for those a synced room shows; a send to the thread's numbers on its SIM; a picture
only as data.

`cargo test -p tauri-plugin-sim-sms` (in `crates/moqui-mobile`): the MMS PDUs from fixed bytes and read back (an
m-send-req of a text, a picture and a group with its SMIL; m-notification-ind, m-retrieve-conf related and mixed, a
Retrieve-Status not OK, text-form part headers and Content-Disposition, UTF-8 and UTF-16, m-send-conf, m-delivery-ind,
m-read-orig-ind, m-notifyresp-ind, m-acknowledge-ind; every truncation, a bad uintvar, too large, too deep); the room
keys; a provider row to items, an MMS of 15 files as two; the queue's feed of at most 5 and its order and limits; the
import's cursor across a restart and its `importDone`; a delivery sent once, `uncertain` after a restart, its row never
posted back; the page's answers (a blocked number's thread, each message's SIM); a number typed for a SIM that says
none, in the check-in and left out of a group; a send with files from the store or shared from Android, as an MMS;
the MMS on mobile data setting, Download and Retry, and an MMS not fetched kept from the server; a clear naming its
room's key; the role's settings.

`cargo test -p moqui-mobile --features phone` (in `crates/moqui-mobile`): a SIM room's clear handed on only with its
key; a compose with shared files and no number.

`cargo test -p moqui-client --test android_settings`: the plugin's role components and their system permissions, the
role asked only after the RCS warning, and the classes its Rust names kept.
