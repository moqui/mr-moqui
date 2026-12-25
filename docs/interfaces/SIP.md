# SIP trunks and phone calls

A user calls a phone number from BasicComms, and a number's calls ring its user, through a SIP trunk provider. The
browser never speaks SIP: it talks WebRTC to Moqui ([WebRTC](WebRTC.md)), and Moqui places the SIP leg toward the
trunk. The phone is one more leg of the call's `CallSession`. Its audio joins the call's room on the media node: the
browsers hear it as a participant, and the phone hears everyone else mixed (mix-minus). Desk and soft phones register
with Moqui's own registrar ([Registrar](#registrar), V4): a call to a user rings them beside the user's tabs, and they
call out as their user.

- The SIP user agent and B2BUA are in `crates/moqui-sip`, on rsipstack; the registrar's bindings are its
  `registrar.rs`, and its side of the user agent `ua_phones.rs`.
- The engine, the listeners and the RTP sockets are in `crates/moqui-host/src/sip/`.
- The voice services are `org.moqui.call.VoiceServices` (`framework/service/org/moqui/call/Voice.js`), with
  `framework/entity/VoiceEntities.xml`; the phones' are `org.moqui.call.SipDeviceServices` (`SipDevices.js`); call
  handling, ring groups and schedules are `org.moqui.call.CallHandlingServices` (`CallHandling.js`, V3); the IVR, queues and
  transfers are `org.moqui.call.IvrServices`, `CallQueueServices` and `CallTransferServices` (`Ivr.js`, `CallQueues.js`,
  `CallTransfers.js`, V5), with the engine's side in `src/sip/ivr.rs`.
- Administration is System, Voice (in basic-comms).
- The design is [plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md) §5.2, and "The V1 gate" in §6.2.

The engine needs:

- the `sip` feature, in the Maximal, Enterprise and Debug packages;
- call media on the same server (`media-server@enabled`, [WebRTC](WebRTC.md));
- its switch, `sip-server@enabled`. It listens on each of its ports that is not empty; switched on with both empty, or
  without call media, it fails and says why on System Home.

## Settings

