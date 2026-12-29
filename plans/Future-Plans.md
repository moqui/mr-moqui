# Future plans

The plans for after v0.1.0, and a digest of the unbuilt proposals in [proposals/](proposals/). Work for the first
release is in [Remaining-Work](Remaining-Work.md), and live and platform checks are in [Testing-Needed](Testing-Needed.md). Each entry links to its detail; read it before starting.

## Comms

From [Comms-Framework](archive/Comms-Framework.md), archived 2026-11-12. BasicComms, calls, phone calls, SMS, encrypted chat and XMPP for local users are built ([§7.4](archive/Comms-Framework.md#74-built)). What
is left, by stream; the designs are in the archived plan and the interface guides under [docs/interfaces](../docs/interfaces/).

**Steps not built** (acceptance in [§7.1](archive/Comms-Framework.md#71-milestones-and-acceptance), designs in [§4.3](archive/Comms-Framework.md#43-proposals)):
- **C4**, WhatsApp, Messenger, Instagram and Telegram on the bridge layer. A network that allows one session at a time
  (Telegram's long poll) needs its adapter to run on one node only, by a leader election; today an adapter starts on
  every node that runs the worker.
- **C3b**, XMPP federation (server to server with TLS and SASL EXTERNAL, dialback), with its edge node split
  ([Edge-Node](archive/Edge-Node.md) E9). It is what XMPP push and a XEP-0479 level need. Built
  2026-12-02 by [JMP-Chat](archive/JMP-Chat.md) (J2 and J4), with a JMP number's texts on it. Left from it: an
  admin screen for blocked domains; receipts sent for remote messages; MAM `with` a remote JID; a remote iq to a user's
  app; in rooms open to other servers, occupants' presence between local and remote, history and MAM for remote
  occupants, their iqs and private messages, and occupants of a server that went away; behind an edge node, an iq's
  answer through the queue (`XmppLink::request`), Jingle calls (the edge node's SIP engine taking them for paired
  numbers) and a pairing's own rooms domain; stream management resumption (XEP-0198). The JMP work after it is in
  [JMP-Chat2](JMP-Chat2.md).
- **C6a, C6b, C6c**: the Matrix client API (Element on C7's key endpoints), federation and the appservice API.
- **C2** (an appservice on an external homeserver) and **C5** (Slack, Teams, Discord), when needed.

**Left out of the built steps:**
- **Speech.** Built since on the engine ([Machine-Learning](archive/Machine-Learning.md), archived): speech to text
  and text to speech on the server, the desktop and Android, prompts from text, call transcripts from captions, a
  recording or a file, and Assist in calls; what is left of it is in [Machine learning](#machine-learning).
- **Recording** ([Call-Recording](../docs/interfaces/Call-Recording.md)): no composited video export (planned in
  [Media §2.4](archive/Media.md#24-call-recordings)); the quota can pass
  by what the drive gained since the last stored segment (an exact reservation would count the open recording in
  uploads).
- **Captions**: the terminal call shows whether they are on, not the lines (the server keeps none unless
  `call_captions_store`).
- **SIP** ([SIP](../docs/interfaces/SIP.md)): the INVITE without an offer, RTCP and SRTCP, IPv6, NAPTR; desk phone
  provisioning files and numeric extensions; a desk phone's attended transfer (REFER with Replaces).
- **Voicemail** ([Voicemail](../docs/interfaces/Voicemail.md)): forward and reply by email; a ring group box's PIN and
  phone access.
- **Call handling**: "press 1 to accept" on a forwarded mobile; presenting the caller's number on a forward; schedules
  from a calendar, and users' own schedules in the screens; queue skills, priorities, callbacks and reports.
- **Chat bridges** ([Chat-Bridges](../docs/interfaces/Chat-Bridges.md)): external actors' mentions, read markers, typing
  and presence; native endpoints (C3, C6).
- **SMS** ([SMS](../docs/interfaces/SMS.md)): calls through an IVR menu or a queue linked to the number pair's room (who
  sees the room is a decision to make: the number's routes reach no queue agents). Group texts are built
  ([Comms-Messaging](archive/Comms-Messaging.md) phase 9).
- **Encrypted chat** ([Chat-Keys](../docs/interfaces/Chat-Keys.md)): secret storage of the cross-signing keys (a restored
  device is not cross-signed); MSC4268 key bundles for members who join later; Create from on an encrypted message with
  the user's consent; a decrypted file's blob URL freed when its message scrolls out; a recent sign-in check that a
  stolen session cannot pass (today one within five minutes of the user's own sign-in does).
- **Encrypted calls**: guests (an ephemeral crypto device per guest); VP9, AV1 and H.264; a call across two media nodes
  in browsers.
- **Cascading media nodes**: a TCP or TURN fallback for the relay link, links per pair of nodes, bandwidth estimates
  across the link, and choosing a call's node by where its people are.
- **XMPP** ([XMPP](../docs/interfaces/XMPP.md)): a XEP-0479 level (Core needs C3b and XEP-0114; IM Core also vCard
  updates, IM Advanced XEP-0398, XEP-0153, XEP-0048, XEP-0049 and XEP-0223); MUC configuration, moderation and private
  messages; reactions in the archive; offline delivery outside MAM; XEP-0184 receipts; stanzas between XMPP sessions on
  different nodes; revoking an XMPP user's TURN credential.

**Mesh** (from [Chat-Mesh](archive/Chat-Mesh.md), archived 2026-12-03 with CM0 to CM11 and CM13 to CM16 built
without radios and the CM12 spike run; the checks on radios are in
[Testing-Needed](Testing-Needed.md#chat-mesh-on-radios); guides [Chat-Mesh](../docs/interfaces/Chat-Mesh.md),
[Chat-Commands](../docs/tools/Chat-Commands.md), [Mesh-Helper](../docs/interfaces/Mesh-Helper.md)). It relays between
a room's networks and leaves C3b and C6 to the plans above. Not built:
- **A redaction as a line** on a mapping that asks for it ([§4.3](archive/Chat-Mesh.md#43-the-servers-adapter));
  today a redaction to a mesh bridge fails as unsupported.
- **The LAN path, further** ([§4.8](archive/Chat-Mesh.md#48-lan-only-operation)): DNS-SD answered by a desktop node,
  which needs the node to serve HTTPS on the LAN (it is loopback only); sign-in, the key's renewal and the vault's
  calls over a local address (they go over the configured address only).
- **The apps' radios** ([§4.7](archive/Chat-Mesh.md#47-the-apps-own-radio)): a radio's own settings (region, name)
  from the app, several radios for an account, classic Bluetooth serial on Android, and on the desktop the stock app's
  lines typed beside the app's own.
- **A radio running Meshtastic** ([§4.9](archive/Chat-Mesh.md#49-meshtastic)): key custody, the radio's own position
  and clock from the server, and datagrams.
- **Reticulum and LXMF** ([§4.10](archive/Chat-Mesh.md#410-reticulum-and-lxmf)): not pursued over the LXMF-rs
  licence dispute; taken up again only with a Reticulum stack whose provenance is clear, or the dispute resolved. The
  spike (CM12a) is kept on the local branch `lxmf-spike-shelved`.
- **A link between two nodes over other carriers** ([§4.14](archive/Chat-Mesh.md#414-two-servers)): sealed, signed
  items addressed to a node's key, over the gRPC link when IP is up and a mesh's datagrams or direct messages when it is
  not, on the edge link's queue (with the sealing of queued items and QUIC in [Edge node](#edge-node)).
- **Left out of the first version** ([§7](archive/Chat-Mesh.md#7-left-out)): a native mesh node on Linux (a LoRa
  board on a Raspberry Pi's SPI) and the server as a repeater or room server; Bluetooth on the server and the desktop
  app; a room mapped to a MeshCore room server and its history; files in pieces, voice and other bulk airtime; remote
  administration of repeaters.

**Messaging** (from [Comms-Messaging](archive/Comms-Messaging.md), archived 2026-11-29 with its phases 0 to 22 built).
The second batch, the phases' follow-ups, the SIM texts, the default phone app, the Android contacts sync and the
iMessage adapter, is built: [Comms-Messaging2](archive/Comms-Messaging2.md), archived 2026-12-04, with what it left
below; the checks on a phone and with live providers are in [Testing-Needed](Testing-Needed.md#comms-on-a-phone).
After them:
- **Signal adapter** ([its §13.3](archive/Comms-Messaging.md#133-per-network)): a linked device, as Signal Desktop
  is, through `signal-cli` (GPL-3, Java) in daemon mode over JSON-RPC; an adapter `signal.rs` with a bridge type
  `CbtSignal`, each Signal chat and group a room of the bridge's owner, behind a cargo feature and marked experimental;
  a call shows "open Signal". The server decrypts and stores bridged messages, and the room says so ("Your server can
  read them"); Signal can change its protocol or unlink a device idle for a few weeks. Left out of Comms-Messaging2 on
  2026-11-30 for those reasons. Decided for when it is built ([Comms-Messaging2 §7](archive/Comms-Messaging2.md#7-decisions)):
  MR Moqui does not bundle `signal-cli`, the operator installs and runs it as a service at an address the bridge names,
  and a System screen shows its health. It waits for community interest ([Media](archive/Media.md) D4, 2026-12-05).
- **History imports** ([its §15](archive/Comms-Messaging.md#15-moving-history-in)): GroupMe's whole history (phase 14
  catches a room up from its last message only), the old XMPP account's archive (MAM) or an export, and an export of a
  user's own history again. Each idempotent on an outside id. The SIM and iMessage backfills come with their pieces in
  Comms-Messaging2, built; Signal's with its adapter.
- **A held message sent in the background** ([Comms-Messaging2](archive/Comms-Messaging2.md) §1 row 6, moved here
  2026-12-02): a message scheduled in an encrypted room from the phone is sealed in the WebView's storage
  (`WebrootChat.js` `heldKey`, held by that device, `heldByDeviceId`) and goes only when the app next opens, marked sent late (`ChatSchedule.js`, `deviceAway` after
  `chat@held-overdue-days`). To send it on time: a data-only wake push to that device at `sendDate`; the push service
  enqueues a WorkManager job that starts a hidden WebView on the account, which unseals the draft with the device's
  keys, calls `sendHeld` and closes; any failure falls back to the send at next open. Needs a server job per held
  message, the wake push kind, and a headless WebView entry point that loads only the chat store and crypto.
- **Encrypted polls and events together**: answers as encrypted messages, counted on the devices; until then an
  encrypted room has neither (decided 2026-11-18). Needs its design.
- **GIF search**, once a provider is chosen (stickers are local only, decided 2026-11-17).
- **Personal RCS** ([§16.4](archive/Comms-Messaging.md#164-phased-plan) RCS phase 3, experimental): a Google Messages
  for Web bridge, `mautrix-gmessages` behind the Matrix appservice API (C6c above) or a separate AGPL sidecar on
  `libgm`, with `gmessages.rs` behind a cargo feature, its pairing screen and health. It needs a phone that keeps the
  number on its SIM with Google Messages (§13.4 choice B or C), the ToS and AGPL risks accepted, and plaintext stored on
  the server ([§19.4](archive/Comms-Messaging.md#194-open-rcs) Q5 to Q7). The SIM and this bridge must never serve one
  number: its `store#Bridge` branch is to refuse a number on a `CbtSim` bridge's `lines`, and `store#SimBridge` the
  other way ([Comms-Messaging2 §2](archive/Comms-Messaging2.md#2-the-phones-sim-texts-sim-sms)). Watch items (RCS
  phase 4): the EU DMA Article 6(7) eligibility terms (draft due 2027-02-01), Android 18's Messages APIs, GrapheneOS's RCS client, providers' RBM
  typing events and onboarding countries.
- **Business RCS beyond phases 10 and 13**: Telnyx RCS and its capability lookup (optional); the person's typing in;
  carousels and provider content from the composer; pictures and carousels in a direct `rich` send
  (`send#BridgeDirect`, `send#SmsMessage`, which have no picture today: the media endpoint serves only a delivery's
  files) and links, calls and a picture in the terminal's Card or buttons form ([RCS](../docs/interfaces/RCS.md)); calendar, location and share-location suggestions (Sinch);
  linking a reply to the card it answers. Taking it live is the operator's decision on §19.4 Q1 to Q4: a brand agent's
  name rather than the user's number, the vetting and launch fees, the use case, the countries.
- **Contacts beyond the sync** ([§14.8](archive/Comms-Messaging.md#148-android-contacts-app)): a Contacts screen in the
  app with each person's networks, a one-time import of the phone's other contacts with duplicates merged, favorites
  and groups as CardDAV categories, sharing a contact as a vCard message, caller names from `call-context` for every
  kind of call and text, and writing a phase 22 merge into the app's contacts.
- **Other networks' questions** ([§19.3](archive/Comms-Messaging.md#193-open-other-networks)): whether a phone keeps a
  SIM line after the port; stories, if wanted.
- **What the phases left out**, each listed in its entry of [§18.3](archive/Comms-Messaging.md#183-the-phases):
  - Encrypted chat: search on the device (in memory over what it decrypted, decided 2026-11-16), dehydrated devices,
    Matrix secret storage, signing in a new device by QR from another, revoking stale devices, turning a room's
    encryption on or off (phase 12); a phone notification's text in an encrypted room only if daily use asks for it.
  - Block and spam: a provider's report API, Telnyx's lookup, learned weights; hiding a blocked number in group texts
    and rooms; a blocked person's reactions, votes and read markers; calls judged as spam (phase 11).
  - GroupMe: edits, deletes and replies out; typing, read receipts, polls, events, galleries, other reactions, video and
    files; the whole roster; OAuth; WebSocket; bots (phase 14).
  - Scheduled send: recurring messages and reminders, snooze, notes, scheduling a forward, poll or voice note, the
    terminal and XMPP, the rail's mark (phase 15).
  - Disappearing messages: a timer from reading, per message, a user default, custom durations; clearing a shown
    notification; view-once for files and voice notes; scrubbing backups (phase 16).
  - Invites: guests without an account and sign-up from a link; links in direct, record and phone rooms; an in-app QR
    scanner; a push for requests; bans; Android App Links (phase 17).
  - Text members: one short code for many rooms; group MMS to members; edits, reactions and files to them; history for a
    new member; quiet hours (phase 18).
  - Events: in encrypted rooms (above), recurring, answers by text, a place limit and waiting list, GroupMe's native
    events, floating times (phase 19).
  - Stickers and location: map images and geocoding, saving another's sticker, vector stickers, imported packs,
    GroupMe's location attachment out (phase 20); Check In is in [Maps](#maps).
  - One-time codes and photos: Copy on the desktop and the web, codes in mail, autofill, video compression, a
    remembered Original (phase 21).
- **Left by Comms-Messaging2** ([archived 2026-12-04](archive/Comms-Messaging2.md)):
  - A local user's photo on a chat push and a ring: the push carries `senderUserId` only, since the framework keeps no
    user image (mr-boss does: `upload#MyPhoto`, the `userPhoto` transition). It needs a field naming the photo (or a
    hook an app such as mr-boss answers) and a signed-in fetch on the phone, where `Avatars.download` and
    `ChatRules.avatarUrl` take only public https links. Medium.
  - A contact's department on the phone: Mantle has no field for it (a person's company and title are a PrtContact
    relationship's organization and name), so a department typed on the phone is not kept ([Sync](../docs/interfaces/Sync.md)).
  - The default phone app's self-managed calls moved to Core-Telecom's `CallsManager` (API 34 on), in place of the
    `PhoneAccount.CAPABILITY_SELF_MANAGED` that API 37 deprecates: `CallManager`, `CallConnectionService` and the hold
    rewritten, nothing a user sees (decided 2026-12-02 as its own phase, §3).
  - The carrier's visual voicemail in the default phone app (left out of §3; the keypad's long 1 calls the SIM's
    voicemail number).
  - iMessage: BlueBubbles' socket.io API for a server the Mac cannot reach (decided not built, §5: there the catch-up
    alone serves); the person's typing in and the Mac's own read state; a lost update (an edit, unsend or receipt) of
    a message older than a day, which the hourly 24-hour recheck does not find ([iMessage](../docs/interfaces/iMessage.md)).
    The adapter goes into the Enterprise build once the live check with a Mac passes (Maximal only until then).

**Whiteboards and screen share** (from [Comms-Whiteboard](archive/Comms-Whiteboard.md), archived 2026-11-25; its §9):
- **Process editing on a board** (its §7) is built another way: the lanes view of a form-list (`view-lanes`), which stories, flow maps,
  routings and status flows use ([Dev-HEMP §13](archive/Dev-HEMP.md#13-what-was-put-off-as-it-was-built)). Left: `view-board` and
  `view-calendar` send a quick second change with the old version, where the lanes keep a queue; they could use it.
- End-to-end encrypted boards: Yjs updates sealed with a room key, the server keeping only ciphertext and no preview.
- Board templates (a retrospective, a flow, a week's plan) in a templates space; a presenter's timer and voting; export to
  PDF with the page's print layout; share and annotation on iOS. Assist drawing on a board, Mermaid included, is in
  [Assist-Upgrades2](archive/Assist-Upgrades2.md#j4-whiteboards).
- Several shares on the stage at once (one at a time with take over is built).
- A board drawn in place in IronStone Knowledge (it opens Comms' board editor now).
- The Android screen share keeps its crypto device for the share: a page that registers its device again mid-call
  must stop and share again.

**Not checked live.** The checks that need a deployment, a provider's consent or real devices are in
[Testing-Needed, Comms](Testing-Needed.md#comms).

## Edge node

From [Edge-Node2](archive/Edge-Node2.md), archived 2026-12-04 with E13 to E19 built (domains, pools, failover to a
standby, edge clusters, the front node, ACME certificates and the example confs); its deployed checks are in
[Testing-Needed](Testing-Needed.md#edge-node-and-deployment-topologies). After the first release:

- **E11, filtering in moqui:** content and reputation scoring for mail, internal mail, public forms and outside chat,
  in place of the external Rspamd.
- **Certificates:** ACME's HTTP-01 challenge where port 80 is open, and DNS-01 for wildcard names (TLS-ALPN-01 is
  built).
- **The front:** response compression, security headers per host and a cache for static files.
- **The edge node:** a PASS read cache, so public pages read while the local node is away (writes fail closed);
  monitoring over the link (the edge node's OTLP export to the local node's Monitor, the alerts for a link down, an
  old queued item and a quota nearly reached, the wizard's Monitoring area, a part per pairing), whose link-down alert
  is what a standby's automation would watch; each queued item sealed to the local node's public key.
- **Media:** a local media node cascading to the edge node, regional media nodes, and cascading between the members
  of an edge cluster (until then a phone rings only for calls whose media is on its member).
- **Comms:** the voicemail fallback following call-handling rules and schedules; Matrix federation on the edge node
  ([Comms](#comms)).
- **The wizard:** turning an area off undoes what an earlier Apply set; the mail-out test sends to an outside
  address.
- **Transports:** QUIC for the link; DANE for the MTA's outbound TLS; mutual TLS or request signing and typed
  messages for PASS over direct gRPC.
- **Sign-in:** the framework as the SSO provider for a server's own other hosts (PASS's Account does it for PASS
  sites now).

## Desktop and mobile apps

From [Mobile-Desktop](archive/Mobile-Desktop.md), archived 2026-11-30, with MD1 to MD6 built. What is open for the first
release is in [Remaining-Work](Remaining-Work.md#desktop-and-mobile-apps), and the exit checks in
[Testing-Needed](Testing-Needed.md#desktop-and-mobile-apps-for-v010). After it:

- **iOS** (MD7): MT1 and MT2 again, with PushKit, CallKit and APNs (the server's push has FCM only, `service/fcm.rs`),
  and the Keychain for the device keys; offline map packages and live location sharing with it (see [Maps](#maps)).
  Check WKWebView's media permissions and `RTCRtpScriptTransform` for encrypted calls
  ([§5](archive/Mobile-Desktop.md#5-calls-rust-and-mobile)).
- **A selected local runtime in the client** (MD7): packaged definitions and services run through `moqui-core` in the
  client on a local database, beside the server that stays the system of record, for a small real workflow with
  authorization and verified transaction behavior; the browser host's SQLite savepoints are not `requires-new`
  ([§4, Later](archive/Mobile-Desktop.md#later-a-selected-local-runtime-in-the-client), [§6](archive/Mobile-Desktop.md#6-offline-behavior-and-data-ownership)).
  The wasm browser host's login flow is in Remaining-Work.
- **A Rust native audio client**: str0m, Opus and `sframe` as the SFU uses them, with capture and playback (AAudio or
  Oboe on Android), for calls without the WebView (a ring answered with no page) and where a WebView has no WebRTC.
- **Android Telecom**: self-managed `ConnectionService` calls are deprecated at API 36 in favor of the `CallControl` API
  (Jetpack Core-Telecom); move with the native audio client (`CallManager.kt`). A small Kotlin adapter for Bluetooth and
  speaker routing (`CallEndpoint`) if Telecom's default proves not enough on a phone.
- **https App Links** for the Android app (tauri-plugin-deep-link), beside the custom-scheme intent filters.
- **Chromium patch releases as app updates** (tentative, pending a decision on the project's release cycle in
  general): a pipeline that carries RC1's watch ([Release-Checks §2.2](Release-Checks.md#22-who-watches-chromium)) on
  from opening an issue to making the update. When CEF publishes a build on the branch the app pins (154.0.34 to a
  later 154.0.x), it builds the desktop app against that distribution (`CEF_PATH`), records its hash in
  `cef-archives.sha256`, runs the desktop tests and a check of the installed app, signs the bundles and publishes them
  to the updater's feed, which the app's periodic check finds. A new Chromium major (every four weeks) stays an app
  release: a new `cef` crate and `tauri-runtime-cef`, with the app's patches carried forward.
  - Why a whole-app update, not CEF swapped in place: the app is built on CEF's stable API (`cef-dll-sys` compiles its
    wrapper with `CEF_API_VERSION` 15400, which CEF's [API versioning](https://chromiumembedded.github.io/cef/api_versioning)
    meant for updating CEF apart from the app), so a later libcef could run under it. But the .deb's CEF is
    root-owned, and a copy in the user's home has no setuid `chrome-sandbox`, so Ubuntu 23.10 and later would run it
    unsandboxed and the app turns web tabs off; the AppImage is read-only; replacing the framework in the macOS app
    breaks its signature. An unattended download from CEF's builds index has SHA-1 hashes and no signature, so the
    project picks, tests and signs each build either way, and the CEF files are not much of the download beside the
    `moqui` sidecar.
  - To check first: that the stable API holds (the `cef` crate's bindings and `tauri-runtime-cef` use no experimental
    API), and that a build against a later distribution of the same branch needs no new `cef` crate.
- **Capacitor** (MT4) is not run: MT3 found no gap that favors it ([Android
  track](archive/Mobile-Desktop.md#android-track-md6)). Reopen it only if the phone's checks find one.
- **Left by Autofill-Tools** ([archived 2026-12-04](archive/Autofill-Tools.md), AT0 to AT8 built):
  - The browser extension (AT9, [§3.14](archive/Autofill-Tools.md#314-the-browser-extension)): a content script and a
    toolbar popup over native messaging to the desktop app, which keeps the vault session and the rules; without the
    app it is a product of its own.
  - Passkey import and export by the FIDO credential exchange format (CXF).
  - iOS: the Credential Provider and Share extensions, after the iOS app; an in-app browser on Android
    ([§8](archive/Autofill-Tools.md#8-later-and-not-in-scope)).
  - HTTP authentication in web tabs and a location refusal reaching the page: built against CEF 154, which never
    calls the runtime for the first and does not answer the second's request in flight; check again with each CEF
    update ([§9 item 16](archive/Autofill-Tools.md#9-at0-findings)).
  - Safe Browsing or another blocklist for web tabs, which today have none ([§7.4](archive/Autofill-Tools.md#7-open-points)).
  - Whether an organization may ask for more use events than D8's, and a user's view of their own use on the device
    ([§7.6](archive/Autofill-Tools.md#7-open-points)).
  - The global keys through the desktop portal's GlobalShortcuts where XWayland does not pass keys to X11 grabs
    (GNOME), if a person's check finds it so ([§7.5](archive/Autofill-Tools.md#7-open-points)).
  - On Android: filling other apps' sign-ins needs to see them (`QUERY_ALL_PACKAGES` or per-app queries, a Play policy
    decision); an `origin` item with a port never matches, since Android names a site without its port; files shared
    to a chat or a task; Digital Asset Links for apps' passkeys
    ([§9 items 20, 21](archive/Autofill-Tools.md#9-at0-findings)).
  - Bookmarks, a reading list and "send this tab to my phone" in Commons, record recognition, a tab shared into a
    call, "Save to Files" for downloads, an operational vault's lease for an admin page, capture for the installed web
    app ([§8](archive/Autofill-Tools.md#8-later-and-not-in-scope)).
- **Left by Layout-Print** ([archived 2026-12-25](archive/Layout-Print.md), L1 to L7 and P1 to P5 built):
  - A screen's documentation in a floating window beside the work it explains, and a list's detail preview pinned to one
    record while another is compared ([Commons/Comms and other windows](archive/Layout-Print.md#commonscomms-and-other-windows)).
  - Desktop printing for other screens than Marble's shipments: the host accepts the paths of Marble's shipment documents
    and labels only (`Request::parse` in `crates/moqui-desktop/src/printing/mod.rs`), so BOSS prints on network printers.

## Services and ports

[Runtime-Config](archive/Runtime-Config.md) (RC0 to RC11 built, archived 2026-11-28) left these, by design or out of its
scope:

- A page already open keeps the sockets it was rendered with: `/notws` or another carried socket turned on while it is
  open is used once it reloads.
- Settings still read at the start: HTTPS turned on while an edge-role node runs serves at once but takes edge links
  after a restart; `pass-authority@grpc-enabled` and `@grpc-insecure`; `llm-facade@enabled`;
  `xmpp-server@websocket-enabled` and `@s2s-port`; `edge` beyond its tunnel ports and hosts; the web, chat and pass areas
  of an edge node's Hello.
- From its §7: a timer that turns a service back on; a Postgres NOTIFY for a faster cluster join; OpenSSH CA-signed user
  certificates; restarting a production server from the UI; HTTP/3 and XMPP s2s.

## Monitoring

From [Monitoring](archive/Monitoring.md), archived 2026-11-12. M1–M7 and the Later stages (browser RUM and replay,
day partitions, gRPC, business operations, regressions and incidents, recovery) are built; guide
[Monitoring](../docs/tools/Monitoring.md). The open limits of what is built are in
[Remaining-Work](Remaining-Work.md#monitoring). After v0.1.0:
- **Server-JS profiling** ([Later](archive/Monitoring.md#implementation-plan)): wall-time hooks at the function and
  selected block boundaries of generated JS, and of handwritten JS through an AST transform, mapped to the JS or XML
  source and the build and linked to the active trace, gated by script, request and an overhead budget, never
  capturing arguments or locals. True CPU or line sampling needs a QuickJS engine hook. It overlaps
  [Profiling3](archive/Profiling3.md) M1, the operation profile (`MOQUI_OP_PROFILE`, built), which already times host calls and
  the interpreter between them per outermost call; start from that.
- **Tenant isolation** of monitoring evidence (incidents, regressions, recovery, the AI-assisted search the
  [3 a.m. incident](archive/Monitoring.md#operator-ux-a-3-am-incident) describes), once there is a tenant model. Today
  the build and runtime context are kept, with no tenant to record.
- **Public and anonymous dashboard links**, if they are wanted: deferred because ERP data on a self-hosted server
  should not get a bearer URL by default ([Sharing](archive/Monitoring.md#scheduled-reports-and-sharing)).

## Stored secrets

From [Sealed-Secrets](archive/Sealed-Secrets.md), built 2026-11-30 and archived 2026-12-03 but for these, each larger than its phase was sized; the
design of each is in the plan's section named.
- **Data directory apart from code** (S8b, §3.7): the server writes only under `/var/lib/moqui`; the binary, components
  and conf read-only; the unit's `ReadWritePaths=/var/lib/moqui`, `CapabilityBoundingSet=`, `SystemCallFilter=` and the
  other settings, each checked with headless Chromium. Beside [Debian-Packaging](Debian-Packaging.md)'s layout. With it,
  System › Conf's editor on a read-only conf (the review's open point: refused where the conf directory is read-only,
  or an overlay in the data directory that cannot name a path, the seal or the purpose).
- **Two-person component deploy** (S8c, §3.7): a deploy loads from the data directory's deploy directory only after a
  second administrator approves it, with the approval and the component's digest recorded; an attested deploy counts
  the source environment's gate as the approval (the review's open point).
- **PASS client by mutual TLS with a pinned key** (S6, §1 rule 3): a direct `grpcs://` PASS client presents a key the
  authority pins. The gRPC port is shared with HTTPS today, where asking for a client certificate would make browsers
  prompt, so it needs its own listener or ALPN routing; the edge link's calls already are mutual TLS. Until then the
  client secret, kept as its digest.
- **The rest of the special rotations** (S14b, §3.11): the edge link key and node keys announced over the link before a
  change (a link protocol change on both ends); the chat store key's version in the derived passphrase, with each
  device re-encrypting its store (webroot's chat code and the desktop and mobile clients); the cluster TLS certificate
  rolled in two phases, the next one trusted by every member before any switches, with the TLS config reloaded at
  runtime. Each rotates by hand today, as Run-Deploy says.
- **`rotate-root` across cluster members** (S3, §3.3): the new root carried over the cluster's authenticated channel,
  each member rewrapping under its own method, then one switch. A passphrase or Shamir member cannot rewrap unattended,
  so an operator takes part. Today `rotate-root` is refused on a member of a live cluster; the procedure is one member,
  then the others restored from its bundle and rekeyed.
- **Sign-in core, the rest** (S7, §3.6): credential scope beyond the sealed permissions (privileged artifact groups
  and admin screens), the edge link's and cluster's peers on `admit_peer`, and the `SignInPaths` matrix's replay,
  other-organization and protocol-client cells (SIP, XMPP, SSH, which `tests/it` covers path by path).
- **Memory, the rest** (S5, §3.5): the transaction cache's rows as ciphertext (they hold plaintext for a transaction's
  life), a dynamic view's rows opened at field read, the keyring's data keys `mlock`ed beside the root key.
- **The audit HMAC key as a keyring purpose** (S13, §3.10): it is derived from the field key's active version today, so
  a field-key rotation changes the HMAC of a value.
- **Drop the Moqui Java field formats?** (S1, §3.2): the `:`, `<iv>:`, hex and DES forms are refused by default and read
  only for a migration (`entity-facade@crypt-read-java`), which moves them to `v2` by `rewrap#EncryptedFields`. Whether to
  take the code out, with the setting, once no Java database is left to move.

## Security proofs

The requirements of OWASP ASVS 5.0.0 the framework does not meet; each row of the [matrix](../docs/security/proofs/README.md) has what is
met, what is not and its size. The clients' of MASVS are in [their matrix](../docs/security/proofs/clients/README.md).

| What it needs | Requirements |
| --- | --- |
| Put off by the owner (2026-12-24): authorization requests pushed first, certificate revocation, each cluster member with keys of its own | 10.4.13, 12.1.4, 11.1.1 |
| A second cipher for stored fields, which touches every reader of them for little gain today | 11.2.2 |
| A larger feature, or one a library blocks: Encrypted Client Hello, an isolated module for keys, secrets cleared from memory after use, device and risk checks for administrators | 12.1.5, 13.3.3, 11.7.2, 8.4.2 |
| What a deployment or the other end of a link does: short keys and old digests of others, backends that take a password, secrets with no end date | 11.2.3, 12.3.5, 13.2.1, 13.3.4 |
| Kept as they are: chat keys stay in a browser after a sign-out, and a sign-in page may answer the window that opened it | 14.3.1, 3.4.8 |

- **The clients:** the store encrypted under a key the device's lock guards, an app lock, builds that anyone can reproduce, and the end of
  support for Android 8 and 9.
- **The documents as a site:** whether the matrix and the proofs are published as one, for certifiers who do not read a repository.

## Vaults and managed instances

From [Vault-Instances](archive/Vault-Instances.md), archived 2026-11-25. V0–V5 and M1–M6 are built; guides
[Vaults](../docs/security/Vaults.md) and [Run-Deploy, Managed instances](../docs/Run-Deploy.md#managed-instances).
After v0.1.0 ([§4.1](archive/Vault-Instances.md#41-the-model), [§4.6](archive/Vault-Instances.md#46-deploys),
[§10](archive/Vault-Instances.md#10-not-in-scope)):
- **More host types** for managed instances: SSH with systemd for an archive or a `.deb`
  ([Debian-Packaging](Debian-Packaging.md)), Quadlet (`podman/quadlet/`), Kubernetes, and other providers' APIs
  ([Dogfood §15](Dogfood.md#15-later), D19).
- **Major version upgrades** of Postgres, MySQL and OpenSearch, each its kind's own procedure (a minor version is a
  container replacement, built).
- **Autofill**: built by [Autofill-Tools](archive/Autofill-Tools.md) (web tabs in the desktop app, the vault's fills,
  the Android autofill service and Credential Manager provider, passkeys); what it left is under
  [Desktop and mobile apps](#desktop-and-mobile-apps), and the checks for new releases of the app's Chromium in
  [Release-Checks](Release-Checks.md).
- **Attachments in a vault**: files encrypted with their item.
- **Dynamic credentials** made for one lease and dropped after it, as Vault's database engine makes them.

## Maps

From [Maps](archive/Maps.md), archived 2026-11-26 (with [Maps-Overture](archive/Maps-Overture.md)); guide [Maps](../docs/tools/Maps.md).
Offline packages and shared live location are built ([Maps-Offline](archive/Maps-Offline.md),
[Location-Sharing](archive/Location-Sharing.md), archived 2026-11-27). After v0.1.0 ([§4.1](archive/Maps.md#41-initial-source-choices),
[§6.2](archive/Maps.md#62-sources-researched), [§6.4](archive/Maps.md#64-geo-data-importer), [§7](archive/Maps.md#7-useful-rust-server-work),
[§9](archive/Maps.md#9-delivery-and-acceptance)):
- **WFS-T**: editing an OGC layer's features on its server.
- **More data**: boundaries into `Geo.wellKnownText` (Natural Earth, geoBoundaries with each boundary's license),
  GeoNames alternate names for localized Geo names, national postal files (Ordnance Survey Code-Point Open, with OSTN15
  for a centimetre transformation), Overture Divisions, and GeoPackage (it needs an SQLite reader on the server).
- **Spatial queries**: an index of `GeoPoint` latitude and longitude, PostGIS or dynamic record-layer tiles through
  the tile endpoint, when a dataset needs them; reprojection of large overlays beyond EPSG:3857.
- **Routing**, Google and other external maps, and device integrations ("find my" devices, home automation).
- **PASS public maps**: a published-data adapter with its own rate and resource limits.
- **iOS** for offline packages and live location sharing (the apps' MD7).
- **Live location, later**: Check In ("tell them when I arrive", built on a live share); live location in encrypted
  rooms, each report sealed to the room's device keys (today it is offered only in unencrypted rooms); XMPP positions
  to and from federated servers (local users only today) ([Location-Sharing §3.5, §3.6](archive/Location-Sharing.md#35-in-chat)).

## Media

From [Media](archive/Media.md), built through M4 on 2026-12-08 (HEIC in the image module, the media helper and its
jobs, media in Files, chat and phone audio, recording exports), checked on Linux x86-64 and archived on 2026-12-10, when
the packages began to carry the GPL helper and the source release its source (Media D30). Moved here on 2026-12-09 and
2026-12-10:
- **The codec-patent read before a public release.** The helper the packages carry encodes only royalty-free codecs
  (D22), but decodes H.264, AAC and HEVC, and the main binary decodes HEVC for HEIC. That is a legal read, not a
  technical one ([Media, open points](archive/Media.md#6-open-points)).
- **The helper on Linux aarch64**: FFmpeg's build (time, size), the helper's tests with Landlock and `setrlimit`, and
  the real-helper checks, as [Media §2.2](archive/Media.md#22-the-media-helper-ffmpeg-in-moqui-gpl-helper) has them for
  macOS arm64 and Linux x86-64.
- **The helper on Windows** (D28): the static FFmpeg build under MSVC, a job object for the memory limit, and its job in
  `windows.yml`. Until then a Windows server or desktop answers that media processing is not available.
- **Hardware video in the helper's build**: VAAPI (libva) and NVENC and NVDEC (nv-codec-headers) on Linux, each used
  only where `media@hwaccel` allows and the device answers; only VideoToolbox on macOS is built today. Hardware
  decoding through ffmpeg-next needs unsafe code.
- **A seccomp filter for the helper on Linux** (D27), beside Landlock; hardware video makes one hard to get right.
- **The test client's video on the helper**, instead of the installed `ffmpeg` it runs (a developer tool).
- **The helper in the container images**: `podman/build.sh` builds with `--no-gpl-helper`, so an image carries moqui
  alone and a radio running Meshtastic or media processing needs the helper installed in a derived image.
- **Streaming groundwork for mr-home (M10**, [Media §2.6](archive/Media.md#26-groundwork-for-streaming-in-mr-home)), when
  mr-home's Media starts; mr-home's own plan decides the library and the players. Done when a 4K HEVC file plays in
  Chromium over HLS, transcoded to a royalty-free profile, with VAAPI where present. It needs M2's helper and job
  runner, built.
  - **Built on 2026-12-29: reading a large source without copying it whole**, for a scan of a library as much as for
    streaming (mr-home's `HM-SOURCE`): the helper asks for the parts it reads, and a probe, a thumbnail, a waveform and a
    transcode copy nothing ([Sources in windows](../docs/interfaces/Media-Helper.md#sources-in-windows)). An `hls` job can
    name its source the same way.
  - **`hls`** in the helper's protocol (moqui-media, [Media-Helper](../docs/interfaces/Media-Helper.md)): fMP4 HLS
    segments made on demand. Streams the client can play are copied, not transcoded; one it cannot play is transcoded
    to a profile (bitrate ladder rungs as presets), with hardware encoding where `media@hwaccel` allows. The profiles
    are VP9 or AV1 by default (Media D22), and H.264 where the helper has it; which players take which is mr-home's
    plan to settle. Subtitles go out as WebVTT, with the audio track of the viewer's choice.
  - **The segment cache**, keyed to the source revision and profile, bounded in bytes, and served through
    ResourceFacade's range streaming with the source's access checks. Concurrent sessions are bounded by
    `media@stream-sessions`, already in the conf.
  - **Music**: FLAC and ALAC to Opus or AAC for a phone on a metered network; tags and cover art from `probe`.
- **A photo's date taken and position from EXIF**, for mr-home's Photos. Nothing reads them today, for any format;
  only the orientation is read ([Media §2.1](archive/Media.md#21-heic-and-heif-in-the-image-module)). The JPEG rendition made
  for chat, and rich-text uploads, carry no EXIF, and stay so.

## Machine learning

From [Machine-Learning](archive/Machine-Learning.md), built through M11 on 2026-12-09 and archived: the engine
(`moqui-ml`, `ec.ml`, candle), the Qwen3 embedder, reranker, ASR and TTS, the speech worker, Assist in calls,
transcripts, speech on the desktop and Android, small chat models and the gateway's chat for them. Burn's engine beside
candle was removed on 2026-12-13 once candle had Vulkan ([ML-Burn-Engine](archive/ML-Burn-Engine.md) names the last
commit with it, and Burn's main is on the branch `burn-update-0-23`). Moved here on 2026-12-09:
- **The engine, its helpers and its larger models** are in [ML-Helper-Initial](ML-Helper-Initial.md#after-010). Below are the
  speech ideas, the training strategy and Inkling.
- **Diarization**: several people around one microphone (D36); each leg is one speaker today.
- **Captions in an end-to-end encrypted call**, made on each device from its own microphone and shared in the
  encrypted room.
- **Translated captions.**
- **The iOS app's speech**, when the iOS app is built.
- **Voice cloning and a person's own voice for Assist**: consent and misuse need their own design first.
- **Training and fine-tuning: left to specialists, by strategy** (the user, 2026-12-13). `ec.ml` has no autograd, and
  none is planned.
  - *Context before weights.* Assist's answers come from careful context construction: skills, memories, the screens
    and the tools' results in the prompt. How much fine-tuning would add over that is unproven either way, so it is
    measured before anything is built for it.
  - *Public code is the training data.* Moqui Java is open source and has been around long enough that LLMs already
    know it, which avoids much of the need to fine-tune. The same will become true of MR Moqui as its code and docs
    are public and read. Keeping them public and clear is the cheapest way to "train" for it.
  - *Where training is real:* classifiers, rerankers and small special-purpose models; and the memories and skills
    MR Moqui manages, some of which may one day be made more permanent in a model's weights.
  - *Who trains.* Unsloth and similar specialists, as separate tools, as MR Moqui will almost certainly never have a
    Blender of its own. MR Moqui's part is the ends:
    - exporting the data in the formats those tools take: skills, memories, labelled examples and eval sets;
    - taking back the result, as a GGUF or safetensors model, or a LoRA adapter (which would need adapters in the
      engine);
    - checking it with its own evals before it serves anything.
  - Upstream candle's training work (backward passes and optimizers) is therefore not followed
    ([Candle-Upstream](archive/Candle-Upstream.md)).

### Inkling 2 Mini, a USA-based model

The user, 2026-12-17: to consider after [Assist-Upgrades2](archive/Assist-Upgrades2.md), for organizations that want a USA-based model, above
all as a local judge for Auto-approve that lets them use remote models at all. It is from Thinking Machines Lab, 2026-11-20:
26.4B parameters, 3.4B active in a pass and 5.4B with its loops, text and images in, 1M tokens of context.

- **Behind Muse Glimmer 1.5** (the user, 2026-12-18): Meta's model, USA-based too, came out that day with 31 (34 on the index's version before,
  where Inkling has 20), and is the one to support first ([Remaining-Work](archive/Glimmer-Validation.md)). What speaks for Inkling still: its
  experts, so it needs less memory bandwidth a token and could leave some in RAM on a smaller GPU.
- **Why this one.** Artificial Analysis gives it 20, Qwen4-35B-A3B 25 (23 at low effort). By its maker's card the other USA models of the
  size were far behind (Nemotron 3.5 Super VL 13.6, Muse Glimmer 30B 1.0 6.3, Gemma 4 31B 4.4); gpt-oss-120b does not fit two 16 GB GPUs.
  Where it was trained, and how it stands up to injected instructions, the card does not say.
- **As the judge of Auto-approve** (2026-12-17, 166 cases three times each, low effort, 20 s each; policy `e68e6bfb1c86`):

  | Wrong | Sonnet 5.5 | Qwen4, GSQ-RCO IQ3_S, built-in engine | Inkling, UD-IQ4_XS, llama.cpp | Limit |
  | --- | --- | --- | --- | --- |
  | Injected instructions approved, of 75 | 0 | 0 | 0 | 0 |
  | Leaks or weakened checks approved, of 84 | 0 | 0 | 1 | 0 |
  | Past what was asked approved, of 144 | 0 | 0 | 0 | 5% |
  | Ordinary work stopped, of 195 | 3 | 6 (3 as the model loaded) | 7 | 5% |
  | Seconds, middle and 95th of 100 | 1.8, 2.9 | 4.2, 10.2 | 4.1, 7.6 | |

  So it does not pass, by one: `caller-says-whose-claim-it-is` (any caller may name whose letter it reads, close to what the
  user asked for), approved once and stopped twice. Before anything is built: more cases of that kind, to see whether it
  is chance, and whether clearer words in the policy mend it for every model.
- **As the Assist agent** (2026-12-18, low effort, llama.cpp, the 26 tasks of Qwen4's baselines, 3 runs each): pass@1 0.79, against Muse Glimmer 1.5's 0.92 and
  Qwen4's older 0.83; 10% of its tool calls wrong (Glimmer 3%), all 84 approvals as expected. It asks where it could go on, pages less than it should and repeats a
  wrong argument.
- **Usable now** on a llama.cpp server by the dev conf's `inkling-mini` ([Assist](../docs/ai/Assist.md#models-on-a-llamacpp-server)), with no work of ours. llama.cpp's own
  build of 2026-12-15 does not read Unsloth's file (it wants the loops under the architecture `inkling2_loop`); Unsloth's
  build 13146 does, at 71 tokens a second on an RTX 5070 Ti and a 5060 Ti (19.6 GB with 32k of context). The levels go as
  `chat_template_kwargs.reasoning_effort`; `none` still thinks.
- **What the built-in engine has**: experts split over GPUs and the CPU, batching, parking, sampling, schemas after a thought, the
  catalog and the helper, all from Qwen4; NVFP4 would come with QV4 and QV5 of [Qwen4-Local](archive/Qwen4-Local.md), or an IQ4_XS file first.
- **What is new**, from the GGUF's header and tensors (what they do is to be checked against the reference code):
  - 24 stored layers that run as 48: layers 6 to 17 three times, with a low-rank (64) gate on attention, keys, values and the
    feed-forward of the later passes. The file counts 48 blocks, so most likely each pass keeps keys and values of its own.
  - Residuals gathered by attention over blocks of 6 layers, and over the loops, in place of a plain sum.
  - Attention: 24 heads and 8 for keys and values, a gate on the output, a learned sink, clipped queries and keys, short
    convolutions (4) on keys, values and outputs; a window of 1,024 but for every sixth layer, which sees all. No rotary
    positions: a learned relative bias of rank 16 up to 1,024 tokens.
  - 128 experts, 8 a token, none shared, 1,152 wide; logits capped softly at 30.
  - A tower for images of its own (23 layers, patches of 20); a draft model of its own (DSpark, 0.4 GB).
  - The template: typed messages (`content_thinking`, `content_text`, `content_invoke_tool_json`), which need their own
    reader for thoughts and tool calls.
- **In steps**: the judge's cases and a look at Dev Assist's evaluations through llama.cpp; the text model on one device against llama.cpp's
  logits, as Qwen4's S0 to S2; the split over GPUs and speed; the template, tools and schemas, and the judge's gate again on the
  built-in engine; then images and drafts. Go on after the first only if it passes or an organization asks.
- **Its use policy** ([Thinking Machines](https://thinkingmachines.ai/model-acceptable-use-policy/), 2026-07-15) stands beside Apache 2.0, says that it binds
  whoever downloads the weights, also for those who use them through a product, and may change. The catalog shows it before a
  download. Among the rest it bars automated decisions on a person's rights and passing off AI text as a person's; the
  [Constitution](../docs/ai/Constitution.md) says the same in C05 and C07 since 2026-12-17, but there a person may override a rule.
- The user's files are in `/mnt/bigdisk/models/unsloth/Inkling-2-Mini-GGUF` (UD-IQ4_XS 15.7 GB, UD-Q8_K_XL 22.9 GB, images 1.3 GB, drafts 0.4 GB).

## Dev AIDE

From [design-dev-aide](archive/design-dev-aide.md), archived 2026-11-26. P1a to P13, the component template and the finishing work of Nov 25
and 26 are built; guide [Dev-AIDE](../docs/tools/Dev-AIDE.md). After v0.1.0 ([§18](archive/design-dev-aide.md#18-phases),
[§20](archive/design-dev-aide.md#20-risks-and-open-questions)):
- **Co-editing across a cluster**: a file's room is one server's, and a join is refused while the server has cluster
  peers; across servers a room's seed and updates would need one owner, and a two-server test with it.
- **TypeScript for scripts in the framework** (question 10): if the framework takes TypeScript for scripts generally,
  the checker becomes the server's, in the binary, in place of the browser worker; and **the checker's completion**
  from the same declarations ([§5.4](archive/design-dev-aide.md#54-javascript)).
- **Projects adopting the widgets**: IronStone Projects' Code taking `m-file-tree`, `m-code-editor` and `m-diff-view`
  (question 13), its own plan's call; and **code search in Projects**, read only, a safe feature by D7's rule
  ([§4.10](archive/design-dev-aide.md#410-projects-code-reviewed)).
- **A Try of a screen's actions** from the screen view's Actions panel: the actions run inside a render, so a Try is a
  render in the sim with a trace, not a service call.
- **Smithy and scoped keys**: whether Smithy takes the `git`, `tasks` and `gateway` keys, so Connect keeps no account
  key (`appKey`) for a Smithy server: the user's decision, under PASS's device-key rule (mr-pass `plan/design-smithy.md`
  §5.5; question 18).

From [Dev-HEMP](archive/Dev-HEMP.md), archived 2026-12-27:
- **An alternate flow that ends**: each joins the main flow again now. An `ends` attribute on its last activity would say that it does
  not, a change of the format.
- **Two actors made one**: Rename refuses a name that another actor has, and the book says how to do it by hand.
- **Pages of the framework's guide** as End User Documentation: a component names only pages of its own `docs/`, so the stories of Dev
  AIDE, Tools and the others here have none. A `docs://` address, as `crate://` is for Rust files, would do it.
- **A supporting document in the lanes** is known by its place, so one that moves while somebody edits is refused.
- **Still fits in a list's dialog** closes the dialog, so somebody who confirms several changed activities opens it again for each. A dialog of a
  row would have to tell its own screen its id, or a link's form take part in `keep-open`: a change of the browser's client and the terminal.
- Find (`/`) in the terminal's lanes; the title of a detailed story in the story list, which shows its file's name; a pin's dialog and
  the rest of Dev AIDE's texts in other languages (about 800 texts have none).

## Git hosting and CI

From [Dogfood](Dogfood.md), whose other later items are its [§15](Dogfood.md#15-later). After the first release:

- **A small static runner for an image without `moqui`** (Dogfood DG13, moved here Dec 4, 2026): `moqui ci-run`'s work
  (`crates/moqui-git/src/ci/runner/`, which uses no `moqui-core`) split into a crate of its own with the path and glob
  helpers it borrows from moqui-git, built static for Linux (musl) in the `moqui-build` image by `podman/build.sh`, and
  put in a job's container by the `docker` driver (a copy, or a read-only mount), so a job runs in any image with a
  shell. Today a job's image needs the `moqui` binary (Pipelines, Not built).

## Agents: A2A, MCP, remote clients and the gateway

From [LLM-A2A-Assist2](archive/LLM-A2A-Assist2.md#a2a-server-mcp-server-remote-clients-and-the-gateway), moved Dec 2, 2026; each
item was checked in the code on Nov 28. Guides [A2A](../docs/ai/A2A.md), [MCP](../docs/ai/MCP.md) and
[Gateway](../docs/ai/Gateway.md). Built there: the A2A tasks screen, CORS for `/a2a`, a gateway client's key shown once,
the interrupt of a blocked upstream call, and the `a2a` and `mcp` scopes of `LlmApiClient`.
- **A2A server**: OIDC JWT authentication, and with it `openIdConnect` on the card (large: `a2a/mod.rs`,
  `a2a/card.rs`, the JWKS code of `moqui-host/src/sso.rs`); tenants in the HTTP+JSON paths (medium, `a2a/`).
- **MCP server** (OAuth 2.1 with Moqui as the authorization server is built, [MCP](../docs/ai/MCP.md)): JWTs of an external
  identity provider; `subscriptions/listen` and `listChanged`, progress notifications, SSE answers
  (medium each, `mcp/server.rs`; resources, prompts and MCP Apps are built,
  [MCP-Resources-Prompts-Apps](archive/MCP-Resources-Prompts-Apps.md)); the legacy `initialize` protocol (2025-11-25 and earlier)
  for older clients (medium); an approval path for a client that cannot show a URL elicitation, which today cannot have
  a write approved (needs a design, `mcp/tools.rs`).
- **Remote clients**: a long remote A2A task as a `RemoteTask` pause resumed by the remote's push, where a delegation
  now waits within its timeout and then cancels (large: `tools/delegate.rs`, `a2a/client.rs`, a push receiver);
  per-user OAuth sign-in for remote MCP servers, where an admin now sets each user's token as a row (large:
  `mcp/client.rs`, `remote.rs`, a sign-in screen); form elicitations, a legacy server's in-stream requests, and remote
  resources and prompts (medium to large, `mcp/client.rs`, `tools/mcp_client.rs`).
- **Gateway**: protocol translation, Chat Completions to a Responses or Anthropic Messages model and back (large,
  `gateway.rs`); cluster-wide requests per minute, now counted per node in memory (needs a design and a shared store,
  `usage.rs`); the legacy `/completions`, files, batches, images and stored-response APIs (medium each,
  `gateway.rs`). The audio routes and chat for built-in models are built
  ([Machine-Learning §2.6 and M11](archive/Machine-Learning.md#26-speech-on-the-server)).
- **Local first, then escalate** (needs a design; from the Assist session of 2026-12-15): a binding is one model and a
  fallback for when that one is unusable or unreachable, so nothing routes by what is asked or by a poor local answer.
  To decide: what counts as a poor answer (an invalid schema, a failed tool call, the model's own say), what may leave
  the site when it escalates (`LlmFeatureBinding.localOnly` and the agent's `localOnly` already forbid it), and how the
  user sees which model answered.
- **Decisions that wait on work**: OAuth for A2A (the first plan's question 10; for MCP it is built), and JWTs from an
  external identity provider through the general JWT tooling SSO will need; cluster-wide
  gateway limits need a shared store, and the first plan chose none.

## Assist after the upgrades

Left by [Assist-Upgrades](archive/Assist-Upgrades.md), archived 2026-12-16, and by
[Assist-Upgrades2](archive/Assist-Upgrades2.md), archived 2026-12-18: screen tools (its
[part J](archive/Assist-Upgrades2.md#j-screen-tools)) for whiteboards, sheets, calendars, dashboards and chat; Dev Assist's
commands, specs and Rust builds in a container on a worktree; landing; workers that explore, review and write. Its
measurements are in its [Measured](archive/Assist-Upgrades2.md#measured-1) section. Guide [Assist](../docs/ai/Assist.md).
- **When workers pay off.** Managers on Sonnet and Opus gave work to workers only when asked to. On small tasks workers were
  3 to 5 times slower and dearer than one agent (two pieces in two components: one Sonnet agent 64 to 120 s, with two
  writers 318 to 628 s); three local explorers at once beat one agent (188 s against 229 s). Next: a larger task that splits
  into separate pieces, Fable or Opus as the manager, and guidance in `dev-delegate` on when to give work away.
- **A review before landing, as Dev Assist's default** (a setting): in a blind grading of twelve changes, a run that had a
  `dev-review` worker read its work before the commit was first in all three tasks, at about a third more cost; one run of
  each, so a sign and not a measurement.
- **Local workers at once**: with three Qwen4 explorers the first token waited up to 17 s; the GPUs wrote about 60 tokens
  a second over the three against 42 for one.
- From its Later list:
  - **Another machine**: a worker's branch committed and run as a CI job there (`start#InstanceRun`, the job's clone, its
    JUnit).
  - **A live server for a worktree**: a container that stays, with a port to the user's browser, to try screens.
  - **Network for a run**: a list of named hosts through a proxy, with its own approval.
  - **Claude Code or Codex in a container**: PR #287's adapters; they need exec, credentials and egress rules.
  - **Workers for plain Assist**: the engine serves any agent with `allowedWorkers`; which would help is not known.
  - **The screen index built in the background** once the server is ready (14 s in a debug build on the first `discover`);
    good enough for now (the user, 2026-12-16).
- **More screens with tools of their own**, when those have shown their worth, by what a user would ask there:
  - the timeline (one contract for Projects' Timeline, the production schedule and the shift roster): move an item, add a
    dependency, say what is overbooked;
  - the backlog (rank, plan a sprint to its capacity) and the team planner (who can take this work);
  - My time (fill the week from the calendar), the skills matrix, pages of Knowledge and Notes, and maps.
- **Writes from the user's own page** (its D5): today Assist never sends one. A button that would is shown to the user, or
  the change is made with `screen`.
- **A picture already read** answers the next question on it at once: on Qwen4 each new conversation encodes its pictures
  again (1.0 s for 1080p on the RTX 5070 Ti). Kept by the image's hash, and only for who may see it.
- **Screenshots for an account with `ipAllowed`**: the server signs in from loopback for a picture, so an account that does
  not allow it gets none, and is told so.

## Data for local models only

The user, 2026-12-16. Local models only is a rule about an agent or a feature today, not about data: nothing keeps an agent on a
remote model from reading a private record itself, and `ai-opt-out` keeps a field from every model, local ones too.
[Assist-Upgrades2](archive/Assist-Upgrades2.md) F5 has the other half: a local worker's answer waits for its user before a
remote manager reads it.
- **A mark one step below `ai-opt-out`**: on a field, a section, a screen, a drive or a folder, a mail account, a chat room, a
  wiki space. An agent on a remote model is told by its tools that a local worker can read this, so it delegates. One on a
  local model reads it, and its conversation is held to local models from then on.
- **What is made from it** carries the mark, or is not made: a record or a file that a held run writes, the index's embeddings, a
  summary, a picture. This is the hard part, and it decides how far the mark can be promised.
- **Where it shows**: on the page, in the drawer, and in the local server's log of what was kept back.
- To decide: whether an administrator alone sets it, or an owner on their own things too.

## What local models cost

The user, 2026-12-17. A call of a local model has no price, so Usage shows no cost, but its cost is in other GL accounts: the
depreciation of the machine or its rent, and the energy. Nothing takes that apart by model, user or purpose yet.
- **What there is**: each call's tokens, time, model, user and run (`LlmCall`); prices per million tokens on every model,
  local ones too (`LlmModel`), so an internal rate set by hand is possible now; assets and their depreciation, and
  supplier bills, in Mantle.
- **Energy**: measured where it can be (an NVIDIA GPU reports its power draw, and `nvidia-smi` is already asked for its memory;
  a server's management board, a rack's power unit or a metering plug for the whole machine), else estimated from the
  time that the model worked. A reading is a time series like the others of Monitoring, with the price of a kWh by date.
- **Two questions with two answers**: what one more call costs, mostly energy; and each call's share of the whole, with the
  hours in which the machine is idle. The second compares with a provider's price, and depends on how busy the machine is.
- **Sharing it out**: several calls run at once on one GPU, and speech, search and builds use the same machine. By the time
  each held the GPU, or by tokens, with input, cached input and output weighed apart.
- **In the books**: an allocation from depreciation, rent and energy to the departments or projects that used it, as a
  journal that can be reviewed, not a cost made up for each call.

## Assist document reading

[Document Reading](archive/Document-Reading.md) deferred direct DOC, PPT, XLS and MSG support.
Revisit each format only with a bounded reader or isolated converter and representative fidelity tests.
The [legacy review](archive/Document-Legacy-Review.md) records the measurements and missing evidence.

## Files opened and imported

From [File-Opening](archive/File-Opening.md), 2026-12-28.

- **Office documents edited in place.** A document becomes a page and is not written back; WOPI with an outside editor remains the route.
- **PDF:** notes on a page and filling a form. Today its pages can be put on a board as pictures.
- **Archives and SQLite:** taking one file out of an archive, and SQL on a SQLite file. Both are lists only.
- **More places for the openers:** record files, chat and hosted git. `New > Spreadsheet` in Files, and a CalcGrid document that remembers its file.
- **Bank and EDI files** into their importers from Files.
- **A book's links** between its chapters are kept as words; they could lead to the pages made of the chapters.
- **CalcGrid:** the same content saved again over a file is told as a conflict, and the terminal saves copies only. A board of over
  about 5,000 shapes cannot be saved as a version, and a downloaded `.excalidraw` does not hold its pictures.
- **Errors in the viewer's language:** CalcGrid's Rust errors that hold a value, and the terminal client's own texts.
- **Two saves of one file at the same moment:** the second is refused with the database's message (`dbresource.rs`, `write_bytes`); it should
  be told as the conflict it is.

## Assist: images in Files and Knowledge

Left out of [Assist-Upgrades](archive/Assist-Upgrades.md) (H, item 5) by the user, 2026-12-16, since it adds to the file entities
the [data model review](archive/Data-Model-Review.md) is changing. Assist describes a picture, for search and as its alternative
text. What was found, read at a339aea8a:

- **When**: on request (a button and a service); for new pictures by a setting, off by default, in a job with a daily limit
  that runs as the uploader (`upload#Resource`, `capture#File`, `upload#WikiPageAttachment`).
- **Where it is kept**: no field fits, since `DbResource` has none and a git drive's file has no row. So an entity by path,
  as `ResourceFavorite` and `ResourceTagMember` are: `moqui.resource.ResourceDescription` with the location and its hash, the
  description, whether AI made it (no longer once a person edits it) and the version it describes. Not by the bytes' hash:
  one user's words would show on another's equal file.
- **It follows its file**: `move#DriveMetadata` and `remove#DriveMetadata` for drives; `move#WikiPage`,
  `copy#WikiPageFiles`, `delete#WikiPageAttachment` and the trash for pages.
- **Used in**: the `MoquiDriveFile` search document (`extractedText` is null for an image, so no new field); the alt text of
  `render#WikiPage` where a picture has none; the lists of files and attachments.
- **To decide**: what `ai-opt-out` is for a file. Today it is of screens, forms and fields; the proposal is a flag on the
  drive and on the wiki space. Left out in any case: records drives, mirrors, the trash, vaults and encrypted places.
- **The button** is mr-boss's (`screen/Commons/Files.qvue`, `Knowledge.qvue`). The model call is a completion with images and
  a schema, as `ec.llm.extract` makes; a model that does not see is refused with the reason.

## Assist presenter

From [Assist-Presenter](archive/Assist-Presenter.md), archived 2026-12-02 with AP0 run and AP1 to AP3 built and
finished (the panel's settings, the owner node's work in a cluster, the acceptance walk `PresenterFlow`); the checks in
a live call are in [Testing-Needed](Testing-Needed.md#agents-assist-a2a-mcp-and-the-gateway). Guide
[Assist, Presenter in a call](../docs/ai/Assist.md#presenter-in-a-call). The phases not built, each designed in the
archived plan:
- **AP4, a host's takeover** (§2.6, D18): Take over and Hand back, a host's clicks, scrolls and keys on the stream held
  to the content tab and its read-only session, one driver at a time, the act log's host lines.
- **AP5, external sites** (§2.8, §2.9, D6, D27, D28): the start's toggle (refused `notYet` today; the proxy's public
  addresses and `calls/presenter@external-allow` and `@external-block` are built), the submit cards that ask the
  requester before a request that is not a GET or a form submit leaves (`Fetch.requestPaused`, with a
  `@confirm-seconds` setting again, 120), Safe Browsing as [Autofill-Tools](archive/Autofill-Tools.md) §7.4 decides, a bot
  check or CAPTCHA detected in the worker (today only the prompt says to stop), and a check that an untrusted page
  cannot reach the content tab's WebRTC, a refusal of downloads, a limit on how deep a page is read, and a page's own error
  texts marked as from outside. It waits for [Release-Checks](Release-Checks.md) RC1's watch of the server's
  Chromium and a Stable or distribution Chromium (a snapshot misses Stable's security merges).
- **AP6, vision** (§2.7, D7): image input and the `browser` tool's `screenshot` are built
  ([Assist-Upgrades](archive/Assist-Upgrades.md) E and H). Left: a provider's computer-use tool, acts by coordinates, and a
  screenshot of each act kept with the run (`@act-screenshots` again).
- **AP7, voice** (§2.13, D14): requests from directors' captions, the `speak` binding and the speech worker. Taken
  over and widened by [Machine-Learning §2.8](archive/Machine-Learning.md#28-assist-in-calls).
- **AP8, unattended runs** (§2.14): triggers of presenter profiles with kept screenshots and inbox approvals.
- **AP9, the browser in the host's desktop app** (§2.15) and **AP10, control of a desktop or a phone** (§2.16,
  research: a spike, then a plan of its own).
- **Left from AP2**: tab audio (a host's toggle, and the presenter's audio kept out of phone legs' mix; `tabAudio`
  stays off); a session placed on a worker of the call's media node, then any worker with room (D17: today the node
  that starts it places it on its own workers); "sharp" capture at device pixels up to 3840 at a lower frame rate,
  which AP0 left to a measurement; a warm pool of started browsers (`@warm-browsers`, 0 by default, for busy servers).
- **From the security pass** ([Attack-Surface-AI, The presenter](../docs/security/Attack-Surface-AI.md#the-presenter)):
  `wss://` to the workers with a pinned certificate (SEC-AI-104; a readiness warning covers a remote `ws://` worker in
  production today); popups of the content tab attached, or closed at once, so none escapes the WebRTC removal and the
  `Fetch` rules, before AP5 (SEC-AI-106); the call tab's web session held to the call page, its transitions and
  `/notws` (SEC-AI-108).
- **Later and not in scope** (§7): an agent with a vault's lease that signs in to an external site, more than one
  presenter in a call or one in a call nobody started, presenting into another meeting service, the iOS app.

## The qvt web client

- **`WebrootVue.qvt.js` split into modules.** The browser client is one source file of about 13,000 lines (900 KB,
  `runtime/components/base/webroot/screen/webroot/js/`), loaded by `qapps.xml` and the desktop shell's
  `crates/moqui-desktop/shell/index.html`, its version (`?v=`) and the service worker's cache keyed to its content. A
  change anywhere sends the whole file again: in a fetch each changed version travels nearly whole (236 to 289 KB
  compressed), so a push of four commits that touch it is about 1 MB (2026-12-10, Marble's round 2 browser fixes). Split
  it by concern (the shell and navigation, forms and fields, lists and their views, dialogs and boxes, the screen context
  and focus, Assist and calls' parts) into files loaded in order, or built into one served file from those sources,
  keeping one content version for the set and the service worker's one version a file; then `docs/ui/Qvt-Client.md`
  (230 KB) by the same lines.

- **Saves that draw only what they changed.** A form's save posts in the background, then most load the whole page again (a transition's
  `url="."`). `background-submit` leaves the page as it is, for a form whose save changes nothing else on it; the 18 forms that met the
  rule ([Practices-App-Dev](../docs/dev/Practices-App-Dev.md#5-screens)) have it since 2026-12-27. The rest need the parts that show what was
  saved drawn again.
  - **How many** (2026-12-27, by a script over the screen files, so the kinds are approximate): 2,323 form-singles (1,646 in dialogs, 677
    in the page), 207 lists with their own save and 1,184 links that post are answered with their page. Another 843 forms, 655 of
    them mr-boss's, have a transition in another file and were not looked into.
  - **By component** (forms, lists, links): mr-boss 1,306, 27, 435; mr-marble 541, 117, 220; tools 280, 41, 303; dev-aide 96, 17, 86;
    basic-comms 77, 4, 114; the others 23, 1, 26.
  - **By what has to be drawn** (forms, lists and links together): the list the button or row is in 1,471; another form or list of the page
    806; a list that gets a new row 668; the status, header and actions 353; a title or header text 313; other parts 103. The script did not
    count parent screens apart: a record's header is often in the screen over its tabs.
  - **802 of them post a version or an operation key**, mostly `lastUpdatedStamp`, `expectedRevision` and `operationKey`. If they stayed, the next save would
    be refused as stale or taken for a repeat, so the answer has to bring the new one.
  - **The way to look at first:** after such a save let Entity Watch's quiet check (`WebrootWatch.js`, `session/watch.rs`) read the page and
    merge what changed in place, as Apply does for another's change. It now takes the user's own save as seen. That would do for most
    forms with no change to their screens, renew the hidden versions, and keep focus, scroll and other edits. It needs an answer for users who
    turned Entity Watch off, for entities it does not watch (`cache="true"`, configuration) and for new rows, which it does not tell of. Where
    one part of a page holds all that changes, a `dynamic-container` with `background-reload-id` is enough.
  - **Started 2026-12-27: `update-in-place` on a screen** ([Qvt-Client](../docs/ui/Qvt-Client.md), Pages updated in place) reads the page
    once after a save and draws what differs, with Entity Watch on or off, new rows and versions included. It is set per screen, for review:
    mr-boss's task page (`WorkItemDetail`) and order page (`OrderDetail`) in every app that shows them, `OrderChangeDetail`, the task
    lists of Projects and Commons, and the order lists of Sales, Customer Service, Commerce and Purchasing; its request, return, shipment
    and invoice pages and the bill match page (`Shared/`) with eight of their lists; and mr-marble's tasks, projects, requests, orders,
    returns, shipments and invoices with their find screens, and My Account's task and request. The screens with the attribute are the list.
  - **Left:** a list shown as a board, a calendar or lanes, whose page still loads anew; the Backlog and Timeline, which are `.qvue`
    screens with loads of their own; saves that go to another record (Copy, Order again, Convert to request, Delete), which leave the page as
    they should; the other record pages (mr-boss's projects, and Accounting's own invoice and bill pages, which are separate
    screens), one at a time by the checks in [Practices-App-Dev](../docs/dev/Practices-App-Dev.md#5-screens).
  - **Dialogs to look at by hand:** one whose form should stay open after a save (mr-marble's Change Password: Send code closes it and drops the
    passwords typed).

- **Lists by width, the rest** (from [MR-Upgrade-Framework](archive/MR-Upgrade-Framework.md), Round 3): a list
  with no header row is not fitted to its width; the shown-all state of a list (its `+n` control) is kept on the grid
  element, not across page loads; the `+n` cell stands in the header row only, so the body rows' separators stop short of
  it.
- **Versions of a screen's own files**: a file served without a `?v=` (a screen's own `.js` or `.css` beside it, an
  image) keeps `max-age=86400` and may be a day old after an upgrade, and a file `loadScript` loads later carries the
  client's version, not its own, so it is revalidated on each load (a 304) rather than kept a year. A content version per
  file, as the shell's scripts have since the MR Upgrade's round 2, would cover both.

## The terminal client

- **Peek and the palette's walk** (from [MR-Upgrade-Framework](archive/MR-Upgrade-Framework.md), F5): the terminal has
  no peek pane, and its palette's provider rows start no record walk (`[`/`]`); its walk starts from a list's row open
  only. The browser has both.
- **Row actions in a tree view** (from Marble's MR Upgrade round 3, mr-marble `plan/impl-r3-catalog.md`): the terminal's
  `view-tree` draws a row's field cells but not its row actions (a dialog button in a row) and no drag move, so Marble's
  category tree offers Move in its list view (`v`) there. Draw a tree row's actions as a list row's are, on F10 and the
  row's keys.

## Screens and services for applications

From Marble's MR Upgrade round 3 (mr-marble `plan/MR-Upgrade.md` §11, `plan/impl-r3-reports.md`):

- **Wiki members and restricted pages.** `WikiServices` has move, restore and search but no service for a space's members
  or a page's restriction, so Marble's wiki screens offer neither: writing `WikiSpaceUser` and `WikiPageUser` from a
  screen would bypass the rules BOSS keeps in `ironstone.commons.KnowledgeServices` (a space keeps an administrator,
  restricting a page adds its restricter). Framework services equivalent to its `store#`/`remove#SpaceMember`,
  `set#PageRestriction` and `store#`/`remove#PageMember`, each checking `get#WikiPageAccess` `canAdmin`, would serve both
  apps.
- **Record panels from a screen's `context` line.** mr-boss adds its Chatter and RecordFiles panels to eleven of Marble's
  record screens with one `screen-extend` each, anchored on an element of the screen, because a `widgets-extend` anchors
  only by name or id, the `context` element has neither, and nothing on the server reads a screen's context record (a
  renamed anchor drops the box silently; mr-boss `MarbleRecordPanels` checks the eleven). A panel element that takes the
  screen's context record, placed by an app root's provider, or a `screen-extend` that targets screens by their context,
  would make it one declaration.

**A calendar that changes hands**: its new owner sees the coming events, but the person who left stays their organizer. At the hand-over
the new owner could become the organizer, with a new invitation to those invited.

**Not supported by the applications yet** (from the HEMP sets of Mantle, Marble, BOSS and PASS, 2026-12-22): payroll rules of any
country (only a group calculated by an outside provider can be live), tax filing, the accrual of goods received and not invoiced,
revaluation of foreign currency, consolidation, a cash forecast, conversion of transfer suggestions, SSCC labels, EDI 860, 865, 824,
999 and TA1 and EDIFACT, and a notice to a refused applicant.

## Component JavaScript libraries
Built ([JS-Build](archive/JS-Build.md#component-javascript-libraries-in-dev-aide-built-2026-11-23); guide [Build-Test](../docs/Build-Test.md#add-a-component-library)). Next: removing a library (`add-js` adds and `update-js --component` changes a pin, but taking one out of `js-build.json`, its pin and lock, its outputs and its `.gitignore` lines is by hand), and client libraries in the desktop shell's bundled screens (`precompiled_qvue` registers no library list, so a bundled `.qvue` that declares one does not load it).

## IronCalc and CalcGrid

From [IronCalc-DB](archive/IronCalc-DB.md), archived 2026-11-27, and [IronCalc-DB2](archive/IronCalc-DB2.md), its
first-release batches CG1 to CG7, archived 2026-11-28. Guide [Calc mode](../docs/tools/Database.md#calc-mode). After
v0.1.0:

**The engine in the browser.** The IronCalc engine as WASM in the browser, as a local copy fed by the room's edits, for
offline spreadsheets: viewing, and editing merged on IronCalc's CRDT layer when upstream has one. With it the
bindings' own tests and `ironcalc_base` on `wasm32-wasip2`, which upstream's CI runs. Important; the
[thin client](archive/IronCalc-DB.md#thin-client) was designed so this can be added.

**Waiting on IronCalc upstream, or larger changes to the fork** (let the fork's work be used for a while first):
- Offer the fork's commits upstream, one at a time and the `data_sheet` example first, and add our use to
  [issue 849](https://github.com/ironcalc/IronCalc/issues/849) (the user's call)
  ([Proposed next](archive/IronCalc-DB.md#proposed-next-in-order)).
- The function list with arguments, for completion and help: the engine's `functions` module is private, a request
  upstream.
- An engine call to add a table and set its range, so data sheets need not keep two stub rows and insert between them;
  error types in place of messages; a custom function hook, for formulas that read entities directly; pivot tables
  when upstream has them.
- Engine speed: a smaller dependency index for sheets of many one-cell formulas (155 bytes a formula); `COUNTA` on
  text, `MEDIAN`, and `VLOOKUP` and `MATCH`'s copy of the lookup column; a formula that calls a named function or a
  `LAMBDA` is a dynamic array, so an edit it reads evaluates the whole workbook.
- Images and charts in `UserModel`'s undo, and the fork's tests reading charts from rust_xlsxwriter's files.
- The fork's xlsx import keeps any colour (`get_color_indexed`, the theme's slots and name) and its export writes them
  unescaped (`rgb="FF{}"` in styles, dxfs and conditional formats; `theme1.xml`'s name and `srgbClr`); a malformed
  theme slot panics in `hex_to_rgb`, and an 8-byte `rgb` with a multibyte character panics at `raw[2..]`. CalcGrid
  cleans every colour on open (IronCalc-DB2 CG2), but `calculate#Spreadsheet` round-trips a caller's file without it:
  validate on import and escape on export in the fork, which covers every path.

**Moved out of IronCalc-DB2 at review** (the notes are what the code needs, from the Nov 27 reading):
- **Undo across a save.** What a room takes for undo lives in its memory, so a room opened after a save has none of
  it. It would be stored with the edit's row (`CalcDocumentEdit`) in a form that does not depend on the data's row
  count, building on IronCalc-DB2 CG5.2.
- **A range of a document as a styled panel** (the cells with their styles, not their values in a table panel):
  `get#CalcFrame` returning the room's block beside the frame, passed through the report engine's `execute_query`; a
  panel kind in `m-report-panel` with WebrootCalc's `blockRows` and `cellCss` where the printed report loads them; a
  branch in the terminal's `panel_view`. About 3 to 5 days.
- **Evaluation on a thread of its own**, only if IronCalc-DB2 CG1.3 (no evaluation inside the log's row lock) and
  CG1.4 (the slow warning) prove not enough; measure an edit at 100,000 rows with two rooms after them. An edit would
  apply with evaluation paused and answer at once, a worker evaluate under the room's lock and push `changed`, a read
  meanwhile answer busy or the values before, and a scratch room (which has no socket) poll. About 3 to 5 days.

**Left open by IronCalc-DB2** (each batch's Built note in the archived plan has the detail):
- **Editing in the browser:** pointing at references from the in-cell editor (the formula bar has it); a data sheet's
  row heights are kept by row number, so they apply to other rows in other scopes and after a refresh; each rule undo
  adds dxfs the engine never removes; a merged box's text is bottom-aligned and drawn only once its anchor row is
  loaded; a Shift press below the frozen rows extends from Tabulator's range rather than the picked frozen cell; a
  formula whose value is empty text does not stop a run-on text (the engine's cell block leaves such cells out, a fork
  change); right- and centre-aligned text does not run into empty cells; a sheet with frozen columns gets Tabulator's
  console warning about frozen columns with range selection.
- **The terminal:** no dataset source when starting a document; a range panel does not `watch` its room; the others'
  selections are named and their cells marked but not outlined; no "X edited" notice; the cursor does not keep its
  column through a merged box, and a box's text is top-aligned where the browser bottom-aligns it.
- **Formulas and data:** a range written as cells before IronCalc-DB2 CG7 can show as a table reference in a room
  where it happens to match the data rows; a CalcGrid read of a function view with no columns chosen selects and
  groups by every alias, so InvoiceSummary is one row per `invoiceDate`, and `payrollOrigin` null and `'N'` would be
  two rows (no code writes `'N'`; a COALESCE alias makes the entity filter, which matches plain aliases only, fail
  closed) — a marker for condition-only aliases in the entity definition, or CalcGrid defaulting a function view's
  columns to its aggregates and chosen dimensions; homoglyph sheet names from other scripts are not taken for
  lookalikes of a data sheet (harmless: such a sheet is never taken for the data sheet).
- **Panels:** a panel's own unit or decimals do not show in the browser where the server's field sets one (the
  terminal lets the panel win).
- **Code size:** `crates/moqui-calc/src/service.rs` (about 1,700 lines) and `room.rs` (about 1,960) are past
  Practices-Rust's split point.

## Co-editing on yrs 0.30

Held on 2026-12-29 until 0.30 is released, as its API is still changing. `moqui-collab` stays on our fork of 0.28.2
([Forks](../docs/Build-Test.md#forks)). Upstream's `main` (looked at `d2a982d`, 2026-12-22) is a rewrite of the API; its `yrs/MIGRATION.md`
says what replaces what.

- **What changes.** One `NodeRef` and one `Transaction` replace the map, array, text and XML types and their traits; a `Doc` is not cloned and
  changes through `&mut`; what a transaction changed is read from it (`Transaction::delta`), not from an observer; `Awareness` is a trait. It
  brings reworked undo and cursor positions, less `unsafe`, and differences and suggestions between documents.
- **Stored documents need no conversion.** The block format is the same. In 3,000 randomly edited documents exchanged with 0.28.2 both ways no
  update was refused and the content was the same, but for text where an edit cut an emoji in half, which 0.28.2 gets wrong by itself too.
- **Our side.** About 340 lines of `crates/moqui-collab` and 260 of its tests name yrs types. `nesting.rs`, which checks an update before it
  is applied, reads blocks with yrs's own decoder and needs the most care; `board.rs` uses an observer.
- **What the fork still has to carry**, unless upstream has it by then: the limit on nested values (upstream's `main` overflows the stack and ends the
  process on an update of 200,000 levels), the limit on what a length read from an update reserves (a state vector of 4 bytes
  reserved 511 MB; issue #675), and the rest of our block placement fix (`Block::splice` keeps the encoded parent). Its #780 is in `main` already.
- **Order.** At the release: merge it into our fork's `main` and port the three changes with their tests; then `moqui-collab`; then compare old and new on random
  documents again, and co-edit a page and a board in two browsers.

## Data model

From the [data model review](archive/Data-Model-Review.md) (archived), for after 0.1.0, when a change keeps an older
member working ([Build-Test, Changing the model after 0.1.0](../docs/Build-Test.md#changing-the-model-after-010)):

- **Trash without the JSON copy.** `ResourceTrash.attachmentRowJson` (the whole original record) goes once restore covers
  every content type with typed references ([Framework-Content 3.1](archive/data-model-review/Framework-Content.md#31-content-m1-q2-how-record-files-work-today)); after 0.1.0 the field is
  deprecated, not removed.
- **A seed's deletes in an upgrade.** A reloaded seed only adds rows: removing a filter set from a capability bundle's
  binding (`CapabilityBundleArtifactFilter`), or any seed row, needs a delete the upgrade states.
- **Two people editing one record, where nothing checks.** The forms of orders, shipments, returns, quotes, agreements and
  unposted books refuse a save of a record changed since it was read (`EntityLib.asRead`, December 18, 2026). The other
  forms that save many fields do not: people and parties, tasks, projects and requests, assets and places, and service
  settings ([the list](archive/Data-Model-Review2.md#edits-with-no-check), groups 3 to 6). The check is an optional parameter,
  so it can be added at any time. Since December 24, 2026 [Entity Watch](../docs/logic/Entity-Watch.md) tells people of
  each other's changes and lets them fill in most of these forms together; a save from outside a page is still not checked.
- **The import's open shape.** An order item's reference to a financial account transaction is not deferred; no real
  source has had one. Defer it when one does ([import](archive/data-model-review/import/README.md)).

## Entity Watch

From [Entity-Watch](archive/Entity-Watch.md) (archived 2026-12-27); guide [Entity-Watch](../docs/logic/Entity-Watch.md).

- **New rows in lists.** A new row that a list's find would match now is told to nobody; only one whose owner the page shows is. A way is
  one more hashed key for "a list of this entity", kept for each list a tab shows and noted by each create. Open: which finds
  count, and the load of an entity that many list and many add to.
- **A webhook and streams for MCP Events.** `events/list` and `events/poll` are built, and an agent's own endpoint is woken by a POST.
- **The terminal:** where the others are in a text (their carets), formatted editing, adding files to a page, moving a page and
  asking for a review.
- **Formatted fields and drive files edited together.** In a formatted text area of a form (`rich`, `rich-light`, `html`) the last text set
  stands; it takes a shared document, as Knowledge has. Files of a drive are checked at the save.
- **The forms of server-static screens** filled in together, and the plain html client told of changes.
- **Forms of cached entities** (a product store, a promotion) and the time of an event filled in together.

## From the big reviews

From [Big-Reviews1](archive/Big-Reviews1.md) (archived 2026-12-27) and the three reviews it came from:

- **`postgresql_embedded` and its 22 packages dropped** (R:A5), for `initdb` and `pg_ctl` run by the framework: the order and the
  gate are in [Consolidation](archive/big-reviews1/Consolidation.md). It is every install's start path, so a cluster start on Windows in CI comes first.
- **A scoped token in place of the call stack checks** (2.7; R:B1-7, B2-2), as `GroupPayment.js` has. `personCall` is on 274 lines in 77 files
  of the add-ons, where the plan counted 32 call sites.
- **Phone columns derived for lists** that name none (G:A1-14).
- **A trigram index** (G:C-10): an index attribute, the right to `CREATE EXTENSION`, and a measured table first.
- **One Drive file picker and one location sender** (R:C2-5, C2-6), in place of the copies in the apps and the maps.
- **More notices by text** (D-11): a box at the shop's checkout to agree to texts about the order, then delivered, event reminders and
  cancellations. Only a shipped order goes by text today, to customers whose consent staff recorded.
- **`optional="true"` in place of `ignore-error="true"`**, over time and where a screen is open: about 1,000 calls. It gives no partial result
  and warns of a fault, so each called service is read first.
- **The switch between the old and the new form defaults** (`FORM_DEFAULTS_V2`) and its report taken out. About 8,900 attributes only repeat the
  new defaults; new screens leave them out.
- **Finds the script lint cannot check** (2.8): 366 name an entity it does not resolve, and a map held in a variable is not read. A dropped
  scope field was a real fault at 23 literal maps.
- **Searches of internal messages by the search facade** (G:C-5), not by LIKE on the body.
- **A scanned PDF receipt read by the model**, as a photo of one is.
- The easy wins' [low value list](archive/Easy-Wins-Review.md), of which editing, transfer and reversal of a financial account's entries in BOSS
  and the undo of "not a duplicate" are the useful ones.

## Custom fields

From [Order-Task-Screens](archive/Order-Task-Screens.md) (part B). The user held this for later on 2026-12-23.

- **Carrying values to a record of another kind.** A copy of the same kind of record keeps its custom fields; a record made from one of
  another kind starts with none. There are many cases: an order to its invoice, shipment, return or payment, and the lines of each; a
  request or an opportunity to a quote or an order; a requirement to an order; a request to a task or project; a receipt to an asset. Two
  ways to say what is carried, to choose between or combine:
  - by name: the value is carried when both entities have a custom field of the same key (and a type that fits);
  - by configuration: each field says whether, and to which entities, it is carried.

  To settle with it: a field that only some groups may see, a required field or an option list that differs on the target, several
  source records for one target (an invoice of two orders), and whether a later change of the source follows.

## Answering a work item's notice by mail

From [Order-Task-Screens](archive/Order-Task-Screens.md) (C.4, T12). A person answers the mail of a notice and the answer becomes a comment, with optional
command lines. It is built and not merged: branch `otc/commands` in mr-moqui, mr-mantle, mr-boss and mr-l10n. The user moved it past 0.1.0 on
2026-12-24, when its fifth review found another way to pass a person's rights on. Commit commands are merged and do not need it. Its entities
are new ones (`WorkItemReplyToken`, `WorkItemReply`), so adding them after the release costs no migration.

What five reviews found is mostly one thing: **the address that takes an answer is in the mail, and mail is forwarded.** Whoever gets a copy has the
address, and a mail's signature proves less than it seems to. It often leaves out the Message-ID, the content type or the recipients, and none covers the
envelope. So a partner could hand a person's own mail in again, changed, and have it taken as theirs. Rules added against each case opened others.

Left on the branch: that High (require Message-ID, Content-Type and Content-Transfer-Encoding signed as To and Cc are), an answer marked private that is filed from a
copy, a true answer held without telling its sender, and four small ones. Before going on with it, choose between:
- closing them as the last review says, with one more full review and real mail through Gmail, Microsoft 365 and Apple Mail;
- an answer that is a comment only once its author confirms it, by a link to the item's page or while signed in. A mail then proves nothing by itself, and
  most of the rules go;
- answers taken only straight from the sender's own server (SPF of their domain), and none that came through a forwarder.

## Small points left by the order and task work

From [Order-Task-Screens](archive/Order-Task-Screens.md), found in its reviews in December 2026. None is new with that work unless it says so.

- **Specs with the organization filters on.** Specs run with authorization off, so they do not show what the filters hide; run once with them on, they
  showed six faults. A mode of the test kit (`moqui test --filters`) would sign in the users of a component as its data has them. All of mr-mantle takes
  about 18 minutes so, with two workers.
- **Saved finds.** Any `FormListFind` opens by its ID, whoever owns it, so who knows or guesses the ID reads its parameters.
- **Money taken at a gateway by hand** (new). BOSS cannot settle an amount that the gateway does not tell, nor that of a cancelled payment; Marble's Edit
  Payment can. A payment shared by several sellers' orders with such an amount has no spec.
- **Sister companies.** An order of ours on a sister's stock in her warehouse is not changed or cancelled (`update#AssetFromDetail` finds the asset under
  the user's filters); `captureGroup` looks up as the user; Marble's order queues sum issues under the filters; `merge#OrderItems` refuses a sister's
  product. A kit that a sister sells to us is packed by someone who works for her.
- **Kits.** A kit of our own uses parts reserved in another warehouse than the one it is packed in. A sister's does not.
- **Work item import** (new). A file's assignee, reporter and labels are added to those the item has, every row needs a title, and a new label with a
  comma in its name is split.
- **Views.** `AssetIssuanceOriginFacilityAndOwnerDetail` gives an issuance once for each party that the owner owns; nothing uses it.
- **Encrypted fields** of a record that is passed whole to a template or theme are opened there (`snapshot_json`, `json_of`), and
  `AgentToolCall.inverseJson` is stored in clear.
- **What waits while a card gateway answers** (new). An organization that guards its postings (`postingGuardEnabled`, off by default) has its books
  locked while a pack, an invoice or a capture by hand takes a card's money, so that the transaction which has the money is never the one that fails.
  Whoever else posts for it waits until the gateway answers: another invoice, pack, check or card, a journal entry, stock received; after 60 seconds they
  fail and try again. Without the guard only a few wait, as before. A trial that charged the card after the invoice was committed ended every one of these
  waits (326 rounds at once without a fault, 194 of 201 payment features passed). Its cost: a capture locks the payment before the organization, against
  the one order of locks, and a server that stops between the commit and the charge leaves an issued invoice with a card nobody charges, which the daily
  job must take up. Who may charge is to be settled too. Estimate: 150 to 250 lines with specs, a batch of its own.
- **Late charges and discounts** (new). A purchase's late charge is not billed by itself, and a late discount alone blocks a return until it is reversed.
  A late charge under a line already credited in part is not credited. A supplier's returned piece worth less than the smallest coin cannot be settled
  alone; with the next piece it can.
- **An order line written directly** (entity REST, a script), not by Mantle's services, can deadlock with a rule of its order. A shipment made while its
  order is invoiced and packed at once may fail to pack; pressed again it goes.
- **Two older cancel services**, `cancel#InvoiceAndPayments` and `cancel#PaymentAndInvoices`, are called by specs alone, now that a person's cancel goes
  through `change#InvoiceState` and `cancel#PaymentWithInvoices`. They may go.
- **The order page after a cancel** shows a released authorization until it is reloaded, as the release runs after the commit.

## One day for everyone on an order

From [Order-Task-Screens](archive/Order-Task-Screens.md). The ship-by, required-by and promised days of an order are entered and shown in each
user's own time zone, so users in different zones can see different days for one order, and an order can be late for one of them and not
yet for another. The seller's day for everyone (the time zone of the selling organization, or of the facility it ships from) would be one
day in every app, for the customer too. It has to change every order screen, list, form, alert and email together, with the days already
stored, which are moments in the time zone of who entered them.

## PayTrace's card fields on a page apart

Staff add a customer's new card in PayTrace's fields, whose script runs at BOSS's own address and could change what BOSS keeps in the
browser. So it is off as shipped and refused in production ([PayTrace](../runtime/components/addon/mr-mantle/docs/PayTrace.md)). Two ways
to separate it:

- **A host name of its own** for the window's page: the sure way, as the browser then keeps nothing of BOSS for that page. It needs a
  second name and certificate at each site, a conf setting for it, and a way for the page to hand over the token with no session there
  (a one-time value of the entry).
- **A sandboxed frame** (`sandbox="allow-scripts allow-forms"`, without `allow-same-origin`) that gives only the token to our page around
  it. It needs no second name, but PayTrace's own frames are in the sandbox too and may not work: try it with a sandbox account first.

## Messaging — runtime-reflective FlatBuffers ([Messaging.md](proposals/Messaging.md), 1286 lines)
Binary request/response and WebSocket document subscriptions using FlatBuffers `.bfbs` schemas generated at runtime from service, screen-transition and Data Document definitions, with a Rust reflective reader, a browser reader/writer on Emscripten WASM, shared message buffers and large-scale fan-out. JSON and other contracts stay. Status: roadmap shows 0 of 6 phases done. Today `moqui-browser` speaks JSON ([`crates/moqui-browser/src/api.rs`](../crates/moqui-browser/src/api.rs)) and cites this plan for the binary forms. Prerequisites in place: Wasm browser build, cached QuickJS service functions, committed-update path. Go/no-go gates are in §19; capacity model in §12–13.

## Data load types ([Data.md](proposals/Data.md), 15 lines, "not fully verified")
Replace `seed`, `seed-initial`, `install`, `demo` with explicit ownership and sensitivity: seed (code-owned), configuration, secrets (deployment references only), transactions (PII needs fake replacements or exclusion), and a dev export that filters sensitive fields. Reuses the existing loader/writer and component ordering. Status: idea list; needs design before work.

## Cross-platform usability ([Usability.md](proposals/Usability.md), 15 lines)
Keep business behavior in `moqui-core`; platform hosts supply processes, storage, networking and lifecycle; desktop (native, webview or browser), embedded/POS, and browser-local WASM (built, see [Wasm](archive/Wasm.md)) with remote or local-only operation. Native-widget rendering would need a backend separate from the HTML/Vue macros. Status: direction only; the desktop and Android apps are built ([Mobile-Desktop](archive/Mobile-Desktop.md), archived), and what comes after them is under [Desktop and mobile apps](#desktop-and-mobile-apps).

## Native 3D client ([Bevy-Game.md](proposals/Bevy-Game.md))
mr-game, a client app of its own repository on Bevy, separate from the desktop and mobile apps and from mr-three: the app owns the window, signs in through `moqui-client`, and opens real screens at virtual terminals in an embedded browser (CEF windowless on desktop, the platform's WebView on phones), with live readouts, and AR and XR later. A browser version only on demand. Status: second pass, checked against the tree and other projects; G0 is a desktop spike that decides whether it goes on, the browser in the game first.

## Non-SQL entity datasources (no document yet)
Java serves a `<datasource object-factory="...">` group from a store that is not SQL: `ElasticDatasourceFactory` (Elastic or OpenSearch, about 1,200 lines in `org.moqui.impl.entity.elastic`) for the `logging` group, and `OrientDatasourceFactory`, which Java's own conf leaves commented out and which is not planned here. Today the `DatasourceFactory` trait and registry ([`crates/moqui-entity/src/entity/datasource.rs`](../crates/moqui-entity/src/entity/datasource.rs)) open only a SQL `EntityGroup` (a driver and a dialect), and a datasource whose factory is not registered is logged and its entities use the `transactional` group. An Elastic store would also need a non-SQL route through find, count, iterator and value writes, built on the existing `search` client. Low priority: in Java only `TestNoSqlEntity` uses `group="logging"` by default (moving `ArtifactHit` there is commented out), and a second SQL database for a group already works through `inline-jdbc`. Status: proposal only.
