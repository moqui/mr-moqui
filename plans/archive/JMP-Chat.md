# JMP Chat

> Archived 2026-12-02: J1 to J7 built (J2 as J2a to J2e), tested against hand-written stanzas; nothing run live yet.
> The open work and the live run are in [JMP-Chat2](../JMP-Chat2.md); the federation leftovers that are not JMP's
> (J2c, J2d) in [Future-Plans](../Future-Plans.md#comms); the checks in [Testing-Needed](../Testing-Needed.md#comms-with-live-providers).

Status 2026-12-02: plan, checked against the code (Dec 1); J1 to J7 are built (J2 as J2a to J2e); the live checks (J0) are not done. Its decisions are in §8. The
phases are built against JMP's documented forms with hand-written fixtures, and a live account (J0) settles the facts
they rest on before each phase is called done. It builds XMPP federation (C3b), designed in
[Comms-Framework §4.3](Comms-Framework.md#43-proposals) and [Edge-Node §5.4](Edge-Node.md#54-comms-on-the-edge-node),
and is where C3b is now planned.

JMP ([jmp.chat](https://jmp.chat/), Soprani.ca, on Cheogram) is a personal phone number: US or Canadian, $4.99 a
month with unlimited texts and per-minute calls, extra lines at $2.45. Its texts and calls are carried to the person's
XMPP account, and it has an optional SIP account for calls. It is for people, not for businesses' bulk use: no 10DLC
brand or campaign, and no automation on its routes. Two uses drive this plan:

- **Home:** a household's own numbers on its own server, with texts, calls and voicemail in Comms, for less than a
  business provider and with no messaging registration.
- **Business phones issued to individuals:** a number the business pays for and gives one person, which can pass to
  someone else when they leave.

The number lives on this server as a `PhoneNumber` routed to its person (`PnrUser`), ringing their tabs and devices,
with its texts, calls and voicemail in one pair room per outside number, as SMS numbers on Telnyx, Twilio and Sinch
are today ([SMS](../../docs/interfaces/SMS.md)).

**Against the archived decision.** [Comms-Messaging §9 and §13](Comms-Messaging.md#9-the-users-own-phone-number)
replaced Cheogram by porting the number to an SMS and SIP provider. That stays the path for a business number. This
plan adds JMP as the personal path, now that federation is worth building for its own sake.

Contents: [1 JMP](#1-what-jmp-offers) · [2 what exists](#2-what-this-builds-on) · [3 shape](#3-shape) ·
[4 design](#4-design) · [5 tests](#5-tests) · [6 phases](#6-phases) · [7 left out](#7-left-out) ·
[8 decisions](#8-decisions) · [9 sources](#9-sources)

## 1. What JMP offers

From JMP's FAQ, privacy page and the Soprani.ca hub (§9). None is checked live; *(check)* marks what J0 settles.

- **Texts** are XMPP messages between the account's JID and `+1NXXNXXXXXX@cheogram.com`. Short codes are
  `33733;phone-context=ca-us.phone-context.soprani.ca@cheogram.com`. Picture messages work, through file links *(check:
  OOB, XEP-0066, and from which host)*. Group texts are in beta *(check: XEP-0033 addresses or another form)*. Delivery
  receipts "as indicated by the carrier" *(check: XEP-0184 or chat markers)*. Texting over SIP is not supported.
- **Calls** go to the JID by Jingle by default (Cheogram's PSTN calls) *(check: Jingle Message Initiation, XEP-0353;
  RTP sessions, XEP-0167; ICE-UDP, XEP-0176; DTLS-SRTP, XEP-0320; codecs)*. A **SIP account** is optional: the bot
  command `reset sip account` gives the username (all digits), a three-word password and a host on Bandwidth (the
  hub's example `jmp.cbcbc7.auth.bandwidth.com:5008`, UDP), and changes the password each time. `configure calls`
  sends calls in to the JID, the SIP account, or any `xmpp:`, `sip:` or `tel:` URI. **JMP says SIP calls are not
  encrypted** *(check: TLS and SRTP on the host anyway; where calls in come from; codecs)*.
- **Voicemail** arrives as a message with the audio file and a transcription, when JMP takes the call.
- **The bot** is `cheogram.com`, with chat commands (`help`, `configure calls`, `reset sip account`, `change jabber
  id`, `lnp`, `plan settings`, `usage`) and ad-hoc commands *(check: XEP-0050 nodes)*.
- **No emergency calls** (911, 112, 999), by JMP's own statement.
- **No API or webhooks**, and "no automations, marketing, or campaigns" on its routes.
- **Federation**: JMP delivers to any XMPP server it can reach by s2s; the account's JID changes with `change jabber id`.
- Numbers are kept 30 days after cancelling; porting in takes one to two weeks (`lnp`).

## 2. What this builds on

- **XMPP for local users (C3a)** ([XMPP](../../docs/interfaces/XMPP.md)): `crates/moqui-xmpp` (framing, SCRAM, FAST,
  `session/`, `registry.rs`, `conn.rs`), the host's `src/xmpp/`, `XmppServices`. A server for its own users only:
  `Session::target` (`session/iq.rs:46-80`) knows only the domain, `rooms.` and `upload.`; a message elsewhere is
  `remote-server-not-found`; the roster refuses outside JIDs (`iq.rs:353-356`). OOB links become files only from this
  server's uploads (`chat.rs:286-292`). Push (XEP-0357) waits on federation (`Outbound` has nowhere to send, and the
  host builds its server with `Server::sharing_guard`, which hard-codes `NoFederation`: a constructor taking a guard and
  an outbound comes with J2). The stream code is the client's alone: `framing::stream_header` writes `jabber:client`,
  the session takes only `jabber:client` stanzas, and the TLS listener asks for no client certificate
  (`with_no_client_auth`), so s2s is a module of its own rather than a mode of `Session`. Presence to a remote JID is
  dropped silently (`session/chat.rs`). The conf has `xmpp-server@s2s-port`, empty, a plain string in the XSD, in
  neither the conf schema's attribute list nor the listener's selectors, and nothing listening.
- **C3b's design**: s2s on 5269, TLS with SASL EXTERNAL, dialback (XEP-0220) as the fallback, remote users reaching
  only rooms with `ChatRoom.federationEnabled`; with an edge node, s2s on the edge node with `xmppIn`/`xmppOut` queues
  and a replicated list of local JIDs (Edge-Node §5.4 "XMPP federation (C3b) with an edge node"). The data model has
  `ChatExternalUser` for a native endpoint's remote JID, and the `ChatBridgeType` `CbtXmpp` (`xmpp`) exists already;
  the federation's bridge row is one of it.
- **Chat bridges** ([Chat-Bridges](../../docs/interfaces/Chat-Bridges.md)): `ChatBridgeAdapter`
  (`moqui-core/src/service/chat_bridge.rs:302`), registered by `moqui-channels` (`lib.rs:61-72`); `ingest#Event` with
  `transportVerified`. The SMS core (`moqui-channels/src/sms.rs`, `SmsProvider` at :444) is HTTP-shaped (a request,
  a webhook). GroupMe's `push.rs` is the pattern for a connection held by one node under a lease
  (`EdgeSenderLock`), with `keeps_status`.
- **Numbers and pair rooms**: `PhoneNumber` (`voiceTrunkId`, `messagingBridgeId`, route, `roomTextsEnabled`),
  `PhoneNumberUser` grants, `Sms.js` `ensure#PairRoom`, `check#SmsSend`, `receive#Sms`, `usersOf`; calls and voicemail
  as `CetCall` events in the pair room.
- **SIP trunks** ([SIP](../../docs/interfaces/SIP.md)): provider profiles as `VoiceProviderProfile` enumerations
  (`VoiceSetupData.xml:30-35`); `optionValue` Y allows UDP, TCP and plain RTP (D-V4: an explicit profile, never a
  silent downgrade); `Voice.js` `PBX_PROFILES`, `VERIFIED_PROFILES`, `storeTrunk`, `engineConfig`.
- **Calls**: moqui-rtc carries WebRTC (str0m, ICE-lite answers to browsers; one full-ICE agent in the relay link) and
  the SIP engine's legs (`moqui-sip`'s own SDP, SDES only: no ICE or DTLS attributes); no Jingle gateway. XMPP passes
  Jingle only between local users' sessions. The phone leg types are `CltPstn` (a number through a trunk) and
  `CltSipDevice`, with about thirty places in the call services that branch on them.
- **Usernames**: nothing refuses one beginning `+` today (`create#UserAccount` has no character rules), and `jids.rs`
  leaves `+` unescaped.

## 3. Shape

```
 JMP / Cheogram                                 this server (or its edge node for s2s)
 +1555...@cheogram.com ──s2s (C3b)──▶ +15551234567@<domain> ──▶ bridge sms-jmp ──▶ pair room (texts, MMS)
 cheogram.com bot      ──s2s─────────▶ the number's JID      ──▶ account commands (J7)
 Jingle call           ──s2s─────────▶ the number's JID      ──▶ Jingle gateway (J5) ──▶ rings the route
 Bandwidth SIP host    ◀─SIP/UDP──────  VoiceTrunk profile JMP (J1) ──▶ rings the route, calls out
 person's other XMPP server ◀─c2s──── XMPP client adapter (J6), when the JID stays elsewhere
```

A JMP number is one `PhoneNumber` with its trunk (the SIP profile, while calls are on SIP) and its messaging bridge
(a `CbtSms` bridge with adapter `sms-jmp` on federation, or `sms-jmp-client`). Everything after the bridge is the SMS
path as built.

## 4. Design

### 4.1 The SIP trunk profile (J1)

- `VoiceSetupData.xml`: `VppJmp`, `enumCode="jmp"`, "JMP personal number (UDP, plain RTP; no emergency calls; not yet
  verified live)", `sequenceNum="4"`, `optionValue="Y"`. The comment above the profiles says Y also covers a named
  public provider whose SIP has no TLS or SRTP.
- `Voice.js`: `NO_EMERGENCY_PROFILES = ['VppJmp']` beside `PBX_PROFILES`; `storeTrunk` refuses `emergencyCapable` Y
  for one (`emergencyNotOffered`). Not in `PBX_PROFILES` (its credentials are the person's JMP account and never sign
  a call in). Into `VERIFIED_PROFILES` (which holds enumCodes: `'jmp'`) only after
  J0's live call. Built Dec 1: the profile, the refusal and `readiness()` leaving such trunks out.
- Setup in SIP.md "JMP": `reset sip account`, then host and port as given, transport UDP (TLS and SRTP first if J0
  finds them), plain RTP, register on, emergency off; running the command again changes the password, so update the
  trunk (J7 does it for you). The leg to JMP is not encrypted; the browser leg is. A home that needs emergency calls
  keeps another trunk marked emergency-capable.

### 4.2 Federation (C3b), one process (J2)

To the archived design, in `moqui-xmpp` (s2s module beside `conn.rs`) and the host's `src/xmpp/`:
- **Listener and streams.** `xmpp-server@s2s-port` (5269 when on) through the listener registry with an `enabled`
  switch ([Runtime-Config](Runtime-Config.md)); outbound streams by `_xmpp-server._tcp` SRV (and
  `_xmpps-server._tcp` direct TLS, XEP-0368), A/AAAA fallback, one stream each way per remote domain, idle close.
- **Authentication.** TLS required. SASL EXTERNAL with the remote's certificate checked by WebPKI for its domain;
  dialback (XEP-0220) as the fallback, keyed by `xmpp-server@dialback-secret` (generated when unset, as
  `scram-decoy-key` is). The RFC 6120 domain checks (`from` the authenticated domain, `to` ours), stanza size and depth
  limits, per-domain rates and a per-domain block list for admins.
- **Settings** as attributes of `xmpp-server` with their defaults in `MoquiDefaultConf.xml`, the XSD and the conf schema:
  `s2s-enabled` (false), `s2s-port` (5269), `dialback-secret`, `s2s-rate`, `s2s-burst`, `s2s-max-domains`.
- **Remote JIDs in chat.** A message from a remote bare JID to a local user is a direct room with an external actor
  (`ChatExternalUser` on the XMPP endpoint), refused by the user's block list and a per-user "who may message me"
  (contacts only by default); outside JIDs allowed in the roster with subscriptions; remote users in rooms with
  `federationEnabled`. `ChatEventExternal` keeps stanza ids for receipts and corrections.
- **Files.** An inbound OOB link from a remote JID is fetched (public addresses only, size cap, safe content type, as
  `fetch_media` does) and stored as the message's file; outbound files go as OOB links to signed media URLs
  (XEP-0363 stays for local clients).
- **XEP-0184 receipts** both ways, and XEP-0357 push now delivered through `Outbound`.
- **The number JIDs (J3) are routed here**: a localpart beginning `+` is a number, never a username (new usernames
  beginning `+` are refused, and a readiness check lists any that exist); one with an `sms-jmp` bridge goes to that
  bridge, any other is `item-not-found`.
- **The federation's bridge.** One `ChatBridge` of `CbtXmpp` with adapter `xmpp` (the host's, registered when the node
  starts): a DM with a remote JID is a room mapped by `ChatRoomBridge` (`externalRoomId` `local/remote`, as SMS's
  `ours/theirs`) and a federated room by its JID, so delivery, retries, receipts and the Problems list are the bridges'
  own. A core hook (`moqui_core::comms`, `XmppLink`: send a stanza, or an iq and wait for its result) lets the
  adapters of `moqui-channels` and the SIP engine send through it without calling up the crate chain.

### 4.3 The JMP bridge (J3)

- **Network and adapter.** `CbtSms` with adapter `sms-jmp` in `moqui-channels` (D-J7), its own `ChatBridgeAdapter` that
  reuses the SMS core's event types, preflight and pair-room path rather than `SmsProvider`'s HTTP shape (`sms.rs` gives
  them up as functions first). The SMS screens, `store#PhoneNumber`, the People list and `store#Bridge`'s `sms-` rule
  take it as they are. `configJson`: the number (E.164), the gateway domain (`cheogram.com`), limits. One bridge per
  number; the number's JID is `+15551234567@<domain>`, registered with JMP by `change jabber id` (or at sign-up).
- **In.** A message from `<number>@cheogram.com` to the number's JID (handed by the router to a Rust service of
  `moqui-channels`, `receive#JmpStanza`) becomes an `SmsEvent` for `ingest#Event`
  (`transportVerified`, as the stanza came over an authenticated s2s stream from `cheogram.com`); the pair room is the
  number's and the outside number's, so texts sit with the SIP or Jingle calls and voicemail. Files by OOB as in §4.2.
  Group texts by J0's form. Anything from another domain to the number's JID is refused.
- **Out.** `deliver` sends a message stanza from the number's JID to `<outside>@cheogram.com` through `Outbound` (s2s,
  or the edge queue); `check#SmsSend` before it (grants, limits, opt-out); receipts by XEP-0184 to
  `note#DeliveryReceipt`; an s2s failure in time is a failed delivery.
- **No automation** (JMP's terms; refused as `jmpNoAutomation` where RCS numbers are refused):
  `VoicePolicy.smsSystemNumber` cannot be a JMP number; `roomTextsEnabled` is refused on a number whose bridge is `sms-jmp`; `send#SmsMessage`
  (system texts) refuses one. Scheduled sends by the person stay.
- **Bot messages** from bare `cheogram.com` go to a room of the number's owner named for the account (J7 adds the
  command UI).
- **Screens.** System, Voice, Numbers: "Texts through" lists JMP bridges, marked " · JMP"; Settings, Chat lets the
  number's person set it up (self-service as GroupMe's, behind a `chat@jmp-self-service` setting) with the steps to run
  at JMP.

### 4.4 Federation behind an edge node (J4)

Edge-Node §5.4's design as written: the 5269 listener, outbound streams, certificate, SASL EXTERNAL and dialback on the
edge node; the replicated list of local JIDs (users, federated rooms, **and the number JIDs**); messages and
subscriptions in on `xmppIn` keyed by the local bare JID, handled by `XmppServices.receive#RemoteStanza` (granted to
`_EDGE_`); iqs delegated or refused `recipient-unavailable`; local stanzas out on `xmppOut` keyed by the remote bare
JID. A home server behind NAT then takes JMP's texts while it is away, and they arrive in order once. The all-in-one
node runs it for its paired node. The attach wizard (E10) gains the s2s DNS checks.

### 4.5 Jingle calls through Cheogram (J5)

- A Jingle gateway in the host on moqui-rtc: XEP-0353 propose/proceed/accept, XEP-0166/0167 sessions mapped to and from
  SDP (XEP-0176 ICE-UDP, XEP-0320 DTLS-SRTP, XEP-0293/0294, XEP-0215 for TURN), Opus and G.711.
- A call in from `<outside>@cheogram.com` to the number's JID is a phone call on that number, a `CltPstn` leg as a
  trunk's (D-J8): it is a PSTN call through Cheogram, so call handling, the route, voicemail, the pair room, recording
  and captions are a SIP call's with no new branches. The SIP engine carries it: its leg thread's transport becomes a
  trait, with RTP and SDES as today and str0m as a full ICE agent with DTLS-SRTP for Jingle, and its `Leg` says how
  it is signalled (SIP or Jingle). Jingle maps to str0m's SDP, not `moqui-sip`'s. The engine and the s2s stream must
  be on one cluster member. A call
  out from the Dialer on a number whose calls are on Jingle goes to `<outside>@cheogram.com`.
- A number carries calls by its trunk (SIP) or by its bridge (Jingle): a `PhoneNumber` field `callsByEnumId` (Trunk,
  Bridge). With Jingle, the SIP account and its plain RTP are not needed; JMP's `configure calls` sends calls to the JID.
- Encrypted end to end to JMP's media (DTLS-SRTP); still not emergency-capable.

### 4.6 The XMPP client adapter (J6)

For a person who keeps their JMP account's JID on another XMPP server.
- `crates/moqui-xmpp` gains a client side: STARTTLS and direct TLS, SASL SCRAM-SHA-256 (SHA-1 when that is all the
  server has) and PLAIN only over TLS, bind, stream management, carbons (XEP-0280) so the person's own sends from
  their phone show in the room, and MAM (XEP-0313) catch-up after a reconnect.
- The client is Moqui's own, on the crate's framing and SCRAM (`ClientExchange`, made generic over its hash for SHA-1):
  tokio-xmpp is a dev-dependency only, MPL-2.0, which `deny.toml` would refuse in the linked graph.
- Adapter `sms-jmp-client` (`CbtSms`, `adapterName` picks it): the JID and password in `configJson`
  (encrypted), one connection per bridge held by one node under a lease, as GroupMe's `push.rs` coordinator does,
  with `keeps_status`. A carbon of the person's own text is stored as theirs, which needs an `ingest#Event` item
  that maps to the bridge's owner (it refuses `localIdentity` today). On another member `deliver` forwards to the
  lease holder. In and out as §4.3, only from and to `cheogram.com` JIDs; other contacts on that account are
  not bridged.
- The room says the server stores the texts (as SMS rooms do). Jingle (J5) rides the same connection.

### 4.7 Account commands and setup (J7)

- XEP-0050 ad-hoc commands to `cheogram.com` from the number's JID (both adapters): `reset sip account` fills the
  trunk's username, password and host itself; `configure calls` sets where calls go (the SIP account or the JID);
  usage and balance in Settings, Chat's JMP section. A command's form (a XEP-0004 model in `moqui-xmpp`; nothing in the
  repository speaks XEP-0050 yet, and its data form helpers are minimal) rendered there, since System, Chat bridges has
  no page per bridge.
- Trunk presets in System, Voice, Trunks: choosing a profile fills its transport, media, register and emergency
  defaults (every profile, not JMP alone): the add dialog reloads for the chosen profile, as other screens'
  `depends-on` fields do.

### 4.8 Value and cost

| Piece | Value | Cost |
| --- | --- | --- |
| J1 SIP profile | Calls in and out today, with no new code beyond a rule | Small; the leg to JMP is not encrypted |
| J2 C3b in one process | Every XMPP contact on other servers, push to phones, federated rooms; the base of J3 to J5 | Large: s2s, dialback, remote actors, file fetch, receipts; a new public port and its attack surface |
| J3 JMP bridge | Texts, MMS and group texts in the pair room beside calls, for $4.99 and no 10DLC | Medium on J2: an adapter on the SMS core |
| J4 edge split | Home servers behind NAT federate and keep texts while away | Medium: designed in E9; queues, replication, delegation |
| J5 Jingle | Encrypted calls to JMP, no SIP account, no plain RTP on the internet | Large: the Jingle and SDP mapping, a new leg type |
| J6 client adapter | JMP without moving the JID; also a general XMPP client for later bridges | Medium-large: the client stream, carbons, MAM; texts stored from another server |
| J7 commands, presets | Setup with no trips to the bot; fewer wrong trunks | Small to medium |

## 5. Tests

- **Regression** (each under its budget): `Voice.spec.js` one feature for J1 (a JMP trunk on UDP and plain RTP saves,
  emergency refused, `engineConfig` `profile: "jmp"`, `inboundDigest: false`); `moqui-xmpp` unit tests for the s2s
  stream, SASL EXTERNAL, dialback and the domain checks against an in-process second server; `moqui-channels` tests for
  the `sms-jmp` adapter against a fake Cheogram on loopback s2s (a text each way, MMS by OOB, a group text, a receipt, a
  refused sender domain, the no-automation refusals); an `sms-jmp-client` test against the crate's own XMPP server in
  process; framework specs `XmppFederation.spec.js` (the remote message rules) and `SmsJmp.spec.js` (the no-automation
  refusals; the SMS specs are `SmsRoomMembers` and `SmsSpam`, there is no `Sms.spec.js`); a Jingle offer and answer
  mapped to SDP and back.
- **Integration** (`moqui-host/tests/it`): s2s between two hosts; through an edge node (queued while away, in order
  once); a Jingle call ringing a user and reaching voicemail.
- **Acceptance**: one federation walk against Prosody in a container (dialback and EXTERNAL), run on request.
- **Live** (Testing-Needed rows, the user's account): J0's checks; then each phase's round trip with real JMP.

## 6. Phases

| Phase | What | Done when |
| --- | --- | --- |
| J0 | Facts with a live JMP account: SIP host transports, SRTP, source addresses, codecs; Cheogram's stanzas for texts, MMS, group texts, receipts, voicemail, bot commands and Jingle (captured from a Conversations or Dino session) | §1's *(check)* marks settled, the stanzas kept as test fixtures |
| J1 | SIP trunk profile (§4.1), SIP.md section, Testing-Needed row. Built Dec 1, not yet run live | A call each way on a JMP number |
| J2 | C3b in one process (§4.2), XMPP.md and the attack surface docs. Built Dec 1: J2a (the s2s protocol in `moqui-xmpp`) and J2b (the host: settings, the s2s port, SRV and `s2s-hosts`, guarded connections, the router for the server's iqs, the `XmppLink` hook, push leaving, `s2s-require-valid-certs`); J2c (remote users in chat: conversations as `CrtExternal` rooms on the federation bridge, the `xmpp` adapter, `receive#RemoteStanza`, who may write, outside JIDs in the roster with RFC 6121 subscriptions and presence, receipts in). Left from J2c: an admin screen for blocked domains, receipts sent for remote messages, MAM `with` a remote JID, a remote iq to a user's app. J2d (files each way by XEP-0066 links, fetched at public addresses; rooms an owner opens to other servers, with remote occupants joining, their messages stored and reflected, the room's messages to them). Left from J2d: occupants' presence between local and remote, room history and MAM for remote occupants, remote occupants' iqs and private messages, occupants of a server that went away. J2e (number JIDs: a localpart beginning with + is a number's, never a user's; new + usernames refused; a readiness warning names existing ones; a stanza to a number's JID is item-not-found until J3's bridge takes it) | DMs and a federated room with a Prosody and a public server; push delivered |
| J3 | JMP bridge (§4.3), SMS.md and Chat-Bridges.md sections. Built Dec 2: the `sms-jmp` adapter on the SMS core's preflight and worker (texts and receipts each way, files as XEP-0066 links, the bot room both ways), `SmsServices.receive#JmpStanza` from the host's router, the `jmpNoAutomation` rules, Settings › Chat's JMP section (`chat@jmp-self-service`) and a readiness warning while federation is off, tested against hand-written stanzas. Left: a stanza error back for a sent text does not yet fail its delivery. Left for J0: the stanzas' real forms, group texts (`groupMax` 0 until JMP's form is known: one comes to its sender's pair room) | A JMP number's texts and MMS in its pair room beside its calls |
| J4 | Edge split (§4.4). Built Dec 2: `xmpp-server@s2s-through-edge` on the local node (its stanzas on the queue, `xmppOut` up and `xmppIn` down, routed in order and waited for), the edge node's `edge@xmpp-s2s-port` for every pairing's domain (the streams' domains follow the pairings), the replicated `xmppJids` (users, rooms open to other servers, numbers) for not-found at the edge node, iqs and joins `recipient-unavailable` while away, an all-in-one node's own s2s port serving its pairings, the offer's `s2sPort` and the wizard's `_xmpp-server._tcp` rows. Left: an iq's answer through the queue (`XmppLink::request`, J7's commands need direct federation or J6), a pairing's own rooms domain (the default `rooms.` is assumed) | J3 through an edge node, with the local node away and back |
| J5 | Jingle calls (§4.5). Built Dec 2: moqui-xmpp `jingle.rs` (XEP-0166/0167/0176/0320 to and from one bundled SDP audio section, XEP-0353), the SIP engine's Jingle legs (`sip/jingle.rs`: propose and proceed, initiate, ringing, accept, transport-info, terminate, hold by session-info; `sip/jingle_media.rs`: str0m full ICE with DTLS-SRTP on the leg's socket, Opus, PCMU or PCMA), the leg worker's media RTP or Jingle, `PhoneNumber.callsByEnumId` (`PcbBridge`) in `store#PhoneNumber`, `receive#PhoneCall` (only from the bridge's gateway) and `place#PhoneCall`, Numbers' Calls by, and `tests/it/jingle.rs` (a call each way through a fake Cheogram, heard by a browser). Left: DTMF on a Jingle leg (J0: what Cheogram sends), Jingle through an edge node, a ring timeout of its own for an outbound proposal | A JMP number with no SIP account takes and places calls |
| J6 | XMPP client adapter (§4.6). Built Dec 2: moqui-xmpp `client.rs` (SRV places, STARTTLS or direct TLS, SCRAM-SHA-256(-PLUS), SCRAM-SHA-1 or PLAIN, binding, carbons, presence at a negative priority, the archive query, carbons unwrapped), the `sms-jmp-client` adapter (`jmp_client.rs`: a coordinator of leases and a session thread a bridge, the `sms-jmp` take and delivery shared, a send on another node retried, the archive after a drop), `chat@jmp-client-node-max`. Left: `sent` carbons stored as the owner's own message, a catch-up across a restart, stream resumption (XEP-0198), an end-to-end test with a real gateway (J0) | J3's round trip with the JID on another server |
| J7 | Commands and presets (§4.7). Built Dec 2: moqui-xmpp `commands.rs` (XEP-0004 forms read and submitted, XEP-0050 list, execute and answers), `JmpServices.list#Commands` and `run#Command` over federation for the bridge's owner, `apply#SipAccount` making the number's JMP trunk from a result's SIP account (Voice.js `storeJmpTrunk`), Settings › Chat › JMP › Account (JmpCommands: the form a row a field, kept in the web session between steps), Voice.js `PROFILE_PRESETS` and `get#TrunkPresets`, Trunks' preset links. Left: the bot's real command nodes and result fields (J0; the SIP account is found by field names), commands of a number whose JID is elsewhere (J6), usage and balance shown in the JMP section | `reset sip account` updates the trunk with no copy and paste |

J1 stands alone and comes first. J2 to J4 are C3b and serve every XMPP user. J5 to J7 can go in any order after J3.

## 7. Left out

- Porting a JMP number to Telnyx, Twilio or Sinch: the existing path, nothing to build.
- SIP MESSAGE for texts: JMP does not carry texts over SIP.
- XEP-0114 components and Moqui as a component of an outside server: federation is Moqui's own.
- Emergency calls through JMP: JMP has none.
- JMP's own voicemail when calls ring Moqui: Moqui's voicemail answers first; JMP's only reaches the room by J3 if
  `configure calls` leaves it to JMP.
- A XEP-0479 compliance level: after J2, with the IM items Future-Plans lists.

## 8. Decisions

| # | Decision | Date |
| --- | --- | --- |
| D-J1 | JMP is a calls-only SIP trunk profile first, with UDP and plain RTP allowed by its profile (D-V4), never emergency-capable | 2026-12-01 |
| D-J2 | C3b is built here, in one process first and then with its edge node split | 2026-12-01 |
| D-J3 | The JID registered with JMP is the number's, `+15551234567@<domain>`; localparts beginning `+` are numbers, never usernames | 2026-12-01 |
| D-J4 | Jingle calls through Cheogram are a phase after the JMP bridge | 2026-12-01 |
| D-J5 | The XMPP client adapter is a phase, for a JID kept on another server | 2026-12-01 |
| D-J6 | No automation on a JMP number: not the system's text sender, no text members relay, no system texts | 2026-12-01 |
| D-J7 | A JMP number's bridge is `CbtSms` with adapter `sms-jmp` (`sms-jmp-client` for J6), not a network of its own, so the SMS screens and rules take it as they are | 2026-12-01 |
| D-J8 | A Jingle call is a `CltPstn` leg carried by the SIP engine, with the signalling on the engine's leg, not a new leg type | 2026-12-01 |
| D-J9 | Build first against the documented forms with hand-written fixtures; J0's live captures replace them before a phase is called done | 2026-12-01 |

## 9. Sources

- https://jmp.chat/, https://jmp.chat/faq, https://jmp.chat/privacy, https://jmp.chat/pricing
- https://hub.soprani.ca/t/how-do-i-set-up-sip-with-jmp/71, https://hub.soprani.ca/t/cheogram-bot/74,
  https://hub.soprani.ca/t/jmp-architecture/62 (2017, historical)
- XEP-0220, XEP-0368, XEP-0066, XEP-0184, XEP-0033, XEP-0050, XEP-0280, XEP-0313, XEP-0353, XEP-0166/0167/0176/0320;
  RFC 6120 §13 (s2s security)