| Property | Default | |
| --- | --- | --- |
| `sip-server@enabled` | `false` | The SIP engine's switch |
| `sip-server@port` | `5060` | SIP over UDP and TCP; empty leaves it closed |
| `sip-server@host` | `127.0.0.1` | The address `sip-server@port` binds |
| `sip-server@tls-port` | empty (off) | SIP over TLS; 5061 by convention. The certificate comes from `runtime/cert` (for `sip-server@public-address`, else `default`), as the HTTPS listener's and TURN's do. A client must finish its TLS handshake within 10 seconds; at most 128 handshakes run at once, 8 from one source |
| `sip-server@tls-host` | `sip-server@host` | The address `sip-server@tls-port` binds |
| `sip-server@rtp-ports` | `20000-20999` | The UDP range of the phone legs' RTP, one port a leg |
| `sip-server@rtp-host` | `sip-server@host` | The address the RTP sockets bind |
| `sip-server@public-address` | the bound address | The address in Contact headers and SDP, for a server behind 1:1 NAT. A host bound to every address does not start without it |
| `sip-server@tls-ca-file` | the system bundle (`/etc/ssl/certs/ca-certificates.crt`) | The CA certificates that verify a trunk's TLS certificate |
| `sip-server/limits@request-rate`, `sip-server/limits@request-burst` | `20`, `100` | New requests (outside a dialog: INVITE, REGISTER, OPTIONS and the rest) a second from one source, and how many it may send at once; past them its requests are dropped unanswered. `0` turns it off |
| `sip-server/limits@max-transactions` | `2000` | New requests are dropped while the engine runs this many transactions (those of sources it does not know at three quarters of it); calls going on are not cut. `0` turns it off |
| `sip-server/limits@max-connections` | `500` | TCP and TLS connections open at once; one past it is closed. `0` turns it off |
| `sip-server/limits@max-connections-per-source` | `100` | TCP and TLS connections open at once from one source (an IPv6 /64 is one), so one source cannot hold every connection phones keep open; one past it is closed. `0` turns it off |
| `sip-server/limits@max-connections-per-unknown-source` | `10` | The same for a source with no trunk's address, no phone's binding and no connection that authenticated, so unauthenticated hosts hold few of the slots. `0` turns it off |
| `sip-server/limits@max-unknown-connections` | `250` | TCP and TLS connections open at once from unknown sources (as above) all together, so many such sources do not hold every slot. `0` turns it off |
| `sip-server/limits@unauthenticated-seconds` | `30` | An accepted TCP or TLS connection on which no request authenticated (a phone's REGISTER, a PBX trunk's digest) and that is not a trunk's is closed after this long, so a connection that only sends keepalives does not hold a slot. `0` turns it off |
| `sip-server/registrar@enabled` | `false` | The registrar for desk and soft phones ([Registrar](#registrar)); off even with the listeners on. Read when the engine starts, as the listeners' settings are: a change starts the engine again |
| `sip-server@domain` | `sip-server@public-address`, else `moqui` | The realm of the digest challenges and the domain phones register to. The phones' verifiers are for it: after a change, each phone needs a new password |
| `sip-server/registrar@min-expires`, `sip-server/registrar@max-expires` | `60`, `3600` | A phone binding's expiry is held between these, in seconds; under the minimum is refused (423) |
| `sip-server/registrar@default-expires` | `600` | The expiry of a binding whose phone asks none |
| `sip-server/registrar@nat-expires` | `60` | The longest expiry of a phone behind a NAT that does not use Outbound, so its REGISTER keeps the NAT's mapping open |
| `calls@forward-max-hops` | `5` | The most forwards one call takes ([Call handling](#call-handling)): a user's to another user or group, a group's fallback group; past it the forward is skipped. 1 to 10 |
| `calls@forward-ring-seconds` | `30` | How long a forward to an outside number rings before the call goes on (to voicemail, or the next step). 10 to 120 |
| `calls/queue@tick-seconds` | `5` | How often the engine asks about each call waiting in a queue ([Queues](#queues)): offers that rang out, the next offer, the wait limit, the caller's place. 1 to 30 |
| `calls@transfer-ring-seconds` | `30` | How long a blind transfer's target rings before the far end goes to the target's voicemail ([Transfer and merge](#transfer-and-merge)). 10 to 120 |
| `calls@prompt-voice` | empty | The voice of every prompt given as text ([Prompts from text](#prompts-from-text)), one of the `speak` model's; empty is its default |
| `calls@prompt-speak-seconds` | `15` | How long a call waits for a prompt's text to be spoken (1 to 120) before it plays the recording or tones |
| `calls@prompt-cache-mb` | `256` | The most the prompts spoken from text keep under `runtime/tmp/speech-prompts`; the oldest played go first; 0 keeps no limit |
| `calls@hold-music-location` | empty | Hold music for calls on hold and in queues without their own (any resource location; WAV or Ogg Opus, looped). Empty: a tone pattern. Use only audio you may use |
| `calls/queue@prompt-location` | empty | A folder with `0.wav` to `9.wav`: a queue caller's place spoken as digits. Without all ten, the place is pips |

The settings apply while the server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC8): the engine is a listener
of System Home and Services and ports. `sip-server@enabled` starts and stops it; it needs call media, so turned on while
`media-server@enabled` is off it is a Failed row naming call media, and the pass that turns call media on starts it too
(turning call media off while it runs asks for the dependents confirmation). Every other setting above in
`sip-server` (its ports, hosts, `tls-ca-file`, `rtp-ports`, `rtp-host`, `public-address`, `domain`, `limits`, and the
`registrar`) is taken by the user agent at its start, so a change starts the engine again; there is one engine a
process, so the old one stops first. A stop registers the node draining at once, so the voice services route no new
call to it, refuses a call that still comes with 503 and a dial, keeps the calls going 5 seconds (none with "end
connections now", for SIP or for call media, also asked while the stop drains, and at the process stop), then hangs each
up as a hangup does (BYE, or CANCEL or a refusal before the answer) and tells the voice services each ended. Turned off
or changed while the server runs it then lets each trunk's registration go (a REGISTER with Expires 0, waited for up to
2 seconds), since it may stay off and the provider would go on sending calls; at the process stop registrations are
left to expire, for the next start to take back. Last it lets the ports go and removes the node's `SipNode` row. Each
listener opens on its own: one that does not (a busy UDP, TCP or TLS port, TLS with no certificate) is named on the row
and opened by the 30-second retry on the running engine (RC11-d), its calls and trunk registrations going on; the node
registers again when its addresses change (TLS opened later, or UDP and TCP after TLS alone; TCP opened beside UDP on
the same port changes none). TLS's certificate is read at each try, so one added to `runtime/cert` later opens it. The
start fails only when none opens. `sip-server/limits@edge-blocks-per-hour` and `edge-alerts-per-hour` are read by the
voice services at each report.

Trunks, numbers, caller-ID grants, fraud limits and emergency locations are records, set up in System, Voice:
`VoiceTrunk`, `PhoneNumber`, `PhoneNumberUser`, `VoicePolicy`, `VoiceUserSetting` and `EmergencyLocation`.

- A trunk's credentials (`VoiceTrunk.authJson`) are an encrypted field. The services that list trunks never return
  them; only the engine's `get#EngineConfig` decrypts them.
- After a trunk or the policy changes, each running engine reloads them.

Open these ports on the firewall, to the provider's signaling and media addresses only where it publishes them:

- `sip-server@port`, UDP and TCP;
- `sip-server@tls-port`, TCP;
- the `sip-server@rtp-ports` range, UDP.

**DNS.** Desk and soft phones ([Registrar](#registrar)) find a server through its SRV record:

```
_sips._tcp.example.com. 3600 IN SRV 10 10 5061 sip.example.com.
```

The certificate in `runtime/cert` must name `sip.example.com`. Trunks are set up with the provider's host, so they
need no record of Moqui's.

## Trunks

A trunk is set up with these:

- the provider's host and port, and its transport;
- the media encryption;
- the digest credentials: username, an authentication username when the provider's differs, the password, the
  realm, and the algorithms allowed;
- whether to register;
- the provider's signaling addresses calls come from (addresses or ranges, none wider than a /8, or a /32 for IPv6:
  `0.0.0.0/0` and `::/0` are refused);
- a From domain;
- whether it takes emergency calls;
- a provider profile.

**Host and port.** A trunk with a port, or whose host is an address, goes to that host and port. One with a name and no
port is looked up by its SRV records (RFC 3263): `_sips._tcp.<host>` for TLS, `_sip._tcp.<host>` for TCP,
`_sip._udp.<host>` for UDP.

- The targets are tried by priority, the lowest first, then by weight, the highest first. Each target's addresses are
  tried in turn, at the record's port.
- With no SRV records, or when the lookup fails, the host's own addresses are used, at 5060 (5061 for TLS).
- Records whose target is `.` say the provider offers no SIP there: the trunk has no address.
- A registration goes to the next target when one takes no connection (5 seconds for TCP and TLS), has no answer in
  32 seconds, or answers 503. A call goes to the next target the same way, before anything rang. An OPTIONS ping
  passes a target only when it takes no connection.
- The registration and the pings look the host up again each time, so the addresses follow its DNS.
- The Request-URI, From and To still name the host (or the From domain). TLS names the host too, for SNI and for the
  certificate check, never an SRV target: a provider's certificate must name the host it is set up with.
- A trunk whose host does not resolve is logged with its id and still loaded; its registration or pings fail, and the
  other trunks go on.

**Transports and media.**

- TLS with SRTP (SDES keys in the SDP, RFC 4568) is the default.
- UDP, TCP or plain RTP need the profile "PBX on a private network". It is for a PBX on the same network, set up as
  a trunk. The services refuse them with any other profile; nothing is ever downgraded silently (D-V4).
- An incoming call to an SRTP trunk that offers plain RTP is refused (488).

**Credentials.** A trunk's credentials answer only:

- its realm (when the realm is set);
- the algorithms it allows: SHA-512-256, SHA-256 or MD5; SHA-256 and MD5 when none are set.

The strongest challenge the credentials allow is answered. A challenge for another realm, or only with another
algorithm, fails the registration or the call. The trunk's status then shows the reason, and no response is
computed.

**Registration.** A registering trunk sends REGISTER every 300 seconds, or as the registrar grants. A failure is
retried after 10 seconds, doubling up to 5 minutes. Each trunk registers on its own: one that fails is logged, and
its status and last error are on the trunk. The admins get a `VoiceAlert` notification. The other trunks go on.

**OPTIONS pings.** A trunk that does not register (an IP-authenticated trunk, a PBX) is sent OPTIONS every minute, so
System, Voice, Trunks shows it Reachable or Failed before a call fails. Any final answer counts as up (a 200, a 405, a
challenge); no answer within 8 seconds is no answer, and three pings in a row with none are down (one lost ping is
not: a failed trunk is left out of the emergency readiness and the calls' capabilities), with the reason as the trunk's
last error, and the admins hear of it as of a failed registration. The status is sent when it changes, and every ten pings.

**Incoming calls** are taken:

- from a trunk's host addresses (every SRV target's, [Host and port](#trunks)) and the signaling addresses listed on
  it (a registering trunk's calls come from its host too). With several trunks at one address, a call is on the trunk
  its number's person set up ([JMP](#jmp-not-yet-verified)), else on the administrators' first, or
- for a trunk with the profile "PBX on a private network" only, from another address with a digest answer for that
  trunk's username: a PBX that authenticates its calls.

A provider trunk's credentials are its account's at the provider, so they never sign a call in: anyone could guess
them online, and a guess would be the provider's password. A call that answers with them is refused, and counts as a
failed digest of its source.

The number called (the Request-URI's user, in E.164) is looked up in `PhoneNumber`. A number routed to a user rings
that user's tabs and devices like a call from a colleague. An unknown number gets 404; with no media server, 480.

## Provider profiles

Only a profile checked by an authorized live call is marked verified. None is yet (§7.3: a fake trunk, a release
label or a refusal notice is no evidence for a live provider).

### Telnyx (not yet verified)

Telnyx is the first provider for the documentation and the live checks (D-V4). Check each value against Telnyx's
current documentation; the live check will settle them.

- In the Telnyx portal:
  - make a SIP Connection with credential authentication, and its username and password;
  - assign the numbers to it;
  - enable TLS and SRTP on it.
- In Moqui, the trunk:
  - host `sip.telnyx.com`, port 5061, transport TLS, media SRTP, profile Telnyx;
  - the connection's username and password;
  - realm `sip.telnyx.com`;
  - algorithms SHA-256 and MD5;
  - register on;
  - the signaling addresses Telnyx publishes, as its inbound addresses.
- Caller ID: a number presented must be one of the connection's numbers. Telnyx does the STIR/SHAKEN attestation.
- Emergency: Telnyx's emergency calling is set up per number, with an address it validates. Enable it on the
  callback number in the portal, and put Telnyx's address id in the `EmergencyLocation`'s provider reference. Then
  mark the trunk emergency-capable.
- SMS is through Telnyx's messaging API, and does not need the SIP trunk ([SMS](SMS.md)). A number with a messaging
  bridge puts its calls and voicemail in the same room as its texts with each outside number (below).

### Twilio Elastic SIP (not yet verified)

**Not yet verified live.** From Twilio's documentation ([Elastic SIP Trunking](https://www.twilio.com/docs/sip-trunking));
check each value against it, and the live check will settle them.

- In the Twilio console, an Elastic SIP Trunk:
  - Termination: a termination SIP URI, `{name}.pstn.twilio.com` (a localized one such as
    `{name}.pstn.ashburn.twilio.com` picks an edge), and a credential list (digest auth: Twilio challenges with 407)
    and, if wanted, an IP access control list of the server's public address (with both, both are enforced; Twilio
    recommends the credential list);
  - Origination: a URI of this server, `sip:<server>:5061;transport=tls` (Twilio suggests `sip:` with
    `transport=tls`, not `sips:`), which Twilio fills with the dialed number;
  - Secure Trunking on: TLS 1.2 or later on 5061, SRTP (`AES_CM_128_HMAC_SHA1_80`; no MKI); a call without them is
    refused;
  - the numbers assigned to the trunk.
- In Moqui, the trunk:
  - host the termination URI, port 5061, transport TLS, media SRTP, profile Twilio Elastic SIP;
  - the credential list's username and password;
  - register off (Twilio's trunks take no REGISTER);
  - Twilio's published signaling addresses (by edge) as its inbound addresses.
- Numbers in E.164 with the `+` (Twilio refuses another form with 400). Caller ID: a number presented must be one of
  the account's Twilio numbers or a verified caller ID.
- Emergency: Twilio's emergency calling is set per number with a validated address (its Emergency Calling page);
  then mark the trunk emergency-capable.
- SMS is through Twilio's Messaging API, not the trunk ([SMS](SMS.md#twilio)).

### Sinch (not yet verified)

Sinch Elastic SIP Trunking, profile Sinch. Not yet verified live: the values are from Sinch's documentation
([SIP trunking](https://developers.sinch.com/docs/voice/api-reference/sip-trunking), Sinch's support articles on TLS
and SRTP for Elastic SIP Trunks); check each against the Sinch dashboard, and the live check will settle them.

- In the Sinch dashboard:
  - a SIP trunk with digest credentials (a username and password), or the server's addresses in its access control
    list;
  - the numbers on it, and its origination (calls in) to the server's SIP URI with `;transport=tls`;
  - TLS: a TLS call is SRTP, and Sinch's trunk port 5061 takes TLS alone.
- In Moqui, the trunk:
  - host: the trunk's termination host the dashboard gives (Voice API apps: `{region}.vp.sip.sinch.com`, such as
    `use1.vp.sip.sinch.com` in North America, `euc1` in Europe, `sae1` in South America), port 5061, transport TLS,
    media SRTP, profile Sinch;
  - the trunk's username and password (a Voice API app: its application key and secret), realm the host;
  - register as the trunk's authentication asks (credentials or the access list);
  - Sinch's signaling ranges as its inbound addresses (North America `206.146.133.0/28`, Europe `206.146.136.0/28`,
    South America `206.146.138.0/28`; media from the `.128/26` ranges, UDP 10000 to 60000).
- Numbers go to Sinch in E.164 (`+12345678900`); a caller ID must be one of the account's numbers.
- Its certificates are Let's Encrypt's, which the server's roots trust. Codecs: G.711 μ-law and A-law, Opus, G.729.
- SMS goes through the Conversation API ([SMS](SMS.md#sinch)), not the trunk.

### JMP (not yet verified)

[JMP](https://jmp.chat/) is a personal US or Canadian number, for a person rather than a business's bulk use
([plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md)). Its texts come by XMPP, not SIP; the trunk carries its calls. From
JMP's FAQ and the Soprani.ca hub; the live check (J0) will settle the values.

- At JMP, in a chat with the bot `cheogram.com`:
  - `reset sip account` gives the username (all digits), a three-word password and a host on Bandwidth with its port
    (the hub's example `jmp.cbcbc7.auth.bandwidth.com:5008`). Running it again changes the password, so update the
    trunk each time.
  - `configure calls` sends calls in to the SIP account.
- In Moqui, the trunk:
  - host and port as given, transport UDP, media plain RTP, profile JMP (it allows UDP and plain RTP by name, never
    as a silent downgrade);
  - the username and password the bot gave;
  - register on;
  - emergency off: JMP takes no emergency calls (911, 112, 999), and a JMP trunk cannot be marked
    emergency-capable (`emergencyNotOffered`).
- The leg to JMP is not encrypted (JMP says its SIP calls are not); the browser's leg is. Use TLS and SRTP instead if
  the live check finds the host offers them.
- **From Moqui** (J7): with the number's texts through its JMP bridge, Settings, Chat, JMP, Account lists the bot's
  commands (XEP-0050, asked over federation from the number's address) and runs one step by step, its form a row a
  field. A completed command whose result names a SIP account (a username, a password and a server) makes or changes
  the number's JMP trunk with it (`JmpServices.apply#SipAccount`: the JMP preset, registering) and sets the number's
  trunk, so `reset sip account` needs no copying. System, Voice, Trunks also starts its add dialog from a provider's
  preset (`get#TrunkPresets`; JMP: UDP, plain RTP, registering, port 5008, not emergency-capable).
- **The number's own trunk** (`VoiceTrunk.ownPhoneNumber`) is what such a command makes. It carries that number alone,
  so several people's JMP numbers can be at one carrier host. The server registers with it, places its calls and exchanges
  their sound at public addresses only; the later requests of a call go where the other side names, as in any call. It is removed
  when a voice administrator routes the number to someone else or sets it to another trunk; choose a trunk for the number
  then. A JMP trunk an administrator made for the number stays theirs, and takes the new username and password while the
  account is at the same host and port. A number on another provider's trunk keeps it, and the person is told to ask an
  administrator.
- With the JID on another server the account's host must be one of `chat@jmp-sip-hosts` (`auth.bandwidth.com`) or a name
  under it; an administrator adds a trunk at any other host in System, Voice, Trunks.
- A home or office that needs emergency calls keeps another trunk marked emergency-capable.

### Calls by Jingle (JMP, not yet verified)

With no SIP account at all, a JMP number's calls can be Jingle calls through JMP's gateway
([plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md) J5): its number's Calls by is "Its JMP bridge" (`callsByEnumId`
`PcbBridge`), its Texts through its JMP bridge ([SMS, JMP](SMS.md#jmp)), and at JMP `configure calls` sends calls to
the number's address. Over XMPP federation (`sms-jmp`) that address is the number's JID here; with the JID on another
server (`sms-jmp-client`, [plans/JMP-Chat2.md](../../plans/JMP-Chat2.md) JC2) the calls come on the bridge's own session
to that account, as to one of its apps. No trunk is needed. Each call is a phone leg like a trunk's (`CltPstn`; D-J8), so its
route, call handling, voicemail, the pair room, recording and captions are the same.

- **Signalling** (host `src/sip/jingle.rs`, moqui-xmpp `jingle.rs`): the gateway proposes a call (XEP-0353) to the
  number's address and gets `proceed` from its resource `moqui` (on a bridge's session, from the session's JID: the call
  is then this server's, and the person's other XMPP apps stop ringing); its `session-initiate` (XEP-0166, RTP XEP-0167, ICE-UDP
  XEP-0176, DTLS XEP-0320) goes to `receive#PhoneCall` with `jingle` and the stream's domain, which takes it only for a
  number whose calls are by its bridge and only from that bridge's gateway. The leg rings (`session-info` ringing), and
  answering it sends `session-accept`. A call out proposes to `<outside>@<gateway>` (on a bridge's session, from the
  node that holds it), and the gateway's `proceed` gets the `session-initiate`; a proposal not taken up in a minute is
  retracted. `transport-info` candidates join the session (at most 32 addresses a call); `session-terminate` ends it either way; hold
  and resume are `session-info` with hold music, as for a trunk's caller.
- **Media** (`src/sip/jingle_media.rs`): str0m as a full ICE agent with DTLS-SRTP on a socket from `sip-server@rtp-ports`
  (its host candidate the engine's public address), Opus, PCMU or PCMA, decoded and resampled to the room's 48 kHz. The
  leg is encrypted to JMP's media server, unlike its SIP calls. Behind a NAT, `sip-server@stun-server` (a STUN server,
  `host` or `host:port`, empty by default) adds a server-reflexive candidate from the leg's own socket. DTMF is RFC 4733
  `telephone-event` both ways (at 48 and 8 kHz), so an IVR menu's keys and a voicemail PIN work as on a trunk's call.
- **Limits.** The SIP engine and the federation stream must be in one process (one cluster member), and a local node
  that federates through an edge node takes and places no Jingle calls (the edge node refuses iqs to its JIDs, and
  dials by Jingle only for its own numbers); a bridge's session
  hands its calls to the SIP engine of its own node. The voice services decide at most 8 calls of one server at once and
  2 of one bridge's session, 32 in all, off the engine's own loop, so other calls and controls go on meanwhile; a call
  past them is refused as busy. No emergency calls.
- The number's texts, MMS and voicemail come through JMP's XMPP gateway, by federation or the bridge's session, not this
  trunk ([plans/archive/JMP-Chat.md](../../plans/archive/JMP-Chat.md) J3, J6).

### Other providers

The generic profile, TLS and SRTP, fits providers that take digest-registered or IP-authenticated trunks:

- Bandwidth, VoIP.ms, Flowroute;
- an Asterisk, FreeSWITCH or 3CX server set up as a trunk (a PBX on a private network with UDP or plain RTP takes
  the profile "PBX on a private network").

Each provider is unverified until its own live check.

## Calls

- **Calling a number.** `place#PhoneCall` starts a phone call (`CskPhone`): the user's browser leg, and a phone leg
  (`CltPstn`) that the engine dials through the caller ID's trunk. BasicComms has the Dialer (Calls, Dialer, and the
  tray's Dialer tab, V3): a keypad, the search for a person or a number through the apps' `recipient-source` providers
  (else the framework's users that a number rings), the number in E.164 by the deployment's rules, and a caller-ID
  choice from the user's grants and their ring groups' numbers. **Hide my number** (the user's setting, or the call's)
  sends `Privacy: id` (RFC 3323, 3325); the trunk still gets the number it authorizes in From.
- **Answering.** When the number answers, the call is active. When the user leaves, or the far end hangs up, it
  ends.
- **Codecs:** G.711 μ-law and A-law, and Opus where the provider offers it. The offer lists PCMU, PCMA and Opus, and
  the answer takes the offerer's order. Phone audio is resampled between 8 and 48 kHz, and transcoded to and from the
  browsers' Opus (moqui-rtc's audio core).
- **Symmetric RTP.** Media goes back where the phone's packets come from (RFC 4961).
  - With SRTP, only an authenticated packet moves it.
  - With plain RTP, only packets from the SDP's address are taken (on any port, for a NAT), the first one latches,
    and from then on only that source is taken. A NAT that changes the address, not only the port, needs SRTP. Keep
    plain RTP to private networks.
- **DTMF** is RFC 4733 telephone-event, both ways.
  - The in-call keypad of `m-call` sends digits (`send#PhoneDtmf`).
  - The digits a phone sends are noted (`note#PhoneLeg` `dtmf`): a 1 acknowledges a recording that asks for it
    ([Notices](#notices)); in an IVR menu the engine takes them itself ([IVR](#ivr)).
- **Hold** is a re-INVITE either way.
  - The provider's `sendonly` or `inactive` is answered `recvonly` or `inactive`, and Moqui stops sending.
  - `hold#PhoneCall` and `resume#PhoneCall` (m-call's Hold) send Moqui's own re-INVITE (`sendonly`); the phone hears hold
    music (`calls@hold-music-location`, else a tone pattern) and is not heard by the others (`CallLeg.heldDate`, V5).
- **Cancel and forks.**
  - A call the user gives up while it rings is canceled (CANCEL, 487).
  - An answer that crosses the CANCEL is ACKed and ended with a BYE, and the call counts as canceled.
  - When a provider forks and several phones answer, the first answer wins; the others are ACKed and ended.
  - An outbound call that rings 60 seconds is canceled.

## Call handling

A call to a number routed to a user (`PnrUser`) or a ring group (`PnrRingGroup`) gets a plan when it arrives
(`receive#PhoneCall` hands it to `CallHandlingServices` `inbound#PhoneCall`, kept in `CallRoute`): a list of steps, each
"ring these users and numbers for so long", a voicemail box, a refusal or the end. The engine rings the first step for
its seconds (`voicemailSeconds`); when its timer ends, when everyone rung declines, or when a forward to a number fails,
the engine asks `begin#Voicemail` as before, and the plan answers with its next step: `mode: ring` with `ringSeconds`
(the engine rings on, with a new timer that replaces the last), the plan's box, or nothing (the call ends). Each step has a
token (`CallRoute.stepSeq`, `stepToken` in the answers): the engine's timer and the services' `voicemail` control carry
the token of the step they came from, and one that arrives after the plan moved on is `stale` and changes nothing, so a
late decline or timer of an earlier step cannot skip the step that rings now.

**The Blocked list** (Settings, Call handling, Blocked numbers; or Block in a phone room's menu). A user's one
`CallerList` of type `CltBlocked`, made on the first block, which a rule cannot name: a caller on it (a number, or a
prefix ending in `*`) is refused, 603 Decline, before every rule below, with no voicemail. A ring group's member who
blocked the caller is left out before any leg is made (no tab, phone or mobile rings, and no missed call is logged); in
order or round robin their turn is skipped and the next member rings. A user who blocked a person in chat is not rung
by their calls: a direct call to them is refused as one to nobody (`noCallee`), and a room's call leaves them out with no
leg and no callee log. The list's numbers' texts are kept out of the user's sight too
([SMS, Blocked numbers and spam](SMS.md#blocked-numbers-and-spam)).

**A user's rules** (Settings, Call handling; `CallHandlingRule`, read in `sequenceNum` order, each while its schedule
is open or closed):

1. Anonymous rejection: a caller with no number is refused, 433 Anonymity Disallowed.
2. Selective rejection: a caller on the rule's list is refused, 603 Decline (or goes to its target, such as voicemail).
3. Selective acceptance: only callers on the lists ring; the others are refused, or go to the rule's target.
4. Selective forward: a caller on the list goes to the rule's target.
5. Do not disturb (`UserStatus`, the account menu or the settings): straight to voicemail.
6. Always forward: every call goes to the target.
7. Busy: in a call with call waiting off (`CallHandlingSetting.callWaiting`, off by default): the busy rule's target, else
   voicemail.
8. The ring: the user's tabs, phones and, with **simultaneous ring**, their mobile (`ringMobile`, `mobileNumber`, under
   `mobileScheduleId` when set), for their box's rings; then the no-answer rule's target, else voicemail.

A target is an outside number, another user (their rules apply), a ring group, voicemail, or a refusal. Forwards are
bounded: a user or group already in the plan is skipped (a loop), as is a forward past `calls@forward-max-hops`, a
forward back to the caller's own number, and an emergency number (never a target). A forward to one of this deployment's
numbers routes inside, to its user or group, never through the trunk.

**Forwards to outside numbers.** A forwarded number is a phone leg of the user's (`CltPstn` under their participant),
placed through the trunk of the number the call came in on, which is its caller ID. It is under the full fraud policy:
the user needs outbound calls and the forward permission (`VoiceUserSetting.forwardEnabled`, set by a voice admin);
international and premium destinations need the deployment's and the user's permission; the user's limits at once and
per day count their forwards with the calls they place, the deployment's calls in a day count every forward (a ring
group's fallback too), and the engine checks the destination and its calls at once again. A forward that is refused is
left out of the plan, or closed as failed when its turn comes; a step left with nothing ringing goes on at once.

**Ring groups** (System, Voice, Ring groups; `RingGroup`, `RingGroupMember`). A group rings its members all at once
(`RgsSimultaneous`), in order (`RgsInOrder`, `ringSeconds` each) or in round robin (`RgsRoundRobin`: in order, starting
after the member rung first last time, `RingGroupState.lastMemberUserId`). Members in do not disturb, or busy with call waiting off, are
skipped, when the plan is made and again when their turn comes; each member's mobile rings with them. Every member rung
gets a `CallUserLog` row (`CurRingGroupMember`): answered, or missed (seen at once when another member answered). With
nobody answering, or outside the group's schedule, the fallback runs: the group's own voicemail box (its members share
it, and its heard state), another group, an outside number (set by a voice admin, so the deployment's policy alone
applies), or the end.

**The first answer wins** across every fork of an inbound call, in one transaction on the call's row: a tab, a desk or
soft phone, a mobile or a forwarded number. Every other offer ends (the tabs' close, the engine cancels the phones and
the forwarded numbers) and a late answer is hung up. The caller's leg is answered toward the trunk when the winner
answers.

**Schedules** (System, Voice, Schedules for the deployment's; a user may keep their own; `CommsSchedule`,
`CommsScheduleRule`): weekly hours (a span past midnight runs into the next day), hours on dates, and holidays, once or
each year, read in the schedule's time zone (a time zone that is not known is logged and read as the server's). A date
with a dated rule is read from its dated rules alone.

**Presence** comes from the user's answered legs (`UserStatus.inCall`): leaving one of two calls keeps it, whichever
leg (a tab, a phone, a forwarded number) is left.

## IVR

A number routed to a menu (`PnrIvr`, System, Voice, IVR menus; `IvrMenu`, `IvrOption`) is answered by the engine at once:
`receive#PhoneCall` answers `ivr`, the menu, and the engine runs its keys (`src/sip/ivr.rs`, a state machine with no
I/O, like voicemail's):

- the menu's prompt (the admin's uploaded audio, made Ogg Opus as a greeting is: WAV or Ogg Opus, or with the media
  helper any audio file, its loudness made even, [Voicemail, Greetings](Voicemail.md#greetings); else its text spoken, [Prompts from
  text](#prompts-from-text); else three rising tones), then a key; a key during the prompt cuts it short;
- `maxDigits` above 1 is an extension: keys until `#`, the most keys, or a pause of `timeoutSeconds`;
- no key in `timeoutSeconds` plays the menu again, `maxRetries` times, then the timeout target;
- a key no option has goes to the invalid target; a menu without one plays two falling tones and the menu again, and
  counts it as a retry;
- outside the menu's schedule (`commsScheduleId`, a `CommsSchedule`) its closed target runs instead of the menu.

Where a choice goes is `IvrServices.route#IvrCall`'s answer (`CallTarget`):

| Target | The call |
| --- | --- |
| `CtgUser`, `CtgGroup` | A user (their call handling rules) or a ring group (its strategy): V3's plan (`CallRoute`); the caller hears ringback, and the engine's timer moves the plan on as for any inbound call |
| `CtgVoicemail` | A voicemail box: the engine starts voicemail with the plan's step token |
| `CtgNumber` | An outside number, set by a voice admin: the deployment's fraud policy (international and premium off until enabled, emergency numbers never) |
| `CtgQueue` | A queue ([Queues](#queues)) |
| `CtgMenu`, `CtgRepeat` | Another menu, or this one again; a call goes through at most 20 menus (`CallIvrState`), so a loop of menus ends |
| `CtgEnd` | The engine hangs up |

An option may have its own prompt ("connecting you to sales"), recorded or as text, played as the call goes on. The
call's path through the menus is kept in `CallIvrState.pathText`. Moqui ships no recorded speech: prompts are the
admin's recordings, their texts spoken, or tones.

### Prompts from text

A menu's prompt, an option's, a queue's position prompt, a voicemail greeting
([Voicemail](Voicemail.md#prompts-from-text)) and a notice may each be text instead of a recording (plans/archive/Machine-Learning.md
§2.6): `IvrMenu.promptText`, `IvrOption.promptText` and `CallQueue.positionPromptText` (System, Voice, IVR menus and
Queues: the Prompt and Audio dialogs, or `store#IvrPrompt` and `store#CallQueueAudio` with `promptText`),
`calls/recording@prompt-text`, `calls/captions@prompt-text`, `calls/transcript@prompt-text` and
`calls/assist@prompt-text`. A recording wins over its text. The services pass the
text in their answers (`promptText`, `sayText`, `positionPromptText`, `greetingText`) and the engine
(`src/sip/prompt.rs` `text_audio`) gets its audio from `SpeechServices`' prompt cache (`text_prompt`, also the service
`get#TextPrompt`): spoken by the model bound to `speak` in the voice `calls@prompt-voice` (empty: the model's default)
as a 48 kHz WAV, kept under `runtime/tmp/speech-prompts/` by text, voice and the model's version (its endpoint, name,
`api-config` and revision), so it is spoken once and again only when one changes; the directory is held to
`calls@prompt-cache-mb` (256, the oldest played going first). A text is spoken ahead when it is saved (an async
`get#TextPrompt`, counted against the admin or box owner who saved it), so calls normally find it ready. A call never
waits long for one: the speaking is cut at `calls@prompt-speak-seconds` (15) and at the prompt's length, a prompt
another call is speaking answers at once, and one that failed is not tried again by a call for three minutes, so a slow
model is not asked once per caller (a queue's announcements included). A box owner's greeting text is spoken as them
(their quota, the external-user refusal, their `LlmCall`); an admin's menu or queue text in a call as the framework's.
Nothing bound to `speak` is logged as a warning once (then at debug, as a deployment with no speech model plays its
notices' tones on every call), and a model not downloaded, a timeout or a failure as a warning each time; the prompt
plays its recording or tones as it would with no text: never a broken call.

## Queues

A call goes into a queue (`CallQueue`; System, Voice, Queues) from a number routed to it (`PnrQueue`), an IVR option or
a transfer: a `CallQueueEntry`, waiting.

- **What the caller hears.** Hold music looped (the queue's uploaded audio, converted as a prompt is, so any audio file
  with the media helper, else `calls@hold-music-location`, else a soft
  four-tone figure), and every `announceSeconds` their place: a chime, the queue's position prompt when uploaded (else
  its text spoken, [Prompts from text](#prompts-from-text)), then
  the place as digits when `calls/queue@prompt-location` has `0.wav` to `9.wav`, else a pip a place (a long tone past 9).
  An edge or all-in-one node plays a paired node's uploads, and hold music or prompt folders of its own conf: set those
  settings alike on both.
- **Offers.** Every `calls/queue@tick-seconds` the engine asks `tick#QueueCall`. The waiting calls are offered oldest
  first to the queue's free agents (`CallQueueAgent`: logged in, not paused, not in a call, out of wrap-up, not ringing
  for another queue call) by its strategy: the agent idle longest (since their last queue call ended, else since they
  logged in), round robin (after the last one offered) or all at once. An offer rings the agents' tabs and phones as
  any call does, with a `CallUserLog` row (`CurQueueAgent`); the first answer wins. An offer that rings `ringSeconds`
  ends (the agents rung missed it) and the next agent is offered; one who missed the call is offered it again only when
  nobody else is free. An agent who declines ends their offer at once: the call waits on (it does not go to voicemail)
  and the next tick offers it to another agent, the one who declined only when nobody else is free.
- **Locks.** A tick, a call entering and an agent's status change lock the queue's row first, then a call, then its
  entry, as an answer locks the call, then the entry; so two ticks of one queue never wait on each other. A tick that
  fails (the services unavailable for a moment) is tried again on the next one, up to three in a row, before the call
  ends.
- **After the call** the agent who answered is in wrap-up for `wrapUpSeconds` and skipped.
- **Limits.** A call that waited `maxWaitSeconds`, one that finds `maxLength` calls waiting, and one outside the queue's
  schedule go to its fallback (a `CallTarget`, as an IVR option's). A caller who hangs up abandons the entry.
- **Agents** log in, pause, resume and log out in Calls, Queues (`set#QueueAgentStatus`), which shows each queue's calls
  waiting, the longest wait and the agents free; System, Voice, Queues shows the same for every queue and each agent's
  state.

## Transfer and merge

Every call is one `CallSession`; these move legs and people, not media (§5.1). `CallTransferServices`, from m-call's
Hold and its More menu (Transfer, Add a participant, Merge another call, Make it a meeting):

- **Blind transfer** (`transfer#Call` mode `blind`): the call's outside party (its answered phone leg) goes to a user, an
  outside number or a queue, and the user's leg leaves at once (`CerTransferred`). The far end hears ringback until the
  target answers; a target that does not answer in `calls@transfer-ring-seconds` (the engine's timer, then
  `expire#CallTransfer`), or declines, missed it, and the far end goes to the target user's voicemail (a number's: the
  call ends). A transfer to a queue puts the far end in it at once. The timer of a transfer that is over (answered, or
  the call moved on to a queue or another transfer) does nothing.
- **Attended transfer** (mode `attended`): the far end is put on hold (hold music, not heard by the others), the target
  rings in the same call, the user talks to them, then `complete#CallTransfer` (the target answered: the far end comes
  off hold with them and the user leaves) or `cancel#CallTransfer` (the target leaves, the far end comes back).
- **Races.** A call that still rings is not transferred. A request names the call's `revision`: a stale one is refused,
  and so is a second transfer while one is open (`CallTransfer`), so two cannot both win. The target answering and the
  far end hanging up are each one transaction on the call's row: if the far end hangs up first, the transfer is
  canceled, the call ends and the target's answer finds it ended; if the target answers first, the transfer completes
  and the call goes on until either hangs up. Two outside parties left alone by a transfer to a number stay bridged
  until one of them hangs up.
- **Who.** A user transfers, adds to and merges only calls they are in (an answered leg). An external user (the
  framework permission `EXTERNAL_USER`) neither transfers nor adds, as they start no call to people of their choosing,
  and is offered no queues.
- **Add a participant** (`add#CallParticipant`): a user rings in the call (a direct call becomes a group call first), or
  a number joins it as one more phone leg. An end-to-end encrypted call adds no phone legs.
- **Numbers** a transfer or an add calls are calls the user places: their outbound permission, the deployment's and
  their international and premium permissions, emergency numbers refused, and their limits at once and per day, which
  count the numbers they added or transferred to (`CallLeg.dialedByUserId`) with the calls they placed and forwards; the
  number presented is the one the call came in on, else the user's first caller ID. One of our own numbers goes to the
  user or queue it routes to.
- **Merge** (`merge#Calls`): another call the user is in moves into this one, which becomes a meeting; its people and
  legs move (a browser joins the new room with the same leg, a phone leg is moved by its engine: the control `move`),
  its own legs on hold come back, and the other call ends (`CerMerged`). Calls on two media nodes merge only with
  cascading media nodes on (`media-server@cascade-enabled`, [WebRTC](WebRTC.md#cascading-media-nodes)): the other call's phones
  stay on their node, which relays to this call's node; without it they are refused (`differentNodes`). **Make it a meeting** (`convert#CallToMeeting`): the call goes on as long as
  anyone is in it.
- **A desk phone's transfer.** A registered phone's blind transfer (REFER, RFC 3515) is checked before it is
  answered: its user transfers the call to the `Refer-To` user (a username, or a number) as in the browser
  (`CallTransferServices.refer#Call`), and only when that went is it answered 202, then a NOTIFY of `200 OK`. One the
  services refuse (a number the fraud policy keeps out, a user the `call-target` hook refuses), or that has no answer in
  10 seconds, is answered 403 and the phone keeps the call. A phone's attended transfer (REFER with Replaces, RFC 3891)
  is refused (501): transfer from the browser instead.
- **New legs hear the notices.** A leg that joins by a transfer, an add or a merge gets the recording and captions
  notices as a late joiner does: a browser leg when it binds, a phone leg when it answers (`notify#PhoneLeg`, and a 1 to
  acknowledge under `calls/recording@ack-required`).

**Screen pop.** When a phone call rings a user or an agent, their ring bar (and m-call) asks `get#CallContext`, which
calls the apps' `call-context` providers as that user (`ShellServices.call#Providers`: each read in its own transaction,
one that fails left out) with the caller's number, and shows who it is with links to their records. IronStone's provider
matches its parties' phone numbers, under the Comms app's organization filters, and lists their open requests.

## Voicemail

An inbound call to a user goes to their voicemail box (V2) when it rings the box's rings with no answer (the engine's
timer, from `receive#PhoneCall`'s `voicemailSeconds`), when the user is in another call (`voicemail: busy`: not rung),
when the user declines it (the control `voicemail` from `decline#Call`), or on the access number (`PnrVoicemail`). The
engine asks `VoicemailServices.begin#Voicemail`, answers the call itself, plays the greeting and a beep, records the
caller as Ogg Opus, and hands the file to `store#Voicemail`; `*` in the greeting, or the access number, opens phone
access with a PIN. All of it is in [Voicemail](Voicemail.md).

## Notices

What a browser in the call sees as an `rtc` frame, a phone leg hears as a prompt mixed over the call's audio. The
services send it with `VoiceServices.notify#PhoneLeg` (`send#SipControl`, action `prompt`) to the engine of the call's
node, which plays a tone pattern for each notice (`src/sip/prompt.rs`) and then the deployment's audio, when a
property names a WAV file (16-bit PCM, mono or stereo, 8 to 48 kHz, at most a minute; any resource location), else the
notice's text spoken (`calls/recording@prompt-text`, `calls/captions@prompt-text`, `calls/transcript@prompt-text`,
`calls/assist@prompt-text`; [Prompts from text](#prompts-from-text)). A notice's text is localized first, as the
browser's notice is: a phone leg has no locale, so the `LocalizedMessage` of the server's default locale is spoken (the
default `calls/assist@prompt-text` is the browser notice's own words, so one translation serves both). A notice that
comes while another plays waits for it.

| Notice | When | Tones | Audio |
| --- | --- | --- | --- |
| `recording` | A recording starts, or the phone answers while one goes ([Call recording](Call-Recording.md#the-notice-and-consent)) | 1400 Hz, 400 ms | `calls/recording@prompt-audio` |
| `recordingAck` | The same, under `calls/recording@ack-required` | 1400 Hz twice | `calls/recording@prompt-audio` |
| `captions` | Captions turn on, or the phone answers while they are on ([WebRTC, Captions](WebRTC.md#captions)) | 900 then 1200 Hz | `calls/captions@prompt-audio` |
| `transcript`, `transcriptAck` | A host keeps a transcript, or the phone answers while one is kept ([Call recording, Transcripts](Call-Recording.md#transcripts)); twice under `calls/transcript@ack-required` | 1100 Hz (twice) | `calls/transcript@prompt-audio` |
| `assist` | Assist starts listening, or the phone answers while it listens, after `captions` when they came on with it ([Assist in calls](../ai/Assist.md#assist-in-calls)) | 900, 1200 then 1500 Hz | `calls/assist@prompt-audio` |

- **Acknowledging** a recording is pressing 1. The phone's DTMF comes back through `note#PhoneLeg`, and
  `CallRecordingServices.ack#LegRecordingNotice` logs it with the method `dtmf`. Other keys, and a 1 when nothing asks
  for it, are the call's own.
- **Withdrawing** is hanging up.
- Audio that does not read is logged, and the notice plays its tones only.

## Registrar

Desk phones (Yealink, Polycom, Grandstream) and soft phones (Linphone, Zoiper, Groundwire, on a computer or a mobile, the
native-calls path of §7.2) register with the SIP engine, which is their registrar (plans/archive/Comms-Framework.md §5.2
"Registrar for phones", V4). It is off unless `sip-server/registrar@enabled` is true, even with the listeners on; until then a
REGISTER is refused (403) without a challenge, so a phone pointed here is not blocked for failed digests, and phones may be added but cannot register or ring.

**Phones and their credentials.** A user adds a phone in Comms, Settings, Desk and soft phones
(`SipDeviceServices.create#SipDevice`). Its credentials are generated: a ten-digit username and a 22-character random
password. They show once, with the domain, the port and the transport, each with a copy button; the password is never
stored. Adding a phone, and a new password for one, ask a sign-in in the last five minutes
([Recent-Auth](../security/Recent-Auth.md)). What is kept (`SipDeviceVerifier`, encrypted) is a digest verifier per algorithm for `sip-server@domain`: HA1 =
H(username:realm:password), as RFC 7616 and RFC 8760 define it.

- **Profiles.** A standard phone has a SHA-256 verifier only. The registrar challenges with SHA-256 first and MD5 second
  (RFC 8760), and an MD5 answer from a standard phone fails: it counts against its source like any failed digest. The
  legacy profile keeps an MD5 verifier too, for a phone that has no SHA-256; choose it only for such a phone. Where
  every phone and trunk has SHA-256, set `sip-server@md5-digest` to false: MD5 is then not offered or taken, a trunk that
  asks for it gets no answer, and no legacy phone is made.
- **New password** (`rotate#SipDeviceCredential`) makes a new password for the same username, deletes the old
  verifiers, and ends the phone's registrations on every engine; the phone stops until it has the new one.
- **Remove** (`revoke#SipDevice`) deletes its verifiers, ends its registrations and hangs up its calls. It cannot
  register or ring again.
- An admin sees everyone's phones and removes one in System, Voice, Phones.

**Setting up a phone.** In the phone or the app, add a SIP account:

- username and password as shown; the domain (also the registrar, or server, or proxy) is `sip-server@domain`;
- transport TLS on `sip-server@tls-port` (5061) with SRTP media (SDES) for a phone outside the office network. UDP or TCP on
  `sip-server@port` is for a phone on the same network, with plain RTP;
- with an SRV record (`_sips._tcp`, [Settings](#settings)) a phone given only the domain finds the server;
- behind a home router, turn on the phone's "outbound" (RFC 5626) or keepalive option where it has one;
- leave the registration expiry at its default; the registrar holds it to its limits.

**Bindings.** Each registered contact is a binding (`SipRegistration`, one row each): the contact, the flow the REGISTER
came over (transport, and the source address and port as `rport` gives them, RFC 3581), its Call-ID and CSeq, its
Outbound instance and reg-id, when it expires and was last refreshed, and the phone's user agent. Settings shows them.

- A phone may have several bindings (at most 10), say a soft phone on two computers.
- Expiry is the contact's, else the request's, else `sip-server/registrar@default-expires`, held between
  `sip-server/registrar@min-expires` and `sip-server/registrar@max-expires` (one under the minimum is refused with 423 and
  `Min-Expires`).
- `Expires: 0` on a contact removes it; `Contact: *` with `Expires: 0` removes them all.
- A REGISTER with the same Call-ID must have a higher CSeq; one out of order is refused (500) and changes nothing.
- An expired binding, one of an older credential revision, and those of a removed phone cannot ring. The engine sweeps
  expired bindings every 5 seconds, and the job `expire_SipRegistrations` removes the rows of an engine that stopped.

**NAT.** Phones behind NAT mostly do not do ICE, so the registrar keeps the path the phone opened:

- **The flow.** A call to the phone goes back over the flow its REGISTER came on: the same TCP or TLS connection, or,
  over UDP, its source address and port from the listener's own socket, which the NAT's mapping lets in. The address in
  its Contact is never dialed. A TCP or TLS connection that closes ends the bindings over it.
- **Outbound (RFC 5626).** A phone that sends `Supported: outbound` with `+sip.instance` and `reg-id` binds its flow; the
  200 says `Require: outbound` and `Flow-Timer` (25 seconds over UDP, 120 over a stream), and the phone sends CRLF
  keepalives, which the engine answers. Such a binding keeps its expiry. Over UDP a phone may send a STUN Binding
  request on the SIP socket instead (RFC 5626 §4.4.2): it is answered there with the address it came from
  (XOR-MAPPED-ADDRESS, no authentication, `moqui-sip` `stun.rs`), before the SIP stack sees it.
- **Short expiry.** A phone behind a NAT (its Via does not name where it sends from) without Outbound gets at most
  `sip-server/registrar@nat-expires` (60 seconds), so its own REGISTER keeps the mapping open.
- **RTP latching.** A phone's RTP is answered where it comes from. With SRTP, only an authenticated packet moves it.
  With plain RTP, packets are taken from the SDP's address or from the address the phone signals from (its NAT's,
  when its SDP names its private address), on any port until the first one latches; then only from that source.

**Calls to a phone.** When a call rings a user (a call from a colleague or a browser, or a call to their number
through a trunk), each of their phones registered with the call's node gets a leg (`CltSipDevice`, offered), and the
engine forks an INVITE to every live binding of it, beside the ring in their tabs. With cascading media nodes on
(`media-server@cascade-enabled`), a phone registered with another node rings there too: its leg's media is on that node
(`CallLeg.mediaNodeId`), whose room relays to the call's node.

- The offer is Opus, G.722 (wideband desk phones; 16 kHz audio on its 8000 RTP clock) and G.711, with
  telephone-event; SRTP to a binding over TLS, plain RTP otherwise.
- The first answer wins, through the call services' state machine: the answering phone's leg is the user's in the call,
  and the other offers end. Their tabs stop ringing, and the other bindings and phones are canceled; a phone that
  answers after is ACKed and ended with BYE. A tab that answers first cancels the phones the same way.
- A decline on any of them declines the user's ring on all of them: in a tab, or a phone's 603 Decline or 600 Busy
  Everywhere (`EndReason::Declined`, `note#PhoneLeg` `declined`). A phone's 486 Busy Here (on another call) ends only
  that phone's leg (`busy`): the user's tabs and other phones ring on. A phone whose reject key sends 486 stops only
  itself; set it to send 603 (most desk phones call it "reject with decline") for a decline everywhere.
- A phone rings as long as the call may ring (`ringSeconds`, from the call's ring expiry; at most 5 minutes). With a
  voicemail box, tabs and phones ring together for the box's rings; then the call goes to voicemail and every phone
  still ringing is canceled. A decline that leaves nobody rung sends the call to voicemail at once ([Voicemail, When a
  call goes to voicemail](Voicemail.md#when-a-call-goes-to-voicemail)).
- An inbound phone call is answered toward its trunk when the user's phone answers. The phone hears the call's notices
  (recording, captions) as a phone leg does.

**Calls from a phone.** A registered phone's INVITE answers a challenge (`Proxy-Authorization`) with its credentials,
and the call is placed as its user (`SipDeviceServices.receive#DeviceCall`), with the phone as their leg:

- a colleague's username is an internal call, which rings their tabs and phones;
- anything else is a number, through `place#PhoneCall`: the user's outbound permission and caller ID, international
  and premium, the limits, and the emergency path first. A phone gives no more than its user has.
- The phone hears ringing (180) until the far end answers, and the call ends when either hangs up.

**Mobile.** On a mobile, a SIP soft phone registered this way is how calls ring natively (§7.2). Push to wake a
sleeping app is the app's own service; the registrar does not send pushes.

## Fraud controls

Scanners probe SIP listeners for weak credentials, then place international calls (§5.2). Each of these is a release
gate.

- **Floods are held.** New requests from one source are held to `sip-server/limits@request-rate` (`sip-server/limits@request-burst` at once), and
  dropped while the engine runs `sip-server/limits@max-transactions`; TCP and TLS connections past `sip-server/limits@max-connections`, or past
  `sip-server/limits@max-connections-per-source` from one source, are closed
  ([Settings](#settings); moqui-lib `source_guard.rs` `RequestGate`). While that rate is on, the sources the engine does
  not know (no trunk's address, no bound phone's, no connection that signed in) also share 200 new requests a second,
  2,000 at once, 50 and 500 of them INVITEs, and three quarters of the transactions: the rest is the trunks' and phones'.
  Requests in a dialog and responses always pass.
- **Failed digests block the source address, not the account.**
  - A request from an address that is not a trunk's is challenged: expiring nonces, and nonce counts that cannot be
    replayed (`moqui-sip` `digest.rs`).
  - Each failed answer counts against its source.
  - At `authFailureLimit` (5) failures in `authFailureWindowSeconds` (600), the address is blocked for
    `authBlockSeconds` (3600). Everything it sends is dropped unanswered, before a transaction is made.
  - The engine counts failures in memory; the block is kept in `VoiceAuthFailure` (so it holds after a restart), and
    the admins get one alert for it.
  - An IPv6 source counts as its /64. At most 50,000 sources are tracked; past that the ones not blocked go first.
  - No user account is ever locked or counted. An admin clears a block in System, Voice, Fraud.
- **International and premium destinations are off.**
  - They need the deployment's `VoicePolicy` and the user's `VoiceUserSetting` both.
  - Premium is the policy's E.164 prefixes (`+1900`, `+1976` by default).
  - Numbers are classed by the policy's home country code (1 by default).
  - With home country 1, the area codes of the plan's other countries (Bahamas, Barbados, Jamaica, the Dominican
    Republic and the rest of the Caribbean, Bermuda) are international: they dial like domestic numbers and are the
    usual toll-fraud destinations. US territories (Puerto Rico, the US Virgin Islands, Guam) stay domestic.
- **Outbound calling is per user.** A user needs outbound enabled in their setting.
- **Caller ID is authorized per user.** A user presents only a number granted to them (`PhoneNumberUser`).
- **Limits.**
  - Concurrent phone calls: 20 in all, 2 per user.
  - Where the calls that come in on trunks go is decided for as many at once as a quarter of the request workers
    (`tools@request-pool-max`, at least 2); the others wait their turn while their callers do. The calls of one paired
    node have half of those places, and those of all paired nodes leave one.
  - Calls a day: 100 per user, 1,000 in all.
  - Each is a `VoicePolicy` value, and a user's own setting can lower its own, never raise it.
  - A user's calls count the numbers they forward to, add to a call or transfer a call to.
  - Calls placed at once cannot pass a limit together: placing a call, a forward, a transfer to a number and an added
    number each lock one row (`NamedLock`, scope `CallLimit`, key `all`) until their transaction ends, then count the call rows, which that
    transaction makes. A call refused or never placed rolls back; a forward or added number the limits or policy refuse
    is closed `CerRefused`, which no limit counts.
  - Provider spending limits are set at the provider.
- **The engine checks again.** Before an INVITE goes to a trunk, the engine classes the number itself. It refuses
  international or premium numbers the deployment does not allow, an emergency number outside the emergency path, a
  non-emergency trunk for one, and calls past the concurrency limit, whatever asked for the call.
- **No header injection.** The caller's display name is cleaned of line breaks and quotes, and an extra header with
  a line break is not sent, so a user's name cannot add a `P-Asserted-Identity` the provider trusts.
- **IP-authenticated trunks over UDP.** A UDP source address can be forged. Prefer TLS (the default) or TCP for a
  trunk taken by its address.
- **Logs.** rsipstack logs whole SIP messages at INFO, SDES keys and digest answers included; the host keeps only
  its warnings and errors.

## Emergency readiness

Emergency numbers (the policy's `emergencyNumbers`: 911, 112 and 999 by default) are routed before ordinary prefixes
and limits (D-V2).

- An emergency call goes only through an emergency-capable trunk.
- It needs the user's registered location: a validated `EmergencyLocation`, their own or that of a number they
  present.
- It needs the location's validated callback number. The call presents it as caller ID, with `P-Asserted-Identity`.
- It needs a notification destination: the location's `notifyEmailAddress`. It and the admins are told of each
  emergency call.
- Without any of these the call is refused with a message naming what is missing (`emergencyNotReady`). System,
  Voice, Emergency shows the same list, and `get#VoiceCapabilities` returns it (`emergencyMissing`).

Before emergency calling is enabled for a deployment, check off:

1. The trunk's provider takes emergency calls, and the trunk is marked emergency-capable. A profile whose provider
   takes none (JMP) cannot be.
2. Each location's address is validated with the provider, and its provider reference recorded.
3. Each callback number is provisioned with the provider for its location (Telnyx: emergency calling enabled on the
   number with its address).
4. Each user who may call has a registered location. Mobile and remote users update theirs when they move.
5. The notification destination reaches someone who can act: a front desk or a security desk (Kari's Law).
6. The operator has reviewed the deployment against its jurisdiction's rules. The [US guidance on Kari's Law and RAY
   BAUM'S Act](https://www.911.gov/issues/legislation-and-policy/kari-s-law-and-ray-baum-s-act/) covers direct dialing, notification and dispatchable location.
   Other jurisdictions need their own review.
7. A live check uses the provider's approved test procedure (in the US, a test call to 933 where the provider offers
   it). Never place an unarranged call to an emergency number.

Moqui supplies the controls and the notices; meeting the rules is the operator's job.

## Behind an edge node

A local node behind NAT takes its trunks and outside phones through its edge node (plans/archive/Edge-Node.md §5.4 "Voice
(SIP)", E8; [Run-Deploy](../Run-Deploy.md#a-local-server-with-an-edge-node)). The edge node runs the SIP listeners,
the RTP and the call media; the local node keeps the numbers, the users, the call state and the boxes.

- **Setup.** The SIP properties above go in the edge node's `.env` (`sip-server@enabled`, `sip-server@port`, `sip-server@tls-port`, `sip-server@host`,
  `sip-server@public-address`, `sip-server/registrar@enabled`); the local node needs none. Trunks, numbers and phones are set up on
  the local node. The edge node gets the trunks and the policy by replication (set `voiceTrunks`, `authJson` encrypted
  at rest there), registers them and keeps them registered while the local node is away; it loads them again when a
  change arrives.
- **The wizard** (System › Edge Node, plans/archive/Edge-Node.md §5.7 "As built (E10, phones)"). Discover shows the edge
  node's SIP engine, the local trunks and their numbers that go through it, its registrar and how many numbers have a
  fallback. Apply writes `edge/node@sip-enabled` in the local node's `runtime/.env` (on unless `false`; unpairing removes
  it). Off, the local node sends `voiceTrunks` and `voiceFallbacks` empty, so the edge node's engine registers no trunk
  and answers no number from a fallback; the edge node's `SipNode` row stays but takes no new call, no phone rings
  through a binding there (Apply removes them), and its registrar
  signs no phone in. Test checks the row, that the edge node's engine loaded every enabled trunk (its offer lists them
  with their state) and that its copy holds every fallback. The DNS step checks the SRV records of the edge node's
  `sip-server@domain` (`_sips._tcp` for its TLS port, `_sip._udp` and `_sip._tcp` for the other) against its names and
  ports.
- **Its node.** The edge node registers no `SipNode`: its link's Hello names its SIP addresses, its registrar's realm
  and switch, and the local node keeps the row (`edgeLinked`, `sipDomain`, `registrarEnabled`), beside its media
  node's, so its calls go there and `send#SipControl` crosses the link. Phone calls go to it also while its media row
  drains (the wizard's calls off), since its trunks and phones reach only it.
- **Routing.** The engine's services run on the local node (delegated): `receive#PhoneCall` (which waits 7 s, under the
  user agent's 10 s), the leg and trunk notes, the IVR, queues and transfers, voicemail's begin, PIN and keys. Run as
  the edge link's user `_edge_`, they act only for calls whose media is on that edge node. The local node is told how
  long the edge node waits, starts nothing past it and rolls back what ran past it, so a call the edge node gave up on
  leaves no ringing session or dial; the engine hangs up, and dials nothing into, a call whose phone it refused as
  decided too late.
- **Phones outside.** The registrar is the edge node's, without the verifiers: phones are made on the local node with
  verifiers for the edge node's realm (its `sip-server@domain`, which the local node reads from its `SipNode` row, as it does
  its registrar switch), and each digest answer is checked on the local node (`check#SipDeviceDigest`), which holds the
  HA1, while the edge node keeps the nonces and their counts. The local node takes an answer from the edge node only
  for that realm, with a nonce at most 330 seconds old, and each nonce count once, so an answer the edge node kept
  cannot be used again. Phones sign in only while the local node is reachable (503 while it is away, not counted as a
  failed attempt), and register again when it is back.
- **Audio.** A greeting or prompt the edge node does not have is fetched from the local node and kept; a saved message
  played by phone is fetched for the call that gave its PIN. Each box's greeting is copied to the edge node ahead, for
  the fallback.
- **While the local node is away** (decision 4): a call is answered from its number's replicated fallback
  (`PhoneNumberFallback`, set `voiceFallbacks`): ring the number's outside fallback (the user's mobile when they ring it
  with their calls and may forward to it, or a ring group's outside number) through the trunk the call came on, held
  per number to the user's limits at once and a day (a ring group's: the policy's), then
  take a message ([Voicemail](Voicemail.md#while-the-local-node-is-away)); a number with neither, and an IVR, queue or
  access number, gets 480, so the trunk's own failover can act. Call handling rules and schedules are not followed then.
- **On an all-in-one node** ([Run-Deploy](../Run-Deploy.md#an-all-in-one-node), plans/archive/Edge-Node.md §10): one engine
  for both sides. Trunks come from the server's own config and the local node's copy. An inbound call goes by the
  number dialled: the server's own `PhoneNumber`, else the local node's copies, else the trunk's owner. Phones go by
  realm: the server's `sip-server@domain` is checked on the server, the local node's domain is delegated to it. The local
  node's ids are keyed by node, and the fallback applies only to its numbers.
- **Several local nodes** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.1, E16). One engine takes every pairing's
  trunks, each pairing's keyed by its node. An inbound call goes by the number dialled to the pairing whose copies
  have it: a number of its trunks (`PhoneNumber` replicates in `voiceTrunks`, its trunk alone), so a number with no
  fallback row is found too, or one with a fallback; else by the trunk it came on. A number two pairings' copies have
  is refused (404) and logged with both. Phones go by realm: a local node's `sip-server@domain` goes with its Configure, and
  the edge node's registrar takes that pairing's phones in it, so its Hello and offer name it as the realm the local
  node makes verifiers for; the same username in two domains rings each its own phone. A domain two pairings name is
  refused. A local node that names no domain registers in the edge node's own `sip-server@domain`, which works while it is
  the only one paired; a phone that registered there before its local node had a domain still rings. A number's fallback
  is read from its owner's copy, and a message the engine recorded is queued to the pairing whose call it was, also after
  a restart (its spool sidecar names the pairing). Each offer lists only that pairing's trunks.
- **Not through a front node** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.7, E19): a front node runs no SIP engine and
  takes no call signaling. Before an edge cluster ([Run-Deploy, Full stack](../Run-Deploy.md#full-stack)) the SRV
  records and each member's `sip-server@public-address` are at the edge members' own addresses, with their SIP and RTP ports
  open there; a front pairing carries no `SipNode` row.
- **An edge cluster** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.6, E18). Every member runs an engine and loads every
  trunk, so each places calls out and takes those a trunk sends it. Only one registers the trunks: the holder of the
  `NamedLock` row with scope `EdgeSender` and key `sipTrunks` (a 30-second lease by the database's clock, renewed every 10 seconds, taken over
  by another member within a few seconds of lapsing, let go when its engine stops); the others ping them. A provider
  sends its calls to the member that registered. Each member is a SIP node of its own: the local node keeps a `SipNode`
  row for each from its link to it, and a phone's binding names the member it registered with, so a call to the phone
  goes through that member. **For now, point desk phones at one edge member** (the one that usually registers the
  trunks): a phone rings only for a call whose media is on the member it registered with, and an inbound trunk call
  lands on the holder, so phones spread over the members by SRV would not ring for those calls. Per member, as on any cluster: the registrar's nonces
  and their counts (a nonce from another member is challenged again; sharing the key would let an answer captured at
  one member be replayed at another, whose counts never saw it) and the fallback's forward counts, so each limit
  holds per member. A phone rings only for a call whose media is on the member it registered with: cascading between
  edge members is later work.

## Status

- `get#VoiceCapabilities` reports separately (§3.1):
  - supported: the binary has `sip`;
  - configured: `sip-server@enabled` is true and a trunk exists;
  - active: a SIP engine runs beside a media node, and a trunk has not failed;
  - the reason when one is not;
  - emergency readiness.
- System, Voice, Status shows them, with the SIP nodes and media nodes.
- Each engine registers its node (`SipNode`) every 20 seconds.

## Not yet

- **Call handling.**
  - A forwarded mobile that its carrier's voicemail answers wins the call: there is no "press 1 to accept" yet.
  - A forward presents the number the call came in on, not the original caller's.
  - A calendar-based schedule from a provider (BOSS's calendar) is not built; schedules are hours and dates.
  - Not checked with a live provider: forwards and simultaneous ring are tested against the services and the fake trunk.
- **IVR, queues and transfer** (V5).
  - No text to speech: prompts are recordings the admin uploads, or tones; queue places are spoken only with uploaded
    digit prompts.
  - A desk phone's attended transfer (REFER with Replaces) is refused; transfer attended from the browser.
  - A transfer moves a phone call's outside party; between users in the browser, add the person instead.
  - Merging calls on two media nodes waits for cascading SFUs (W7).
  - Queue offers are made on the engine's tick (`calls/queue@tick-seconds`), so a waiting call may ring a newly free agent
    a few seconds late; there are no skills, priorities or callbacks.
  - Not checked with a live provider or a real desk phone's REFER (403 and 202 with its NOTIFY are checked against the
    tests' fake far end).
- **Registrar.**
  - Provisioning files for the common desk phones come later; a phone is set up by hand.
  - Without `media-server@cascade-enabled` a phone rings only for calls whose media is on the node it registered with.
  - An extension is a colleague's username; there are no numeric extensions yet.
  - Not checked with a real desk phone or app yet: the in-memory phones of the tests play their part.
- **Offers.**
  - An INVITE without an SDP offer (late offer) is refused (488).
  - Video in an offer is refused with port 0 (D-V3: SIP legs are audio only).
- **RTCP.** No RTCP is sent, and the RTCP that comes is dropped; SRTCP is not supported. Call quality from RTCP
  reports comes later.
- **Trunk DNS.** NAPTR records are not looked up, so a trunk's transport is the one set on it. SRV weights are an
  order, not a random share. Over UDP a dead first target costs each registration its 32-second wait before the next
  is tried. Not checked against a real provider's SRV records.
- **IPv6** is not tested.
- **Behind an edge node.** Not checked with a real trunk or phone through a deployed edge node; the fallback's forward
  is checked by unit tests only, not end to end.

## Tests

- `cargo test -p moqui-sip`: the V1 cases against an in-process fake trunk, in about 3 seconds:
  - digest and SRTP vectors;
  - registration;
  - calls each way with media and DTMF;
  - hold;
  - cancel and a crossing answer;
  - forked answers;
  - failed digests blocking a source;
  - a provider trunk's credentials refused for a call in, a PBX trunk's taken;
  - a flood from one source held to its rate while another source calls in;
  - inbound ranges wider than a /8 or a /32 ignored;
  - a call over TLS with SRTP;
  - trunk hosts by SRV (`resolve_tests.rs` on fixed records): the order, the fallback to the host's addresses, an
    explicit port or an address with no lookup; a registration and a call that fail over on 503; calls in taken from
    every target; TLS to an SRV target naming the trunk's host, past a target that refuses connections;
  - two phone legs mixed;
  - the registrar against in-memory phones (`ua_phones_tests.rs`): a SHA-256 registration and MD5 refused for a
    standard phone, a replayed REGISTER refused, several bindings, unregistering one or all, expiry, rotation and
    revocation, a call forked to two bindings with the first answer winning, `rport` and an Outbound TCP flow (its
    keepalive, a call over the same connection, its close), and a phone's own signed call;
  - the bindings on simulated time (`registrar_tests.rs`), G.722 negotiation and audio, and plain RTP latching behind a
    NAT (`media_tests.rs`).
- `cargo test -p moqui-host --test it sip::`: an outbound and an inbound call on a real server, through a fake trunk,
  heard by a browser stand-in; a desk phone that registers, rings for a colleague's call, answers in G.722 and is
  heard by the colleague's browser; and (V5) a call to an IVR number answered by the engine, whose caller presses 1 into
  a queue, hears its music, and is answered by the queue's agent.
- `cargo test -p moqui-host --test it edge_sip::` (about 11 s): the edge node in a child process with its SIP engine,
  registering the fake trunk set up on the local node, a call routed by the local node to voicemail and stored there,
  a desk phone made for the edge node's realm registering with its registrar and rung by a colleague's call, and with
  the link down a call answered from the number's fallback whose message arrives once the link is back.
  `./moq test framework --spec EdgeVoice`: the link-kept `SipNode`, `_edge_`'s limits, the fallbacks, a queued message
  stored in the number's box, the digest checked on the local node. `cargo test -p moqui-host --lib sip::edge`,
  `sip::fallback`: the engine config from the copies, a fallback's fields, its message without phone access.
- `cargo test -p moqui-host --features sip --lib sip::ivr`: the IVR menu on simulated time: an option, a key during the
  prompt, no key and the retries to the timeout target, a key no option has (the invalid target, or a retry), an
  extension's keys until `#`, its length or a pause, nested menus, and the tone patterns (ringback, hold, a queue place).
- `./moq test framework --spec Ivr`: admin only; DTMF routing to a user's ring, a nested menu, a voicemail box and a
  queue; the timeout and invalid targets; a menu's closed hours; a loop of menus ending.
- `./moq test framework --spec CallQueue`: admin only and agents' own status; the agent idle longest first, an offer
  ringing out (missed) to the next agent; wrap-up skipping an agent; all at once with the first answer winning; the
  wait limit and the length to the fallback; an abandoned call; the stats.
- `./moq test framework --spec Transfer`: a ringing call, a stale revision and a second transfer refused; attended
  cancel and complete; blind with the far end hanging up first and with the target answering first, and a target that
  does not answer to voicemail; international, premium and emergency refused and a domestic number dialed; the
  recording notice on a transferred number and its acknowledgement by pressing 1; add a person, an encrypted call
  refusing a number; a merge on one node and a refusal across two; a call made a meeting; a desk phone's REFER refused
  (the engine's 403) and the same REFER to a domestic number taken; a `call-target` provider (the example gallery's)
  refusing a transfer, an add and a call to a user it keeps out, with the same requests reaching another.
- `cargo test -p moqui-sip refer`: a REFER's target, and Replaces not taken; a REFER the host refuses answered 403
  with no NOTIFY, and one it takes answered 202 with a NOTIFY of `SIP/2.0 200`.
- `cargo test -p moqui-sip stun`, `…stun_keepalive`: the Binding answer (RFC 5769's mapped address, IPv6, what is not
  a Binding request left alone), and a UDP phone's keepalive answered on the SIP socket beside its CRLF keepalive.
- `cargo test -p moqui-sip pinged_with_options`: a trunk that does not register shows Reachable when it answers OPTIONS
  and Failed when three pings in a row had no answer.
- `cargo test -p moqui-host --lib sip`: the notices' tone patterns, prompt audio from WAV, prompts queued one after
  another, the registrar's settings and a phone's ring time; voicemail's ([Voicemail, Tests](Voicemail.md#tests)).
- `./moq test framework --spec Voice`: the services' authorization, fraud controls (inbound digest for a PBX trunk
  only, inbound ranges no wider than a /8 or a /32), six calls placed at once on their own threads against the limits at
  once and per day (exactly the limit placed), emergency routing, a phone leg's
  notices and its acknowledgement by pressing 1, and capabilities.
- `./moq test framework --spec CallHandling`: anonymous, selective reject, accept and forward by caller list, business
  hours and holidays across a time zone (the plan read at a given time), forward loops and the hop bound, a forward to
  the caller skipped and one to our own number routed inside, do not disturb and busy with and without call waiting, the
  forward permission and international refused, simultaneous ring to a mobile whose answer wins over the tab, and
  presence with a phone leg and a tab leg.
- `./moq test framework --spec RingGroup`: admin only; all at once with a member in do not disturb skipped and the
  first answer canceling the rest; a member's mobile winning; in order step by step to the group's box; the box shared
  by its members and refused to others; round robin across calls; a schedule and the other fallbacks.
- `cargo test -p moqui-sip ua::phones::tests::a_busy_phone_ends_only_its_ring_and_a_decline_declines` and
  `cargo test -p moqui-host --features sip --lib sip::tests`: 486 against 603 and 600, the refusal statuses, and that
  only a leg's last ring timer moves its call on.
- `./moq test framework --spec SipDevice`: the registrar off by default, credentials shown once with only verifiers
  kept, another user refused with the same parameters, rotation and revocation, a phone ringing beside the tabs with
  the first answer winning (a phone, a tab, one of two phones), a phone call to a user with phones and a voicemail box
  (all ring until voicemail, which cancels the phones; a decline on a phone goes to voicemail, a busy phone stops only
  itself), and a phone's call to a
  colleague.
