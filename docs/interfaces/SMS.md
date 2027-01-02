# SMS and MMS

Texts to and from outside numbers, through the provider's messaging API and webhooks, on the chat bridge layer
([Chat bridges](Chat-Bridges.md)). Business RCS goes through the same core and providers ([RCS](RCS.md)). Telnyx is the first provider (D-V4). A number's texts, calls and voicemail land in one
room per outside number. The design is [plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md) §5.6, §5.4 ("One
conversation per outside number"), §4.3 ("Business channels"), milestone C4-SMS. Texting needs no SIP engine: a number
with a messaging bridge and no trunk texts.

- **Rust:** `crates/moqui-channels` (the `channels` feature of the host, in Maximal and Enterprise): the
  provider-neutral adapter and its webhook (`sms.rs`), and each provider's module (`providers/`: Telnyx's `telnyx.rs` is
  the `sms` adapter). `crates/moqui-core/src/service/chat_bridge_web.rs`: the webhook and media
  routes' core (`chat_bridge::webhook`, `media`, `media_url`), `store#BridgeMedia` and `send#BridgeDirect`. The host's
  routes are `crates/moqui-host/src/channels.rs`.
- **Services:** `org.moqui.call.SmsServices` and `Sms.js` (the pair room, the checks before a send, texts that come in),
  `org.moqui.SmsServices.send#SmsMessage` (the system's sender), `ChatBridgeServices` (`ingest#Event` with media,
  `note#DeliveryReceipt`), the SMS parts of `VoiceServices`/`Voice.js` (a number's `messagingBridgeId`, the SMS limits).
- **Entities:** the C4-SMS block of `framework/entity/VoiceEntities.xml`: `SmsOptOut`, the SMS fields of
  `VoicePolicy`, a delivery's receipt on `ChatBridgeDelivery`; `ChatRoom` type `CrtExternal`. The daily counts use
  `moqui.server.BucketCounter` in `ServerEntities.xml` under the `SmsSend` scope.
- **Screens:** System, Chat Bridges (the bridge), System, Voice: Numbers (Texts through) and Fraud (the SMS limits, the
  system's number); Calls History's Text a number, and a number typed in Chat's new-chat pickers; the pair's room in
  Chat (its SMS icon and bridge chip).

## Setup

1. **The provider.** In the Telnyx portal: a messaging profile with the numbers on it, an API key, and the account's
   public key for webhooks. Set the profile's inbound webhook URL to `https://<server>/channels/<chatBridgeId>/webhook`.
2. **10DLC (United States).** Texts from a local US number to US phones need the brand and campaign registered with The
   Campaign Registry through Telnyx (an operator's step in the portal, which takes days); the numbers are then assigned
   to the campaign. Keep its id in the bridge's `campaignId` for the record. Moqui does not register or check it: an
   unregistered number's texts are refused or filtered by the carriers (Telnyx answers its own error, kept as the
   delivery's reason, `notRegistered` for the codes known).
3. **The bridge.** System, Chat Bridges, a bridge of network SMS whose configuration (kept encrypted, never shown again)
   is JSON:

   | Key | What |
   | --- | --- |
   | `apiKey` | The API key, required |
   | `publicKey` | The webhook public key (base64 Ed25519), required for texts that come in |
   | `messagingProfileId` | Sent with each text when set |
   | `campaignId` | The 10DLC campaign, for the record |
   | `apiBaseUrl` | `https://api.telnyx.com` |
   | `maxTextLength` | 1600 characters |
   | `maxMediaCount`, `maxMediaBytes` | 10 files and 1 MiB in all for an MMS that goes out |
   | `maxInboundMediaBytes` | 5 MiB (at most 20 MiB), the largest file taken from a text that comes in: each fetch reads no further |
   | `webhookToleranceSeconds` | 300, at most half the replay cache's live time (150 under its default 300 s), as a timestamp ahead of now is taken until the window past it |
   | `sendsPerMinute` | 60 (the bridge's own field wins); Telnyx's long-code rate is lower per number, so set it to what the account allows. It counts for one bridge on one node: bridges on one account share the provider's limit, so divide it among them |
   | `allowInternalAddresses` | false; only a test's fake provider needs it |

4. **The numbers.** System, Voice, Numbers: Texts through the bridge. A number's users (the user it rings, a ring group's
   members, its caller-ID grants) are the members of its pair rooms; only users granted the number (Caller IDs, or a ring
   group's number) send from it.
5. **The server.** `moqui_conf__channels__webhooks_enabled=true`; `channels@public-url` the https base the provider reaches this server
   at (an MMS that goes out is refused, `mediaUnreachable`, without it); System, Voice, Fraud: the SMS limits (people's
   texts a day each and in all; the system's own texts a day; promotional texts a day per number, which is also the limit
   of a number's notices) and the system's number (sign-in codes).

**Behind an edge node** ([Run-Deploy](../Run-Deploy.md#a-local-server-with-an-edge-node), [plan](../../plans/archive/Edge-Node.md)
§5.4). A local server that providers cannot reach takes its texts through its edge node:
- The webhook URL in the portal is the edge node's: `https://<edge node>/channels/<chatBridgeId>/webhook`. The edge node
  checks the signature with the bridge's public key (replicated to it; the API key stays on the local node), answers 200
  once the text is queued, and the local node takes it when its link is up, once, without checking it again.
- `moqui_conf__channels__webhooks_enabled=true` is on the edge node (`conf/edge/MoquiEdgeConf.xml`). On the local node `channels@public-url` is
  the edge node's address; the Edge Node wizard sets it.
- MMS. Each file of a text that goes out is put on the edge node before the send, and the provider fetches it from
  there (`/channels/<chatBridgeId>/media/<token>`, for `channels@media-minutes`). While the link is down the text waits.
  Files of texts that come in are fetched by the local node from the provider, as without an edge node.
- On an all-in-one node ([Run-Deploy](../Run-Deploy.md#an-all-in-one-node)) the server's own bridges and numbers and
  the local node's share the webhook route; each id and number belongs to one side, and the server refuses one the
  other side has.
- With several local nodes on one edge node ([Run-Deploy](../Run-Deploy.md#several-local-nodes-on-one-edge-node)) a
  number belongs to the first local node whose copies have it (another's record for it is kept as a conflict), and
  bridge ids may be the same on two: a local node whose ids may collide sets `channels@public-url` to one of its
  terminate host names and gives that address in the portal ([Chat-Bridges](Chat-Bridges.md#administration)).

## The number pair's room

One room for each pair (our number, their number): `ChatRoom` type `CrtExternal`, named their number, visible to its
members only, mapped to our number's messaging bridge by a `ChatRoomBridge` whose `externalRoomId` is `ours/theirs`.
`SmsServices.ensure#PairRoom` finds or makes it under the number's row lock, in a transaction of its own, before a text
is taken in (`ingest#Event` refuses an unmapped room) and before a call links to it, and adds as members the users the
number reaches; a user who left stays out until they open it again (Text a number). Its members are the number's
users and nobody else: no member adds another (`add#Member` refuses in a `CrtExternal` room), and when a grant ends or
the number's route, bridge or ring group changes (`revoke#CallerId`, `store#PhoneNumber`, `delete#PhoneNumber`,
`delete#RingGroupMember`), the users it no longer reaches are taken out of its pair rooms at once (`Sms.js`
`syncNumberRooms`), so they see none of the pair's later texts; one reached again is back at the pair's next text or
call. The outside person is an external actor of the bridge (`ChatExternalUser` keyed by their number).

- **Calls.** A phone call to or from the pair (`receive#PhoneCall` for a user or a ring group, `place#PhoneCall`) is in
  the room: `CallSession.chatRoomId` is set and its start and end are `CetCall` events there. Nothing else about the call
  changes: the room's members are not in the call and cannot see or join it by being in the room (a phone call is left
  out of the room members' view in `Calls.js` `canSee`). A number without messaging makes no room for its calls. Calls
  through an IVR menu or a queue, and the voicemail access number, are not linked.
- **Voicemail.** A message left on such a call is a `CetCall` event (action `voicemail`, its `voicemailId`) in the room;
  its audio stays the box's, for the box's readers only.
- **Text a number.** Calls History has it beside Call a number for a user with a number that texts:
  `open#PairRoom` (the same checks as a send) opens the room in Chat. Chat's new-chat pickers (New direct message, the
  phone's Start chat) do the same with a number typed in their search (`searchUsers` with `numbers=true`, then
  `textRoom`); several numbers picked start a group text (below), and a number with people picked says a text goes to
  numbers only. In the mobile app the pickers also find the phone's own contacts as the user types.
- **Names.** A phone room is named by its numbers. The page shows a name for each number it can find: the phone's own
  contacts in the mobile app first (read on the phone, never sent to the server), then the server's: `find#PhoneNames`
  (Chat's `phoneNames`, at most 50 numbers a request and 600 an hour a user) asks the apps' `call-context` providers,
  as the user, for each number's first contact's name, and only of numbers of the user's own phone rooms. The page asks
  the server for all of a room list's numbers, not only those the phone does not know, so the server cannot tell
  which numbers are in the phone's contacts. With no app that gives one, the numbers stay as they are; a contacts
  permission given later names the rooms again without a reload.

## Group texts

A group MMS is one room for its set of outside numbers: `CrtExternal`, named the numbers (`+1801..., +1385...`), its
`externalRoomId` `ours/<a>,<b>,...` with the others' numbers in E.164, unique and sorted (`Sms.js` `groupKey`), so the
same people make the same room whoever writes first. A group is our number and at most 8 others: a send has 8
recipients at most, and a group text that came in is its sender plus at most 7 others (the adapter's `group_max`,
`get#BridgeCapabilities` `groupMax`; Telnyx's limit is the carrier's, about 10 in all); a send to more is refused
(`tooManyNumbers`). On a bridge whose provider carries no group texts (`groupMax` 0) Text a number with several numbers
is refused and a group room refuses to send (`groupTextsNotSupported`), and a group text that comes in is the sender's
pair room. Our own numbers are never a group's
others: a group that has two of ours is ours, and a group MMS never goes to one of our numbers.

- **In.** A `message.received` with more than one recipient (Telnyx's `to` and `cc`, `providers/telnyx.rs` `recipients_of`, at
  most 32 read) passes `recipientList` to `receive#Sms`, which finds our number among them (one of this bridge's) and
  the group's room of the sender and the other recipients: the sender is always kept, then the first 7 others in
  order. A sender that is not a number in E.164 (a short code) keeps a room of its own, never another person's pair
  room. A text to one number is the pair's room, as before.
- **New groups are limited.** A new group room is made for at most 5 groups a day from one outside number and 50 a day
  for one of our numbers (`BucketCounter` `group:<ours>:<sender>` and `groups:<ours>`); past that a group text goes to
  the sender's pair room, with a line that says it was a group text kept there, and no new room reaches the number's
  users. A group whose room is there already still takes its texts.
- **Out.** A reply in a group room goes as one group MMS (`POST /v2/messages/group_mms` with `to` as the list and no
  `messaging_profile_id`, which that endpoint does not take) from our number. Each number is checked as a single text
  is (`check#SmsSend`: opt-out, the destination's class, emergency) and counts as one text toward the day's limits
  (the carrier bills a group MMS once a recipient); one refused (a STOP from one member, for one) refuses the whole
  send before the provider and takes the counts back.
- **Receipts.** Telnyx sends one receipt a recipient, each naming the group's message (`group_message_id`, the
  delivery's remote id) and its recipient. Each recipient's is kept (`ChatBridgeDelivery.recipientReceiptsJson`), and the
  message's Info lists them by number. The delivery's receipt is theirs together (the least of those not failed); one
  failed recipient does not fail the delivery while another got it, and the delivery fails only when every recipient
  failed.
- **Start one.** Text a number with several numbers (`open#PairRoom` with `toNumber` comma-separated, each checked as
  a send), or several numbers picked in a new-chat picker.

## Text members of a room

An outside number in a private chat room by text (plans/archive/Comms-Messaging.md §18.3 phase 18; `SmsRoom.js`,
`SmsRoomServices`), as GroupMe's SMS members are: it gets each message of the room as a text, "Ann: …", and its replies
post to the room as it.

- **Numbers for room texts.** An administrator marks a number (System, Voice, Numbers: Room texts,
  `PhoneNumber.roomTextsEnabled`). Mark numbers of their own for this. On a number colleagues share with customers,
  adding a customer as a text member diverts every text that customer sends to that number from the shared pair room to
  the room, and blocks the colleagues' sends to them from the pair room (`inRoomByText`) while they are a member; the add
  dialog warns when the pair room was active. A moderator or owner of the room adds a member on one of their granted numbers
  that is marked (`add#TextMember`), with their confirmation that the person agreed (`consentDate`), and the person gets
  a welcome text that names the room and the adder and says "Reply STOP to leave".
- **One room per outside number on each of our numbers** (decided by the user, plans/archive/Comms-Messaging.md §19.1). A text
  has no room in it, so while a number is a text member on one of ours, all of its pair texts to that number go to that
  room (`receive#Sms`, before the spam filter, which does not judge them). A second room takes another marked number; with
  none free, `noFreeNumber`: "This person is already a text member of <room> on this number; another number is needed."
  A member of an archived room still takes the number (their texts go to the pair room meanwhile), so unarchiving never
  makes two rooms for one person; the dialog says the room is archived. Two adds at once take the number's row lock in
  turn, and should two mappings ever be found, the text goes to the pair room and the error is logged. While they are a
  member, a text from the pair room of the two numbers is refused (`inRoomByText`), so a reply never lands somewhere
  unexpected; a group text with them goes as ever, and calls still use the pair room.
- **The mapping.** The member is an external actor of the number's bridge (its `ChatExternalUser` keeps the number, not
  the adder's name for them, which is the room's own: `ChatRoomBridge.memberName`), and its mapping is a `ChatRoomBridge`
  with `memberChatActorId` and the external room id `<ours>/<theirs>#<chatRoomId>`. It gets messages only (edits,
  reactions, deletes, polls and calls stay in the room) and never its own member's; other members' replies reach it
  ([Chat-Bridges](Chat-Bridges.md#text-members)).
- **The adder's permissions.** The room's texts to a member go on the moderator who added them
  (`ChatRoomBridge.addedByUserId`): their account, their grant of the number, their own international and premium
  permissions (`VoiceUserSetting`, checked when they add the number too) and their day's limit (`smsMaxPerUserPerDay`,
  `user:<id>`). When the adder is disabled, loses the grant or the permission, the member's texts stop
  (`adderNotAllowed`, or the permission's reason) and the room's moderators get the `ChatTextMember` notification, once a
  day for the member; a moderator who may text adds them again.
- **Out.** The adapter sends `<sender>: <text>` (the sender's name cut to 30 characters, the whole to the bridge's
  `maxTextLength`, ending "…"), photos, videos and sounds within the MMS limits, and a line for any other file. It checks
  each in room mode (`check#SmsSend` with `chatRoomId`: no user's grant, the number still marked (`roomTextsOff`), the
  pair not opted out, the destination class, the room's day and everyone's day), so a refusal fails that member's
  delivery alone. No typing goes to a text member.
- **STOP and HELP.** STOP is applied as for any text (the pair opts out) and also takes the member out: its mapping
  ends, its member row is left, and the room says "<name> left by replying STOP". START opts back in and does not add
  them back. HELP gets one answer a day, naming the room and the deployment (`chat@server-name`, when set). A member taken out of the room (People, Take out) has its mapping ended by a SECA
  (`SmsRoom.secas.xml`); its texts go to the pair room again, as do texts to an archived room.
- **Limits and cost.** Each message is a text to each text member. The add dialog and the composer say so. A room's
  text counts in its adder's day (`smsMaxPerUserPerDay`), the room's and everyone's. VoicePolicy (System, Voice, Fraud):
  `smsRoomMaxMembers` (10 a room), `smsRoomMaxPerDay` (500 texts a room a day, counted as `room:<chatRoomId>` and in
  `smsMaxPerDay`), `smsRoomAddsPerDay` (20 adds a user a day, `roomAdds:<userId>`).
- **Never** in an encrypted room, a direct, record, phone or public room, a private room every user may read
  (`visibilityEnumId` other than `CrvMembers`), or one with disappearing messages, checked again under the room's lock; a room with
  a text member cannot get a timer either, since it has a mapping in force.

## Texts that come in

`POST /channels/{chatBridgeId}/webhook` (off unless `channels@webhooks-enabled`):

1. The host reads the raw body first, at most `channels@webhook-max-bytes` (256 KiB; a larger declared or sent body is
   413), and hands it with the headers to the bridge's adapter on a request worker. An unknown bridge (or an id that is
   not one), one this build has no adapter for, and a disabled one to anyone but its provider get the answer of an
   unsigned request (401 `not signed`, counted for web protection), so bridge ids cannot be probed. A disabled bridge
   checks the signature first and answers its provider 503, so the provider tries again once it is enabled.
2. The adapter checks `telnyx-signature-ed25519`, the Ed25519 signature of `{telnyx-timestamp}|{raw body}` under the
   bridge's `publicKey` (aws-lc-rs, the crypto provider rustls already links), before it parses anything. A missing or
   wrong signature, or one whose timestamp is more than `webhookToleranceSeconds` from now, is the one 401 above and
   counts for web protection as a refused login. A signature already worked within the window is answered 200
   `duplicate` and not worked again, one still being worked on another worker 409; neither counts for web protection
   (the signature is the provider's, and counting it could block the provider's address). A signature is held from
   when its request is taken and let go when it was not worked (not 2xx), so the provider's retry of one that failed
   goes through. The cache is the distributed one the system-message HMAC check uses (`moqui.security.hmac.replay`,
   `chat_bridge::replay_take`), so a copy that reaches another node of a cluster is caught there once that cache is
   shared (it stays on its node until a distributed cache is configured, as for the HMAC check); the ids below dedupe
   on any node. A request that cannot be checked against it (the cache missing) is 503 and not worked.
3. `message.received`: `SmsServices.receive#Sms` checks that our number's messaging bridge is this one (else 200,
   `ignored`), keeps a STOP, START or HELP (below), finds or makes the pair room, and hands the text to `ingest#Event`
   (`transportVerified`: no inbound token, honored only inside that bridge's webhook, which `chat_bridge::webhook` marks
   on the context; a caller passing the parameter alone gets `badToken`) as transaction the webhook's event id, item the message id. A webhook sent
   again is a `duplicate` and does nothing; so is the same message under a new event id (`ChatEventExternal`). Its files
   (`media`) are fetched by the adapter, each on its own, within `maxInboundMediaBytes`, and kept as `ChatAttachment`
   rows of the room with no uploader (`store#BridgeMedia`): a type outside images, audio, video, vCard, plain text and
   PDF is kept as `application/octet-stream`, so nothing from a network is served as a page. A sound or video gets its
   media once the message is kept (`make#AttachmentMedia`, plans/archive/Media.md §2.5): AMR audio and 3GP video, which browsers
   do not play, get a copy made by the media helper (`web-audio`, MP3; `web-video`, WebM), kept beside the file as
   `<name>.play.<extension>` (`ChatAttachment.variantLocation`), which the room's player gets (Chat's `attachment`
   transition with `inline`; one not made yet is asked of the job then, and the room offers the download meanwhile)
   while a download gets the original; its bytes count against `channels@inbound-media-bytes-per-day` when that is set. Without the helper the file is served as it
   came. A file that cannot be
   fetched is named in the message (`[A file not received: image/png]`) and the rest go on. The first text of a new
   outside number is filed on a record by the apps' `external-conversation` providers (`file#ExternalConversation`, as
   the room's first local member: IronStone files it on the one party with that number); until one filed it
   (`ChatRoomBridge.filedDate`), each new text tries again, and a failure is logged and the text kept.
4. `message.sent` and `message.finalized` (the receipts of texts that went out): `note#DeliveryReceipt` keeps the
   receipt on the message's delivery (`sent`, `delivered`, `unconfirmed`); a `sending_failed` or `delivery_failed` fails
   the delivery (`deliveryFailed`, with the carrier's reason), which its sender may send again. A receipt never takes a
   delivered text back to sent. A receipt of a text Moqui did not send is answered and left.
5. A failure of the server's own is 500, so the provider tries again; the batch was stored before (§4.1).
6. A one-time code in a text that came in (plans/archive/Comms-Messaging.md §18.3 phase 21; `ChatPrivacyServices
   mark#OneTimeCode`, after the text is taken in): 4 to 8 digits within 40 characters of a keyword (`chat@otp-keywords`,
   comma separated; English by default: code, verification, OTP, passcode, PIN, login, 2FA and the like), never part of a
   phone number, price, date, time, year or link, and none when two are as near. The message keeps it (`content.otp`)
   for its Copy, in the room and in the notification. When the code is the text's only candidate and every local member
   of the room has "Delete a text's one-time code a day after it came" (`CHAT_OTP_DELETE`), the message disappears a day
   after it came (phase 16's `expireDate`); Keep on it takes that back. The provider and the phone network keep their
   own copies.

## Texts that go out

A user writes in the pair's room; the delivery layer sends it. Before the provider, the adapter asks
`SmsServices.check#SmsSend`, and a refusal fails the delivery with its reason (shown on the message, not retried):

| Reason | When |
| --- | --- |
| `numberNotGranted` | The sender is not granted our number (a member through its route alone reads but does not send), or the message has no sending user (a text in a room never goes as the system) |
| `internationalNotEnabled`, `premiumNotEnabled` | The destination's class (Voice.js `classify`, as for a call) is not enabled for the deployment and the user (VoicePolicy, VoiceUserSetting) |
| `emergency` | An emergency number: texts to them are not sent from here |
| `optedOut` | The person sent STOP to our number and not START since |
| `consentRequired` | A promotional text (`send#SmsMessage` `isPromotional`) with no `sms-consent` provider saying yes, or one saying no or failing: an app root's (asked as the sender, of the apps they may open) or one a component registers in its conf (asked for every sender, the system included; [Comms](../tools/Comms.md)) |
| `dailyLimit` | The sender's (`smsMaxPerUserPerDay`, 200) or all people's (`smsMaxPerDay`, 2000) texts of the day, counted in `BucketCounter`; the system's own texts (sign-in codes) have a budget of their own (`smsSystemMaxPerDay`, 500, counted apart), so people's texts cannot use up what sign-in codes need. The check and the count are one step (`reserve`) under the lock of the day's count (all people's, or the system's), so sends at once cannot pass a limit together; a text that does not reach the provider (refused, retried, unreachable) is taken off again (`release#SmsSend`), and one whose answer was lost still counts. A promotional text also counts for its number (`smsMaxPromotionalPerNumber`, 1000, counted as `promo:<number>`); one with no user (a campaign's) counts there alone, not against the system's budget, so a campaign never uses up what sign-in codes need. A notice with no user from another number than the system's counts for that number too, apart (`notice:<number>`), with the same limit. Counts that name a number are kept under a hash of it |
| `textTooLong`, `tooManyFiles`, `mediaTooLarge`, `mediaUnreachable` | The bridge's limits, or no `channels@public-url` for a file |

The text goes to `POST /v2/messages` with the delivery's idempotency key in `Idempotency-Key`; Telnyx does not dedupe
on it, so the adapter is not idempotent. Its outcome:

- 2xx with the message id: accepted (the id is the delivery's remote id, for the receipts).
- 429 or 503: tried again after the backoff. 401 or 403 (the key): tried again, the bridge not connected.
- Another 4xx: failed, with Telnyx's reason (`optedOut` for its STOP block, 40300; `badNumber`; `notRegistered`;
  else `providerRefused`).
- A connection that could not be made: tried again, the bridge not connected.
- An answer lost after the request went (a timeout, a reset, another 5xx): uncertain. It is never sent again on its
  own; its sender, a moderator or a bridge admin may send it again (`retry#Delivery`), and then it may arrive twice.

Its files go as addresses the provider fetches: `GET /channels/{chatBridgeId}/media/{attachment}.{expiry}.{signature}`
under `channels@public-url`, signed with HMAC-SHA-256 under `channels@media-key` (generated when unset), good for
`channels@media-minutes` (60), for a file of a message with a delivery to that bridge only, sent as an attachment with
`nosniff`.

Each text that reached the provider (accepted or uncertain) counts for the day of its sender and of the deployment.

## Opt-out

A text whose whole body is STOP (or STOPALL, UNSUBSCRIBE, CANCEL, END, QUIT, OPTOUT, REVOKE) opts the person out of
texts from that number of ours (`SmsOptOut` per pair); START (UNSTOP, YES, OPTIN) opts back in; HELP (INFO) is kept as
the pair's last keyword. A STOP or START is applied once for its message (`note#SmsOptSignal`,
`text:<messageId>`), so a copy of the webhook that comes after a later keyword changes nothing. The keyword is still a
message in the room. Moqui sends no reply to a keyword: Telnyx's
messaging profile answers STOP and HELP itself (its opt-out management), and blocks a send to a number that sent STOP
(its error 40300, kept as `optedOut`; the pair's `SmsOptOut` is then marked too, so the next text is refused before the
provider). A provider that tells of an opt-out or opt-in itself (an event, not a text) is kept the same way, once per
event (`note#SmsOptSignal`). The opt-out also gates the system's texts. On a number of an RCS bridge a keyword holds
for every number of the bridge (the person writes to one agent for all of them): a STOP to one stops them all, a START
starts them all again, and a send is refused while any of the bridge's numbers has the person's STOP
([RCS](RCS.md#how-it-works)).

## Blocked numbers and spam

A text from an outside number is judged before its room takes it (`SmsSpamServices.judge#SmsText`, `SmsSpam.js`, in a
transaction of its own; plans/archive/Comms-Messaging.md §18.3 phase 11). Nothing is dropped: a number of ours may reach several
users, so a block or a spam verdict takes the room out of one user's sight (`ChatRoomMember.filterEnumId`) and leaves
it for the others. A room out of sight is listed only under the rail's **Spam & blocked**, counts nothing, and pushes
and notifies nothing (no socket event, no device push, no `joined` push for a new member). STOP, START and HELP are
applied first, as above, so an opt-out of a spammer still holds.

- **Blocked numbers.** A user's one Blocked list (`CallerList` of type `CltBlocked`, made on the first block; Settings,
  Call handling, or Block in a phone room's menu: `block#PhoneNumber`, `unblock#PhoneNumber`) holds numbers and
  prefixes (`+1900*`). A call from one to the user is refused before every rule, 603 Decline with no voicemail (SIP,
  Call handling). A ring group's member who blocked the caller is left out before any leg is made: none of their tabs,
  phones or mobile rings and they get no missed call; taken in turns (in order, round robin), their turn is skipped and
  the next member rings. The user's pair rooms with the number are blocked (`CmfBlocked`). A group text is not filtered
  by one number's block: the room is its other numbers' too, so its texts still show (as on iOS). Block in a group
  text's menu blocks that conversation alone.
- **The spam filter.** On unless VoicePolicy `smsSpamFilter` is N, and for each user unless they turned off Filter spam
  texts (`CallHandlingSetting.spamFilter`; off brings their rooms in Spam back). A text is judged only while the room was
  never marked Not spam and has no message from a local sender. A number trusted for everyone, or known, is judged by the
  admin's number rules (`SsrNumber`) alone: trusted is an admin's Not spam, or three distinct users' that outnumber the
  reports; known is on a member's own caller list that no reject rule uses (a reject list never vouches for a number), a
  user's mobile number, or named by an app's `call-context` provider for a new conversation (asked as the room's first
  member; a provider that fails counts as knowing it). A user who said Not spam to a number never gets it in Spam (but
  for the admin's number rules). Its score is the sum of the weights of the rules it matches (`SmsSpamRule`, System, Voice, Spam), spam at
  `smsSpamThreshold` (100). The seeded rules: the first text of a new conversation 40, any link 30, a shortened link's
  host (bit.ly, tinyurl.com, ...) 40, words spam often has (gift card, verify your account, unpaid toll, ...) 40, each
  distinct person here who reported the number 50 (less one for each Not spam; an admin's report reaches the threshold
  alone), the provider's line type `nonFixedVoip` 40. So a first text with a shortened link is spam, one
  with a link alone is not. Patterns are plain text (words on word boundaries, a host or `*.host`, a number or a prefix),
  never regular expressions, and only the first 2,000 characters of a text are read. A spam room's links do not open
  until Not spam, and it is not filed on a record by the apps until then.
- **Not spam** (the room's banner; `mark#NotSpam`) brings the room back for every member it was Spam for, marks it never
  to be judged again (`ChatRoomBridge.notSpamDate`; a block still applies), votes the number not spam for the user (their
  own rooms trust it) and counts the rules of its last verdict (`notSpamCount`).
- **Report spam** (`report#Spam`) acts on the reporter. In a pair room it puts the number on their Blocked list (its
  calls refused too) with their spam vote; the teammates whose filter is on get the room in Spam only when nobody here
  ever replied in it, and the reporter's Unblock withdraws the vote and brings those rooms back. In a group text it hides
  the room for the reporter alone and votes only against the numbers they pick (none by default). One report is not
  spam for anyone else: it takes two people's (or an admin's). No provider's report API is used. The rule counts
  (`spamCount`) and the votes (System, Voice, Spam: an admin trusts, reports or clears a number for everyone there) show
  what misfires; the weights are the admin's to set.
- **The provider's number lookup** (optional, off by default: VoicePolicy `smsSpamLookup`). A paid lookup of the line type
  (`ChatBridgeServices.lookup#BridgeNumber`, the adapter's `lookup_number`; Twilio Lookup v2, below), asked only for a
  first text from an unknown number in E.164 whose local score is within the Line type rules' weight of the threshold, so
  the answer can change the verdict. An answer is kept `smsSpamLookupDays` (30) on the number (`SmsSpamNumber`), at most
  `smsSpamLookupMaxPerDay` (100) are asked a day (`BucketCounter` `lookup`, reserved in a transaction of its own so no
  lock is held through the provider's answer, and given back when the lookup fails), and a failure or a timeout (3 s)
  adds nothing. Telnyx's number lookup is not built.
- **The purge.** With the property `chat@spam-purge-days` (MoquiDefaultConf.xml) above 0 (0, the default, keeps everything), the daily
  `clean#ChatRetention` deletes the texts older than that in each phone room that every current member has in Spam
  (`purge#SpamRooms`), each room on its own: one that fails is logged and the rest go on.
- **Failure tolerance.** A judge that fails is logged and the text goes in unfiltered: an error never hides or loses a
  text.

## The system's texts

`org.moqui.SmsServices.send#SmsMessage` keeps the interface of the Java stub (`countryCode`, `areaCode`, `contactNumber`,
`message`, `isPromotional`; `successful`, `messageId`, `errorMessage`) with `fromNumber` and `userId` added, and is
internal (`allow-remote="false"`). From `fromNumber`, else `VoicePolicy.smsSystemNumber`, it goes straight to the
provider (`send#BridgeDirect`: no room, no delivery row, no retry), so a sign-in code (`UserServices.send#AuthcCodeSms`)
is seen by nobody else. `check#SystemSender` answers whether there is such a number, on a bridge that is on; the account
screens offer a factor by text only then. The checks are `check#SmsSend`'s, with the system's own day limit (`smsSystemMaxPerDay`) when
`userId` is empty: the people's texts do not count toward it, nor it toward theirs. A promotional text with no user
counts for its number's day of promotional texts instead (`smsMaxPromotionalPerNumber`), and one that is not promotional
but goes from another number than `smsSystemNumber` for that number's day of notices, with the same limit. A refusal
or a failure is an error with its `reasonCode`. Marketing's texts (Mantle) go through it with `isPromotional`, sent as the system from the
sending profile's number, and Mantle answers the `sms-consent` hook from its consent records, registered in its
`MoquiConf.xml` so the system's sends are asked too.

**Notices by text** (Mantle). A customer hears by text that an order shipped, beside the store's email, once a shipment.
It is off until the store's organization has a ready sending profile for texts whose purpose is Transactional (BOSS,
Sending profiles): the profile gives the number, the quiet hours (a text waits for their end), the throttle and the cost.
The number is one of the organization's messaging numbers. Give the notices another number than the system's: from the same
one they count with the sign-in codes, and a STOP to them stops the person's codes too. The customer needs a mobile number
and a recorded consent to texts with the organization, for that number or for none by name; a STOP, or a withdrawal for any
number, ends them all. A text whose shipment was taken back to Packed while it waited is not sent; it goes when the shipment
ships again. One whose profile has ended or is not ready is tried five times in about half an hour, then fails. No other notice
goes by text, and none to staff.

A text of the system may be a rich message (`rich`: words with buttons, or a card, as `ChatRichServices.send#Rich` takes
it; [RCS, Rich messages](RCS.md#rich-messages)). It is checked first by `normalize#Rich` as an app's (its own postbacks
and Twilio template) with no files, so no picture and no carousel, and a bad one is refused (`badRich`, `badSuggestion`,
`badImage`, `tooLong`) before anything is counted. `send#BridgeDirect` checks it again: business RCS sends the cards,
and every other bridge its text form, in place of `message`. `rcsOnly` (true or false) is the text's own way on an RCS
bridge, over the bridge's `smsFallback`.

## Capabilities

| Operation | SMS |
| --- | --- |
| Text, MMS files | yes, within the limits above; the bridge's `maxMediaBytes` is its `mediaMaxBytes` capability, which Chat's composer fits a compressed photo under (phase 21) |
| Delivery receipts | yes (`receiptStatus`; a failed one fails the delivery) |
| Edit, delete, reaction | no (refused before the change: `bridgeUnsupported`) |
| Idempotent sends | no: a lost answer is uncertain |
| Group texts | yes: group MMS, one room for a set of outside numbers (8 recipients at most, plus our number), receipts per recipient |

## Providers

### Twilio

**Not yet tested with Twilio.** The `sms-twilio` adapter (`crates/moqui-channels/src/providers/twilio.rs`, group texts
in `twilio/group.rs`) is built from Twilio's documentation and checked against a fake Twilio only; have it tested live
before relying on it. What is above holds for it too (the checks before a send, the pair and group rooms, opt-out,
the limits); this section is what differs.

1. **The account.** In the Twilio console: a phone number (a US or Canadian long code for group texts), an API key
   (`SK...` and its secret; or the account's Auth Token for the API too), and the account's primary Auth Token, which
   signs every webhook. For US texting the number needs A2P 10DLC registration through Twilio (or a verified toll-free
   number); Moqui does not register or check it (Twilio's 30034 and 30032 are kept as `notRegistered`).
2. **A Messaging Service** (optional): a text then goes from the service (`MessagingServiceSid`; its sender pool picks
   the number) instead of `From` our number. Leave the service's own status callback empty: each send names the
   bridge's webhook as its `StatusCallback`.
3. **The webhook URL.** On the number (or the Messaging Service's Integration), "A message comes in": `POST
   https://<server>/channels/<chatBridgeId>/webhook`, exactly as Moqui sees it: `channels@public-url` and that path,
   or the bridge's `webhookUrl` when Twilio reaches the server at another address (a proxy). Twilio signs the URL it
   posts to, so a different scheme, host, path or query fails the signature (the default port may be named or not:
   both are tried). Twilio does not try a webhook again after a 5xx by default (only a connection that could not be
   made, once): set the number's "Primary handler fails" fallback URL to the same URL, or add a connection override
   to the URL (`#rc=3&rp=5xx,ct`; Twilio does not sign the fragment, and Moqui leaves it out of the check), so a
   text that came while the server was busy is not lost ([Chat bridges](Chat-Bridges.md#the-adapter-contract),
   retries by provider). Put the override on the bridge's `webhookUrl` too (the full URL with the fragment): the
   status callbacks of its sends and its group Conversations' webhooks name that URL, so only there do they carry it.
4. **The bridge.** System, Chat Bridges, network SMS, adapter `sms-twilio`, configuration (kept encrypted):

   | Key | What |
   | --- | --- |
   | `accountSid` | The account, `AC...`, required |
   | `authToken` | The primary Auth Token, required: the webhooks' signature key (and the API's auth with no API key) |
   | `apiKeySid`, `apiKeySecret` | The API key the API calls and file fetches use (Basic auth), both or neither |
   | `messagingServiceSid` | `MG...`: texts go from the service instead of from our number |
   | `conversationServiceSid` | `IS...`: the Conversations service group texts are kept in; else the account's default service |
   | `webhookUrl` | The URL Twilio posts to, when it is not `channels@public-url` and the route's path |
   | `apiBaseUrl` | `https://api.twilio.com` |
   | `conversationsBaseUrl`, `mediaContentBaseUrl` | `https://conversations.twilio.com`, `https://mcs.us1.twilio.com`; https, as `apiBaseUrl` (http only for a test's fake, with `allowInternalAddresses` off production) |
   | `lookupsBaseUrl` | `https://lookups.twilio.com`: Lookup v2's line type for the spam filter (`GET /v2/PhoneNumbers/{number}?Fields=line_type_intelligence`, the API's Basic auth, paid per number; asked only with VoicePolicy `smsSpamLookup` on, above). Not yet tested with Twilio |
   | `maxTextLength` | 1600 characters |
   | `maxMediaCount`, `maxMediaBytes` | 10 files and 5 MB in all for an MMS that goes out |
   | `maxInboundMediaBytes`, `sendsPerMinute`, `allowInternalAddresses` | As for Telnyx |

**Out.** `POST /2010-04-01/Accounts/{AccountSid}/Messages.json`, form-encoded, Basic auth: `To`, `From` or
`MessagingServiceSid`, `Body`, a `MediaUrl` for each file (the file's signed address), `StatusCallback`. Twilio's `sid`
is the delivery's remote id. Twilio has no idempotency key for a send, so an answer lost in flight is uncertain and
never sent again on its own. Its error codes:

| Code | The delivery |
| --- | --- |
| 21610 (the person sent STOP) | `optedOut`, and the core marks the pair opted out (`note#SmsKeyword` STOP), so the next text is refused before Twilio |
| 21211, 21614 | `badNumber` |
| 21408 (the region is not enabled for the account) | `internationalNotEnabled` |
| 30007 | `filtered` |
| 30032, 30034 | `notRegistered` |
| 20429, 21611, HTTP 429 | tried again after the backoff |
| another | `providerRefused`, with Twilio's message |

**In.** Every webhook is a form post signed in `X-Twilio-Signature`: Base64 HMAC-SHA1 under the Auth Token of the URL
and each parameter's name and value, sorted by name (case-sensitive), with no separators; a JSON body is signed by its
SHA-256 in the URL's `bodySHA256` and the URL alone. It is compared in constant time. The token is a secret, so behind
an edge node the signature is checked on the local node ([Behind an edge node](#setup)); the edge node only queues.
The signature has no time in it: a copy is answered `duplicate` while the replay cache holds it, and after that the ids
make it a no-op (an inbound `MessageSid` is taken once, a receipt never moves a delivery back). With no `authToken` on
the local node a queued request waits rather than being refused. Each answer of 2xx, the edge node's too, is empty
TwiML (`<Response/>`, `text/xml`), so Twilio sends no reply of its own making.

- An inbound text (`MessageSid`, `From`, `To`, `Body`, `NumMedia` and `MediaUrl{N}`, `MediaContentType{N}`) goes to
  `receive#Sms` as Telnyx's does. Its files are fetched with the API's Basic auth (Twilio's media URLs need it); a
  redirect to another host (Twilio's file store) never gets the `Authorization` header.
- A status callback (`MessageStatus`, `ErrorCode`), one a change and in no set order: `sent` is sent, `delivered` and
  `read` delivered, `undelivered`, `failed` and `canceled` failed with Twilio's code (`Twilio error 30003: the phone is
  unreachable`); `queued`, `accepted`, `scheduled` and `sending` are before the carrier and left. A late `sent` never
  takes a delivered text back. A `failed` with 21610 (the person sent STOP since) also marks the pair opted out,
  once for that message (`note#SmsOptSignal`, event `<MessageSid>:21610`).

**Opt-out.** With Twilio's Advanced Opt-Out on (the default on a Messaging Service), Twilio answers STOP, START and
HELP itself, blocks sends to a number that sent STOP (21610, above), and still posts the keyword's text with
`OptOutType` (`STOP`, `START`, `HELP`). Moqui takes the opt-out from that inbound text only, by its own keywords as
for Telnyx, and once for the message (`receive#Sms` applies a STOP or START through `note#SmsOptSignal` as
`text:<MessageSid>`, so a copy of the webhook after the replay cache let it go changes nothing); the text is still a
message in the room. A keyword the account added
in Twilio that Moqui does not know is a text to Moqui, and Twilio's block of the next send (21610) marks the pair then.
Turn Twilio's own replies off in the console only if the organization answers keywords another way.

**Group texts** go through Twilio's Conversations API: its Messages API has no group MMS. A group is our number and at
most 9 others (a Twilio group Conversation has at most 10 participants, our number one of them), all US or Canadian
(+1) long codes; another is refused (`groupTextsNotSupported`).

- **Made once.** A group room's first send looks its Conversation up by a unique name of the bridge and the room's
  numbers (so a send after a lost answer finds the one made before, never a second; one found closed is deleted,
  freeing the name), else makes it in one request with all its numbers (`POST /v1/ConversationWithParticipants`:
  `UniqueName`, and a `Participant` each, our number by its `projected_address`, the others by their `address`), and
  keeps its SID on the room's mapping at once (`ChatRoomBridge.externalThreadId`, `store#MappingThread`), so every
  later try carries it. When Twilio answers that another Conversation has these numbers (50438: one it made for a group
  text that came in), that one is found among the first other number's Conversations (`ParticipantConversations`, at
  most 10 pages) by its participants and kept instead.
- **Ready.** Before a send uses a Conversation (once a process): one gone (404) or closed is let go from the mapping
  and the send tried again, which makes a new one; one Twilio still initializes (it adds the participants after its
  answer) waits five seconds; and the bridge's webhook is on it (`onMessageAdded`, `onDeliveryUpdated`, method `post`,
  the bridge's webhook URL; added when none of its webhooks names that URL, at most 5 a Conversation, and the send tried
  again when the add fails). A message Twilio refuses has its Conversation checked again on the next send.
- **The message.** Nothing reaches a phone until it is posted (`POST /v1/Conversations/{CH}/Messages`, `Author` our
  number), so a step before it that fails is tried again; an answer lost on the post itself is uncertain. A group text
  carries words only: Twilio takes a Conversation's files only as uploads to its Media Content Service, which the
  adapter does not do yet, so a group text with files is refused (`groupMediaNotSupported`).
- **In.** `onMessageAdded` is a text of the Conversation (`Author` the sender) in the room whose mapping keeps it
  (`Inbound.thread_id`), else the group room of the Conversation's numbers; `onDeliveryUpdated` is one recipient's
  receipt (`ParticipantSid`, `Status`, `ErrorCode`), kept per recipient as Telnyx's are. A Conversation's participants
  are read from Twilio (within 5 seconds) once a process, and again for a receipt of one it does not have. A
  Conversation of one outside number (Twilio's autocreation of a 1:1 text: its participant's `proxy_address` is our
  number) is the pair's room. One with no number of ours (no `projected_address` or `proxy_address`: another system's
  Conversation on the account) is left, and logged as an error that says so.
- **Groups others start.** They reach Moqui only when the number's Messaging Service hands inbound messages to
  Conversations (autocreation); set the Conversations service's webhook (post-event, `onMessageAdded`,
  `onDeliveryUpdated`) to the bridge's webhook URL too. Turning that on moves every inbound text of the service into
  Conversations (the 1:1 ones then come as Conversations of one number, above), so do it only for a number kept for
  group texts.

**Not confirmed in Twilio's documentation** (check them in the live test): the HTTP status Twilio answers for a
Conversation whose unique name is taken (taken as 409, then found by the name); whether
`ConversationWithParticipants` answers 50438 for a group Twilio has already; the `Media` parameter of `onMessageAdded`
and its files' address (`/v1/Services/{IS}/Media/{ME}/Content` on the Media Content Service); the codes 30032 and 30034.

### Sinch

**Not yet tested with Sinch**: the adapter (`providers/sinch.rs`, adapter name `sms-sinch`) follows Sinch's
documentation of the Conversation API ([API reference](https://developers.sinch.com/docs/conversation/api-reference/),
[callbacks](https://developers.sinch.com/docs/conversation/callbacks),
[MMS](https://developers.sinch.com/docs/conversation/channel-support/mms)), not the end-of-sale XMS `/batches` API.

1. **In the Sinch dashboard**, in one project:
   - a Conversation API app, in the region its data stays in (US, EU or BR); note the project id and the app id;
   - the app's **SMS** channel (a service plan with our numbers), and for texts with files its **MMS** channel (a Sinch
     MMS account, its sender the same number: plain-text replies to an MMS come on the SMS channel, so set up both);
   - an access key (key id and secret) of the project;
   - a webhook on the app to `https://<server>/channels/<chatBridgeId>/webhook` with a secret, its triggers
     `MESSAGE_INBOUND`, `MESSAGE_DELIVERY`, `OPT_IN` and `OPT_OUT`. The delivery reports come through it, signed with
     its secret: a send names no `callback_url`, whose reports Sinch would sign with another secret (the app's
     `secret_for_overridden_callback_urls`) and not send again once refused.
2. **The bridge**: network SMS, adapter name `sms-sinch`, configuration (besides the common keys above, whose defaults
   here are `maxMediaCount` 1, `maxMediaBytes` 1 MiB, `maxTextLength` 1600):

   | Key | What |
   | --- | --- |
   | `projectId`, `appId` | The project and the app, required |
   | `keyId`, `keySecret` | The access key, required: an OAuth2 token from `https://auth.sinch.com/oauth2/token`, kept until a minute before it runs out (an hour) |
   | `region` | `us` (default), `eu` or `br`, where the app was made; another is refused when the bridge starts, and an app in another region answers 404 (`wrongRegion`, the texts held) |
   | `webhookSecret` | The webhook's secret, required; behind an edge node, a request queued while the local node has none waits for it |
   | `smsSender` | Our number on the bridge, for an opt-out or opt-in Sinch reports (they name no number of ours) |
   | `mmsSender` | The MMS channel's sender; a text with a file from another number, or with no `mmsSender`, is refused (`mmsNotSetUp`) |

- **Out.** One text is one `messages:send` from the room's number: words on the SMS channel (`SMS_SENDER`), a file
  on the MMS channel (`MMS_SENDER`; words and a file as one `card_message`, its `description` the words). A text has
  at most one file (`tooManyFiles`: Sinch sends one a message). `correlation_id` is the delivery's id. Sinch dedupes
  nothing, so a lost answer is uncertain. A 401 drops the token and sends once more with a new one. What the bridge's
  setup stops (a second 401, a 403: `billingLimit` for the project's credit limit, else `providerRefused`; a 404:
  `wrongRegion`) holds the texts, tried again with the bridge not connected and its last error saying which, until an
  administrator fixes it; 429 and 503 are tried again; another 4xx fails (`providerRefused`).
- **In.** The signature is checked on the server that holds the secret (behind an edge node, the local node:
  [Behind an edge node](#setup)). Only the SMS and MMS channels are texts: a message on another channel of the app
  (Messenger, WhatsApp, RCS: an `rcs-sinch` bridge takes RCS, [RCS](RCS.md)) is left. Sinch keeps a text's files 7 days, and they are fetched as the text comes in.
  `DELIVERED` and `READ` are delivered, `FAILED` fails the delivery with Sinch's reason; `QUEUED_ON_CHANNEL` and
  `SWITCHING_CHANNEL` are left.
- **Opt-out.** `OPT_IN` and `OPT_OUT` do not fire for a STOP texted on SMS: a STOP comes as a text and goes through
  the keyword rule ([Opt-out](#opt-out)), as with any provider. An `OPT_OUT` or `OPT_IN` Sinch took (consent
  management) is a STOP or START from their number to `smsSender`, applied once by its `request_id`.
- **Known limit: an MMS with several files.** Each file comes as its own event, so each is its own message in the
  room, and a caption sent with them is repeated on each.
- **No group texts**: the Conversation API documents none, so the bridge's `groupMax` is 0 and a group room on it
  refuses to send (`groupTextsNotSupported`).
- **Tests**: `crates/moqui-channels/src/tests/sinch.rs`, against a fake Sinch on loopback: the token fetched once,
  kept, refreshed and dropped on a 401; the SMS and MMS channels and their refusals; Sinch's answers by class; texts,
  files, reports, opt-outs and opt-ins in, another channel's message left; the signature good, bad, missing, old,
  ahead, not base64, of another algorithm and replayed; no group texts; a webhook an edge node queued checked on the
  local node (a forged one refused and kept, a good one handed to the adapter, one with no secret here waiting). No
  test takes a queued Sinch text into its room: the in-memory test database cannot store `ingest#Event`'s batch
  inside the queue's transaction.

### JMP

**Not yet tested with JMP** (plans/archive/JMP-Chat.md J3; its live checks are J0): the adapter (`crates/moqui-channels/src/jmp.rs`,
adapter name `sms-jmp`, network SMS) is a [JMP](https://jmp.chat) personal number, one a bridge, whose texts are XMPP
messages between the number's address on this server (`+15551234567@<xmpp-server@domain>`) and the outside numbers'
at JMP's gateway (`+15557654321@cheogram.com`), over the server's XMPP federation ([XMPP, Federation](XMPP.md#federation)).
No webhook, no provider key: the federation stream authenticates the gateway's domain. Its calls come by the number's
SIP trunk ([SIP, JMP](SIP.md#jmp-not-yet-verified)), or by Jingle through the gateway with no SIP account
([SIP, Calls by Jingle](SIP.md#calls-by-jingle-jmp-not-yet-verified)), into the same pair room.

1. **On this server**: XMPP on with its domain, and federation on (`xmpp-server@s2s-enabled`, its port 5269 open and
   the domain's `_xmpp-server._tcp` record); System, Readiness warns of a JMP number while federation is off. The
   number is a `PhoneNumber` routed to its person (`PnrUser`).
2. **The bridge**: the person connects it in Settings, Chat, JMP (`JmpServices.connect#MyJmp`, unless
   `chat@jmp-self-service` is `false`), or an administrator makes it: network SMS, adapter `sms-jmp`, `ownerUserId` the
   person, configuration `number` (E.164, the bridge's one number), `gateway` (`cheogram.com` by default) and the common
   limits above; then the number's "Texts through" names it. A bridge an administrator disabled, or set up for somebody
   else, is not its person's to connect again (`disabledByAdmin`, `numberTaken`).
3. **At JMP**: text JMP's bot (the gateway itself, which the bot room here reaches once a first message comes, or from
   any XMPP app) `change jabber id`, and give it the number's address shown in Settings, Chat.

- **A person's own number** (D-J6): JMP takes no automated texts, so a JMP number is never the system's text sender
  (`update#VoicePolicy`, `store#PhoneNumber`, `store#Bridge` refuse `jmpNoAutomation`) and carries no rooms' text members
  ([Text members of a room](#text-members-of-a-room); `store#PhoneNumber` and `check#SmsSend` refuse it, and the add
  dialog leaves it out).
- **A number that goes to another person.** The account at JMP is the person's who connected it. When an administrator
  routes the number to somebody else, has it text through another bridge, or deletes it, that person's own bridge ends
  with it (`Jmp.js` `numberPassed`): it
  is disabled, its kept password is forgotten, the number texts and calls through it no more, and its bot room is no
  longer JMP's. The next person connects their own account. A bridge an administrator made with no `ownerUserId` goes
  on, and the next person gets a bot room of their own; the earlier texts of such a bridge stay with the number, as any
  deployment number's do. A JMP trunk an administrator gave the number is theirs to change, and the answer to the save
  names it. The bot hears only the number's person, while the number texts through the bridge, and a disabled bridge runs
  no account commands.
- **In.** The host's federation router hands a message to the number's address to `SmsServices.receive#JmpStanza`,
  which takes it only from the bridge's gateway domain: from `+outside@gateway` it is a text (the pair room, keywords,
  the spam filter, as any text in); its XEP-0066 links are its files (fetched over https from public addresses), and a
  body that is only its file's link is no words. A receipt (XEP-0184 `received`) marks the delivery it answers, and an
  error answering a sent text (`type='error'`, its id the delivery's) fails the delivery with its condition: each counts
  only from the number the text went to, and an error also from the gateway itself. A
  message from the gateway itself is JMP's bot's, kept in the number's bot room (its owner's private room, mapped
  `bot`), whose messages go back to the gateway, the owner's only (`notBridgeOwner`): commands by hand until J7.
- **Out.** After `check#SmsSend` (grants, limits, opt-out), a `chat` message from the number's address asking for a
  receipt, then each file as its own message with its link (the XMPP upload URL a file of a federated chat has). The
  delivery's id is the first message's id; a lost stream answers nothing back, so a send is accepted once queued.
  Federation off is not connected, and the texts wait.
- **The account's commands** (J7; moqui-xmpp `commands.rs`, moqui-channels `jmp_commands.rs`, Settings, Chat, JMP,
  Account): `JmpServices.list#Commands` and `run#Command` ask the gateway over federation from the number's address,
  for the bridge's owner while the number is routed to them (or a ChatBridgeAdmin), and a command starts only after a
  [recent sign-in](../security/Recent-Auth.md); a SIP account in a completed command's result becomes the number's
  own JMP trunk, or the person is told to ask an administrator ([SIP, JMP](SIP.md#jmp-not-yet-verified)). A number whose
  JID is on another server asks on its account's session, on the node holding it (`notConnected` while none is signed
  in), and its SIP account's host must be one of `chat@jmp-sip-hosts`.
- **With the JID on another server** (adapter `sms-jmp-client`, J6; `crates/moqui-channels/src/jmp_client.rs` on
  moqui-xmpp's client): a person who keeps the JID JMP knows on another XMPP server (and its apps there) gives the
  bridge that account, configuration `jid`, `password` (an app password where the server has one), `number`, `gateway`,
  and optionally `host`, `port` and `directTls` (else the domain's `_xmpps-client._tcp` and `_xmpp-client._tcp` records)
  and `caPem`. The person does it in Settings, Chat, JMP, "My JID is on another server" (`JmpServices.connect#MyJmpElsewhere`,
  refused as `connect#MyJmp` and `badJid`, `badHost`, `passwordRequired`, and without a recent sign-in): the password is
  kept only in the bridge's encrypted configuration, never shown again, and forgotten on disconnect. A changed account
  is signed in to within half a minute, the session with the one before ended. The node holding the bridge's lease (`NamedLock`, scope `EdgeSender`, key `jmp-client:<bridge>`, at most
  `chat@jmp-client-node-max` a node) signs in as an app does (TLS, SCRAM-SHA-256-PLUS, SCRAM-SHA-256, SCRAM-SHA-1 or
  PLAIN over TLS; presence at a negative priority, so the person's own apps come first), with message carbons; the
  gateway's messages, and copies of them the person's other apps were sent, are taken as above. A text the person
  sent from their own phone or another app (a `sent` carbon) is stored in its pair room as theirs and not sent again
  (`ingest#Event` `ownerEcho`, honoured only from the adapter on a bridge with an owner). The account's archive
  (XEP-0313) fills a gap after the last archive id taken, kept on the bot room's mapping (`syncCursor`), so it holds
  across a restart; until the archive has no more, a message that comes meanwhile does not move that id on. A text of
  the archive has the archive's time and is unread as any other; one of more than a day ago gives no push. Files go out through the account's HTTP upload service (XEP-0363), as this server's own file
  addresses need not be public. A send on another node waits until the holder's session takes it. At `trace` on
  `moqui_channels::jmp_client` every stanza in and out is logged, a form's private fields left out: a capture for
  checking against JMP, kept in the local log. Its calls are Jingle calls on the same session, to and from the SIP
  engine of the node holding it ([SIP, Calls by Jingle](SIP.md#calls-by-jingle-jmp-not-yet-verified)). No server
  federation is needed for this adapter.
- **No group texts yet**: how JMP sends one (XEP-0033 addresses) is J0's to check, so the bridge's `groupMax` is 0 and a
  group text that comes in goes to its sender's pair room ([Group texts](#group-texts)).
- **Tests**: `crates/moqui-channels/src/jmp_tests.rs`, against a recording federation link and hand-written stanzas
  (J0 replaces them with captured ones): a text each way and its receipt, a file each way, a group text, a stanza not
  from the gateway refused, the bot room both ways, a text and a call in one pair room, a refused text failing its
  delivery and the owner's own text stored as theirs; `jmp_client_tests.rs` (the client's stream: carbons, the archive
  and its pages, the trace's redaction); `framework/test/SmsJmp.spec.js`: the `jmpNoAutomation` refusals, the
  self-service connect and disconnect, and the connect at a JID elsewhere, each with its positive case.

## Tests

- `framework/test/SmsSpam.spec.js` (blocked numbers and the spam filter: the rules and the threshold; a spam text out of
  every member's sight, counting nothing, its STOP applied; a known, a trusted and a replied number not judged; Not spam
  and Report spam; a blocked number out of the blocker's sight only; a group text; the lookup's gate, cache and day's
  limit; the purge) and `framework/test/CallHandling.spec.js` (the Blocked list refusing a call before every rule);
  `basic-comms/test/BasicCommsTexts.spec.js` (Chat's Block, Unblock, Report spam and Spam & blocked); moqui-channels
  `tests/twilio.rs` (the lookup on the fake).

- `crates/moqui-channels/src/tests.rs`, against a fake Telnyx on loopback (each well under a second): a signed text in,
  the pair room and its members; a replayed, tampered, wrongly keyed, unsigned and stale webhook refused, each with the
  one answer, and the replay held in the shared replay cache (another adapter sees it); an unknown bridge and a
  disabled one answering an unsigned and a signed request as an unsigned request, the disabled one its provider 503; a duplicate
  callback and the same message under another event; a text to a number that is not ours; a reply out with its headers,
  receipts in order and a carrier's refusal; MMS in (a file fetched, a page kept as bytes, a file that 404s named, a file
  over `maxInboundMediaBytes` refused at the fetch) and out
  (the signed address served to that bridge only, while it works), over the count and size limits; a lost answer
  uncertain and not sent again, a 503 tried again and taken, a STOP block from the provider, the provider unreachable; a
  STOP and START, international, a user with no number, a promotional text with no consent, the people's day's limit
  reached with a sign-in code still sent, and the system's own day's limit, all before the provider; a campaign's
  promotional text with no user asked of a conf's `sms-consent` provider (a yes sent, a no and no answer refused, a
  conf's other hook left out) and counted for its number's day of promotional texts, a sign-in code still sent after it; the pair room shared by a text and a call (`receive#PhoneCall`); a sign-in code through the real
  sender, in no room.
- `crates/moqui-channels/src/tests.rs` also has group texts: one room for its numbers whoever writes first, the reply
  out as one group MMS to them all (no messaging profile in its body, counted once a recipient); each recipient's
  receipt, one failed not failing the delivery, all failed failing it; a STOP from one member refusing the whole send
  before the provider; twelve recipients keeping the sender and seven others, two of our numbers both ours, a short
  code in a room of its own, and a sixth new group of a day from one number kept in its pair room.
- `crates/moqui-channels/src/tests/twilio.rs`, against a fake Twilio on the same bed: the bridge's required
  settings; a reply out (form, Basic auth, `StatusCallback`) and its status callbacks out of order; a Messaging
  Service's send; 21211, 20429 and 429, a lost answer, and 21610 marking the pair; 21610 in a status callback
  marking it once; a STOP taken once, a copy past the replay cache straight to the adapter included; the Conversations
  and file addresses https; files fetched
  with Basic auth, kept on a same-host redirect and never sent to another host; the signature (good, wrong token,
  changed parameter, missing, another URL, a replay, a query string, the default port either way, a fragment, a JSON
  body's `bodySHA256`, the bridge's `webhookUrl`); the edge node's event keys; a queued request verified on the local
  node, a forged one refused and kept, and one waiting without an `authToken`; and group texts through a fake
  Conversations API (made once in one request with its participants, its webhook added, then only posts; each
  recipient's receipt; a reply into the room; files refused; a lost post uncertain; a lost create found by its unique
  name, its webhook added then; one still initializing waiting, its webhook added on a retry after a failed add, none
  added when it is there; one gone or closed let go and made again; a Conversation Twilio made, its participants read
  and its files fetched, one of one number the pair's room, one with no number of ours left; Twilio's 50438 taking
  the one it has, found on a second page).
- `basic-comms/test/BasicCommsTexts.spec.js` also has a group text opened in any order and with our own number left
  out, more than 8 refused, and `phoneNames` from a `call-context` provider of the component's own test app root
  (`test/screen/TextNamesApp.xml`) for the user's own phone rooms only.
- `crates/moqui-core/src/service/chat_bridge_web.rs`: a file address signed for its bridge that runs out; a file from a
  network never kept as a page.
- `basic-comms/test/BasicCommsTexts.spec.js`: Text a number in the browser and the terminal, the room it opens, the same
  post from a stranger, an international number.

**Not checked live:** Telnyx and Twilio themselves (their signatures, APIs and webhook shapes are from their
documentation; Twilio's Conversations group texts too), carrier delivery,
group MMS between real phones, and 10DLC registration.
