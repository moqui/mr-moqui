# JMP Chat 2

Status 2026-12-02: JC0 to JC2 built; next the live run (JC3), on the user's account. The JMP work after [JMP-Chat](archive/JMP-Chat.md) (J1 to J7 built, archived 2026-12-02): the
J6 path made ready for a live account, Jingle calls over that account's session, and the live run (JMP-Chat's J0) on a
real JMP number whose JID is on a hosted XMPP server. Federation's live run waits for a public Moqui server (JC5).

## 1. Decisions (Dec 2)

- **Live path: J6 now, federation later.** JMP stays pointed at the person's own JID on another server, and the number
  is the `sms-jmp-client` bridge. Federation (J3, J4, J5) keeps its hand-written fixtures until a public Moqui server
  exists; its live run is in [Testing-Needed](Testing-Needed.md#comms-with-live-providers).
- **Calls: Jingle over the J6 session.** Cheogram's calls to the JID reach the bridge's session as one of its
  resources, and the SIP engine takes them as in J5; no SIP account.
- **The XMPP server is a hosted service**: no server logs, so the client's own trace is the record.
- **Secrets are typed in a Settings form**: the JID and password are kept only in the bridge's encrypted `configJson`
  in the local database.
- **Privacy.** A live account's JID, number, password and captured stanzas never go into the repository, commit
  messages, docs, specs or fixtures. Captures are scrubbed before they become fixtures (numbers to the 555 range, JIDs
  to `example.org`); the number is a local `PhoneNumber` row; `runtime/.env` (gitignored) holds only non-secret
  switches. Before each commit the diff is searched for the live account's identifiers.

## 2. Phases

| Phase | Work |
|---|---|
| JC0 | Archive JMP-Chat and open this plan; its federation leftovers to Future-Plans, its live checks to Testing-Needed. |
| JC1 | The J6 path ready for a live account (§3). Built Dec 2, with the gaps it found: `jmp::deliver_from` sent a client bridge's texts over federation, and `send#Message` dropped a local user's source bridge, so the owner's own text would have gone back to JMP (`ownerEcho`). |
| JC2 | Jingle over the J6 session (§4). Built Dec 2: str0m sends a telephone event whole (`end` set), its updates and final reports its own. |
| JC3 | The live run on the laptop (§5). |
| JC4 | What the live run settles (§6). |
| JC5 | Later, moved to Testing-Needed and Future-Plans (§7). |

## 3. JC1: the J6 path ready for a live account

- **Self-service for a JID elsewhere.** `Jmp.js connectMineElsewhere` and `JmpServices.connect#MyJmpElsewhere` take the
  user's routed number, a JID and a password (and optionally a host, port and direct TLS) and make an `sms-jmp-client`
  bridge with `ownerUserId`. The refusals of `connect#MyJmp` (selfServiceOff, notMine, numberTaken, jmpNoAutomation)
  plus badJid. The password is write-only, as GroupMe's token; `getMine` shows the bridge's status and last error.
  Settings › Chat › JMP gets a second form, "My JID is on another server"; disconnect works for both kinds.
- **Files out through the account's HTTP upload (XEP-0363)**: this server's upload URLs are not public from a laptop.
  moqui-xmpp `client.rs` gets the upload service's disco and slot request; `jmp_client.rs` PUTs each attachment with
  moqui-lib's guarded `RestClient` and sends the GET URL as the XEP-0066 link. `jmp::deliver_from` takes the link
  source, so the federation adapter keeps `get#BridgeAttachmentUrls`.
- **A text from the person's own phone.** A `sent` carbon to `+outside@gateway` is stored in the pair room as the
  owner's message, never delivered back: an `ownerEcho` item flag on `ingest#Event`, honoured only with
  `transportVerified` on a bridge with `ownerUserId` and mapped to that user. The `localIdentity` rule stays for every
  other key.
- **Catch-up across a restart.** The last archive id is kept on the bot room's `ChatRoomBridge.syncCursor`
  (`JmpServices.store#SyncCursor`); a session's first catch-up starts after it.
- **A refused send fails its delivery.** A `type='error'` message answering a sent id goes to `note#DeliveryReceipt`
  as failed with its condition, for both adapters (`receive#JmpStanza` takes it instead of `notTaken`).
- **Bot commands over the session.** The client sessions keep a map of pending iqs; `jmp_commands.rs` asks through
  the bridge's session for `sms-jmp-client`, through federation for `sms-jmp`.
- **Stanza capture.** At `trace` on `moqui_channels::jmp_client` each stanza in and out is logged, with passwords and
  SASL payloads left out. The capture stays in the local log.
- **Tests**: the delivery error, the owner's carbon and the cursor in `jmp_client_tests.rs`; the upload slot request and
  answer in moqui-xmpp; `connect#MyJmpElsewhere` and its refusals and `ownerEcho` without a bridge owner in SmsJmp.spec;
  the new form on BasicComms.spec's existing Settings › Chat render.

## 4. JC2: Jingle over the J6 session

- **A core hook** in `moqui_core::comms` for bridges whose stanzas ride a client session: a bridge's link
  (`install_bridge_link`, `bridge_link`, with its bound JID) and a Jingle sink the SIP engine installs. moqui-channels
  stays below the host.
- **`jmp_client.rs`** registers its session as the bridge's link while connected, and hands Jingle iqs and JMI messages
  (the test moved to moqui-xmpp `jingle.rs`) to the sink with the gateway's domain.
- **The SIP engine**: `JingleSignal` gets `via` (federation or a bridge); `send` goes through the federation link or
  the bridge's, `ours` is the bound full JID for a bridge; `place#PhoneCall` passes `chatBridgeId` so a dial goes by
  the bridge.
- **Behind NAT**: `JingleMedia` adds a server-reflexive candidate when `sip-server@stun-server` is set (empty by
  default), a STUN Binding from the leg's socket on `moqui-sip`'s STUN messages.
- **DTMF**: `telephone-event` negotiated in `JingleMedia`; digits sent for `LegCommand::Digits` and read into
  `LegNote::Digit`, rate-limited as RTP's, so IVR keys and voicemail PINs work on Jingle legs.
- **An outbound proposal's ring timeout**: a Jingle dial not answered in `RING_TIMEOUT` ends with a JMI retract.
- **Tests**: a digit each way in `jingle_media_tests.rs`; the via choice in the `sip` unit tests; a bridge-session
  variant in `tests/it/jingle.rs` (the fake gateway's stanzas through a recording bridge link: a call in, answer,
  audio and a digit), under 15 seconds.

## 5. JC3: the live run (J0 for J6)

Setup, all local:
1. `runtime/.env`: `moqui_conf__sip_server__enabled=true`, `moqui_conf__media_server__enabled=true` and
   `moqui_conf__sip_server__stun_server=` a public STUN server. Nothing secret. With the server up, Monitor › Settings: a
   log rule for the target `moqui_channels::jmp_client` at `trace` (for up to a day), whose lines go to `runtime/log`.
2. As admin, System › Voice › Numbers: the JMP number, routed to its person, Calls by "Its JMP bridge" (after step 3).
3. As that person, Settings › Chat › JMP › "My JID is on another server": the JID and password; wait for "Connected".

Checks, each recorded:
- Sign-in: the mechanism used, and whether an app password is needed.
- Texts: one in, in the number's pair room; a reply out, its receipt marking the delivery.
- MMS: in (fetched) and out (through the upload service).
- A group text: the form Cheogram uses.
- A text from the person's own phone appears as theirs.
- The bot: a message in the bot room; Account lists the commands, runs the balance, the forms captured. Not
  `reset sip account` unless a SIP account is wanted.
- Calls: one in rings, is answered and heard both ways; one out from the Dialer; DTMF to the IVR or a voicemail PIN;
  voicemail when not answered.
- Gaps: the server stopped mid-conversation, a text sent, the server started: the text arrives once.
- Refusals: a send to an invalid number gets its error on the delivery.

The trace's stanzas, scrubbed, replace the hand-written fixtures (moqui-xmpp `jingle_testdata/`, the `jmp_tests.rs`
and `jmp_client_tests.rs` stanzas, `commands_tests.rs`' forms). Results are recorded here and in Testing-Needed's row,
without identifiers.

## 6. JC4: what the live run settles

- Group texts: `groupMax` and XEP-0033 addresses in Cheogram's form; the group test from "pair room" to a group room,
  and SMS.md.
- Account commands: the real nodes and result fields replace the name matching in `jmp_commands::sip_account` where
  the capture shows exact vars.
- Usage and balance in Settings › Chat › JMP: the balance command run from `getMine`, cached for a minute.
- SIP.md and SMS.md: "not yet verified" becomes verified for J6, with what the run found (codecs, the ICE path).

## 7. JC5: later

- **Federation live run** (J3, J4, J5): needs a public Moqui server (`_xmpp-server._tcp`, port 5269, a certificate);
  JMP's `change jabber id` to the number's JID for the run, then back; JC3's checks. In
  [Testing-Needed](Testing-Needed.md#comms-with-live-providers).
- **Jingle through an edge node**, **an iq's answer through the edge queue**, **a pairing's own rooms domain**,
  **stream management resumption (XEP-0198)**: in [Future-Plans](Future-Plans.md#comms).
