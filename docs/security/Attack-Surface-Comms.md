# Attack surface: calls, chat and messaging

The BasicComms app, chat, calls and their media, call links and guests, captions, recording, TURN, SIP, XMPP, voicemail, chat bridges and texts. The sockets and webhooks (`/notws`, `/callws`, `/channels`, `/xmpp-websocket`, `/xmpp-upload`) and the chat key transitions are rows in [Attack-Surface-Routes.md](Attack-Surface-Routes.md). The mail client's screens are in [Attack-Surface-Mail.md](Attack-Surface-Mail.md), and the requests the server makes are in [Attack-Surface-Outbound.md](Attack-Surface-Outbound.md). This is one file of the attack surface map. The index, how to read a row, the defaults and the lock-down advice are in [Attack-Surface.md](Attack-Surface.md).

## The BasicComms app

BasicComms (`runtime/components/base/basic-comms`) is the framework's Comms app. Its `MoquiConf.xml` mounts `BasicComms` (menu title Comms) under `webroot/screen/webroot/apps.xml`, mounts `Voice` and `ChatBridges` under `component://tools/screen/System.xml`, and adds the token route `/call/<token>` ([Call links](#call-links)). It opens no port.

- **Who may open it.** The artifact group `BASIC_COMMS` holds `component://basic-comms/screen/BasicComms.xml` with `inheritAuthz="Y"` (`data/BasicCommsSetupData.xml`). `BASIC_COMMS_USERS` is allowed. `BASIC_COMMS_ADMIN` and `ADMIN` are always allowed. `ALL_USERS` has no grant. `BASIC_COMMS_ADMIN` is named only in that data file: no service or screen tests it. An app that mounts these screens under its own root authorizes them by that root ([Attack-Surface-Apps-BOSS.md](../../runtime/components/addon/mr-boss/docs/security/Attack-Surface-Apps-BOSS.md)). Nothing stops an account from holding both `EXTERNAL_USER` and `BASIC_COMMS_USERS`: `EXTERNAL_USER` is a permission a group carries (`SecurityTypeData.xml`), and `BasicCommsSetupData.xml` has no deny for external users. mr-boss denies its own Comms root (`BOSS_COMMS`, `AUTHZT_DENY`) to its client group `BOSS_PROJECT_CLIENT`, which does not cover the framework's `/apps/BasicComms` mount. The bridge and text services never test `EXTERNAL_USER`: such a user texts only if a voice administrator granted them a number.
- **Screens by family.** `Inbox` (`Mail`, `Compose`, `MessageDetail`) and `Settings/MailAccounts` are the mail client ([Attack-Surface-Mail.md](Attack-Surface-Mail.md#mail-client)). `Chat` and `Panel/Chat` are chat ([Chat](#chat)). `Calls` with `Call`, `History`, `Recordings`, `Voicemail`, `Dialer` and `Queues`, and `Panel/Dialer`, are calls and the phone ([Call services](#call-services), [Call recording](#call-recording), [Voicemail](#voicemail), [SIP](#sip)). `Settings` holds `ChatApps`, `Phone`, `PhoneDevices` and `CallHandling` (below), beside `Index`, `Calls`, `Chat`, `Devices`, `Identities`, `Rules`, `OutOfOffice` and `TextBlocks`. `Home` and `Panel` are the other two subscreens.
- **Transitions.** The transitions answer JSON. The `Chat` and `Calls` transitions that read are `read-only`, most with `method="get"`; the searches the installed apps' pages post take a POST. The ones that change something (`send`, `upload`, `createRoom`, `addMembers`, `startCall`, `createCallLink` and the rest) take only a POST ([CSRF](Attack-Surface-Web.md#csrf)).
- **Services.** The transitions call `org.moqui.comms.*` (the component's screen services), `org.moqui.chat.ChatServices`, `org.moqui.chat.ChatBridgeServices`, `org.moqui.chat.ChatKeyServices` and `org.moqui.call.*`. The phone screens and the Chat screen's bridge transitions call their service with authorization disabled, each in its own transaction, and the service decides by the signed-in user. No REST resource names those services: the one `*.rest.xml` file in `runtime/components/base` (`tools/service/moqui.rest.xml`) has no `org.moqui.chat`, `org.moqui.call` or `org.moqui.comms` service. They are reached only where a screen transition, a socket (`/notws`, `/callws`), an XMPP session, a job or server code names them. A service's `allow-remote` attribute is not the control ([services and `allow-remote`](Attack-Surface-Web.md#services-and-allow-remote)).
- **The people search.** `org.moqui.comms.CommsServices.search#Users` answers the user id and the full name (or username) of every enabled account whose username or name has the term. It reads `UserAccount` with `disable-authz="true"`, at most 50 a call, and an empty term matches every account. It leaves out usernames that start with `_` and every `EXTERNAL_USER` account, and the users the apps' `chat-target` providers refuse (`ChatServices.get#RefusedUsers`, asked with `chat#Target`'s parameters; a provider that fails refuses them all); an external caller finds only the people of their own rooms. A [guarded account](../ai/Guarded-Accounts.md#people) (`GUARDED_ACCOUNT`) and somebody it shares no room with are refused each other here, in every other use of `get#RefusedUsers` and in calls (`chat/RoomReach.js`), unless a provider names the person in `allowedUserIdList`; who shares a room is read on the clock. With `purpose` `call` (the Calls pickers `Calls.xml`, `Calls/History.xml`, and `VoiceTransitions.xml`) it asks the `call-target` providers instead (plans/archive/Security-Review.md SEC-COM-01, fixed). A caller with authorization disabled is refused no one. mr-boss registers `ComposeServices.get#CallTarget` as its `chat-target`. It is behind the `searchUsers` transitions of `Chat`, `Calls`, `Calls/History` and `Settings/MailAccounts`, and of `template/VoiceTransitions.xml`. IronStone's own people search, `ironstone.shared.ChatterServices.search#Users` (Chatter mentions and followers, the share, member, reviewer and assignee drop-downs, the internal To), asks the same `chat-target` hook with the caller's authorization (it does find a project's client contact), and its `get#UserIdsParties` drops a refused id from the mentions and users a note, message, reply, edit or follower add names, as one that does not exist.
- **The dialer.** `Calls/Dialer` and `Panel/Dialer` include `dialerData`, `dialSearch` and `dialNumber` (`template/DialerTransitions.xml`), which reach `CallHandlingServices.get#DialerData`, `search#Dialable` and `VoiceServices.place#PhoneCall` (its checks are under [SIP](#sip)). `search#Dialable` asks the `recipient-source` providers for people with phone numbers. When no provider answers, it searches `UserAccount` by username and full name (a contains match on a term of 2 to 100 characters) and returns each enabled user that one of the deployment's numbers rings, with those numbers, at most 25. That fallback checks no group or permission and does not test `EXTERNAL_USER`. Of either, whom the asker may not call because of a [guarded account](../ai/Guarded-Accounts.md) (`get#RefusedUsers`, hook `call-target`) is left out.
- **Phone screens.** `Calls/Voicemail` (`voicemail`, `audio`, `mark`, `delete`, `restore`, `retryTranscript`, `callBack`) reaches `VoicemailServices` by `voicemailId`: a message of a box the user does not read is `notFound`. `Settings/Phone` (`settings`, `saveSettings`, `setPin`, `uploadGreeting`, `deleteGreeting`, `greeting`) acts on the user's own box only. `setPin` takes only a POST, with the PIN in its body; a request that carries `pin` in the query is refused (400 or 405). `secret_parameter` (`crates/moqui-core/src/context/identity.rs`), the one rule for what `ec.web.getRequestDetails`, the HTTP log's query and telemetry leave out, lists `password`, `secret`, `token`, `credential` and a few names, not `pin`, `ha1` or `response`, so a PIN someone puts in a query is kept in the HTTP log, though the request is refused. `ha1` and `response` are parameters of in-server services only. `Settings/PhoneDevices` (`devices`, `add`, `newPassword`, `remove`) reaches `SipDeviceServices`: a device that is not the user's is `notFound` unless the caller holds `VoiceAdmin`. `Settings/CallHandling` (`handling`, `change`) maps `op` to one of seven `CallHandlingServices` services through a fixed table; a rule, list or schedule of another user is `notFound`. `Calls/Queues` (`setStatus`) changes only the caller's own agent status.
- **Uploads and downloads.** Each download transition asks a service for a location by id, the service answers it only to a caller it allows, and `ec.web.sendResourceResponse` sends the file (`crates/moqui-core/src/web/mod.rs` `send_resource_response`). The content type comes from the stored file name. A user file is `private, no-store`. A file whose name has an active type (HTML, SVG, XML, JavaScript) is sent as an attachment even when inline is asked.
  - Chat files: `Chat/upload` and `Chat/attachment` ([Chat](#chat), its Files item).
  - Files sent in chunks: `Chat` and `Inbox/Compose` include `uploadChunk` (POST) and `uploadStatus` (GET) from `template/UploadTransitions.xml`, which call `org.moqui.edge.ClientSyncServices.upload#Chunk` and `get#UploadStatus`. An upload is found by the current user's id and `uploadId`, so a user reaches only their own. The limits are in [Chunked uploads](Attack-Surface-Files.md#chunked-uploads). An upload with no chunk for `client-sync@upload-expire-hours` (24) is removed by `clean#ClientUploads`.
  - Recordings: `Calls/Recordings` `recordingFile` ([Call recording](#call-recording)).
  - Voicemail audio and greetings: `Calls/Voicemail` `audio`, `Settings/Phone` `greeting` and `uploadGreeting` ([Voicemail](#voicemail)).
  - Prompts, hold music and ring group greetings: System › Voice, below.
  - Mail attachments: [Attack-Surface-Mail.md](Attack-Surface-Mail.md#message-display-and-files).
- **My devices' names.** `Settings/Devices` `peerNames` (Comms-Messaging phase 3) calls `ChatKeyServices.get#PeerNames`
  with up to 50 user ids: it answers the full name (or username) of those the caller's devices reach (the caller, and
  those sharing a room or a live call, ChatKeys.js `reachable`, the same reach as key queries and to-device sends), and
  leaves the others out with no error, so it names no one a verification could not come from.
- **The encryption default.** `Chat` `encryptionDefault` (Comms-Messaging phase 12) calls
  `ChatKeyServices.get#EncryptionDefault` with up to 50 user ids: one bit, whether a new room of the caller and them is
  end-to-end encrypted by default (every one has a crypto device in use). It names no device, count or date; a user an
  app's chat-target provider (or an external caller's reach) refuses, unknown or disabled counts as one with no device,
  after the same device query, so the time of the answer says no more; past an hour's limit of people for a user it answers false
  with `rateLimited`, counted atomically (a cache slot per person with `putIfAbsent`; per node unless a distributed cache
  factory is configured). A device Chat made by itself counts only once used on a later day or verified. `createDirect`
  and `createRoom` apply the same rule through `ChatScreenServices.create#ChatRoom` (`check#DevicesReady`, internal) when the caller gives no `encrypted`; the
  room made carries its label, so a default the server picked shows. With the bit goes what the caller is told those are
  called whom they may start a chat with (`names`, `WatchServices.get#UserNames`: nobody invisible or refused, and nobody past the
  hour's limit), so the head of the unsaved message says whom it goes to by the server's word and not by the link's.
- **Chat apps and app passwords.** `Settings/ChatApps` has the transitions `createXmppPassword` and `revokeAppPassword`, which call `org.moqui.impl.UserServices.create#UserAppPassword` and `revoke#UserAppPassword` for the session's user. `create#UserAppPassword` takes a `name` and a `scope` (`xmpp` here) and makes 20 characters from a 31-symbol alphabet. It stores the SHA-256 login key hash and the SCRAM-SHA-256 salt, iteration count, stored keys and server keys (`UserAppPassword.scram*`, fields not encrypted). It needs a sign-in in the last five minutes (`require#RecentAuth`; a refused form asks the user to confirm and sends again) and sets no expiry. The screen keeps the new password in the session attribute `newXmppPassword` until the screen is next rendered. The password is bound to XMPP: each protocol's login takes only a row made for it, or one made before scopes, which each takes (`login_app_password`, SEC-COM-21; [login, lockout and passwords](Attack-Surface-Web.md#login-lockout-and-passwords)). mr-boss `Commons/Settings/Sync.xml` calls the same services.
- **System › Voice.** `System/Voice` has eleven subscreens: `Status`, `Trunks`, `Numbers`, `CallerIds`, `Fraud`, `Emergency`, `Phones`, `RingGroups`, `Schedules`, `IvrMenus` and `Queues`. The screens are authorized by the System app's group (`SYSTEM_APP`, `ADMIN` always; [Attack-Surface-Admin.md](Attack-Surface-Admin.md)). Every service behind them refuses a caller without the `VoiceAdmin` permission with `notAllowed`; `VoiceSetupData.xml` gives the permission to `ADMIN`. The families are `VoiceServices` (trunks, phone numbers, caller ID grants, emergency locations, the voice policy, user settings, auth blocks, the status), `IvrServices` (menus, options, prompts, call target options), `CallQueueServices` (queues, their agents and audio) and `CallHandlingServices` (ring groups, their members, the shared schedules). A trunk's password is written only: `find#VoiceTrunks` answers `hasPassword`. Three transitions take an audio upload: `IvrMenus/uploadPrompt`, `Queues/uploadAudio` and `RingGroups/uploadGreeting`. Each file is at most 10 MB, is checked as WAV or Ogg Opus by its first 96 bytes, and is stored under `dbresource://moqui/call/prompt/menu/<ivrMenuId>/`, `dbresource://moqui/call/prompt/queue/<callQueueId>/` or `dbresource://moqui/call/voicemail/greeting/<voicemailBoxId>/`. No screen transition serves a prompt or hold music file (no screen names `get#IvrPromptAudio`). `RingGroups/greeting` serves a ring group's greeting to a voice administrator. The shared transitions `searchUsers` and `searchTargets` (`template/VoiceTransitions.xml`) read `UserAccount` with authorization disabled and check no permission of their own.
- **System › ChatBridges.** `System/ChatBridges` is authorized by the System app's group too. Its transitions are `setDisabled` (`ChatBridgeServices.store#Bridge`, with `chatBridgeId` and `disabled` only), `retryDelivery`, `replayRefused` (`replay#RefusedWebhooks`), and nine for the mesh radios: what a radio is and may send, its test, clock, position and room, and the key it is known by (keep, give, forget). The services check `ChatBridgeAdmin` themselves ([Chat bridges](#chat-bridges)).

## Chat

`org.moqui.chat.ChatServices` (`runtime/components/base/framework/service/org/moqui/chat/ChatServices.xml`) holds rooms, members, messages, files, polls, read markers and presence. It is reached from the BasicComms `Chat` screen, from the root chat transitions, the `/ChatKeys` transitions and `/notws` ([Attack-Surface-Routes.md](Attack-Surface-Routes.md)), from XMPP sessions ([XMPP](#xmpp)) and from bridges ([Chat bridges](#chat-bridges)).

- **Who reaches a room.** Entity filters do not apply to `moqui.chat.*`, so each service that takes a `chatRoomId` asks `get#RoomAccess` for the current user. It answers yes for a current member (a direct room's members always), for any user when the room's visibility is `CrvUsers`, and for a record room when the theme's `STRT_RECORD_VISIBLE_SERVICE` answers yes for the user. A room the user cannot reach is "not found". A room whose talk should stay with its members is best made members-only from the start. An external user (`EXTERNAL_USER`) reaches no room bound to a record and no public room they are not a member of. Where an application says that there are no public rooms (`check#PublicRooms`, mr-mantle for a household's request, for who is here only at home and for a household's room), `CrvUsers` opens none, none is listed or searched, and none is made or set.
- **Roles.** Members post, react, pin, and edit or delete their own messages. Moderators and owners delete others' messages and change members. Owners change visibility and archive. The user who makes a room is its owner.
- **Members.** A member adds an enabled account to a room that is not direct (`add#Member`), and a user starts a direct room with one (`create#Room`), only when the apps' `chat-target` providers do not refuse it; a refused user is answered "User X not found", as one that does not exist, and an external user reaches only the people of their own rooms. A public room's mention of a non-member asks the same hook. A provider runs as its app by the user's own grant of the app, with that grant's entity filters, never by an inheritable grant of its caller: `add#Member` and `send#Message` are XMPP client services that `ALL_USERS` may always run (`XmppSecurityData.xml`), and under that grant mr-boss's `get#CallTarget` read every organization's people and answered no one as refused (DC-UI-043, fixed in `screen/shell.rs` `run_in_app`). The account added is not asked. Calls ask the apps' `call-target` providers ([SIP](#sip)).
- **Acting as another user.** A parameter that names another user or actor (`get#RoomAccess.userId`, `send#Message.senderUserId` and `senderActorId`, `signal#Typing.userId`, `set#UserStatus.userId`, `get#UnreadCounts.userId`) is taken only when `ec.artifactExecution.authzDisabled()` is true. `create#Room` skips the record visibility check when authorization is disabled. The root transitions (`/setUserStatus`, `/chatTyping`, `/chatUnread`), the Chat screen's bridge transitions and `/notws` call chat services with authorization disabled; each builds its parameters from named fields and passes no `userId`.
- **Message bodies.** A body is `allow-html="safe"` and at most 65,536 characters; an encrypted room's ciphertext is at most 131,072. `clientRef` matches `^[A-Za-z0-9_.:-]{1,64}$`. The cleaner is ammonia's defaults plus three `span` attributes (`crates/moqui-lib/src/safe_html.rs`). `send#Message`, `edit#Message` and a forward's copy clean the body with `moqui_lib::safe_html::clean_chat` (`StringUtilities.cleanChatHtml`): an `img` keeps its `src` only when it is `/richTextImage/<id>`, any other image loses it, and an image with no `src` is no body. The client matches: in an encrypted room `moqui.chat.clean` (a DOMPurify hook), and for a plain room's stored body and a forward `moqui.chat.ownImages`, drop any other image source, so a message stored before shows none (SEC-COM-02, fixed). The Chat screen shows the cleaned body with `v-html`; the default `Content-Security-Policy` of a screen render has no `img-src`.
- **Agent members.** `add#Member` and `set#MemberRole` take an `agentRef`, a service name, from a moderator or owner of the room, only when it is one of `chat@agent-entry-services` (default `org.moqui.agent.AgentServices.handle#ChatMessage` and `org.moqui.agent.RemoteAgentServices.deliver#ChatTurn`, a remote member's wake: [Attack-Surface-AI](Attack-Surface-AI.md#mcp)). `deliver#AgentMessage` then calls the named service for each message of the room. The BasicComms `addMembers` and `setRole` transitions pass no `agentRef`. No agent comes into a room with a guarded account (`check#AgentMembers`), and one that is there does nothing ([Guarded accounts](../ai/Guarded-Accounts.md)). `send#Message` registers `deliver#AgentMessage` to run once its transaction commits (`registerOnCommit`), checked when it is registered as a call of the current user. The worker makes a fresh context, signs in that user and runs the call with authorization on, and only while the user, the service and the grant that allowed it are the ones it was registered with (`crates/moqui-core/src/service/queued_authz.rs` `Caller`, `Proof`). It runs with authorization disabled only when there was no user (a bridge's inbound message has none) and authorization was off already, or in an install's data load. The agent's own posts, cards and typing name the agent as their sender (`senderUserId`, `userId`), for which the engine alone disables authorization (`crates/moqui-llm/src/chat.rs` `chat_call`). A message that came through a bridge (a radio's line, posted as its user) starts no agent and wakes no remote member (`through_bridge` in `crates/moqui-llm/src/chat.rs`); from a radio only `assist` does, under its own checks.
- **Record rooms.** `ChatScreenServices.lookup#Records` passes the request's `recordEntityName` and `recordId` untouched to the apps' `record-lookup` providers and reads back what they answer; the framework does not use them as entity names. `find#RecordRoom` uses the provider's `entity` when the record is visible, else the request's own string, as the room's key, and refuses a record a provider says is not visible; with no provider answer it calls `create#Room` with the caller's string. mr-boss's provider hands the name to `ironstone.shared.ChatterServices.get#RecordInfo`, which calls `mantle.party.CommunicationServices.get#RecordLinkInfo`; that takes only a record type registered as a `mantle.record.RecordLinkType` row, a fixed list Mantle and the apps seed, and answers any other entity name as not a record type (mr-mantle `party/CommunicationServices.xml`, [Record visibility](../../runtime/components/addon/mr-boss/docs/security/Attack-Surface-Apps-BOSS.md#row-isolation)).
- **Files.** A member who may post uploads a file with the Chat screen's `upload` transition (`ChatScreenServices.upload#ChatFiles`, then `ChatServices.upload#Attachment` for each file in its own transaction). The file is kept at `dbresource://chat/<chatRoomId>/<chatAttachmentId>/<name>` (`chat@attachment-root` names another root). The name is the last path segment with control characters removed, at most 200 characters. The content type is the one the client declared. The service refuses a file over `chat@attachment-max-bytes` and a user's uploads over `chat@attachment-daily-bytes` in 24 hours. A file sent in chunks is at most 25 MB. A file never sent with a message is removed after 24 hours (`clean#PendingAttachments`). Files, XMPP uploads and the media of bridges are scanned for malware when the server has a scanner ([The malware scan](Attack-Surface-Files.md#the-malware-scan)). In an encrypted room the file is kept as `encrypted`, `application/octet-stream`, which no scanner reads. `send#Message` takes only files of that room that the sender uploaded and that no message has yet. The `attachment` transition (GET, `chatAttachmentId`) reads through `get#Attachment`: the room must be readable by the caller at the time of the read, and a file not yet sent is given only to its uploader. The file is sent as an attachment, or inline when `inline=true` and the stored type is png, jpeg, gif or webp. A file whose name has an active type is never inline.
- **Link previews.** After a message or its edit commits, `fetch#LinkPreviews` (`authenticate="anonymous-all"`, registered on commit by `queue#LinkPreviews`) makes the server fetch up to 3 links of the body, so any user who can post makes the server send requests. The request, its address guard and its limits are a row in [Attack-Surface-Outbound.md](Attack-Surface-Outbound.md#requests-the-server-makes). No picture is fetched. A preview is cached in `ChatLinkPreview` for 24 hours (1 hour when it failed), by the SHA-256 of the URL. Previews are off when `chat@link-previews` is `false`, when the sender's preference `CHAT_LINK_PREVIEWS` is `N`, in an encrypted room, and for a bridge's external actor. A sender has the links of `chat@link-previews-per-day` (500) messages and edits a day read; past it a message goes without previews.
- **Presence.** `get#UserStatuses` (`authenticate="false"`, reached from `/userStatuses` with authorization disabled) answers, for up to 500 user ids of the caller's choice, each user's presence, status text, emoji, clear-at time, `inCall` and `lastActiveDate`. It checks no shared room. An account from outside (`ec.user.isOutsideAccount()`: it holds `EXTERNAL_USER`, or is in no group besides `ALL_USERS`, as a customer who registered) gets only its own, and the `userStatus` pushes of others do not go to it (`without_external` in `crates/moqui-core/src/service/chat.rs`). What the server publishes of a user is read whole, by a script no service offers (`UserStatuses.js`), whoever's request it runs in. An id with no `UserStatus` row is answered as offline, the same as an id that is no account. Another user who is offline, or invisible, is answered with no `lastActiveDate` and `inCall` false, and the `userStatus` push to co-members carries `inCall` false for them (SEC-COM-06). The status text and emoji are still answered.
- **Pushes.** Chat pushes are notifications that are not persisted, on the topics `chatRoom:<chatRoomId>` (to the room's member users), `chatUser:<userId>` and `userStatus` (to the user's room co-members). A `/notws` topic is only a filter: a notification is queued on the sockets of the users its `ROUTE_USER_IDS` name, so following another user's `chatRoom:<id>`, `chatUser:<userId>` or `rtc:<callSessionId>` topic delivers nothing. The topics a socket follows and the length of a topic command are bounded (`MAX_TOPICS` and `MAX_TOPIC_COMMAND` in `notws.rs`); what is past them is left out, and logged once a socket.
- **Device pushes** (plans/archive/Comms-Messaging.md §7; `service/chat_push.rs`, `ChatPushServices.xml`). A message pushes to the devices of the room's members, and of a user it mentions who may read the room, by the room's level; no service takes a recipient from the caller (`append#Event` writes the job, `run#ChatPush`, `queue#ReadClear` and `filter#RingUsers` are `allow-remote="false"`). Each push is encrypted to its device's keys (RFC 8291) for every provider; the push service sees the device's token or endpoint, the time, a collapse key or Topic (an HMAC, keyed by `push/web@vapid-key`, of the registration, the room and the kind: no room id, and no link between two users' pushes of a room) and, for FCM, the registration id. A device that moves to another user drops what waits for it, and a send checks the device's user. An encrypted room's push has the room's name and the sender's name, never text; a user whose `CHAT_NOTIFY_PREVIEW` is N gets no snippet. An FCM device that gave no keys gets `{kind, pushId}` only for a chat push; a notification to it keeps its kind, topic and tag only, and a call's ring goes to Google as it was, with `callSessionId`, `chatRoomId` and `caller` readable (`fcm.rs`). The collapse key of a notification, a ring or a SIM bridge's send by FCM is such an HMAC too, of the registration and the tag or bridge. By default a plain room's push carries a snippet of the body (140 characters), the room name and the sender, which a locked device may show; only `CHAT_NOTIFY_PREVIEW` `N` removes the snippet. The payload is written to `PushOutbox.payloadJson` (not an encrypted field) when the job is worked and kept until 7 days after the push is done. A deleted message is left out only when the payload is written: `fan_out_job` keeps, of a message's recipients, only users whose account may still sign in (`signing_in`: not disabled for good, not past its `terminateDate`). At the send the worker checks the time to live (4 weeks), the read marker, that the device is enabled and still the user's, and a native device's key, and drops a push written 30 seconds or more before when its event is redacted, its user left a room that is not direct, or its account may not sign in (`gone_since_queued`), so a push held by do not disturb or waiting on its push service does not outlive those. Retention does not name `PushOutbox`. One thread a node (`moqui-chat-push`) sends all chat pushes one after another, up to 500 a round, each a blocking POST with a 3 second timeout for the whole request (a Web Push or UnifiedPush one), internal addresses refused and no redirects (one exception, for test and development runs only: `push/web@allow-loopback`, false by default and refused on a production instance with an error in the log, lets a push go to a push service on this host's own loopback, `localhost` posted to 127.0.0.1 with no resolver and no proxy; any other internal address stays refused); a 2xx answer is delivered, and an endpoint that never answers is tried a limited number of times. A Web Push or UnifiedPush answer that comes late counts as a failure of its endpoint though delivered, so one that is late again and again is disabled as one that fails is (`PushTransport::slow_after`); storing the endpoint again keeps its failures, and one disabled for them stays disabled (`keep_failures`), so the browser ends its subscription and subscribes again for a new endpoint (`WebrootPush.js` `subscribeAgain`); and each recipient's pushes take a limited part of a round: the rest of that user's are put off to the next round and the pushes due are read again, so a user with many old pushes does not hold everyone else's (`PushTransport::user_round_budget`, `UserBudget`, `put_off`) (plans/archive/Security-Review-Medium.md SEC-COM-81). `store#WebPushSubscription` (`POST /WebPush/store`, any signed-in user) makes a row for each new endpoint (https with a host and no user part, 4,096 characters at most) and, as `register#PushDevice` does, keeps at most `push/web@max-subscriptions` of a user's active, browsers and UnifiedPush apps together, deleting the longest unregistered past it (`cap_subscriptions`, SEC-COM-81), so a user's stored endpoints still decide where the server posts for each message of their rooms, within that number; a user's browser subscriptions are removed at logout, with a session that is ended (a password change ends every session but the one that changed it, `revoke#Sessions` and `end#UserVisit` those named, `revoke#AllAccess` all but the asking one's, and `session-config` `absolute-hours` and `max-per-user` those they end; `forget_sessions` in `web_push.rs`; a session with a new id after a re-authentication goes on with its own, one that only timed out keeps its own, and a browser that signed in again stores it for the session it has now), and by `forget#UserWebPush` when the account is disabled for good or terminated (the entity ECA `UserAccountWebPushEnds`; a lockout is left alone) and when `revoke#AccountAccess` or `revoke#OwnAccess` ends the sessions. `register#PushDevice` (`/qapps/registerClientPush`, a signed-in app holding a live device key of the user) holds a device key to one row; with provider `unifiedpush` its `token` is an https endpoint the server posts to in the same way. A VAPID token goes to whatever host an endpoint names, for UnifiedPush too when the key is set. `send#TestPush` (`/qapps/testClientPush`) queues a push for the caller's own device or the endpoint the caller names, limited in rate for the user, whichever device asks (SEC-COM-81). `ack#Push` (`/qapps/ackClientPush`) counts only the caller's own push or device. `find#PushHealth` (System, Push Health) needs `PushHealthAdmin` (ADMIN) and returns no endpoint or key. A user's do not disturb allowed list (`store#DndAllowed`) is the user's own preference; it lets the people on it ring the user's phones through do not disturb.

## Call services

`org.moqui.call.CallServices` (logic in `runtime/components/base/framework/service/org/moqui/call/Calls.js`) are reached from the BasicComms `Calls` screens and from `/notws` and `/callws`.

- **Who sees a call.** A user sees a call they are a participant of and were not removed from, a meeting whose call link they own, and a group call of a room they are a current member of (not a direct or phone call). Any other call is "not found". Someone who leaves a room or is taken out of it (`remove#Member`) is out of its group calls and meetings that go on once that commits (`leave#RoomCalls`): their legs close, they hear no more of the call's state, and they join again only as a member of the room again; the owner of the meeting's call link stays.
- **A room's call.** `get#RoomCalls` (the `roomCalls` transition, 100 ids at most) answers that a call goes on in a room, its id, since when and how many are in it, to who may join it by the rule above, and for no call to the room's current members; an external user has nothing of a record's room. Every other id is left out of the answer, a room that is not there and one that is not the user's alike; the service starts from the user's own member and participant rows and reads neither the room nor its calls for any other id, so the time does not tell them apart. The push of the same (`roomCall` on `chatUser:<userId>`, `send#RoomCall`, internal) goes to the same people by a query of its own over the room's members, without those who have the room in Spam & blocked. Neither names anyone. `start#Call` for a room locks the room's row, so two starts at once make one call, and refuses (`notAllowed`) who may not join the call that goes on there, as one its host removed. With `quiet` it asks and rings nobody but the one who starts it. The room's line of the call names who began it, for the members of the room, and who was in it has a row of it in their history. Without `quiet`, for a room whose quiet call goes on, it rings the members who are not in it, but those who blocked the caller and those the host removed, and the call is quiet no more, so nobody rings the room by it again. A room with `ChatRoom.callMembersOnly` takes nobody into its call but its current members: `addParticipant`, `mergeCalls` and `create#CallLink` are refused `notAllowed`, a link the room has does not lead into its call, and a participant who is no member sees the call no longer (`membersOnly` in `Calls.js`). The view's `roomName` is for a member of the room alone, and in a record's room for no external user, who may have a member row there.
- **Transitions of a call in other screens.** `basic-comms/template/CallTransitions.xml` is a library: a screen that includes `startCall`, `joinCall` and the others opens them to whom it is open, without Comms; `startCall`, `addParticipant` and `transferCall` reach people and phone numbers outside a room, `searchUsers` runs with the screen's own authorization. Each runs its service with authorization off and as the signed-in user, whose part in the call the service checks; the including screen checks that the room and the call are the ones it is for.
- **Binding a leg.** `bind#Connection` needs the leg to be the caller's, in that call, admitted and answered. The ICE servers go to an admitted participant with an answered leg.
- **Several tabs of one user.** A page says its browser tab's random id (`tab`: 8 to 32 hexadecimal digits, else none) in `start#Call`, `answer#Call`, `join#Call` and `move#Call`, in the request's body. The id is kept in `CallLeg.tabId` while the leg is open, is in no view, push or log, and is no credential: it chooses only among the caller's own legs. Who sees the call is told its first four digits, and only of a participant with more than one answered browser leg, so that the others know the person has two pages in the call and nothing more. A tab is never answered with the leg of another tab, so one page does not take the connection of another. A user has four browser legs in a call at most (`MAX_TABS`). `remove#Participant` closes all legs of the person, and a withdrawal of consent to a recording or a kept transcript is the person's in every tab. So is an acknowledgement, for a browser leg of the same participant only and while one it was given for is in the call (`partyAnswer`): never for another person, a phone, or somebody who left and came back.
- **Typing in several tabs.** `signal#Typing` takes the same `tab`. Those who are told that a user types (the room's members but those who blocked them) are told the first four digits of the tabs only while the user types in two or more: that tells them that the user types in more than one tab, and nothing of who has the room open. The user's own tabs hear of each. Which tabs type is held for ten seconds at most in the cache `moqui.chat.typing.tabs`, by those four digits; no message carries any of it.
- **Another screen's transitions.** A page may send a call's requests to another screen's transitions than the Comms app's (`moqui.call.join`'s `through`), whose
  access then applies. The page takes only a path of its own server, as the requests carry the session token, and checks the
  one it kept for the tab (`sessionStorage`) again as it reads it.
- **Hosts and guests.** Only a call's host or the link's owner removes a participant. Someone with an answered leg in the call, or the owner of the link the guest came by, admits or denies a waiting guest.
- **Call links.** A call link belongs to its maker (`create#CallLink`; with a room, only one the user may post in). A guarded account makes one, a room's invite link and a live location's guest link only with `allowLinks` of its policy (`agent/AccountPolicy.js`); one made before the switch was turned off stays until it ends. It lasts 1 hour to 90 days, a week by default. `find#CallLinks`, `revoke#CallLink` and `open#CallLink` act on the caller's own links. A link of a room leads into the call that goes on there (not a direct or phone call) while its owner may post in the room (`Calls.js` `linkCall`). That gives its owner no more than a member has: they are no host of it, and its guests wait in the lobby whatever the link's policy unless the owner is in the call. The owner's leaving the room takes those guests out.

## Call links

`/call/<token>` is a call link's guest page. Its token is 32 random characters; only its hash is stored. The token is
refused once the link is revoked or expired, and while its owner's account is disabled for good or past its end date; a
guest's credential then works nowhere either. After a guest was removed from a meeting or turned away, each later guest of
it waits in the lobby whatever the link's policy (`Calls.js` `straightIn`); nothing tells one guest from another, so the
same person may ask again under any name. The page's transitions are `joinGuest`, `guestState`, `iceServers`,
`recordingState`, `ackRecording`, `withdrawRecording`, `ackTranscript`, `withdrawTranscript`, `boardFile`,
`uploadBoardFile` and `leaveGuest`, all
without the session token. `joinGuest` takes a name of up to 60 characters and gives a 40-character credential that
lasts 4 hours (hash kept). basic-comms declares a per-client rate limit for it (`call-guest`: `POST /call/*/joinGuest`), which applies only while per-client web protection is on (`webapp-list/webapp[webroot]@trusted-proxies` set, or
`webapp-list/webapp[webroot]/web-protection@enabled` `true`; [Web protection](Attack-Surface-Web.md#web-protection)). On the default conf `joinGuest`
has no per-client limit.

- A guest's credential authorizes signaling and board collaboration for their own call on `GET /callws`. The guest page never puts it in a URL.
  `guestState`, `iceServers` and `recordingState` are `read-only` and take only a POST, so the credential goes in the
  body; a GET with it in the address is a 405. A wrong credential is not counted as
  a failed login.
- Each transition but `joinGuest` and `leaveGuest` checks the token again with `check#CallLinkToken` before it reads the
  credential.
- The route's context gives any holder of the token the link's name, its owner's name, the policy, whether it has
  video, whether it is encrypted, and whether a meeting going on is being recorded.
- `joinGuest` starts the link's meeting when none is going and the link's room has no call, on the first live media node, as a
  call started by the link's owner. Each join makes a `CallGuest`, a `CallParticipant` and a `CallLeg`, and pushes the guest's name to the
  people in the call and to the link's owner.
- A meeting takes at most 50 guests with an open guest leg, waiting or in the call (`callFull`). A guest who leaves,
  whose credential runs out or whose offered leg times out no longer counts (SEC-COM-05). A link takes at most
  `calls@guest-joins-per-minute` joins a minute whatever the client (`tooManyJoins`).
- `/callws` limits the sockets on a node that have not yet sent a credential, in all and from one client address, and
  closes each soon (SEC-COM-04). Another socket is answered 503. A socket refused for its first frame (none,
  not a credential, or one that does not work) counts as a failed sign-in of its client for web protection.
- A leg, a guest's or a member's, has a limit on its joins and on the offers, answers, candidates, tracks and layer choices
  it sends in a minute (`JOINS_A_MINUTE` and `MEDIA_FRAMES_A_MINUTE`); what a person's pages together join and leave is bounded too, whatever legs they name
  (`USER_JOINS_A_MINUTE` and `USER_LEAVES_A_MINUTE` in `notws/rtc.rs`). Each count is of the person who sends, so one
  person's use takes nothing of another's, and past it they are answered `rateLimited`. The media node keeps a
  bounded number of candidates and layer choices of a leg, and a guest's credential has a bounded number of sockets on a node
  (`MAX_GUEST_SOCKETS`): the oldest closes for a new one.
- `guestState` shows a waiting guest nothing but their admission. Once admitted, a guest sees the names of those in the
  call. They never see the room, its members or its history.
- A guest leg can negotiate media only once admitted (`bind#GuestConnection`).
- Revoking the link, or removing or denying the guest, ends the credential and closes the guest's legs.
- A link made end-to-end encrypted (W8) takes no guest (`encryptedNoGuests`): a guest has no crypto device. The page says
  so from the token's route context (`encrypted`).

### Presentation and meeting boards

Stage requests (`ask`, `take`, `approve`, `lower`, `stop`, `inkMode`, `inkSurface`) use the admitted participant and current bound leg. A non-host cannot take the stage from a host. Ink applies only to a screen stage. Its drawing mode controls who may send a stroke or pin one. A host or the presenter may clear it. A snapshot request is taken only from one the drawing mode lets draw, and goes to the presenter's page, which asks its user when someone else asked. The stage legs receive carries no request's board id. The SFU marks guest recipients at every join. During a follow presentation only these recipients receive the screen video.

A signed-in local web leg gets the `member_screen` flag at bind. The socket tracks the presenter from stage revisions (`note_stage`). Before spending the rate allowance or resolving a screen, it checks both flags for `follow/navigate` and `follow/locate`. A location update changes the section, dialog or pointer on the last resolved screen. `catchUp` asks for the latest position. For a call spanning media nodes, a leg node forwards the follow frame to the origin, which relays it to the other leg nodes. Each delivers it only to eligible member pages. The page quietly drops refusals marked `follow:true`, including `followRate`. A follower receives permitted identifiers declared by the screen or a read-only transition, including name values such as `userName`. A member can therefore receive the name even when their own session lacks permission to open the destination.

A collaboration join for a meeting board binds the page to the meeting, leg and actor. Reads, edits and outgoing frames use that room’s in-memory grant. Call and membership changes publish `collab-recheck` after commit, prompting a check on the next tick. The periodic check asks again every ten seconds. A socket has an allowance of updates and of awareness messages. After some excess updates in a row, one removes that socket’s clients from the document.

A board's picture on another page (`moqui.board`) is no way in of its own: it reads the board screen's `board` and `image` transitions or joins the board's room as any editor does, with the same checks, and is taken down on the room's 403. The page sends no update and no pointer from it.

A board element that runs a page (`iframe`, `embeddable`, a magic frame) or carries generated HTML (`customData.generationData`) is refused by the codec and dropped by the page, and an update may set only the background and grid. An element's link is a web address, `mailto:` or a path of this server: the codec refuses an update with another, a saved scene's is left out as it is read, and the page sends none. A `.excalidraw` file added to a board is another person's text: the page copies only the known fields of each element, each held to its type and bounds, gives new ids, keeps only `http`, `https`, `mailto` and this server's own links, uploads its pictures as any other, and refuses a drawing too large for the server to save or for a browser to draw (`sceneParts` and `sceneCost` in `WebrootWhiteboard.js`; a line is measured by its points, never by the sides the file states). The codec checks the update as every other. `removeImages` (POST) takes away uploads that an Add did not use: only for a user who may change the board (`get#CollabBoard` `canEdit`), only files of that board by exact name, and never one the board shows now, a preview or a meeting's capture. `imageRoom` answers a reader of the board how many images and bytes it takes more. Guests get no other editor's user id; a presence's name and followed leg are the server's. A board's SVG previews are attachments served as `image/svg+xml` with an attachment disposition and the sandboxing CSP, shown only through `<img>`.

The guest page’s POST transitions `boardFile` and `uploadBoardFile` check the link token against the guest credential’s link, then require a live board grant with view or edit access respectively. Revoking a link ends its guest credentials and schedules the grant recheck. A replacement link uses a new token.

The Assist presenter's call tab binds a `CltBrowser` leg of the profile's chat user, an agent member of the room; it is
publish-only at the media node (its own leg named as `screen_of`), never a person in the call, and refused in an
end-to-end encrypted call. Its stage kind `browser` is set only by `present#BrowserLeg` (internal, after a host started
the presenter), and takes follow frames from that leg alone. While the host has not let guests watch, the SFU keeps the
presenter's screen from guest recipients (`set_members_screen_only`, checked where guest screens are gated): a guest
is offered the track and sent no media, so turning guests on needs no new negotiation. The `presenter` notice reaches
every leg, guests included, so it carries the banner's state and the directors' user ids only; the requests, their
requesters, the act log and the content tab's page are `get#PresenterPanel`'s, for the call's hosts and the directors
still admitted to it.

## Call captions

Call captions (W6, [WebRTC](../interfaces/WebRTC.md#captions)) send call audio out to a speech provider, so they are off
unless `calls/captions@enabled` is `true`. `start#Captions` and `stop#Captions` (the Calls screen's `startCaptions`,
`stopCaptions`) need a signed-in user with an answered leg in the call; anyone else gets `notFound`. An `EXTERNAL_USER`
turns on neither captions nor Assist or a transcript, which need them (`notAllowed`), and reads those others turned on. Nobody turns
them on while a [guarded account](../ai/Guarded-Accounts.md) without `allowAgentsAround` is in the call (`guardedInCall`), and they stop when one
joins, somebody in the call becomes one, or the switch is turned off. A guarded account turns none on, whatever it is allowed. An end-to-end
encrypted call is refused. Every leg, a late joiner's and a guest's too, gets the notice naming the provider before its
audio is captioned. The provider is the `transcribe-live` model binding, else the `transcribe` one, reached through
`moqui-llm`'s address guard (a private address needs `allow-private-network`), or a model on the built-in engine's
`local` endpoint, where the audio stays in the server's process; either is counted against the quota of the user who turned captions on, and kept
as an `LlmCall`. No screen transition names `org.moqui.call.SpeechServices.transcribe#Audio` or `get#SpeechProvider`:
other services call them (captions, voicemail transcription, mr-mantle's process checks;
[services and `allow-remote`](Attack-Surface-Web.md#services-and-allow-remote)).
`transcribe#Audio` reads any `audioLocation` it is given, so its caller decides what may be sent out. Captions are not
stored unless `calls/captions@store` is `true`.
`transcribe#CaptionAudio` takes only a participant of the call as the quota's user, caps a chunk at 4 MiB, and as
`_edge_` takes only a call whose media is on the edge node. Each caption goes to every leg of the room, a guest's too,
as `{rtc: 'caption', leg, participant, name, seq, text}`; the text is the provider's answer, trimmed only
(`crates/moqui-host/src/rtc/captions.rs`). Caption jobs run on the service pool and take only a part of its workers for all calls
of the node. The captions thread decodes every browser's Opus with moqui-audio's decoder, which checks each packet and catches a panic. A stored caption is a
`CallTranscript` row with `callSessionId` and `callLegId` and no `callRecordingId` (`store#CallTranscript`, which takes
only a leg of that call). Only a kept transcript's services read them, and only those tagged for it (below): a caption
kept by `calls/captions@store` alone is read by no service. `expire#Recordings` deletes a live caption (no recording,
no voicemail, no voice note) older
than `calls/captions@retention-days` (30; 0 keeps them); other `CallTranscript` rows are deleted by `callRecordingId`
(a recording's) and by `voicemailId`. The call's participants have no reader of them; the notice of the captions says that the
text is kept, and for how many days. A reader of the entity (the database, entity
REST for `ADMIN`) reaches them. `stop#Captions` is refused with `captionsOff` once `calls/captions@enabled` is turned
off, so captions already on then stop only with the call.

**Transcripts** ([Call recording, Transcripts](../interfaces/Call-Recording.md#transcripts),
plans/archive/Machine-Learning.md §2.9). `start#CallTranscript` and `stop#CallTranscript` (the Calls screen's
`startCallTranscript`, `stopCallTranscript`) are an admitted host's only, past every captions refusal (an encrypted call
is `encrypted`); `set#RoomCallTranscript` a room's owner's or moderator's, refused for a room whose calls are encrypted.
While one is kept the media node stores each caption, with the notice to every leg that the call's hosts keep it.
`store#CallTranscript` holds the policy on the server for each caption: it is the transcript's (`transcriptStartedDate`)
only while the transcript is kept and not paused and that leg was noticed, has not withdrawn (a withdrawal on another
leg of its participant or phone number counts) and, under `calls/transcript@ack-required`, acknowledged, so neither a
media node that missed a `keep: false` nor `calls/captions@store` puts a leg's words in a transcript against its answer.
`ack#TranscriptNotice` and `withdraw#TranscriptConsent` are `anonymous-all`: a signed-in user's own answered leg, or a
guest's by its page's credential (`get#GuestState`, admitted only; CallGuest's
`ackTranscript`, `withdrawTranscript` check the link token first); anyone else gets `notFound`. `ack#LegTranscriptNotice`
is internal (a phone's DTMF), and one 1 answers only the notice the phone heard last. The tagged rows are read only by
`get#TranscriptDocument`, `get#TranscriptOptions` and `save#Transcript` (`CallTranscriptServices`, the Calls and
Recordings screens' `transcriptOptions`, `saveTranscript`), for the call's hosts (admitted hosts and the call link's
owner), during the call or after it (`get#Call`'s `transcriptSavable`, History's Transcript); a recording's
(`transcribe#Recording`, a job of the transcripts' drain run as its requester; `claim#`, `run#RecordingTranscript`
internal, `drain#RecordingTranscripts` only with authorization disabled) for whoever may play it; a file's
(`transcribe#File`) for whoever may view it (`get#DriveAccess`), or a video of HOME's Media (`mediaItemId`) for who may
give it to a model (mr-mantle's `get#VideoForAssist`: their own library or their household's, never through a share; asked
at the request and again as the job runs), as a job of the files' transcripts' drain run as its
requester (`claim#`, `run#FileTranscript` and `note#FileTranscriptProgress` internal, `drain#FileTranscripts` only with
authorization disabled), one waiting or running for a user (`transcribeRunning`, counted under a lock on their
account row); anyone else gets `notFound`, and a file job (`get#`, `discard#FileTranscript`, a save from it) is its
requester's alone. A file not WAV or Ogg Opus goes to the media helper through `SpeechServices.prepare#SpeechAudio`
(internal, `phone-wav` at 16 kHz into `runtime/tmp/speech-audio`, removed after); what speech to text reads into memory is held to
`calls/transcript@max-file-mb` by the file's stat, its type told from its first bytes. A save writes only where the
caller may write (`update#WikiPage`, `save#Text`, each checking it; a `saveDriveId` the caller may not write is
`notFound` before any of its paths is probed), by default the caller's private notes space and personal drive, which
`get#TranscriptOptions` names without making. A file's transcript document stays on its job (`CallFileTranscript`,
never sent to the browser) until `save#Transcript` takes it (`fileTranscriptId`, the caller's own job, then deleted),
the caller discards it, or `calls/transcript@file-job-days` after it ended (`expire#FileTranscripts`, hourly). A summary
goes to the `summarize` binding only when asked, and to a model that is not local only after the dialog said so
(`summaryNoticeSeen`, else `summaryNotLocal`).

**Assist looks at a shared screen** ([Assist](../ai/Assist.md#a-shared-screen)) only at a request of someone who may ask it in
the call, and only while an admitted host lets it (`set#CallAssistLook`, off by default) and the sharer has not said no
(`change#CallStage` `assistLook`: each person sets only their own, kept on their `CallParticipant` for the whole call). The picture comes from the sharer's page
(`answer#AssistLook`), so nobody's media is decoded on the server. It is taken once, for the request the run waits on,
from the user of the leg that was asked; the share must still be the same one, and everything else is checked again. All
other answers read the same (`taken` false). The body is an image of at most `assist@max-attachment-bytes`, drawn again by the
bounded image code. A guest's and a phone's share, and any end-to-end encrypted call, are refused. The sharer's page checks
its own user's no before and after it draws, so a server that asks anyway gets nothing. Every leg is told of each picture.

**Assist watches a call** ([Assist](../ai/Assist.md#watching-a-call)) only while an admitted host lets it (`set#CallAssistWatch`,
off by default) and it talks with a director. The server gives the media node the legs that may be watched: of people signed in, on
a web page, who did not refuse (`allow#CallAssistWatch`, each for themselves alone). The node asks one page at a time, and takes a
picture (`assistPicture`, `crates/moqui-host/src/rtc/watch.rs`) only from the leg it asked, of what it asked for, a JPEG of at most
90 KB, two a second at most. The node does not decode it: the engine's helper does, as any picture for a model there. It is kept
nowhere and leaves the server for no outside model. What the model makes of it is a request like any other in a call, with the
rights of the one it talks with, checked again.

**Assist in calls** ([Assist](../ai/Assist.md#assist-in-calls)) listens through captions. Only an admitted host turns
it on or off (`start#CallAssist`, `stop#CallAssist`) and switches members on (`set#CallAssistDirector`: a
signed-in, admitted member only, never a guest or an agent); turning it on adds Assist's chat user to the call's room as
an agent member as the host (the room's rules decide), taken out again when Assist goes off if it was not a member
before, and its voice as an agent leg, and the captions' notice to every leg says Assist is listening (a phone hears the
captions' notice again). Assist goes off when that leg leaves the call, however it does. The media node hands what
each leg said to the internal `hear#CallAssist`, which starts a run only for an answered, non-agent leg of a director (a
host, a switched-on member, or with a presenter the presenter's directors) whose words begin with their own assistant's
name, as that director, on the chat surface in the call's room: their permissions, `AgentUse`, quota and approvals hold
(a write waits for an approval card in the chat, decided as chat cards are). **The answer's audience is policy, not an
oversight:** it is spoken to every leg of the call, guests, phone parties and people who joined by a link included, as
if the director read it out themselves, since they chose to ask in front of the call and the notice has told every leg
that Assist listens. What the director's permissions let Assist read can therefore be heard by everyone in the call; a
director who should not share something does not ask for it there. The chat post keeps chat's rule: in a room with an
external member the answer is said but not posted, and the run's conversation stays the director's own (its approvals
and questions in their Assist drawer). A leg's speech recognized as a director's (the captions attribute it by leg, not
by voice) is taken as theirs: someone speaking on a director's device is heard as that director. Assist's own leg is
never transcribed.

**Assist that talks in a call** ([Assist](../ai/Assist.md#talking-in-a-call)), which a host picks, hears one director's leg
after they said their assistant's name, and no other leg. What it asks for comes to the internal `hear#CallAssist` with
`askKind` and no name; the leg must still be a director's, as for a request by name, and the run is theirs with their approvals.
Only the built-in worker, in the media node's process, may hold it. The live model reads what one person says and the
answers of that person's runs. It has one tool, which starts such a run, and a call of it with no voice since the last one is
refused. An edge node may name a request for a leg it holds without the name, as it could already with the name. The media node
keeps the last 20 seconds of each leg's voice in memory while Assist talks in the call.

## Call media

Off unless `media-server@enabled` is true (on `media-server@port`, 10000 by default), and only in a binary with the `rtc` feature (Maximal, Enterprise, Debug). One UDP socket on `media-server@host` (127.0.0.1 by default); browsers are told `media-server@public-address` (the bound address by default; a wildcard bind without it does not start). It carries ICE (STUN) and DTLS-SRTP for every browser leg (`crates/moqui-rtc`, on str0m, ICE-lite). A STUN check goes to the peer whose ICE session it names and is signed for (its ufrag and password from the SDP exchange over the authenticated socket), and any other datagram to the peer that has the address it came from; anything else is dropped. **An address** (`crates/moqui-rtc/src/sfu/addresses.rs`) is learned only from such a check, and is the leg's whose check came from it first until none came for 30 seconds, so a leg's check with a forged source takes nothing from another leg, one that still connects included, and does not send the leg's own media there while the other has it. The links to other media nodes do not go by address, as those can be known beforehand: each of their datagrams starts with a byte that no other protocol on the port has (0xF0) and the link's id, which is no secret and only says which link's ICE, DTLS and SRTP are asked (`relay.rs`), and one without that start is never a link's. Eight addresses are kept of each leg, those something came from last, so a phone that changes networks keeps its call, and a leg checked from more than 512 without an ICE restart is ended. Who can forge an address before its owner's first check from there can still hold it, eight at once for each leg, and has their own leg's media sent there. A peer exists only after its leg's `join` was bound by the call services and reached the media node; leaving, a newer generation of the leg, the call's end (`send#MediaControl`) and ICE consent loss remove it. At most 200 rooms and 50 legs a room on a node; SDP over 64 KiB is refused. Media is hop by hop: the SFU decrypts and re-encrypts each stream, except the frames of an end-to-end encrypted call (below), which it forwards as they come. The node registers itself (`CallMediaNode`) every 20 seconds; a call whose node stops registering ends. It starts and stops while the server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC8, `listeners/media.rs`): turned off, or started again for a new port, address or public address, the node registers draining at once (no new call is placed on it), keeps its calls 5 seconds (none with "end connections now", and at the process stop), then closes its UDP and ICE-TCP sockets, removes its row and ends its calls (`expire#Calls`, `CerMediaNodeLost`). Its driver's command channel is one per process and cleared by the stop that owns it, so a frame for a stopped node is answered `noMedia`. `/callws` and the call frames on `/notws` stay mounted while it is off: a call's media may be on another member.

**Voices in a place** ([Comms](../tools/Comms.md#voices-in-a-place), [WebRTC](../interfaces/WebRTC.md#voices-in-a-place)) use the same socket and are no legs of a call: a peer of theirs has no `join` and no row. It exists for a line that the rooms of the notification socket gave to a page (`crates/moqui-host/src/notws/room/voice.rs`), under a random name that this page alone is told. Its frames are taken from the page's own socket alone, its first offer once, and only one that is a single audio line to send and eight to receive (`lines_of` in `crates/moqui-rtc/src/voices.rs`; anything else is refused before it is parsed). The engine is apart from the SFU: it has no tap, no injected source, no relay and no video, so no recorder, caption, agent or phone leg can be put on it. **Who hears whom** is decided in one place (`Member::may_sound`, `Member::pair`) at every word of a page and every turn, five a second, from what the server believes of where people are and never from the page's word on whom it hears. A frame passes only while speaker and listener are both told yes, the engine closes a line it is not told of, and it passes nothing after three seconds without word. Distance is no protection: whoever is in a space can be sent every voice of it, eight at once, and a changed page plays them all as loud. What the server cannot keep from happening is a recording by who may listen. A STUN check goes to the voices when it names a line's ICE session, and to the calls otherwise; any other datagram goes by its address, which belongs to the line or the leg whose check came from it first, until none came for 30 seconds (`OfCalls` and `knows` in `place_voices.rs`, `learn` in `voices.rs`). So neither the owner of a line nor somebody in a call takes the other's sound by a check of their own with a forged source, and no line takes another line's. Who can forge an address before its owner's first check from there can still take it. Between two legs of calls the same holds (above). The voices' thread, queues and rates are their own (`place_voices.rs`), and a panic in it ends the lines and no call. A user's lines are bounded (four, ten new ones a minute), as are those of a space and of the server.

Cascading media nodes (`media-server@cascade-enabled`, off by default) add relay links between the media nodes of a call on the
same UDP sockets: one str0m peer a room on each side, DTLS-SRTP like a browser leg, negotiated only by `rtc-signal`
messages on the cluster's client-certificate HTTPS transport (kind `relay`), so only a cluster member opens one. The
origin takes a limited number of links, for a room and in all, and refuses more (`tooManyRelays`); a message of an older link is
dropped, a room that ended takes no new link, and a link not connected within 10 seconds is dropped. A leg node forwards
to the origin only its own legs' tracks; the origin decides nothing a leg node asks beyond the layers it sends it. Any
cluster member may open a link for any room id: the cluster's members are trusted alike.

ICE-TCP (`media-server@tcp-port`, off unless set) takes TCP connections on the same address, a limited number in all and from one
source address. A connection that sends
nothing for a time is closed, and so is one of which no peer soon took a frame (its first is the ICE check that proves
the leg's password); those that wait for that are limited too, in all and from one source. Each carries
RFC 4571 frames of up to 2,048 bytes into the same SFU, which accepts only what a peer's ICE session takes. The frames
have a queue of their own with a share for each connection (`rtc/tcp.rs`), of which the media thread takes a few a turn, and some
signaling commands, before it runs the media and reads UDP again; it writes to a connection without waiting, and
drops what the connection has no room for. A connection is read at a limited rate
and closed after many in a row that no peer took. A port that
did not bind as call media started is opened by the listener registry's retry once it is free, on the running node with
the same limits ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC11-c).

A bound leg's `mute`, `hand`, `reaction` and `unpublish` call frames are sent to every other leg of the room as a new
frame of only that frame's own fields (booleans, an emoji of at most 64 bytes, a short `mid` or `source`), with `from`
and `callLegId` the sender's, made by the media node (`crates/moqui-host/src/rtc/driver.rs` `relayed_frame`). An
admitted guest's leg sends them too. A call frame is at most 128 KiB; a larger one is refused (`tooLarge`). A leg's
relays of these are rate limited (`RelayBucket`); the rest are answered `rateLimited`. The room's media node keeps the last
`mute` of each leg and the raised hands with their order (a number of its own, never the page's) in memory until the leg
leaves, and tells them to a leg that joins later: what everyone in the call was sent before. Any other `rtc` value is answered as an error.

End-to-end encrypted calls (W8, [WebRTC, Encrypted calls](../interfaces/WebRTC.md#encrypted-calls)) open nothing new.
Each browser SFrame-encrypts its frames (RFC 9605, AES-128-GCM on WebCrypto, in an `RTCRtpScriptTransform` worker) with
a key of its own per call and epoch. It sends that key to the other browsers' crypto devices as Olm to-device messages
over the `/ChatKeys` endpoints (C7 core), so the server holds and relays only Olm ciphertext; no chat Megolm session is
used. What the server and the media nodes still see: the RTP headers and header extensions (the audio level for the
active speaker), each frame's size and timing, the first 10 bytes of a VP8 keyframe and the first 3 of other VP8 frames
(kept in the clear so the SFU finds keyframes and sizes; authenticated as SFrame metadata), the SFrame header (the
sender's key index and epoch, the counter), and who is in the call with which device. The roster the browsers send keys
to is the server's (`get#Call`): a server that adds a device of a user in the call gets that leg's keys. A browser takes a
key only from the device the roster names for its leg (the Olm sender, which the server cannot forge), with that leg's key
index in its KID (refused while another leg has that index), and decrypts a track only with the keys of the leg it comes
from, each counter once (a replay window); a frame that does not decrypt is dropped, never played. A sender sends only
with keys it made, so a server-made roster cannot make two senders share a key and its nonces. A call page shows each
device as unverified (emoji and QR verification are in My devices, C7, but the call does not read their trust yet). The mode is set at the start (`requireE2ee`, a room's or a link's policy) and never lowered, and a
leg of such a call binds only with a crypto device of its user (`noCryptoDevice`); recording, captions, phone legs, desk
phones, forwarded numbers, guests and merges are refused. The browser's crypto store is encrypted at rest with a store
key the server gives only to its signed-in user (see Chat keys). Two tabs of one browser in the call give each other their
keys over the tabs' `BroadcastChannel`, whose name has a tag of that store key, so another account in the same browser
profile does not know it; the server hears nothing of it, and a tab takes such a key only for a leg the roster has under the
same user and device, with that leg's key index. Left as before: a page still open in the call keeps its keys in memory when
another account signs in in the profile, and script in a page of the user reaches them.

## Call recording

Off unless `calls/recording@enabled` is true ([Call recording](../interfaces/Call-Recording.md)). It opens no port. An
admitted host of the call, or the owner of its call link (in the meeting or not), starts, pauses, resumes or stops it
(`org.moqui.call.CallRecordingServices`, `CallRecordings.js` `isHost`); the recording's owner who is no longer a host
also pauses, resumes and stops it. The call must be active, with a media node, and not end-to-end encrypted. Only the
owner deletes a recording, once it stopped. The recorder runs on the
media node, takes frames from a bounded queue and spools under `runtime/tmp/call-recording/`. `store#RecordingFile`
(called by the recorder in the server; no screen transition names it) refuses a spool path outside that directory and a
location outside
`dbresource://moqui/call/recording/`. The files are read only through `get#RecordingFile` by segment id, from the
BasicComms Calls `Recordings` screen's `recordingFile` transition: the one who recorded it and the call's hosts get the
file, anyone else "not found" (an empty JSON answer) for the same id. No route serves those `dbresource://` locations
to users, and an app's record links (BOSS) go through the same services. The guest page's `ackRecording` and
`withdrawRecording` take the guest's credential and act on its own leg only. Every leg gets the notice, and each is
logged (`CallNoticeConsent`, with every earlier acknowledgement and withdrawal in `CallNoticeConsentHistory`). One
person consents again after a withdrawal a limited number of times, on a recording and on a transcript; a withdrawal
is always taken.
The files count toward the quota of the owner's personal drive, its `quotaBytes` or
`resource-facade/uploads@personal-drive-max-bytes`, the smaller (`CallRecordings.js` `quotaLeft`): then a full drive refuses a start, and a recording that fills it stops, so recording cannot
fill the database past the quota by more than a segment. With no personal drive yet or no quota the bounds are
`calls/recording@max-mb` (2048) a recording and `calls/recording@retention-days` (90); nothing bounds how many recordings
a host makes. Retention deletes the files and
rows (`expire_Recordings_hourly`).
A recording has one OS thread and one store thread, with no cap of their own; it needs a room, so the room cap bounds
them. A full tap queue drops frames and never blocks the media loop; past 100 dropped the recording fails. The spool
file is `runtime/tmp/call-recording/<callRecordingId>/<period>-<seq>-<leg>-<source>.<ogg|webm>` (the key and the leg
cut to `[A-Za-z0-9_-]`), the stored one
`dbresource://moqui/call/recording/<callRecordingId>/<callRecordingSegmentId>.<ogg|webm>`, and the download name
`call-recording-<id>-<kind>[-<source>]-<period>-<seq>.<ext>`: every part is made by the server. `recordingFile` (GET)
sends the file inline only for an audio or video type. An edge node's queued segment (`_edge_` only) cannot name a
spool path or a recording of a call whose media is not on it.

## TURN

The embedded TURN server (`crates/moqui-rtc` `turn/`, host `rtc/turn.rs`, `listeners/turn.rs`) runs beside the media node while
`media-server/turn-server@enabled` is true (off by default) and call media runs (with call media off it is a Failed row and
binds nothing), each listener on its setting that is not empty:
`media-server/turn-server@port` (UDP and TCP, 3478 by default), `media-server/turn-server@tls-port` (TLS, empty by
default), and 443 on `media-server/turn-server@tls443-host` (empty by default). TLS uses the
`runtime/cert` certificates. Relays are UDP sockets in `media-server/turn-server@relay-ports`. The listeners bind `media-server/turn-server@host`, which is
`media-server@host` when empty. The URLs given to clients name `media-server/turn-server@public-host`, the media node's public address when
empty. It starts and stops while the server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC8): a change of its ports,
hosts, public host, relay range or secret starts a new server (beside the old one when no port collides, else after the
old one stopped), whose URLs the media node registers and advertises as it starts; the old one's URLs go at once and its
listeners, connections and relays close 5 seconds later (at once with "end connections now", and at the process stop),
which ends its allocations. A public host that is a name is compared as written and looked up as a server starts. The
relay peers and the caps apply to the running server for new permissions and allocations; a permission it holds already
lasts until it expires (5 minutes). Its rules:

- **Credentials** are short-lived TURN REST ones: `<expiry>:<legId>`, HMAC-SHA1 with `media-server/turn-server@auth-secret` (generated
  when unset; is-secret). They go only to an admitted leg (`get#IceServers`, `get#GuestIceServers`). An expired one
  is refused, and so is one of a leg that left (revoked by the media node, for 24 hours). On an edge node a local node's
  are `<expiry>:<legId>@<pairing>`, signed with that pairing's secret and taken only while it is active (E16). A credential
  lasts `media-server/turn-server@credential-hours` (4; held to 1..24). `media-server/turn-server@external-urls` are handed out with the same username and a
  credential under the same secret. A request with no credential is answered by `turn-server-proto` with a 401 and a
  nonce; a nonce lasts 600 seconds. An XMPP user's credential (`xmpp.<userId>`) is never revoked; it ends at its expiry.
- **Relay peers** are only the media nodes' media ports (and `media-server/turn-server@allowed-peers`, by address and port). A permission
  to any other address, or a channel to any other address or port, is dropped before the server sees it, and nothing
  is relayed to or from one, another port of a media node's address included. The exception is an XMPP user's own
  credential (`xmpp.<userId>`, from `XmppServices.get#IceServers`, XEP-0215), for calls between XMPP clients: it may
  relay to public unicast addresses too, never to loopback, private (RFC 1918, unique-local), link-local, shared
  (100.64/10), multicast or documentation ranges, nor an IPv6 address that carries an inside IPv4 one (6to4 of one,
  IPv4-compatible, NAT64, Teredo), nor another port of a media node's address (the `allowed_peers` addresses, which hold
  the media node's public
  address and its bind address when that is not a wildcard), nor the address a TURN listener is bound to, nor any
  of the host's own addresses (`TurnConfig::own_addresses`: its interfaces' as read at start, the TURN and media public
  addresses, `sip-server@public-address` and the webroot's `http-host` when they are addresses; SEC-COM-18)
  (a relay there would come from the server itself, past a firewall that keeps the outside off those ports).
  A public address of the host that is neither (the address behind `media-server/turn-server@public-host` when it differs from the media
  address, another interface) is not refused.
- **Limits:** two allocations per credential, `media-server/turn-server@max-allocations` in all, and `media-server/turn-server@max-kbps` each way per
  allocation; excess data is dropped. A stream buffers at most 64 KiB without a whole message. No TCP relays to
  peers are offered.
  The two allocations are counted by the request's leg, over all of its usernames. `turn-server-proto` also takes
  RFC 8489's USERHASH, and the last of two USERNAMEs, so a request with either is dropped before it (SEC-COM-269). A username is given to the server's
  user table only when the request's MESSAGE-INTEGRITY holds for that name's password (`admit_message`,
  `Message::validate_integrity`); any other request gets the server's 401, as an unknown name does (plans/archive/Security-Review.md
  SEC-COM-13, fixed). turn-server-proto has no removal, so names that proved their password stay for the life of the
  process, bounded by the credentials the services issue. The TCP and TLS listeners take a limited
  number of connections at once, in all and from one source (an IPv6 /64 is one). A connection has a short time to send its first whole
  message (the TLS handshake included), and is closed after a time with nothing read or written, when too many messages
  wait to be written to it, or when a write takes too long. The UDP listener has no per-source limit; it reads
  datagrams into a 2,048 byte buffer.

coturn can take its place ([TURN](../interfaces/TURN.md)), with the same secret and a deny-all, allow-media-node
peer rule.

## SIP

The SIP engine (`crates/moqui-sip` on rsipstack, host `src/sip/`) runs beside a media node, only in a binary with the
`sip` feature (Maximal, Enterprise, Debug), and only while `sip-server@enabled` is true (off by default). Each listener is
on while its port is not empty: `sip-server@port` (UDP and TCP on `sip-server@host`, 5060 by default),
`sip-server@tls-port` (TLS on `sip-server@tls-host`, the `runtime/cert` certificates; empty by default). Each phone leg has a UDP RTP socket in
`sip-server@rtp-ports` on `sip-server@rtp-host` (a Jingle leg's socket also sends one STUN Binding request to
`sip-server@stun-server`, when set, and takes only that server's answer to its transaction). It starts and stops while the server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md)
RC8, `listeners/sip.rs`), and with call media not running it is a Failed row and binds nothing: turned off, or started
again for any changed setting (its user agent takes them all at its start), it registers draining (the voice services
route no new call to it), refuses a new call with 503 and new dials, hangs its calls up 5 seconds later (at once with
"end connections now", for it or for call media, and at the process stop) and tells the voice services each ended; a
live stop then lets its trunks' registrations go (Expires 0); last it closes its listeners and removes its `SipNode`
row. A listener that did not open (a busy port, TLS with no certificate) is opened by the 30-second retry on the running
engine (RC11-d), with the same limits as one opened at the start: its port is counted as a listener's before it takes a
connection, so the unauthenticated close below holds on it too (the connection caps hold on every stream connection,
whatever its port). Its command
channel is one per process and cleared by the stop that owns it. An exposed SIP listener is scanned within hours, so its
rules are release gates ([SIP](../interfaces/SIP.md) "Fraud controls"):

- **Who is answered.** An INVITE from a trunk's host (each address of its SRV targets, for a trunk set up by name
  with no port, looked up again at each registration and ping) or listed signaling addresses is a trunk's call (on a
  trunk a number's person set up from their own account, only one to that number: "JMP's account commands"); any other
  INVITE or REGISTER is challenged with SIP Digest (SHA-256, then MD5 unless `sip-server@md5-digest` is false; nonces
  that expire after 5 minutes and carry random bytes and a MAC under a per-process key, nonce counts that must go up). Only a PBX trunk's credentials
  (profile "PBX on a private network") answer it: a provider trunk's are the provider account's password, so a digest
  with them is refused and counted as a failure, and a provider's calls come only from its addresses. A listed address
  range is at most a /8 (IPv4) or a /32 (IPv6); the services refuse a wider one and the engine ignores it. An OPTIONS from a trunk's address is answered 200 and
  any other method outside a dialog from it 481. Other requests from addresses that
  are not a trunk's are not answered. A trunk's addresses are what DNS answers: each SRV target's addresses replace
  the trunk's at each registration and ping (`resolve.rs`, `ua.rs`), from the system resolver with no DNSSEC
  requirement, so whoever can answer that lookup names the addresses that place calls as the trunk with no digest.
  A request that matches a live dialog is handed to it before the source, trunk and digest checks (`ua.rs` `incoming`,
  `match_dialog`): rsipstack matches by Call-ID and the two tags and checks that the CSeq does not go back, and no code
  compares the source with the dialog's peer. So a BYE (ends the leg), a re-INVITE (answered from the leg's local
  media; the leg's RTP then goes to the new address, with new SRTP keys when the offer has them) or a REFER (passed to
  the host as the leg's transfer request) that names a dialog's ids is handled whatever address it came from. This
  side's Call-ID is 20 random characters; the ids are seen by a network peer on the path of UDP or TCP signaling, not
  over TLS. The source of a request is the connection's peer, else the top Via as rsipstack rewrote it from the
  datagram's real address and port (a client's own `received` and `rport` are stripped); rsipstack drops nothing for a
  Via that does not match its source. Without the registrar, REGISTER is refused (403) without a
  challenge, so it counts no failures. Over UDP a
  source address can be forged, so a trunk taken by its address is best on TLS (the default) or TCP.
  A digest answer whose `uri` is not the Request-URI (`uri_matches`) is refused with 403 and not counted. The UDP socket also answers a STUN
  Binding request (the RFC 5626 keepalive) from any source with a Binding success that carries the source's address (32
  bytes for IPv4, 44 for IPv6). That answer is sent before the SIP stack sees the datagram, so it is given with the
  registrar off, to a blocked source, and outside `sip-server/limits@request-rate`. No other STUN message is answered.
- **The registrar (V4).** Off unless `sip-server/registrar@enabled` is true, even with the listeners on. With it, a REGISTER
  and a phone's INVITE answer the same challenge with a desk or soft phone's credentials: a generated username and a
  22-character random password that is shown to its user once and never stored. Only its digest verifiers are kept
  (`SipDeviceVerifier.ha1`, encrypted, per algorithm and realm): SHA-256, and MD5 only for a device of the legacy
  profile, so an MD5 answer for a standard device fails. A failed or replayed answer counts against its source as any
  failed digest; no device or account is locked. Each REGISTER or signed INVITE looks the username up once
  (`get#SipDeviceAuth`), within the per-source rate. Rotation deletes the old verifiers and revocation the device's,
  and either ends its bindings and its calls on every engine. A binding is the flow the phone opened (its transport
  and source address and port, the transport the connection's, not the Via's claim); the INVITE of a call to the phone
  goes back over it only, never to the address its Contact names, and
  a stream connection that closes ends its bindings. A dialog whose first request came or went over TCP or TLS keeps
  that connection for every later request. A UDP dialog, and one whose connection closed, is routed by rsipstack
  (its dialog and transaction modules, read at 0.8.5) by the remote target and the route set, the Contact and
  Record-Route the peer gave: the ACK of a 200 and every later request (BYE, re-INVITE) go there, a name is resolved,
  and a `;transport=tcp` target with no open connection is dialed. The endpoint sets no target locator, whitelist or
  outbound proxy, and no code checks the address of a Contact; `media_target_allowed` guards RTP only. The registrar
  keeps the Contact URI whole as text (bounded only by the 65,535 byte message) and uses it only as the INVITE's
  Request-URI; a REGISTER's `User-Agent` is cut to 200 characters without control characters. A REGISTER whose CSeq
  does not go up is refused. A device has at most 10 bindings, and expiry is held to
  `sip-server/registrar@min-expires`..`sip-server/registrar@max-expires`. A phone's own call is placed as its user through the same
  checks as the browser's (`place#PhoneCall`: outbound permission, caller ID, international and premium, limits,
  emergency first, then for a guarded account `allowOutsideCalls`, which forwards, transfers, adds and texts ask too), so a phone's credentials give no more than its user has. Plain RTP from a phone is taken from its
  SDP's address or the address it signals from (its NAT's), on any port until the first packet latches.
  `SipDeviceServices.create#SipDevice` gives any signed-in user a credential for their own account (another user's only
  with `VoiceAdmin`), at most 10 active devices a user, with the registrar on or off, after a sign-in in the last five
  minutes, which a new password for one asks too. The
  credential holds until `rotate#SipDeviceCredential` or `revoke#SipDevice`, until an administrator's
  `revoke#AccountAccess`, or while the account is disabled or past its end date (`get#SipDeviceAuth` answers nothing then); a
  password change does not end it. `find#SipDevices` returns each binding's source address, port and user agent to the
  device's owner and to a voice administrator, never a verifier.
- **Failed digests block the source.** `authFailureLimit` failures in `authFailureWindowSeconds` from one address
  block it for `authBlockSeconds`: its SIP datagrams and stream messages are
  dropped before a transaction is made, no SIP answer is sent (a STUN Binding request on the UDP port is still
  answered, as is a UDP datagram that reads as a request but is malformed: rsipstack answers it 400 itself, before the
  block and the source's rate are asked, one short answer to one datagram; its TCP and TLS connections stay open within
  the connection caps), and the block is kept in
  `VoiceAuthFailure` across
  restarts (the engine counts failures in memory and writes only the block). The blocks an edge node's engine reports
  are kept as `edge:<address>` rows apart from the local engines', never handed to them, removed once ended and
  capped an hour ([Attack-Surface-Cluster-Edge.md](Attack-Surface-Cluster-Edge.md)). An IPv6 source counts as its /64. The
  engine tracks a limited number of sources; when full, the ones not blocked go first, so rotating addresses does not lift
  the blocks. No account is locked or counted.
  A nonce's MAC covers the address the challenge was sent to (`NonceBook::nonce`, `verify`; an IPv4-mapped IPv6
  address is the same address): an answer with a nonce not issued to its own source is challenged again and not
  counted, so only a source that received the challenge counts failures against itself. A failed answer from a trunk's
  target or listed inbound address is refused (403) and never counted (`authenticate`, `trunk_address`; SEC-COM-25,
  fixed; a number's own trunk is not one of these); a block an operator set or one reloaded from `VoiceAuthFailure` still applies to it.
- **What an incoming call reaches.** Only a number in `PhoneNumber` rings anyone, through the call services'
  ringing; the SDP must be audio with a codec in common, and SRTP when the trunk's profile requires it (488
  otherwise).
- **Outbound.** Calls go out from `send#SipControl` (the `rtc-signal` cluster topic, kind `sip`, to that node),
  which only the voice services send, after their checks (caller ID grant, outbound enabled, international and
  premium off by default, concurrency and daily limits, the emergency path). The only other source is an edge node's
  engine, which dials a number's replicated fallback
  forward itself while its local node is away ([Edge node](Attack-Surface-Cluster-Edge.md#edge-node)), through the
  engine's `dial` (the class check) and within the number's limits; a number of another trunk is refused. Those forward
  counts are in memory (`crates/moqui-host/src/sip/fallback.rs` `ForwardCount`), so a restart of the edge node's engine
  starts each number's forwards-a-day count again. With home country
  1, the area codes of
  the plan's other countries (the Caribbean's, Bermuda's) are international. The engine checks the number's class,
  the emergency trunk and the concurrency limit again before an INVITE goes out. A display name or extra header with
  a line break or a quote is cleaned or left out, so it cannot add headers (a `P-Asserted-Identity`) to the INVITE.
- **Forwards to outside numbers (V3).** A call that comes in can make the server dial out: a user's forwarding rules,
  their simultaneous ring to a mobile, and a ring group's fallback number. That is toll fraud's other door (a caller
  rings in to be bridged to a premium or foreign number), so a forward is a phone leg under the same checks as a call
  the user places (`VoiceServices` `forwardCheck` and `dialForward`): the user needs outbound calls and
  `VoiceUserSetting.forwardEnabled` (off by default, set only by a voice admin); international and premium need the
  deployment's and the user's permission; emergency numbers are never a target; the user's limits at once and per day
  count their forwards with the calls they place, and the deployment's calls in a day count every forward; and the
  engine checks the class and its calls at once again before the INVITE. A ring group's fallback number is set by a
  voice admin and checked against the deployment's policy. The caller ID of a forward is the number the call came in
  on, never one the caller supplied. A forward to one of this deployment's numbers is routed inside (no hairpin through
  the trunk), a forward back to the caller's number is skipped, and a call takes at most `calls@forward-max-hops`
  forwards, with a user or group already in its plan skipped, so rules cannot loop a call or fan it out without bound.
  Caller lists and rules are the user's own (another user's are "not found"); the rule's target is checked when it is
  saved and again when a call uses it.
- **Transfers and adds to outside numbers (V5).** A user in a call can make the server dial out by transferring the
  call's outside party to a number, or adding a number to the call; a desk phone can ask for a transfer with REFER.
  Each is a call the user places, under the same checks (`CallTransfers.js`, `VoiceServices` `forwardCheck` with
  `transfer` and `dialForward`): outbound calls enabled for the user, international and premium only with the
  deployment's and the user's permission, emergency numbers refused (they are dialed directly), the user's limits at
  once and per day (which count every number they added or transferred to, `CallLeg.dialedByUserId`, so adding numbers
  one by one does not get past them), the deployment's calls in a day, and the engine's own check of the class and its calls at once
  before the INVITE. The limits are counted under one lock (`NamedLock`, scope `CallLimit`, key `all`), so calls placed at once cannot pass them
  together. A REFER is taken only from a registered phone's answered leg in a call, as its user; its target is
  a username or a number under those checks, checked before the phone is answered (403 when refused, so it keeps the
  call); an attended REFER (Replaces) is refused. A person called, transferred to or added must pass the apps'
  `call-target` providers (IronStone: someone whose party Mantle's `PartyReach.js` `visibleParties` answers,
  SEC-BOS-98), answered as a user that does not exist when refused. Only someone in the call (an
  answered leg of theirs) may transfer, add or merge; a call that still rings is not transferred; a stale revision or
  a second open transfer is refused. An external user (`EXTERNAL_USER`) neither transfers nor adds. An end-to-end encrypted call adds no phone legs. An IVR option, a menu's or a
  queue's fallback to a number is set by a voice admin and checked against the deployment's policy when it is saved
  and when a call uses it; a menu loop ends after 20 menus, and a queue's fallback chain after 10.
- **Credentials.** Trunk credentials are `VoiceTrunk.authJson`, encrypted; they answer only the trunk's realm and
  allowed algorithms. `store#VoiceTrunk` (`Voice.js` `storeTrunk`) clears the stored password when the host, port,
  transport, username, authUsername or realm changes and the password is not given again (`passwordCleared`), and the
  trunk is written only by that service, never a generic tool, REST or request load (`SERVICE_WRITTEN_ENTITY_KEYS`). TLS to a trunk verifies its certificate against `sip-server@tls-ca-file` (the system bundle by default),
  for the trunk's host as set up, never an SRV target's name, so a changed SRV record cannot point a trunk at a server
  that does not hold the provider's certificate.
  `VoiceServices.get#EngineConfig` returns each enabled trunk's decrypted `password`, and
  `SipDeviceServices.get#SipDeviceAuth` returns a device's decrypted `ha1` verifiers. Both are `authenticate="false"`
  and are called by the SIP engine in process with authorization disabled; no screen transition names them ([services
  and `allow-remote`](Attack-Surface-Web.md#services-and-allow-remote)). `VoiceServices.send#SipControl`,
  `receive#PhoneCall`, `note#PhoneLeg`, `record#AuthFailure`, `register#SipNode`,
  `SipDeviceServices.store#SipRegistration`, `receive#DeviceCall`, `VoicemailServices.check#VoicemailPin`,
  `act#PhoneVoicemail`, `store#Voicemail` and `CallTransferServices.refer#Call` are declared and called the same way.
  As the edge node's delegate user `_edge_`, `record#AuthFailure` and `note#TrunkStatus` take a report only from the
  edge node's own engine (`edgeAllowed`).
  `receive#DeviceCall` and `refer#Call` sign in as the device's user by name (`internalLoginUser`) before they place or
  transfer a call, in a request-pool job of the engine, which has an execution context of its own (`request_pool.rs` `run_work`).
- **Media.** SRTP (AES_CM_128_HMAC_SHA1_80, SDES keys over TLS) unless the trunk's profile is a private-network PBX;
  a packet that fails its tag or replay window is dropped. RTP goes back where the leg's authenticated packets come
  from. Plain RTP is taken only from the SDP's address (for a registered phone, also the address it signals from; from any
  address when the SDP's address is unspecified, 0.0.0.0) and, once the first packet latched, only from that source;
  anything else is dropped, so a guessed port neither injects audio nor takes the call's audio. RTCP is dropped.
  Until a packet latches, a leg sends its RTP to the address and port the SDP names, but never to an address no phone
  can be (`moqui-sip` `media::media_target_allowed`): an unspecified, multicast or broadcast address, port 0, the leg
  socket's own address, and loopback or link-local unless the socket is bound in that scope. A private address stays
  allowed (a phone behind NAT names one); the first refusal per target is logged.
  rsipstack logs whole SIP messages (SDES keys, digest answers) at INFO, so the host keeps only its warnings.
  The SDP parser has no limit of its own (the message's 65,535 bytes bound it); the `c=` address is any IP literal,
  an unspecified one means hold, and only formats the `m=` line lists are used. SRTP has one context for every SSRC
  and a 64-packet replay window, checked before the tag and updated after; a key with an MKI is refused, and SRTP and
  plain RTP are never mixed or downgraded.
- **Codecs.** G.711 and G.722 are decoded in house, in safe Rust: tables are indexed only with masked values and sums
  saturate. Opus is opus-rs 0.1.42, a Rust port of libopus with no C code but with unchecked indexing
  (`get_unchecked`), raw pointers and `transmute` throughout. The wrapper (`crates/moqui-audio/src/opus.rs`) sets
  the output size (5,760 samples) and checks each packet's framing before the library sees it (`packet_valid`,
  SEC-COM-87). Frames come from a
  phone or trunk that negotiated Opus, and from any leg that publishes audio, a guest's included, while the call has a
  mixed recording, captions or a phone leg (each decodes every browser's Opus). The decoder catches a panic
  and is made anew, for every one of these. A jitter
  buffer holds 10 frames a stream, and a stream idle 5 seconds is dropped.
- **DTMF.** `DtmfReceiver` takes a new digit only after the previous digit's end bit or 40 ms of RTP time, and
  `DigitRate` allows 20 digits a second (`dtmf.rs`). The leg's worker reads at most 64 datagrams a tick
  (`read_datagrams`) and sends each digit to the engine over an unbounded channel, and the engine spawns a task and
  calls `note#PhoneLeg` for each. The engine logs each digit of a
  call at debug (`crates/moqui-host/src/sip/mod.rs`); the default level is info (`logging@level`), and digits of a
  voicemail or IVR session return before that line, so a voicemail PIN typed on a phone is not logged even at debug.
- **Floods.** rsipstack has no caps of its own, so the engine's transport inspector holds new requests to
  `sip-server/limits@request-rate` a second per source (`sip-server/limits@request-burst` at once; an IPv6
  source as its /64), drops them while `sip-server/limits@max-transactions` run, and closes TCP and TLS connections past
  `sip-server/limits@max-connections`, or past `sip-server/limits@max-connections-per-source` from one source, so one source cannot
  hold the connections the registrar's phones keep open. All unknown sources together (no trunk's address, bound phone's
  or authenticated connection's) have a rate of new requests, one of INVITEs among them, and a share
  of the transactions (`strangers.rs`): this bounds what rsipstack keeps of answered requests
  and the cost of clearing it, and leaves the known the rest. What is over is dropped unanswered; requests in a dialog
  and responses pass, so calls
  going on are not cut. A request is in a dialog only when
  `DialogLayer::get_dialog` finds its Call-ID and both tags (`ua.rs` `is_new_request` with `Known`); a CANCEL, or the ACK
  of a non-2xx answer, passes only when it names an INVITE the inspector let through (`AdmittedInvites`: the top Via's
  sent-by and branch, a limited number kept a short time), and an ACK whose dialog exists passes. Every other request,
  a made-up To tag included, is held to the rate and the transaction cap. `incoming` treats an INVITE or REGISTER with no
  matching dialog as a new one (challenged, or taken as a trunk's call from a trunk's address). A blocked source is
  still dropped first. Answers sent before an incoming call's decision expire, and are limited in number.
  A TLS client has a short time to finish its handshake; the handshakes at once are limited, in all and from one source (an IPv6
  /64 is one), and a connection past either is closed. A TCP or TLS connection that sends no byte for a time is
  closed (rsipstack's default; a CRLF keepalive counts as a byte). An accepted TCP or TLS connection on which no
  request authenticated (a phone's REGISTER or call, a PBX trunk's digest) and that is not from a trunk's address is
  closed after `sip-server/limits@unauthenticated-seconds`, and a source with no trunk address, phone binding or
  authenticated connection holds at most `sip-server/limits@max-connections-per-unknown-source` (SEC-COM-26). A SIP message over a stream is at most 65,535 bytes.
- **Limits.** A leg's jitter buffer holds 10 packets; a leg's consumer queue a second of frames; datagrams over 2 KiB
  are cut. A leg reads at most 64 datagrams of its RTP socket each tick (`MAX_DATAGRAMS_PER_TICK`). The engine registers its node (`SipNode`) every 20 seconds.
- **Settings that name addresses and audio.** `sip-server@public-address` is the address put in Contact headers and SDP, and
  is required when a SIP host binds every address. `sip-server@domain` is the digest realm (`sip-server@public-address`, else `moqui`,
  when empty). `voicemail@prompt-location`, `calls@hold-music-location`, `calls/recording@prompt-audio` and
  `calls/captions@prompt-audio` name resource locations (any scheme) whose files the engine reads and plays to callers.
  They are empty by default.

## XMPP

The XMPP server (`crates/moqui-xmpp`, host `src/xmpp/`, [XMPP](../interfaces/XMPP.md)) runs only in a binary with the
`xmpp` feature (Maximal, Enterprise, Debug) and only while `xmpp-server@enabled` is true (off by default), for
`xmpp-server@domain`. Each client listener is on while its port is not written empty:
`xmpp-server@port` (STARTTLS, required before anything else; 5222 by default) on `xmpp-server@host`, `xmpp-server@tls-port` (direct TLS; 5223 by default) on
`xmpp-server@tls-host`, and `/xmpp-websocket` with `xmpp-server@websocket-enabled`. Federation (server to server, C3b)
is a further public port while `xmpp-server@s2s-enabled` is true, below. `xmpp-server@host` defaults to `0.0.0.0`, so `xmpp-server@port`
listens on every IPv4 address once XMPP is switched on. `xmpp-server@tls-host` is empty by default and then takes `xmpp-server@host`; an empty
host is `0.0.0.0`. A direct TLS handshake and a STARTTLS handshake each have a time limit. A connection with nothing read
for a time is closed, and a write the client does not take ends it. It starts and stops while the
server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC8, `listeners/xmpp.rs`): turned off, or started again for a
new domain, port or host, its client ports close at once, `/xmpp-websocket`, `/xmpp-upload/` and an edge node's tunnels
stop reaching it (both routes answer 404 while it is off), and its sessions over every transport are told
`system-shutdown` and end 5 seconds later, at once with "end connections now", and at the process stop; a TLS handshake
still going, an all-in-one node's domain sniff and a connection piped to a paired node end with them. The failed
sign-ins by source are kept across its starts (one guard for every start of it), so a new start unblocks no source.

- **Sign-in** takes app passwords only, never the account password (which would count toward the account's lockout
  and cannot carry a second factor): SCRAM-SHA-256 and SCRAM-SHA-256-PLUS against the verifiers stored when the
  app password was made (salted, 10,000 iterations), with tls-exporter channel binding where the connection has its
  own TLS session and a downgrade (`y` where the server binds) refused; PLAIN over TLS only; FAST tokens (XEP-0484)
  bound to the client's user-agent id, kept encrypted, expiring (`xmpp-server@fast-token-days`), and without channel binding
  refused unless their count grows; a token goes with the app password it was issued under. An unknown user gets a salt
  derived from the name and `xmpp-server@scram-decoy-key` (is-secret, generated when unset), so the exchange does not tell it
  apart, and its salt stays the same across restarts and nodes. A disabled account cannot sign in.
  A session checks every minute (`check#Credential`) that its app password is not revoked, that the
  account is not disabled with no `disabledDateTime` and not past its `terminateDate`, and ends when not (SEC-COM-15).
  An account locked after failed logins keeps its session; its service calls are refused by `internal_login_user`,
  which counts no failure, so the lock ends after `disable-minutes` (SEC-COM-12).
  A SCRAM or FAST sign-in is decided in `moqui-xmpp` from `get#Account` (`canLogin`: `disabled` is not `Y`, or
  `disabledDateTime` is past, and not past `terminateDate`) and the stored verifiers or token, and then asks the host
  (`Backend::sign_in`, `login_verified_app_password`): the key login's gate, `ipAllowed`, a `UserLoginHistory` row and
  `UserAppPassword.lastUsedDate` (at most once a minute); a refusal fails the exchange with not-authorized. A failed
  attempt is a log line at WARN with the address and no username. A PLAIN sign-in goes through `login_app_password`,
  which writes the history row and `lastUsedDate`. The host runs every call of the session, the sign-in lookups
  included, inside `with_client_ip(peer)`, and after the sign-in every service call logs the user in again with
  `internal_login_user`, which refuses a disabled or terminated account and one whose password must change, and checks
  `ipAllowed` of the account and its groups against the session's peer (plans/archive/Security-Review.md SEC-COM-11, SEC-COM-22,
  fixed). The sign-in services `get#Account`, `get#ScramCredentials`,
  `check#PlainPassword`, `check#Credential` and the four FAST token services are `authenticate="false"` and run with
  authorization disabled (`Caller::Internal`). App passwords are made in BasicComms Settings, Chat apps ([The BasicComms
  app](#the-basiccomms-app)), with the scope `xmpp`; SCRAM (`get_scram_credentials`) and PLAIN
  (`login_app_password(.., "xmpp")`) take only a row made for `xmpp`. Chat apps lists exactly
  those rows, as `docs/interfaces/XMPP.md` says.
  Only a TCP connection without TLS must STARTTLS (`session/auth.rs`). A WebSocket whose request was not HTTPS in this
  process is taken: it is offered SCRAM-SHA-256 without PLAIN, and its stanzas go in the clear unless a proxy in front
  ends TLS. PLAIN's authzid must be the authcid. `issue#FastToken` stores the mechanism the client asked for, and
  `get#FastToken` and `use#FastToken` never read it, so a token is taken by either mechanism; for `HT-SHA-256-NONE`
  the proof is `HMAC(token, "Initiator")`, the same for every sign-in, with `count` an attribute beside it (the
  mechanism as XEP-0484 has it). For a name that is no account, `get#Account` runs the exact find and then the
  case-insensitive find and `credentials()` returns; for an account it then calls `get#ScramCredentials` (an account
  find and an app password find), so the lookups before the challenge differ by a service call while the messages are
  the same in form; the time was not measured. A session's own address is the lower-case, trimmed username
  (`jids.rs` `escape_node`), and `get#Account` finds the account by the name's canonical form (NFKC, trimmed, case
  folded; `user/canonical.rs`, plans/archive/Sealed-Secrets.md S7b), then among accounts that keep none any name of that form:
  accounts loaded before the form was kept whose names give one form have one JID, and none of them signs in over XMPP.
  A new account of a name whose form another has is refused (`UserAccountCanonicalUsername`).
- **Failures** are counted per source address (moqui-lib `source_guard.rs`, as the SIP engine counts failed digests):
  some in a short time block the address for a while, a /64 for IPv6; the account is never locked. A SCRAM exchange started and
  not finished counts apart (`SourceGuard::unfinished`). The counter is in memory
  in each node's process (`Server.guard`): it is not shared between nodes, not kept across a restart, and not the web sign-in's.
  Over WebSocket the
  address is the HTTP listener's `ClientAddr` (the client a trusted proxy names), the value web protection uses. Over
  an edge tunnel on a local node it is the `x-moqui-edge-client` header of the tunnel's CONNECT on the down connection
  (`edge_link/down.rs`), which the edge node writes from the TCP peer it accepted: whoever holds the edge node's end of
  the link names any client address, and with it which address is blocked, counted and checked against `ipAllowed`. On
  an all-in-one node it is the accepted socket's. Connections are limited, from one address at once and in all
  (TCP and WebSocket); a connection that has not signed in and bound a resource soon is closed, and one that signed in and bound nothing runs no credential check until then; a stanza or stream header over 256 KiB,
  or nested over 32 deep, ends the stream; a session whose pushes back up is closed. The 256 KiB count
  (`framing.rs` `feed`) leaves out only whitespace between stanzas: a call that ends in `NeedMoreData` at depth 1 is
  counted while a start tag is under way (minidom's builder stays at depth 1 until a top-level stanza's `>`), so a start
  tag sent in pieces that each end in the middle of an attribute counts whole and ends the stream at the limit
  (SEC-COM-82). rxml does not refuse an element for its number of attributes (a token is at most 8,192 bytes); the
  count bounds them. Over `/xmpp-websocket` a frame is at most `max_stanza_bytes`.
  Stream management limits
  the unacknowledged stanzas it keeps, by number and size (SEC-COM-93), and the detached sessions of a user; PEP limits the nodes of a user and the items of a node;
  uploads the slots of a user an hour. A detached session is resumed only by a sign-in of the same user. It runs no
  credential check (`conn.rs` `wait_detached` calls no `tick`), so for up to `xmpp-server@resume-seconds` (300, at most 3600)
  a session of a revoked app password or a disabled account goes on taking pushes into its unacknowledged queue.
  One MAM query returns up to 250 messages, each with up to two more service calls; a MUC join asks up to 100.
  A PEP item is at most 262,144 characters, and `publish#PepItem` keeps one only while the user's PEP items stay within
  `xmpp-server@pep-max-bytes` of UTF-8 (`XmppPepItem.payloadBytes`, the replaced item not counted). `block#Jids` takes
  500 JIDs a call and blocks none past `xmpp-server@block-max-jids`; `enable#Push` adds a row for each `pushJid` and
  `node` and keeps none past `xmpp-server@push-max-registrations` (50, a replacement not counted). Past a cap the IQ is refused
  with `resource-constraint` (type wait); 0 is no cap. There is no per-session stanza rate limit; a session's stanzas are
  worked one at a time.
- **Authorization** is the user's: most stanzas become a service call as the signed-in user, through
  `XmppClientServices` (granted ALWAYS to `ALL_USERS`): those services check the room (`get#RoomAccess`) or work on the
  user's own rows, except `get#Users` (any username, for a caller who is not external; 200 ids and 50 names a call) and
  `get#PepItems` (another user's node, by its access model). `ChatServices.disconnect#UserStatus` and `get#UserStatuses`
  are called as the user and are not in the group; both are `authenticate="false"`. `get#PushTargets` is called with
  authorization disabled. An external user (`EXTERNAL_USER`) learns only the usernames of the people of their own rooms.
- **Stanzas routed with no service call.** An `iq` to another local user's full JID, a `message` to a local user that
  carries no body, OMEMO payload, correction, retraction, reaction, displayed marker or chat state, and a directed
  `presence` to a local user are handed as they are to that user's sessions on the same node (`route_to`). The server
  sets `from` to the sender's full JID. No room or other relation between the two users is checked. `Registry::route`
  drops it before the receiving session's queue when that session's block list (as it read it) holds the sender, holds
  one user to `xmpp-server@routed-rate` a second and `routed-burst` at once towards another user's
  sessions, and past those or a full queue refuses it to the sender with `resource-constraint`; the
  receiving session is never closed for it (SEC-COM-19). A PEP notification to another user is routed the same way.
  The session also drops one whose sender is in its block list when it takes it. A message with a body to a local user's JID opens or reuses the direct room with that user
  (`XmppServices.get#DirectRoom`, which calls `ChatServices.create#Room` with `CrtDirect`) and is stored by
  `send#Message`.
- **Chat pushes to a session.** The users a `chatRoom:` push names are read from the member rows when each event is
  pushed (`ChatServices.xml`: current members, a direct room's always, not filtered and not blocking), so a user who
  left is not named and their session gets nothing, whatever its cache holds. The session's cached room decides only
  how the stanza looks (`direct`, `encrypted`, joined, names), and a `chatUser:` `room` notice clears it. A member who
  can no longer read by another rule but still has a member row is named, as on the web socket.
- **XML** is parsed by rxml 0.14.0 with `RawParser::new()`, the defaults (`framing.rs`). After `<!` its lexer takes
  only a comment or CDATA start, so `<!DOCTYPE`, `<!ENTITY` and `<!ELEMENT` do not parse; a processing instruction and
  an XML declaration after the start are refused; comments are refused by default; an entity reference is one of the
  five named ones or a character reference, so nothing expands. The raw parser does not check duplicate attributes or
  the number of attributes. JIDs are parsed by the `jid` crate, attributes are set through `rxml::NcName`, and nothing
  writes XML by string but the two stream headers, which escape.
- **End-to-end encrypted Moqui rooms** (C7) are not served; OMEMO messages are kept as they came, unreadable to Moqui,
  never in a bridged room, with no text in snippets, search, notifications or agents. PEP items (OMEMO bundles hold
  public keys) are read by access model: `open` any local user who is not external (an `EXTERNAL_USER` reads it only
  when they share a room
  with the owner), `presence` the people the owner shares a room with,
  `whitelist` the owner.
- **TURN for XMPP calls** (XEP-0215): off unless `xmpp-server@turn-enabled` is true; while off, external services are not
  advertised and a request gets an empty list. On, a credential keyed to the user (`xmpp.<userId>`) may relay to public
  unicast addresses only, never loopback, private, link-local, shared or documentation ranges ([TURN](#turn)); it is a
  relay to the internet within the TURN quotas, as a public TURN service's is. An external user (`EXTERNAL_USER`) never
  gets one, and a user at most `xmpp-server@turn-per-hour` an hour (counted on the distributed cache
  `moqui.xmpp.turn.issued`); a refusal is the same empty list. The count is not exact for a user with
  several sessions at once; the limit on connections bounds those.
- **Push** (XEP-0357) registrations are stored, with their app server's secret encrypted; a notification has the message
  count only, and goes to the app server by federation while it is on, else nowhere.
- **Federation** (C3b, `crates/moqui-xmpp/src/s2s/`, host `src/xmpp/s2s.rs`; off by default, `xmpp-server@s2s-enabled`).
  `xmpp-server@s2s-port` (5269) takes any server's stream on `xmpp-server@s2s-host`; STARTTLS is required before
  anything else (a stanza or dialback before it ends the stream with `policy-violation`), and the TLS handshake asks for
  a client certificate but takes any chain, so what a certificate proves is decided once the stream names its domain:
  SASL EXTERNAL only for a chain under the public roots (or `s2s-ca-file`'s) that names the domain as a DNS-ID, else
  dialback (XEP-0220), which proves only control of the domain's DNS; `s2s-require-valid-certs` turns dialback off both
  ways. Dialback keys are HMAC-SHA256 under the hashed `dialback-secret` over both domains and the stream id (XEP-0185),
  compared in constant time; a node without the secret makes one per process. Every stanza must come `from` a domain
  authenticated on its stream and go `to` one of ours, or the stream ends (`invalid-from`, `host-unknown`,
  `improper-addressing`). Per remote domain a rate (`s2s-rate`, `s2s-burst`), and shared ones for the domains of one parent,
  for those at one source address (but a trusted load balancer's address, which stands for many) and for all (`s2s/limits.rs`): all are asked before any is taken from, so a server past
  its own takes nothing of the others', and past any of them its stream is read no faster. A block list, and a
  limit on the pending dialback verifications and the authenticated domains of a stream; a dialback answer counts only for a request
  the stream made and waits for. The services of other servers' stanzas run at most a part of the request workers at
  once, the streams unread while they are taken, and the messages that come back undeliverable are worked in the same
  places, one after another, a domain's in a part of them (`RETURNED_OF_ONE` in `s2s/mod.rs`); stanza size and depth as the client streams', with a bound on its parts and a
  smaller size before its stream is authenticated (`MAX_PARTS` and `UNAUTHENTICATED_MAX` in `framing.rs`); connections counted per source with the client ports'. What waits to go out is bounded
  by its memory as well as its count, a remote domain and in all (`s2s/pool.rs`), so a server that takes nothing costs a
  known amount;
  a room's copies are made one at a time, of known parts only. A user's stanzas to other servers have an allowance, more
  of it for a server not reached yet. Outbound, at most `s2s-max-domains` streams, idle ones closed, the subdomains of one
  domain a quarter at most, and streams opened only to verify a key a quarter with a small share for a source address or
  parent domain; at the limit the one unused the longest closes for a new one; a remote's servers come from its SRV
  records (or `s2s-hosts`), which another domain's owner writes, so the connection goes only to public addresses
  (`moqui_lib::net::public_addresses`, resolved once and connected to as checked) unless `s2s-allow-internal`, which
  still refuses link-local and cloud metadata addresses. What comes in is routed by the host: the server's ping and
  disco#info are answered and a pending request's answer taken; any other iq is refused `service-unavailable`. A message
  or presence to a local user goes to `XmppServices.receive#RemoteStanza` (internal, `allow-remote="false"`, as
  authorization-off work): its `from` must be of the stream's authenticated domain; refused for a domain an
  administrator blocked, a JID or domain the user blocked, and a sender the user's `CHAT_XMPP_REMOTE` does not take
  (contacts by default: a JID the user added or accepted, never one that only asked, or an existing conversation; of a guarded
  account an existing conversation alone, and it adds nobody and invites only its contacts), and
  dropped without an answer, so a stranger cannot tell a user exists. A taken message is stored through `ingest#Event`
  as the federation bridge's own inbound (it sets the bridge's transport mark only around that one call); its sender is
  a `ChatExternalUser`, never a local identity. Presence reaches a user only from a contact they subscribed to, with its
  state and what an app shows of the contact and nothing else, within an allowance for its server, and never closes a
  session that is slow to take it; a probe is answered only for a contact subscribed to them. A receipt counts only for a message of the conversation with
  the JID it came from. A remote file link is fetched by the federation bridge's adapter with the SMS adapters' guards:
  public addresses over HTTPS only (`s2s-allow-internal` lifts both, never for link-local or metadata), three redirects,
  the bridge's size cap, an unsafe content type stored as `application/octet-stream`. A room is reached from another
  server only when its owner opened it (`federationEnabled`, refused for encrypted and timed rooms); a remote occupant
  is never a local identity but an outside member from joining (agents keep out of the room from then on), a nickname
  clash is refused (with a local member's username or shown name too, compared without case, letter width, spaces and
  invisible characters; look-alike letters of two alphabets are not compared), the members see each as `<nick>
  (<server>)`, a room's people of other servers are bounded in all and of one server, and so are their apps, a person's
  and a room's (the constants of `XmppFederation.js`), and its
  messages are reflected only to the room's remote occupants. One a moderator took out loses every occupant row with the
  removal and is refused until a moderator invites them; a blocked domain's occupants, and its subdomains', are out with
  the block. The block closes the domain's streams both ways and ends its federated calls within 10 seconds on each node
  (`xmpp/blocks.rs`), refuses new ones, and holds in the script at once; only a holder of `ADMIN_CONNECTION_MANAGE` sets
  one (`store#XmppBlock`), and the audit log keeps who and when. A `from` of one of this server's own domains is
  refused on any stream and from the edge queue. Stanzas are not logged; a refusal is logged at debug with the domain
  and reason.
- **A JMP number's JID on another server** (J6, `crates/moqui-xmpp/src/client.rs`, moqui-channels `jmp_client.rs`;
  only for a bridge an administrator or the number's person made with adapter `sms-jmp-client`). The node holding the
  bridge's lease connects out to the account's server: the host its config names or the domain's SRV targets, at public
  addresses only unless `allowInternalAddresses`; TLS always, the certificate checked against the public roots and the
  config's `caPem` for the account's domain; SASL refuses anything weaker than PLAIN over that TLS, and a SCRAM
  server's signature is checked and it may send one challenge. A whole sign-in ends after a minute (`SIGN_IN`). The
  password is kept in the bridge's encrypted `configJson`. From the stream only the
  gateway's messages (or carbons and archived copies of them, which count only from the account itself) are
  taken, by the same checks as `receive#JmpStanza`; a server's ping is answered, anything else is dropped.
- **JMP's account commands** (J7, moqui-channels `jmp_commands.rs`). `JmpServices.list#Commands` and `run#Command`
  (not remote) run only for the JMP bridge's owner, while the bridge's number is routed to them, or a ChatBridgeAdmin,
  and send only to that bridge's gateway, from its number's address; starting a command needs a recent sign-in, and
  the screen sends a step only to one that still asks. What is
  written in the bot room goes to JMP's bot only from the bridge's holder. When an administrator routes the number to
  another person or deletes it, the first person's own bridge, its kept password and its bot room end with it
  (`Jmp.js` `numberPassed`). The answers are data forms shown as text and fields, never markup. A result's SIP account
  becomes that number's own trunk (`apply#SipAccount`, internal; `VoiceTrunk.ownPhoneNumber`), with the JMP preset's
  transport and media and never emergency-capable, while the number is still the bridge's and routed to its owner. So a
  person who is no voice administrator names a trunk's host; what holds it: over this server's federation the answer is
  from the authenticated gateway, and over a JID on another server, whose word it only is, the host must be one of
  `chat@jmp-sip-hosts` or a name under it (`auth.bandwidth.com`, JMP's carrier). The engine resolves such a trunk,
  registers with it, places calls to it and exchanges sound with it at public addresses only
  (`moqui_lib::net::internal_address`); the later requests of a call go where the other side names, as in any call
  ("Who is answered", [SIP](#sip)). It carries its number's calls alone:
  calls in from its address are taken on it only when they are to that number, else on an administrator's trunk at the
  address; a number with no trunk never goes out by it; no other number can be set to it; and its address is neither
  known nor free of the block, as an administrator's trunk's is. It never replaces another provider's trunk, nor the host
  of a trunk an administrator made. It is removed when the number is routed to someone else, set to another trunk or
  removed. People who may present the number as their caller ID call by it.
- **Jingle calls of a JMP number** (J5, host `src/sip/jingle.rs`, `src/sip/jingle_media.rs`). A Jingle iq or XEP-0353
  message to a number's address goes to the SIP engine; a proposal is always answered `proceed` (the session decides),
  and a `session-initiate` rings only a number whose calls are by its JMP bridge, from that bridge's gateway domain (the
  stream's authenticated domain, checked by `receive#PhoneCall`), else it is terminated `decline`; that is asked off the
  engine's loop (`src/sip/routing.rs`), for so many calls of one server or bridge and in all at once, so no server's
  calls keep the engine from hanging up, dialing or placing an emergency call; the call then meets
  the same limits as a trunk's (concurrent calls, the route, call handling). Other actions name a session of a leg here,
  by its id, the way it came (federation or the bridge) and the bare JID of its peer (`JingleSignal::is_of`),
  or are answered `item-not-found` (`unknown-session`). Its media is str0m's full ICE with DTLS-SRTP on a port of
  `sip-server@rtp-ports`, so only an endpoint that completed ICE with the leg's credentials and the DTLS fingerprint in
  the signalling exchanges audio. The remote candidates come from the gateway's stanzas, and each gets the leg's ICE
  checks: a leg takes only UDP ones that name an address a phone can be at (`media_target_allowed`, as for RTP), and at
  most 32 (`Remotes`).
- **Federation behind an edge node** (J4, host `src/xmpp/edge_s2s.rs`, `src/xmpp/wire.rs`; off by default,
  `edge@xmpp-s2s-port`). The edge node's 5269 takes any server's stream for its paired nodes' domains, with the same
  stream checks, limits and dialback as above, under its own certificates and dialback secret. What names a JID its
  pairing does not replicate (`xmppJids`: users not disabled, rooms open to other servers, numbers with messaging) is
  answered `item-not-found` (a room or number) or dropped with no answer (a username, so nobody is told which names have
  an account) there, so a stranger cannot fill the queue with stanzas for invented users once the set is whole; before
  it is, stanzas are queued and the local node decides as above. Each item names the authenticated domain, and the local
  node's `receive#QueuedStanza` takes only the queue's own call (the edge user, an item with its receipt), from the
  domain the item names, never one of the local node's own or a blocked one. Outbound, `send#QueuedStanza` refuses a
  stanza not from the sending pairing's domains, so one paired node cannot send as another. A paired node's block list
  (`xmppBlocks`) is refused at the edge node's streams for that node's domains alone (`Blocks::set_each`), so one paired
  node cannot cut another off from a server; at most 10,000 servers are taken from each. The queue's size caps and
  retention bound what waits for an away node, and stanzas may fill half of a pairing's cap: past it a message is
  returned `resource-constraint`, so mail and other items are not pushed out. 64 stanzas at most wait in memory to be
  queued, the streams unread meanwhile.
- **Upload files** (XEP-0363; the route's row is in
  [Attack-Surface-Routes.md](Attack-Surface-Routes.md#host-routes-and-servlets)). An upload is stored at
  `dbresource://xmpp-upload/<xmppUploadId>/<name>` (`xmpp-server/upload@root` names another root). The token is 32 random
  characters for a slot, and for a chat file the first 40 letters and digits of `singleUseCodeHash(xmpp-server/upload@secret +
  ':' + chatAttachmentId)`. The route takes any method: `OPTIONS` is 204, `PUT` writes, and every other method is
  answered as a read. A file that was put is served at its URL with no expiry: the read checks only the token's row,
  `completedDate` and that the location has bytes, and loads the whole file into memory on a request worker. The content
  type is the one the uploader gave the slot. A type that starts with `image/`, `audio/` or `video/` is served inline,
  except the exact text `image/svg+xml` (a type with a parameter or another case, such as `image/svg+xml;
  charset=utf-8`, is inline). Every answer has `nosniff` and `Content-Security-Policy: sandbox; default-src 'none'`. A
  user's slots are limited an hour, by number and by bytes, and uploads count toward no
  drive quota. `attach#Upload` makes a `ChatAttachment` of the room on the same stored file, with the uploader's file
  name and content type. It refuses an upload that is not the caller's own completed one, and the session then logs the
  upload by its file name at WARN, never the URL whose token reads it. `clean_XmppUploads_daily` (`XmppServices.clean#Uploads`) removes slots never
  put within an hour, a completed upload no chat file has `xmpp-server/upload@unattached-hours` (24) after it was put (so a
  file shared only inside an OMEMO message goes then), and expired FAST tokens. `ChatServices.clear#MessageContent` and `clean#PendingAttachments` remove each chat
  file through `ChatServices.remove#AttachmentFile`: a file under the upload root goes, with its `XmppUpload` rows, when
  no other `ChatAttachment` has its location, so a file put over XMPP goes with the last message that has it (deletion or
  retention); and the `XmppUpload` rows made to serve a chat file to XMPP clients (`get#AttachmentUrls`) always go with
  the chat file (SEC-COM-14, fixed).

## Voicemail

Voicemail ([Voicemail](../interfaces/Voicemail.md)) opens no port: it runs on the SIP engine above, for calls to a
user's number that nobody answers, and on the access number (`PnrVoicemail`) when an administrator sets one.

- **The PIN over the phone.** A caller who presses `*` in a greeting, or calls the access number, can enter a box
  number and a PIN. `check#VoicemailPin` (internal) checks it against the box's argon2 hash and limits failures per
  box, which is then refused from any caller for a while, and per source (the caller's number). The source is a caller ID the caller can fake, so the box's limit is the one that holds: a longer PIN is what
  keeps guesses from reaching it, and a new one has at least `voicemail@pin-min-digits` digits. Wrong PINs can so keep an
  owner from their box by phone for a while; the Calls pages go on working. A box that does not exist, has no PIN, or is blocked is refused in
  the same words after the same hash work and is counted the same way, so the answers say nothing of which boxes
  exist. A few refusals end the call, and a refusal whose answer says `blocked`
  ends it at once. Failures for a number with a box are counted on the box, failures for digits with no box on those
  digits. The PIN is never logged, and weak ones (one digit repeated, a run) are refused
  when set. Accepted, the caller hears only that box's new messages, and its keys act only on them (`act#PhoneVoicemail`
  checks the box).
- **The audio route.** Messages and greetings are under `dbresource://moqui/call/voicemail/`, which no route serves.
  The audio is read through `get#VoicemailAudio` and `get#VoicemailGreeting`, from the Calls `Voicemail`,
  Settings `Phone` and System › Voice `RingGroups` screens' transitions: a user's box is its owner's, a ring group's
  box is its members' (messages) and a voice administrator's (settings and greeting); anyone else gets "not found" (an
  empty JSON answer),
  the same as for an id that does not exist. The email notice attaches the audio when the box's `attachAudio` is on.
  An edge node's engine reads greetings, prompts and, after an accepted PIN, a box's messages through `get#CallAudio`
  and `get#PhoneVoicemailAudio`. The engine writes only through `store#VoicemailFile` (internal), which
  takes a spool path only under `runtime/tmp/voicemail` and a location only under the voicemail root.
- **Uploads.** A greeting upload is at most 10 MB and is checked as WAV or Ogg Opus by its first 96 bytes. In a binary
  with the `sip` feature the server decodes and
  re-encodes it (`convert#GreetingAudio`, internal, which reads and writes only under the greetings' root or the
  prompts' root, both locations under the same one)
  and keeps a minute. In a binary without it the upload is stored as it came, under the same root, with its length
  unchecked.
- **Mail out.** The email notice carries only a link unless the owner turns on the audio or the transcript in it; the
  screen warns that mail cannot be recalled. Transcription sends the audio to the speech provider only when
  `voicemail@transcribe` is on.
- **Limits.** A box holds at most `voicemail@max-messages` (the trash not counted) and takes a limited number of messages an hour
  from one number, and from callers with none; past either the caller hears so and nothing is recorded or deleted. A
  message is at most `voicemail@max-seconds` seconds, spooled to disk as it is recorded; one under a second
  is dropped. `voicemail@prompt-location` names a folder (any resource location) of prompts the engine plays; it is
  empty by default.

## Chat bridges

The bridge layer ([Chat bridges](../interfaces/Chat-Bridges.md), C1) opens no port. The host routes two endpoints for
it (`crates/moqui-host/src/channels.rs`): `POST /channels/{bridge}/webhook` and `GET /channels/{bridge}/media/{token}`
(their rows are in [Attack-Surface-Routes.md](Attack-Surface-Routes.md)). The adapters registered
(`crates/moqui-channels/src/lib.rs`, `adapters`) are SMS for Telnyx, Twilio and Sinch, RCS for Twilio and Sinch,
GroupMe, a phone's SIM, iMessage through BlueBubbles, JMP and the JMP client, and the mesh ones. The iMessage bridge's
webhook has no signature: its proof is a secret in the URL's query.

- **Input.** No screen transition names `ChatBridgeServices.ingest#Event`: services and code in the server call it (an
  adapter, after its
  own checks of a webhook's signature or a gateway's session; [services and
  `allow-remote`](Attack-Surface-Web.md#services-and-allow-remote)). It authenticates the bridge by its inbound token
  (`check#BridgeToken`: the SHA-256 against `ChatBridge.inboundTokenHash`, in constant time; a bridge with no hash takes
  none) and refuses the whole batch, storing nothing, for an unknown or disabled bridge, a wrong token, a malformed
  transaction id, more than 200 items or 1 MB, or an item that names a local user. An item posts only as an external
  actor (no login, no `UserAccount`) into a room mapped to that bridge (`noMapping` otherwise), as a
  member a moderator has not taken out, edits and deletes only its own messages, and carries plain text (escaped to
  HTML). An item's `attachments` are refused (`attachmentsUnsupported`); its `media` (up to 10 an item) is fetched,
  outside the message's transaction and within a time and a size for a message and a batch, and
  stored by `store#BridgeMedia`, with a type from a fixed list (else `application/octet-stream`) and a name with no
  path part. `transportVerified` is honored only under the context mark of that bridge. A puppet link to a local user is provenance, never authority. A person's own bridge
  (iMessage, JMP, SIM, GroupMe) makes and maps its rooms itself, for its owner, and an item of what the owner wrote on
  the other side (`ownerEcho`) posts as the owner; an administrator maps the rooms of every other bridge. Its messages fetch no link
  previews, reach a room's agents only under the room's `agentsReadExternal`, and never start the framework's agents.
  A room linked to another network's room or group counts as one with people from outside from the link on, before one of
  them writes (`moqui_core::service::chat::rooms_without_agents`, one rule for `find#AgentHiddenRooms`, the chat agents, remote
  members and a call's assistant).
- **Output.** A room's messages go only to the networks it is mapped to; a link to an external room grants
  no rights. Delivery rows keep no message text. Two other entities do: a refused queued webhook is kept whole in
  `ChatBridgeWebhookRefused.requestJson` for 30 days (the body, the headers but cookie and authorization, the
  signature header), at most 1,000 a bridge, and a batch keeps its items in `ChatBridgeInbound.batchJson` until it is
  done. No service answers them; the database and the entity tools read them. A send that could not reach the provider
  keeps the HTTP client's error as the delivery's `lastError`, and `get#EventDeliveries` answers it as `error` to
  any reader of the room (`get#Timeline` gives each message's `delivery`): the text is `HTTP POST <scheme://host/path>
  failed`, and the path of a Twilio or Sinch send holds the account SID or project id. The delivery worker gives each bridge's
  work to one of a few threads, fewer of them for one person's bridges, for all persons' together and for those that answer slowly
  (`chat_bridge_jobs.rs`), as an iMessage or JMP bridge calls a server its owner chose, which may take its time. An adapter that
  refused its `start` is tried again after a wait, and `deliver_head` holds a bridge's rows while the bridge is not
  started, as for a disabled bridge or a missing adapter. An answer of a person's own Mac has a longest size, a
  page of its messages a larger one, and only a file may be as long as a file may be (`bluebubbles/api.rs`). Every request of the SMS adapters goes through a client that refuses a
  URL that is not https before anything is sent (`RestClient::https_only`, set unless the bridge allows internal
  addresses, a test's fake), so `send#BridgeDirect` (the system's texts), which calls `adapter.deliver` without `start`,
  the inbound file fetches and Twilio's `roster_of` send no provider key in clear text. A sent text carries the bridge's status callback URL to the provider, and a file
  goes out as `/channels/{id}/media/{attachment}.{expiry}.{signature}`: the token (an HMAC-SHA-256 over bridge,
  attachment and expiry) is the only control of that route, and the file must belong to a message with a delivery to
  that bridge; it is served as an attachment with `nosniff`.
- **Webhooks.** On a full node an unknown bridge, a missing adapter and a disabled bridge answer 401 before any parse,
  and the adapter verifies the signature before the replay cache and the parse: Telnyx Ed25519 over `timestamp|body`,
  Twilio HMAC-SHA1 over the configured public URL and the sorted form (never from a `Host` header), Sinch HMAC-SHA256
  over `body.nonce.timestamp`. The replay window is the smaller of the adapter's tolerance and half the replay cache's
  life (`chat_bridge_web.rs`; the cache lives 300 seconds by default, so 150 seconds either side for Telnyx and Sinch),
  and the keys are rows of `moqui.security.SignatureReplay`, which the system-message HMAC check shares and every
  cluster member sees (`service/replay_store.rs`); the cache's live time bounds only the window and how long a key is held. Twilio's signature has no time in it: a copy is caught
  by the replay cache while it holds it, and after that by the ids. A text is deduped for good by its
  `ChatEventExternal` row; a STOP or START keyword is applied before that, by the provider's message time:
  `SmsOptOut.keywordDate` holds the time of the last one applied, and an older STOP or START is stale (a HELP, or a STOP
  noted from a provider's refusal, sets no `keywordDate`). The host works a few webhooks of a bridge at once and lets a
  bounded number wait (`AT_ONCE` and `WAITING` in `channels.rs`), so one bridge's do not hold up another's. A request
  takes such a place once its signature is good (`webhook_refused`); before that it waits among its sender's own, two of
  which are checked at once (`CHECKED_AT_ONCE`), except one whose signature only a paired local node checks; an iMessage webhook, once its secret and a repeat of its event are checked, is answered before
  the message it names is read, which the bridge's own thread does, one after the other (`bluebubbles/named.rs`). Its once-only mark is a `ChatBridgeInbound` row with status
  done; the batch clean-up deletes other done rows after 30 days and keeps the `signal:` marks. On an edge node (or an all-in-one
  node for a paired node's bridge) the Twilio and Sinch adapters' signatures cannot be checked, so
  `chat_bridge_edge.rs` queues any POST that has the signature header, whatever its value, within a rate for a
  client address and one for a bridge (`EdgeRates::take` takes both tokens or
  neither, the bridge's first); there a bridge that exists answers 200, 400 or 429, and a disabled one and an unknown
  one 401, before any rate is spent, and none of these counts for web protection. The webhook path has no secret of
  its own, so an anonymous caller still spends a bridge's allowance. The local node verifies the signature again (`apply#EdgeWebhook`, only for the queue's delegate user with
  the item's receipt), with the time the edge node wrote as the time checked.
- **Texts that come in.** A text is taken only for a number whose `messagingBridgeId` is the webhook's bridge. A text
  from a number not seen before makes a pair room, a member row for each user the number reaches and a joined push
  unless the spam filter hid it. Past `channels@new-pair-rooms-per-day` such a text is kept in its pair room out of every
  user's sight with no push (each member's filter `CmfSpam`, a note on the message; Not spam brings it back), and the
  voice administrators (`VoicePolicy.alertUserGroupId`, topic `VoiceAlert`) are told once a day; `search#ChatEvents`
  leaves out a room the user has out of sight unless the Spam view's `includeFiltered` asks. Its files (each up to
  `maxInboundMediaBytes`, 5 MiB by default) are written under `chat@attachment-root` with no uploader, so no user's
  daily upload quota counts them; a bridge's inbound file bytes are counted a day in the `BridgeMedia` scope of `moqui.server.BucketCounter`,
  and a file past `channels@inbound-media-bytes-per-day` is named as not received. An inbound text runs app providers as a staff user: `file#ExternalConversation`
  signs in the room's first enabled local member (`internalLoginUser`) and calls `call#Providers` with the hook
  `external-conversation` (`mutation: true`), and the spam filter calls the `call-context` hook the same way for a
  first contact. With `VoicePolicy.smsSpamLookup` Y a first contact also causes a paid Twilio Lookup, at most
  `smsSpamLookupMaxPerDay` (100) a day. A Twilio bridge's file fetch carries the API's Basic credentials to the URL in
  the signed webhook's `MediaUrl{N}` only at the API's own origin or the media service's (`media_auth`, SEC-COM-96), and
  the paging of `ParticipantConversations` follows a `next_page_url` that starts with `conversationsBaseUrl` as a
  string. A group text makes, deletes and hooks Twilio Conversations on the provider account with the bridge's
  credentials (`providers/twilio/group.rs`).
- **Spam and blocks.** System › Voice `Spam` has five transitions to `SmsSpamServices` (`update#SpamFilter`,
  `store#SmsSpamRule`, `store#SpamVote`, `delete#SmsSpamRule`); each checks `VoiceAdmin`. Chat's `notSpam` and
  `reportSpam` need a current member row of a phone room and change the room for every member (`SmsSpam.js`: `notSpam`
  sets `notSpamDate` and clears each member's `CmfSpam`; `reportSpam` puts teammates' rooms in Spam). `roomBlock` is
  Chat's third.
- **Administration.** `find#Bridges`, `store#Bridge`, `store#RoomBridge` and `end#RoomBridge` need `ChatBridgeAdmin`.
  `ChatBridge.configJson` is an encrypted field and never returned; the inbound token is kept only as its hash.
  `retry#Delivery`: the message's sender, a moderator of the room, or `ChatBridgeAdmin`; anyone else is told "not found"
  or "not allowed" with the same parameters.
  `ChatBridgeAdmin` is granted to `ADMIN` by `ChatBridgeSetupData.xml`. The Chat screen's `bridgeChoices`,
  `storeRoomBridge` and `endRoomBridge` transitions call `find#Bridges`, `store#RoomBridge` and `end#RoomBridge` with
  authorization disabled; each service checks the permission itself. System › ChatBridges has three transitions,
  `setDisabled` (`store#Bridge`), `retryDelivery` and `replayRefused` (`replay#RefusedWebhooks`, which checks
  `ChatBridgeAdmin` too). A person's own bridge (GroupMe, iMessage, JMP, a phone's SIM) that an administrator disabled is
  not connected again by its person (`PersonalBridge.js` `disabledByAdmin`), only by an administrator; no screen edits a bridge's `configJson`, name or token, and `store#Bridge` replaces
  `configJson` whole and checks only that it is JSON. The SMS adapter
  (`crates/moqui-channels/src/sms.rs`, Telnyx's settings in `providers/telnyx.rs`) reads from the bridge's
  `configJson`: `apiKey` (sent as `Authorization:
  Bearer`), `apiBaseUrl` (`https://api.telnyx.com` by default), `publicKey`,
  `webhookToleranceSeconds`, `maxInboundMediaBytes` (at most the adapter's 20 MiB cap) and `allowInternalAddresses`.
  The other adapters' secrets are in `configJson` too: Twilio `authToken` and `apiKeySecret`, Sinch `keySecret` and
  `webhookSecret`. `start` refuses an `apiBaseUrl` that is not `https://` (`http://` only with
  `allowInternalAddresses`), and every request of the adapter goes through `SmsAdapter::client`, which refuses a URL that
  is not https before anything is sent (`RestClient::https_only`, unless the bridge allows internal addresses), so
  `deliver`, `send` and a bridge whose `start` failed send no key in clear text, and a bridge not started this round
  sends nothing.
  Files a text names are fetched from public addresses only (3 redirects, each checked, 30 seconds, 20 MiB) unless
  `allowInternalAddresses` is set off a production instance (`sms.rs`: a production instance ignores it), which lifts
  the address guard for the API calls and the media fetch of that bridge ([the internal-address
  guard](Attack-Surface-Outbound.md#the-internal-address-guard)).
- **Group texts and phone names** (plans/archive/Comms-Messaging.md §9). Text a number (`open#PairRoom`, Chat's `textRoom`,
  Calls History's `textNumber`) takes up to 8 numbers, comma-separated; each is checked as a send to it is
  (`check#SmsSend`) before the group's room is made, and a group's reply checks each number again before the one group
  MMS goes, each recipient counted toward the day's limits. A group MMS that comes in is the group's room only when our
  number is among its recipients on that bridge; its sender is always kept, our own numbers are never its others, a
  short code keeps a room of its own, and an outside number starts a limited number of new group rooms a day with one of our
  numbers (past that, the sender's pair room), so a sender cannot flood the number's users with
  rooms. `find#PhoneNames` (Chat's `phoneNames`, a GET) answers, for up to 50 E.164 numbers, only those of phone rooms
  the caller is in (their mappings), within an hour's limit for a user (`moqui.sms.names.asked`), the first contact name
  the apps' `call-context` providers give the caller (`call#Providers` as the user, the apps they may open); it takes no
  other user's id, so a user learns of a number only what their own apps would show them for a call from it, and
  cannot read an app's contacts by guessing numbers. `open#PairRoom` has an hourly limit of new rooms a user (`newRoomAllowed`, SEC-COM-99): each call with a new number
  makes a room and member rows for all the number's users and pushes "joined" to them, and it makes the number one of a
  phone room the user is in, which is all `find#PhoneNames` asks, so the bound on what a user with a text number reads
  of an app's contacts is the providers' own answer for that user and the hour's limit.
- **Internal services.** `send#Message`, `edit#Message`, `react#Message` and `redact#Message` take `senderActorId` only
  with authorization disabled. `get#LocalActors`, `get#ActorNames`, `get#RoomBridges`, `check#BridgeSupport`,
  `get#BridgeCapabilities`, `wake#BridgeDelivery`, `run#BridgeDeliveries` and the
  `ChatBridgeServices` internals are written for callers in the server. The attribute that says so is not enforced.
  The internals are `store#BridgeMedia`, `send#BridgeDirect`, `lookup#BridgeNumber`, `store#MappingThread`,
  `note#DeliveryReceipt`, `note#DeliveryPath`, `file#ExternalConversation` (`authenticate="false"`), `apply#EdgeWebhook`
  and `store#EdgeMedia`; `SmsServices` `ensure#PairRoom`, `check#SmsSend`, `note#SmsSent`, `release#SmsSend`,
  `note#SmsKeyword`, `note#SmsOptSignal` and `receive#Sms`; `SmsSpamServices` `judge#SmsText` and `note#SmsJudged`
  (`authenticate="false"`) and `purge#SpamRooms` (`authenticate="anonymous-all"`). No screen transition, REST file or
  token route names any of them (grep of `runtime/components`). `apply#EdgeWebhook` refuses any caller but the edge
  queue (`called_by_queue`); `store#EdgeMedia`, which only the queue kind `chatMedia` names, makes no such check and
  reads the `contentLocation` it is given, to serve at the bridge's media route for the `tokenHash` and `chatBridgeId`
  its caller names. `org.moqui.SmsServices.send#SmsMessage` is `authenticate="anonymous-view"` and takes `fromNumber`
  and `userId` from its caller; its callers are `UserServices.send#AuthcCodeSms` (which maps `contactNumber` and
  `message` only) and mr-mantle's `MessageDeliveries.js`, and no transition names it.

## Chat commands

A user's direct room with the node's user `_NODE_` takes each line as a command ([Chat-Commands](../tools/Chat-Commands.md),
plans/archive/Chat-Mesh.md §4.5). `ChatCommand.secas.xml` queues each message of a room the node is a member of, and
`ChatCommandServices.handle#NodeLine` (`type="rust"`, `allow-remote="false"`, granted to nobody) runs it after the commit,
reading the message, its sender, the room's members and its `ChatEventExternal` origin from the database. It takes a line
only from a local user's message in a direct room of exactly the user and the node, sent from a local session or through
a bridge whose adapter declares `sender_verified` (a mesh radio on a trusted link); everything else gets one vague line. A registered
command (`moqui.chat.ChatCommand`, seed rows only) runs as the user, with authorization on, under its service's own
grants, after the node checks the row's permission. The `moqui>` command line's `service`, `entity`, `js`, `cache clear` and
`status` run through moqui-host's `Extension::chat_command_line` with the prompt's gates (the dev tools,
`terminal@command-line`, `SSH_SHELL`) and its place rule, asked of the sender's request when the message is sent
(`Extension::chat_command_place`, from `queue#NodeLine`, which passes it to `handle#NodeLine`; no HTTP request, as from
XMPP, an API key or a scheduled send, never meets it), inside the Tools app's screen as at the prompt; from a bridge they
and `assist` run only inside the admin session of §4.6 (below). From any origin an `entity`
find of an entity with an encrypted field is refused, and a JSON answer with a secret-named field or a field named as some
entity's encrypted field is withheld; a plain value of a local `js` line is not filtered. Answers are kept out of snippets, pushes and the search index
(`send#Message` `privateText`). A sender must hold `CHAT_COMMAND` or `SSH_SHELL`; a forwarded message and a message of an
agent's run are never commands. `assist` starts an agent run as the user (`AgentServices.start#ChatCommandAssist`, granted to nobody). Every command
and refusal is a `TerminalSession` row of kind `chat`, with the prompt's audit text (no arguments, `js` as a digest).
`open#NodeRoom` and the framework's commands (`run#Help`, `run#Status`, `run#Jobs`) are granted to `ALL_USERS` and check
`CHAT_COMMAND`, `SSH_SHELL` or `ADMIN_OPERATION_VIEW` themselves.

### Admin commands over a mesh

From a bridged sender (a registered mesh address; [Chat-Commands, Admin over a mesh](../tools/Chat-Commands.md#admin-over-a-mesh),
plans/archive/Chat-Mesh.md §4.6) every command waits on `chat/mesh@admin-commands` (`off` by default: none; `registered`; `admin`,
logged at start), and the command line's commands and `assist` on the gate of `crates/moqui-core/src/service/mesh_admin.rs`,
which holds the seven checks in one function: the instance at `admin`; `MESH_ADMIN` (sealed, `ADMIN_ADV`), and
`SSH_SHELL` for the command line; admin turned on for that address by its user (`enable#AddressAdmin`: their own address,
a signed-in request over IP, and a strong sign-in, a password and a second factor or SSO, in the last hour; never from an
agent's run or a mesh line); an unlocked session of that address (`unlock <code>` through
`validate#UserAuthcFactorCode`, which takes the code, or `unlock` alone with the trusted mark `MeshAdminTrust`, set only
by another holder of the sealed `MESH_ADMIN_TRUST`); the replay checks passed (the adapter's `accept#Line` before it posts
the line: not earlier than the last accepted sender timestamp, where the network's messages carry one, its hash not seen, an app's ` ~<counter>.<mac>` good with a
counter past the last; the node finds the accepted line by the event id it was posted under, so a line through any other
way in, another bridge or a forged post, meets none); a direct message over a trusted link (the adapter's
`sender_verified`; a channel never posts as a user, a shared prefix is refused); and, for `service`, `cache clear`, `js`
and a registered command marked `changing`, the confirmation number from the same address within
`chat/mesh@confirm-seconds`. The receiving bridge's trusted link is checked for `unlock`, `lock` and `where` too. A
refusal ends the session; a wrong code, a bad MAC or a wrong number doubles the wait (never a lockout),
and every tenth tells the user and `ADMIN`; a replay (a line seen before, an earlier timestamp, a counter not past the
last) is dropped and audited, never counted, so a recorded line cannot lock its holder out; each unlock is told to the
user and `ADMIN`; `lock all` from any of the user's radios, or by a holder of `MESH_ADMIN_TRUST`, ends the sessions and turns admin
off until it is turned on again over IP. `js` from a bridge runs only inside such a session, and its plain answer is
withheld when it looks like a key or a token (a heuristic). Within a session the command line otherwise has the user's
full authority, as the plan intends, and `js` can do what the server can. The mark is defence in depth: it closes the
known paths to widening the session's own access, not every path a script with the server's power has. A command runs
marked as a command over a mesh (`ExecutionContext::mesh_origin`, never cleared by a script), and the mark goes with the
work it hands on: other contexts, async calls, worker closures, stored queued calls and outbox rows (`meshSession`), and
an `assist` run a line started (its steps and tool calls). Under the mark, whatever the authorization: the entity layer
refuses every write of an entity of `use="configuration"` and of `mesh_admin::GUARDED_ENTITIES` by name (the mesh
admin entities
and radios and a run's mark, an account's sign-in and credentials, group membership, permissions, capability bundles,
artifact grants and filters, sign-in providers, the keyring and vault access, service jobs, the outbox, scheduled chat
messages, and the rows that hold code: wiki spaces, database resource rows, agent code policies and scripts, webhooks,
git rules, report definition versions, email rules, and the nontransactional entities that grant access or run later:
drives and shares, wiki space users, git repositories, mirrors, leases, CI environments, runners and secrets,
deployments, data sources, a managed instance's actions and shares); the resource facade refuses writes, deletes and moves of any file
on the server's disk but under the runtime's tmp (the location resolved to its path, `..` and `scheme:` forms
included), every `git://` location, any location with a `.` or `..` segment and, in any segment, `.env`, keys and
certificates and any file the server runs or compiles (`.fancy` templates among them), each change of a change set
checked; a member's `agentRef` and a conversation's service names run only when the server lists them for that use; an agent run started under the mark keeps it on its `MeshAdminRun` row for every step, tool
call and resume; the conf is not changed or
reloaded; SQL that changes the database and database jobs are refused; `require#RecentAuth` is not passed for disabled
authorization; the `MeshAdminServices` writes need a signed-in request over IP; and a `service` line is a generic call.
A sender timestamp more than 10 minutes ahead of the server is refused and not kept, so a radio whose clock ran ahead
cannot lock its own address out. An agent's write over a mesh becomes a confirmation, decided by
`Decider::mesh` (moqui-llm, channel `mesh`), made only from the open session of the run's address and never in an agent's
context. The unlock code, `lock` and `where` are answered by the adapter and never posted to a room. Each session,
command, confirmation and refusal is a `TerminalSession` row (`mesh-session`, `mesh-command`, and the node's `chat`), with
names and targets, never arguments.

| Threat | Answer |
| --- | --- |
| A replayed message | A message is known by what its sender's packet carries, never by when it was heard: the sender's timestamp (MeshCore) or the packet's id (Meshtastic), with the sender's key. One heard again is the message already posted, whichever room the radio used last, and a command line, and one that changes what a radio follows, is kept to be known again (a day and by its order; 30 days where only an id is carried). Single-use unlock codes (a TOTP step is used once too), the confirmation echo and the app's counter stand beside it. Where the messages carry no time of the sender's, nothing says how old one not heard before is: there `unlock` alone is refused without a command key, whoever is marked trusted, and a command whose message has no id either is not taken. |
| A stolen or copied radio (its key can be exported) | The unlock needs the person's second factor; `lock all`; notices of each unlock. For a user an admin marked trusted, only `lock all` and the notices: the mark trades this defence for access, and the dialog that grants it says so. Its lines and posts go on as the person until it is unlinked: by them, by the account's sign out everywhere or an administrator's revoke of its access, or by a password change that ends the account's keys. The code that links one needs a sign-in in the last five minutes |
| A revoked or lost phone that made a radio's command key | The command key ends with the device, and admin commands are off for that radio until its user turns them on again |
| A forged sender | Direct messages are authenticated by the radios; ambiguous prefixes refused; channels never post as a user; a line not accepted by the adapter meets no replay check |
| Someone on the radio's TCP network | Local addresses only by default; a TCP radio away from this machine verifies its senders, for commands and positions, only when a holder of the sealed `MESH_ADMIN_TRUST` trusts its network, after a recent sign-in. Posts, follows and direct rooms are not held to that: they are taken as the registered users' from such a radio too, never in an encrypted room or one whose messages disappear, and the Mesh radios section says so. Not further defended: a network of its own, or USB |
| Someone reading the traffic later with a captured key | Not defended (no forward secrecy is documented): answers carry no sealed values, a confirmation names a command's target and never its arguments, and a command's arguments should not carry secrets |
| Guessing codes from a stolen radio | The doubling wait, the administrators told after some, the session's end on any refusal |
| Jamming or flooding | Not defended; commands have the first priority in the airtime budget |
| A flaw in the mesh's own cryptography or its closed apps | The unlock and the app's MAC do not rest on it; registered-address identity does |

## Conf-level shell providers

A component's MoquiConf.xml may register a provider of the hooks the framework asks for whoever acts (`screen-facade/shell-providers`; only `sms-consent`, `shell-indicator`, `same-organization` and `socket-room`, `CONF_PROVIDER_HOOKS`; any other element is logged and left out). The framework's own conf (`MoquiDefaultConf.xml`) registers `framework.locationSharing`, `LocationServices.get#ShellIndicator`, the app bar's "Sharing location" chip for every signed-in user whatever apps they may open (`/shellIndicators`, [Routes](Attack-Surface-Routes.md)): it runs with authorization disabled, as every conf provider but `socket-room` does, and is safe so because it reads only the caller's own active shares (a count and their ends, by `ec.user.userId`; no audience, position or other user's row) and answers nothing with no user; the chip's action is a path of this site (`/qapps/maps/MyShares`), and the shell keeps only same-site paths (`indicatorPath` in `WebrootVue.qvt.js`'s `moqui.shellIndicators.set`: a path starting with one `/`, no `//` or `/\`, no space or control character; anything else is no action). call#Providers asks it after the apps' providers for every caller, the system with no user included, with authorization disabled, since the deployment's conf names it: such a provider answers only what its hook asks; conf providers are always asked beside an app's provider of the same name, a "no" from any provider wins, and a provider that fails refuses the text (Mantle's check#SmsConsent reads consent and suppression rows and answers yes or no, nothing else). A promotional text counts against its number's day of promotional texts (VoicePolicy smsMaxPromotionalPerNumber, 1000), and one with no user not against the system's own budget, so a campaign cannot use up sign-in codes; a notice with no user from another number than the system's counts for that number, apart, with the same limit. Marketing's texts (the ledger's SMS channel, MdcSms: each attempt is handed to the framework's `org.moqui.SmsServices.send#SmsMessage`; the consent answer and STOP handling are `mantle.party.MessageSmsServices` check#SmsConsent, which mr-mantle's `MoquiConf.xml` names as the `sms-consent` provider, and note#SmsKeyword; no screen transition names either) are sent as the system from an SMS sending profile's number, which must be one of the organization's telecom numbers that is one of ours with a messaging bridge (MESSAGE_SENDING_CONFIGURE sets it); each text is checked for `PcpSms` consent on the send's topic and the SMS suppression before the call, and again by the framework's sms-consent hook (yes only for a party holding the number with PcpSms granted, for that number or for none by name, with an organization that owns the sending number and no suppression there); a STOP the framework keeps becomes a PcpSms withdrawal and a suppression (an EECA on SmsOptOut, in its own transaction), and a START ends neither; a lost answer is uncertain and never resent; no link, token or tracking in a text. One notice goes by text, that a store's order shipped (`mantle.shipment.ShipmentServices.send#ShipmentStoreText`, called by the rule on the shipment's status and not remote): its recipient, organization and words come from the shipment, it goes only by the organization's sending profile for transactional texts, and the same consent is asked when it is queued and at the hand-off. PASS Email preferences may leave a text message topic, never join one.

`socket-room` alone runs as the user with authorization on (`ask_room` in `crates/moqui-core/src/screen/shell.rs`), whatever its caller has, since what it answers is what that user may see ([Rooms](../tools/Comms.md#rooms)). A user without a grant to the service is refused. The service runs in a context of its own and cannot tell who opened the socket, so the socket does (`is_themselves` in `crates/moqui-host/src/notws/room/asking.rs`), at the join and at each renewal, every 35 seconds: a web session that somebody signed in as another user (Login as, or any login by a service with no credential of the user, `SIGNED_IN_BY` in `crates/moqui-core/src/user/session.rs`) or that is a presenter's (`moqui.presenter`) is in no place (`tests/it/notws_room.rs`, `a_session_of_login_as_is_not_the_users_own`). App code cannot lift either mark. A presenter's content tab and the browser of a picture have no socket at all (`session_user_id` in `notws.rs`). A socket opens with a login key only of the account's own (`KeyScope::Account` in `login_key_user_by_hash` and `check_login_key`): an access token, an app password and a key made for one use answer 401. An agent's run holds neither a session's cookie nor such a key. Only the notification socket asks it: it is no hook of an app root and `call#Providers` refuses its name, so no request runs it with parameters of its own.

Who is from outside is no part of its answer: `right_of` in `asking.rs` asks `user::is_outside_account` (a read that fails counts as outside), and by that a card says `outside`, has the name the person chose (`publicName`) or none, and never a user id, username, `memberId` or tab, for whichever viewer; and a viewer from outside gets no status, no `userId`, and a name only with the chat's word that they may write to the person (`Member::name_of`, `card` and `near_tabs` in `room.rs`), which holds for two minutes at most. A provider can let somebody be seen from a zone they are told nothing of (`zones[].seen`), the one case in which a person is watched who is not told of the watcher; the page has to say so always ([Rooms](../tools/Comms.md#seen-from-a-zone)). `saysOnly` keeps the words of a component's extensions from a visitor, both ways. Tests: `room_tests.rs` (`one_from_outside_is_told_by_the_name_they_chose_or_none` and the three after it) and `tests/it/notws_room.rs`.

## Open questions

These are gaps in this pass. A line that was read is stated above and is not repeated here.

- `crates/moqui-rtc/src/sfu/` and `crates/moqui-host/src/rtc/mod.rs`, `media.rs` and `driver.rs` were not read: whether one participant can make a recording reach its total size with high-bitrate video was not settled (a leg is held to `media-server@leg-packets-per-second`, and to 1,000 frames a second of the recorder's queue, so it cannot fill that alone: ASVS 17.2.5, 17.2.7). `push_crypto.rs` `encrypt_with` and the VAPID signer (the token's audience and lifetime), `moqui_lib::http::RestClient` (how the timeout, the resolver guard and the redirect policy are applied; whether the push timeout bounds the whole of a slow answer), the edge queue (`crate::edge::queue`: its size limits, how long a delivered item's idempotency key is kept, that `contentLocation` is always the queue's own copy) and the tests of these areas were not read.
- BasicComms: the `Settings` screens `Index`, `Calls`, `Chat`, `Devices`, `Identities`, `Rules`, `OutOfOffice` and `TextBlocks`, the `Home` and `Panel` screens, the `*Tui.xml` screens, `template/FilePickerTransitions.xml`, `ComposeServices.xml`, `CommsHomeServices.xml` and `FilePickerServices.xml` were not read. `ChatScreenServices.xml` and the `Calls`, `Inbox` and `Settings` screens were read only for their transition names, authorization calls and file responses. `Settings/Chat.xml` was read for its chat preferences (the transitions from `savePreferences` to `unblockPerson` and those of the status presets, each with an explicit `in-map`), not for the GroupMe, iMessage, JMP and mesh ones added since; its one whole-context call, `applyNotifyDefault`, was not followed into `apply#NotifyDefault`.
- `Chat.qvue`, `Call.qvue` and `CallGuest.qvue` were not read: what the clients do with relayed call frames, guest names and a forwarded message's body (`v-html`) was not checked. Nor was how they show a caption's `text` and `name` (as text or as HTML), an external sender's `displayName`, a delivery's `error` or an RCS message's `metadata`. `ChatExternalUser.avatarUrl` is stored from a bridge's item (up to 1,024 characters, any scheme), and no service that was read returns it.
- mr-boss's own people search (`ironstone.shared.ChatterServices.search#Users`) was not read. Its `get#CallTarget` (`chat-target`, `call-target`) refuses a user whose party Mantle's `PartyReach.js` `visibleParties` does not answer: one the Comms grant's entity filters (`MANTLE_USER_ORG`) keep out, another user's personal contact, or staff of an internal organization the user neither sees nor shares a top-level organization with (SEC-BOS-98).
- `mantle.party.CommunicationServices.get#RecordLinkInfo`, which mr-boss's `record-lookup` provider reaches with the request's `recordEntityName`, takes a fixed list: the record types registered as `RecordLinkType` rows ([Record rooms](#chat) above). `ChatServices.create#Room` for `CrtRecord` when no `record-lookup` provider answers (the caller's entity string) was not read.
- Whether a guest who waits in the lobby longer than `calls@ring-seconds` can still be admitted was not traced (`expire#Calls` closes an offered leg after that time).
- Whether `web-protection` matches `/call/*/joinGuest` against the token route's path as written was not read (the guard's matcher), and whether its `max-per-client` connection cap applies to `/callws` was not traced.
- `docs/interfaces/Chat-Keys.md`, `WebRTC.md`, `SMS.md`, `Chat-Bridges.md` and `RCS.md` were not compared with the code statement by statement.
- TURN: the `turn-server-proto` crate was not read (whether it compares MESSAGE-INTEGRITY in constant time, or answers an unauthenticated request with a reply larger than the request). What the server keeps by client address is bounded: a nonce is computed from the address, the time and a secret (stun-proto 3), so an address that only asks leaves nothing. One that signed in is kept until its allocation ends, and without an allocation for as long as the server runs, so `Turn` lets a username sign in from at most 256 addresses (`MAX_ADDRESSES`). The rest of `turn_probe.rs` and the TURN tests were not read.
- TURN: whether a relay is ever bound to an IPv6 address was not settled; `is_public` takes `internal_address`'s IPv6 rule and refuses NAT64 whole ([Outbound](Attack-Surface-Outbound.md#the-internal-address-guard)).
- XMPP: the edge link's authentication (`edge_link/mod.rs`, the accept side), on which the tunneled client address rests, was not read. How the HTTP listener computes `ClientAddr`, `crates/moqui-host/src/xmpp/upload.rs` (the `/xmpp-upload` route) and its web protection, and `moqui_lib::source_guard` were not read.
- SIP: whether rsipstack takes a server dialog's remote target from the INVITE's Contact (`get_or_create_server_invite`), what `InviteDialog::handle` checks of an in-dialog request besides its CSeq, and whether rsipstack sends a BYE to the Contact of a call that was answered and never ACKed (a forged trunk-address INVITE over UDP would then aim a request without credentials) were not read. How long rsipstack keeps a server transaction this side never answers, and whether `incoming_sender` or the transaction table has any bound, were not read.
- SIP: the types and the configuration `ua.rs` begins with (`TrunkConfig` to `DialRequest`), its `register_at` (the REGISTER to a trunk) and `send_request`, and the host's `leg.rs` outside the worker's loop, `ivr.rs`, `edge.rs`, `owners.rs`, `trunk_lock.rs`, `prompt.rs`, `audio.rs`, `voicemail.rs` and `phones.rs` were not read. Whether a leg sends RTP before it is answered was not read. What bounds the pool that runs a leg's `note#PhoneLeg` calls was not read. Whether the host keeps rsipstack's INFO lines (whole messages) out of the log was not read past the comment in `logging.rs` ("rsipstack at WARN").
- Whether a span or an `ArtifactHit` records service parameters (a `pin` or `ha1` passed to a service) was not settled; a grep of `crates/moqui-core/src/service` found none.
- SIP: `VoicemailServices.expire#VoicemailTrash` is `authenticate="anonymous-all"`, takes no input and deletes only trash past `voicemail@trash-days`. Which callers name it was not traced.
- SIP: opus-rs was not read: whether any packet reaches one of its unchecked indexes out of range was not settled. The WAV and Ogg readers of uploaded greetings and prompts (`crates/moqui-audio/src/wav.rs`, `ogg.rs`, `decode.rs`; formerly in `crates/moqui-host/src/sip/`) were not read.
- SIP: `CallHandling.js` `evaluate` builds any user's call plan with no ownership check. No screen or script under `runtime/components/base`, `addon` or `dev`, or in `crates`, names its service by grep; other callers were not traced. The bodies of `CallHandling.js` (plans and routing), `CallQueues.js`, `CallTransfers.js` and `Ivr.js` beyond their guards were not read.
- Voicemail: a box's `notifyEmail` is any address the box's user types, with no confirmation; with `attachAudio` each message's audio is mailed there. Whether the `EmailMessage` rows made this way are rate-limited or audited was not read.
- Voicemail: whether the phone-access answers tell an existing box from a number with none after a block was not settled.
- Recording and captions: whether an account gets a personal drive with a quota by default, which decides how much the recording quota does, was not read. Captions keep running, on the starter's quota, after the starter leaves the call; whether `Calls.js` stops them when that user's last leg leaves was not read. A captions thread that panics leaves its room in `calls_running`, so a later start only sends the notice again until someone stops captions.
- Bridges and texts: whether room retention deletes `ChatEventExternal` rows (an old signed Twilio text sent again would then appear as a new message) was not read. Whether web protection's request limits apply to `/channels/` answers that are not counted as failed sign-ins was not read. `Voice.js` `grants`, `classify` and `toE164`, on which every send check rests, `CallHandling.js` `blockNumber` and `blockedUsers`, and `ChatBlocks.js` were not read. In `SmsSpam.js` a `call-context` provider that fails, or a first user who cannot be signed in, counts the sender as known, so the text is not judged; whether that can be caused from outside was not traced. `send#AuthcCodeSms` spends the system's daily budget (`smsSystemMaxPerDay`, 500); whether an anonymous caller can drive it is the login flow's question.
- Device pushes: on which thread a call's ring push (`send#WebPush`, which loops the callee's subscriptions) runs was not read. What the service worker and the app show for a push of a deleted message sent within 30 seconds of the message was not read.
- XMPP: a `parse` call of rxml that answers `NeedMoreData` consumes its input (`framing::tests::a_start_tag_cut_inside_its_attributes_counts_toward_the_limit` fails without the start tag's count). Two usernames of one canonical form can no longer be made (S7b); ones loaded before it are listed by `IdentityServices.find#UsernameCollisions`. Whether `send#Message` refuses a plain body in a room that became end-to-end encrypted after the session cached it was not read (`session/chat.rs` reads the cache; `store#EncryptedMessage` checks the room itself). Whether a pool worker's login from `internal_login_user` ends with each call was not read past the comment that says it ends with its context.
