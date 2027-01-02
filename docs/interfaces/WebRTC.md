# WebRTC calls

Calls in the Comms app go through an SFU (selective forwarding unit) inside the moqui binary. A one-to-one call of two
users of this server goes peer to peer first, unless either of them keeps their calls on the server
([The direct path](#the-direct-path)). The design is [plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md)
§5.4 and §6, and for bad networks and the direct path [plans/archive/Comms-Messaging.md](../../plans/archive/Comms-Messaging.md) §8. The
user guide is [Comms](../tools/Comms.md#calls).

- **Media:** `crates/moqui-rtc`, on [str0m](https://github.com/algesten/str0m) (sans-IO: ICE-lite, DTLS-SRTP, simulcast,
  TWCC). The host's driver thread (`crates/moqui-host/src/rtc/`) owns the UDP socket.
- **Signaling:** `rtc` frames on the notification socket (`crates/moqui-host/src/notws/rtc.rs`).
- **Call state:** `org.moqui.call.CallServices` and `Calls.js` (framework), with the model in
  `framework/entity/CallEntities.xml`.
- **Browser:** `webroot/screen/webroot/js/WebrootCall.js`.

## Turning it on

Calls need a binary with the `rtc` feature (Maximal, Enterprise, Debug, or `./moq build -- --features rtc`) and call media
switched on. The dev conf (`runtime/conf/MoquiDevConf.xml`) has it on, on this machine's own address, so calls work
between its browsers:

| Property | Default | |
| --- | --- | --- |
| `media-server@enabled` | `false` | Call media's switch: the media socket runs while it is true |
| `media-server@port` | `10000` | The UDP port browsers send media to; `0` is a free port |
| `media-server@host` | `127.0.0.1` | The address it binds |
| `media-server@public-address` | empty: the bound address | What browsers are told: an IP, or IP:port, for a server behind 1:1 NAT. Required when `media-server@host` binds every address |
| `calls@ring-seconds` | `45` | How long a call rings before it is missed |
| `calls@guest-joins-per-minute` | `20` | The most guests who join by one call link in a minute, whatever their client |
| `media-server@leg-packets-per-second` | `5000` | The packets taken of one leg in a second, about 45 Mbit/s; more are dropped (`moqui.rtc.sfu.over_allowance` counts them), so a participant that floods does not hold up the others. `0` is no limit |
| `media-server@cascade-enabled` | `false` | Cascading media nodes ([Cluster](#cluster)): a leg's media goes to the node of its own socket, which relays to the call's node |
| `calls@direct-path` | `true` | One-to-one calls of two users go peer to peer first ([The direct path](#the-direct-path)); `false` keeps every call on the media server |

On a single server reachable at its own address, `moqui_conf__media_server__enabled=true` with `media-server@host` set to that
address is enough. Behind 1:1 NAT, bind the private address and set `media-server@public-address` to the public one, then forward UDP 10000.
The advertised address must be reachable from the browsers. A configured address does not prove it: test a call from
outside the network. For browsers that cannot reach the UDP port, add ICE-TCP (`media-server@tcp-port`) and the embedded
TURN server, or coturn ([TURN](TURN.md)).

The Calls screen says when calls are unavailable (`get#Capabilities`): supported (the binary has `rtc`), configured
(this server's `media-server@enabled` is true) and active (a media server is up in the cluster).

Call media applies while the server runs ([Runtime-Config](../../plans/archive/Runtime-Config.md) RC8): `media-server@enabled`
starts and stops it, and a change of `port`, `host`, `tcp-port` or `public-address` starts it again (its engine is one a
process, so the old node stops first). An ICE-TCP port that does not bind is named on its row while the UDP media runs,
and the 30-second retry opens it on the running node (RC11-c): its calls go on, and the legs that join from then on are
offered it. A stop takes no new call at once (the node registers draining, so `start#Call`
places none on it), keeps the calls on it for 5 seconds (none with "end connections now", and at the process stop), then
closes its sockets, removes its `CallMediaNode` row and ends its calls as a lost media node's (`CerMediaNodeLost`), so
every participant sees the call end. The SIP engine and TURN need it: they fail with it off and start in the pass that
turns it on, and turning it off while the SIP engine runs asks for a confirmation. `media-server@cascade-enabled` is
read at each bind. `/callws` and the call frames on `/notws` stay mounted while this node's call media is off, since a
call's media may be on another member; a frame for media that is off is answered `noMedia`.

## How a call goes

1. `start#Call` (the Calls screen, the page's call store) makes the CallSession, a leg for the caller and an offered leg
   per callee. It rings each callee's tabs on `chatUser:<userId>`, by Web Push, and by FCM to a native app as a
   high-priority data message ([Qvt-Client](../ui/Qvt-Client.md#install-and-web-push)), and appends a call event to the room.
   The callees are enabled users whom no `call-target` provider of the caller's apps refuses: an app with
   organizations keeps them to the caller's own (IronStone BOSS: the users of the parties the caller may see), and a
   refused one is answered as one that does not exist (`noCallee`). Transfer and Add (`transfer#Call`,
   `add#CallParticipant`) ask the same hook (`notFound`); without a provider anyone enabled may be reached; a provider
   that fails refuses.
2. The callee answers (`answer#Call`). The first answer wins, and the ring ends in the other tabs, which may join after
   ([Several tabs](#several-tabs-of-one-person)).
3. Each page sends `{rtc: 'join', callSessionId, callLegId, sdp}` on its notification socket. The socket's node runs
   `bind#Connection` as the socket's user. That checks the leg and claims its next connection generation, and the frame
   goes to the call's media node with that generation.
4. The media node answers. As other people's tracks arrive, it offers them to the page, and the page answers. Video
   goes in three simulcast layers (rids `l`, `m`, `h`), and each subscriber gets the one that fits its bandwidth
   estimate.
5. Leaving (`leave#Call`, or the socket's `leave`) closes the leg. With `generation`, the connection of a page that an
   app lost and leaves for, the leg stays (`cameBack`) once a later connection was bound to it. A direct call ends with
   either side, and a group call with its last leg. A socket that closes keeps its leg for a minute, so a phone that
   loses its network comes back to the call with no new ring. A reconnect joins again with the next generation, and the
   media node refuses the old connection's frames.

## A room's meeting

A page of another component can have people meet in a chat room without calling anyone: they walk in and out, and those who
are not there see that it goes on. The call is the room's own, with everything a call has.

- **Starting it.** `start#Call` with `chatRoomId` and `quiet` starts the call of a group room with nobody asked to it: no
  ring, no push to a device, no history row or missed call for who was not in it, no agent of the room asked to join. It is
  going on from its start, and the first one in is its host. The room keeps its line of the call, which counts nobody's
  unread. Where a call goes on in the room already the answer is that one (`callActive`, no leg): join it with `join#Call`.
  The room's row is locked meanwhile, so of two who walk in at once one starts it and the other is told of it. A direct room
  has no quiet call (`notAllowed`). The last person in it may leave between the two answers: `join#Call` is then refused
  `callEnded`, and the page starts quietly again. It is quiet and not secret: the room has its line that a call began and
  ended, with who began it, and each person who was in it has it in their call history, with their times, as of any call.
- **Calling the others to it.** `start#Call` without `quiet`, for a room whose quiet call goes on, is the room's ordinary
  call: it rings the members who are not in it, once, puts the caller into it, and the call is quiet no more (`quiet` is
  null, the agents asked to the room's calls join). Who is in it already is answered `callActive`.
- **Rooms whose calls are for members alone.** With `ChatRoom.callMembersOnly` = Y nobody comes into the room's call but its
  current members: nobody else is added or merged into it (`notAllowed`), no call link is made for the room, a link made
  before has a meeting of its own, and a participant who is no member of the room any more sees the call no longer. It is for a room whose
  members are kept by a rule of its own.
- **Its name.** A call's view has `roomName`, the name of its chat room, for a user who is a member of it; null in a direct or
  a phone call and for everybody else, such as a guest or somebody added from outside the room.
- **One call.** Those who walk in, those who join on the call page and the guests of the room's call links are in one call: a
  link of the room leads into the call that goes on there, whoever began it ([Guests by link](#guests-by-link)).
- **What does not start by itself.** `CallSession.quiet` stays with the call: a room that keeps transcripts
  (`keepCallTranscript`) keeps none of it until a host asks. Recording and captions start by somebody asking in every call.
- **What goes on.** `get#RoomCalls` with `chatRoomIdList` (at most 100, else `tooManyRooms`) answers `roomCallList`,
  each `{chatRoomId, callSessionId, inCount, startedDate, isE2ee}`, for the rooms whose call the user may join;
  `callSessionId` is null where none goes on, and `isE2ee` says then whether one would be encrypted. Any other room is
  left out, whether it is there or not, and nothing is read of it, so that the time of the answer tells nothing either.
  `inCount` counts people, one with two devices once, and no agent.
- **The push.** As a room's call begins or ends, or the number in it changes, those same members get `{type: 'roomCall',
  chatRoomId, callSessionId, inCount}` on `chatUser:<userId>` (it has no `kind`; nobody is named), after the change is
  committed. In a room of more than 30 members the changes of two seconds are one push (`publish#RoomCall`,
  `service/room_call.rs`, which has `send#RoomCall` read the state and send it).
- **The transitions.** `component://basic-comms/template/CallTransitions.xml` has all that `moqui.call` and the call
  window ask about a call, which the Calls screen includes: `startCall`, `joinCall`, `leaveCall`, `callState`,
  `roomCalls`, `iceServers`, `capabilities`, the call settings, people added (`searchUsers`, `addParticipant`),
  recording, captions, the transcript, the whiteboards, the presenter and the rest. The call links' own are not among
  them. A screen of another component includes those it needs by name (`transition-include`). They are then its own,
  open to whom that screen is open; the services check the user's part in the call, and the screen checks what they
  cannot know, such as that the room or the call named is the one it is for (`startCall` takes `calleeUserIdList` too,
  and `addParticipant` and `transferCall` reach people and phone numbers outside the room). `searchUsers` needs a grant
  that reaches `org.moqui.comms.CommsServices.search#Users`. The stage and a raised hand go over the socket.

## Several tabs of one person

A user who has a call open in two browser tabs is in it twice: each tab is a leg of its own, with its own microphone,
picture and hand. There is still one `CallParticipant` a user.

- **Which tab.** The page says a random id of its tab (`moqui.tab`, [Qvt-Client](../ui/Qvt-Client.md#the-browser-tab)) as
  `tab` in `start#Call`, `answer#Call`, `join#Call` and `move#Call`. The leg keeps it (`CallLeg.tabId`) while it is open and
  loses it as it closes. 8 to 32 small hexadecimal digits are an id, anything else is none, and without one a call goes
  as it does for a user with one page. An app window of the desktop client says none for a call it starts there: the main
  window is another tab, takes the call's media, and its join gets the leg that was made.
- **Joining.** `join#Call` answers the leg the tab has (`repeated`: a reload), else takes over one of the user's that says no
  tab and has no socket (a call started by a form), else makes a new leg. It never answers with the leg of another tab, also
  when that tab is gone: such a leg leaves by itself a minute after its socket. A user has at most four browser legs in a call.
  At the fifth, legs that lost their socket leave first; if none did it is refused (`tooManyTabs`).
- **In the page.** In a second tab Join here too stands beside Move to this device. It joins with the microphone and the camera
  off (`joinHereToo`). The user's own other tabs are not heard there until Hear this tab on their tile is pressed, or there
  would be an echo; a tab that comes after one that was heard is silent again. The bar *You are in a call* has the same choices
  on every other screen, and is not shown on the call's own, where the lobby has them, Leave too, nor on a page that has a
  lobby of its own for the call (`showLobby`).
- **What is told.** Where a participant has more than one answered browser leg, each of those in the view has `tab`, the first
  four digits of its id; else none has. The view is one for all of the user's tabs, so a page goes by its own leg and
  its own tab, and `myLegId` is for one that has no tab. People are shown as "John Doe · a3f2" (tiles, the people list,
  captions, hands, the stage), and the user's own other tab as "Your tab a3f2". Counts are of people. The terminal's list has
  a row for each tab too, and its Leave leaves with all of the user's, as it is none of them.
- **Leaving.** Leave leaves with that tab only, a direct call too. A host's removal closes every leg of the person, and so does
  their transfer of the call, their phones' too, whichever of them they asked for it from and whether that one is still there. The status "in a call" ends with the last leg. A move goes from the leg it names
  (`fromLegId`) and no other leaves; Hold is of one leg, and `onHold` of the person is true when all of theirs are held.
- **Two people.** Someone with two tabs in a direct call takes it off the direct path for good, and neither the video prompt
  nor another thing for a call of two is shown while either person has two.
- **Notices.** What a person answers to the notice of a recording or a kept transcript is their answer in all their tabs, and in
  one that joins later or takes the call from another ([The notice and consent](Call-Recording.md#the-notice-and-consent)).

## The call's flow

How a call starts and goes on in the page (plans/archive/Comms-Messaging.md §8.3 items 1 to 7, phase 4; the Android parts,
items 4's picture-in-picture, 5 and the native call screen, are later). The user guide is
[Comms, Calls](../tools/Comms.md#calls).

- **Start.** A room's header has Voice call and Video call (`Chat.qvue`; in the tray's Chat tab, its menu):
  `start#Call` with `video` false or true, and `requireE2ee` in an encrypted room. A direct room's call rings the
  person; a group room's starts a group call its members join (one going on is opened to join, `callActive`).
- **Where it shows.** On a phone's width `m-call` is full screen in its compact layout (`m-call-compact`): the other
  person's big avatar for voice, their video with the self view in a corner for video, and mute, speaker (the output,
  where the browser has `setSinkId`), video, flip (the next camera, else `facingMode`), add people and hang up. On a
  desktop (1024 px and wider) a call started or answered shows in the side panel at the right (`moqui.call.show`,
  `state.panel`, `m-call-dock`), the same layout; Calls/Call is its full size, with the grid. The header carries the
  call's E2EE label, `moqui.chat.e2eeLabel`'s call states (`call-encrypted`, `call-phone`, `call`).
- **Voice to video and back.** Video on adds the camera's track to the same connection (`addVideo`: a send-only
  transceiver, in simulcast layers through the media server, with the SFrame sender of an encrypted call) and
  renegotiates with `publish` source `camera`; video off stops the track and makes the transceiver inactive
  (`dropVideo`), with a `mute` frame saying the camera is off. In a call of two the other page sees the track come or
  go and asks, "Bob turned on video" with Turn on my video, or "turned off video" with Turn off my video: a prompt, not a
  new call. It asks only for a change the other person made: not in a leg's first seconds (a late joiner, the other's
  new leg after a move), not for their hold (the prompt waits a moment and looks again), and never in a group call.
- **Picture in picture.** `openPip`: a Document Picture-in-Picture window where the browser has one (the speaker's
  video, mute, video and leave, kept current from the store; Chrome's automatic one when the tab is left, through the
  Media Session action), else the call's screen is left for the floating LiveCall window in the page.
- **Move to this device.** A page of the user's where they are in a call elsewhere (their answered leg is `live`: its
  socket is open there) offers Move to this device. `move#Call` makes a new answered leg of the same participant
  (`movedFromLegId`), named in the push `moving`; the page joins it through the media server. When the media node notes
  its media connected (`note#MediaEvent` `connected`), the leg it moves from closes (`CerMoved`; another tab's stays), the push
  `legMoved` (with `fromLegIds`) stops the first page's media, and the media node's `ended` reaches it too. The other
  side's connection is untouched: it gets the new leg's tracks before the old ones go. A move that never connects is
  left (`leave#Call` with its `callLegId`), and the call goes on with the first leg. One move of a leg at a time: a new
  `move#Call` closes a move that has not connected (`CerCanceled`). A direct call ends when its person has no leg in it
  that connected or a socket holds: a move that never bound keeps nothing going. A call on the direct path stays on it
  (`directPath` allows a person two pages while one moves from the other, and no more): the new page binds direct and
  says `hello` to the other side's page, which makes a second connection to it while its first, to the old leg, goes
  on; the new leg's `connected` peer frame is its media event, the old leg closes, and the first connection goes. When
  the two do not connect (8 s, a failure), the call goes to the media server as any direct call does.
- **Call waiting.** A call that rings while the page is in one offers Hold and answer, End and answer, Decline and
  Decline with a message. Hold (`hold#OwnLeg`, the push `held`) puts the page's own leg on hold; only once the server
  has it on hold does the page send a `mute` frame and stop its media (a refused hold keeps the call, says so, and
  answers nothing). The leg stays in the call: the server keeps a held browser leg with no socket for 30 minutes
  (`HELD_KEEP_MS`), so a socket that reconnects or a page that reloads does not lose it, and the call's view marks it
  `held`, so a reloaded page shows it on hold again. The others see who put the call on hold. The held call's banner
  (in the dock, and inside the call on a phone, whose call covers the dock) has Swap (or Resume): the page first reads
  the held leg (one that ended or moved to another device is dropped, and the call here kept), then holds the call it
  is in, then joins the held leg again, which takes it off hold (`bind#Connection` clears `heldDate`, the push
  `resumed`). In the mobile app the page tells the host `held` (`call_state`), not `left`, so the native call stays.
  Decline with a message declines, then sends the text to the caller's direct room with the user (the call's own room
  for a direct call, else `createDirect`); an encrypted room's message is encrypted in the page, as every message
  there. A phone call has no such room: it is declined and the page says nothing was sent, and the ring bar offers no
  message for one.
- **A socket's bindings.** A page done with a call (it ended, its leg moved, the page joined another) sends `release`:
  its binding goes and its connection is released, with no leave. Joining another call while in one leaves the first.
  A socket keeps at most four bindings: past four the oldest goes for the new one (`notws/rtc.rs` `keep`), never a leg
  the join names in `keep` (the page's call on hold), rather than the page's next call being refused.
- **Terminal.** `CallTui` shows a person on hold; the rest needs the call's media or (a message to an encrypted room)
  its encryption, so it is the browser's.

## Voices in a place

People in a [place](../tools/Comms.md#voices-in-a-place) of a component hear each other without a call. Their sound goes over the same
UDP and ICE-TCP ports as the calls', and nothing else is shared: it has an engine of its own (`crates/moqui-rtc/src/voices.rs`) on a thread of its own
(`crates/moqui-host/src/rtc/place_voices.rs`), so **nothing of a call reaches it**. The engine has no way to take a voice out or to
put one in: no recording, captions, agent or phone leg, no video, no data channel, no relay to another node, and no row or event of it is
written.

- **One connection a page**, its line, which the page offers: one `m=audio` that is `sendonly`, for the microphone, and eight that are
  `recvonly`. Any other offer is refused before it is parsed. Opus alone, without RED; another voice on a line, or the microphone going on or off, changes no SDP.
- **Eight slots.** Of those a page may hear, the nearest who talk have one; who falls silent keeps it until another needs it. The page is told whose voice is on
  each before the first packet of it, and a slot that somebody else had within the last second is quiet for 200 ms between the two. The time stamps run on over the change.
- **It fails closed.** The rooms of the notification socket tell the engine all of who hears whom at each change and once a second. A frame goes on only when its
  speaker speaks, the listener hears the speaker, and the speaker lets the listener hear. A line that is not told of is closed; without word for three seconds nobody
  hears anybody, and after ten all lines are closed. Who listens is let in only once the speaker's page answered a ping sent after the card that says so.
- **The driver of the calls** hands on what is a line's, and what no leg takes. A STUN check names the connection it is for, so it goes there wherever it came
  from. Everything else goes by its address, which is that of whose check came from there **first**, a line or a leg, until none came for 30 seconds: nobody takes what
  another sends by a check of their own with a forged source. It protects no address that was forged before its owner's first check. A line keeps the eight addresses
  it was checked from last, and is closed after 512 checks from others. What waits for the thread is bounded; a voice that waited 60 ms is dropped, a datagram of a call never for one.
  A failure of the thread closes the lines, which come back, and leaves the calls.
- **Limits:** 150 packets a second of a line, 400 bytes a frame, SDP of 64 KiB, and the settings `room-voice-people` and `room-voice-lines`.
- **ICE:** each line has a TURN credential of its own, as a leg has, revoked at this server's TURN when the line ends.
- **Kept:** nothing. The log has at most "the voices of a place failed" with a code, and the one number, `moqui.rtc.voices.dropped`, counts datagrams.

What it takes, the engine on a thread of its own in a release build on an Apple M1 Pro that had other work, every line talking and sent eight voices, beside a call
of four that lost no frame in any of these:

| Lines | Of a core | Datagrams sent | |
| --- | --- | --- | --- |
| 50 | 36% | 21,000/s, 21 Mbit/s | |
| 100 | 59% | 42,000/s, 42 Mbit/s | |
| 150 | 82% | 63,000/s, 63 Mbit/s | |
| 200 | 97% | 80,000/s, 80 Mbit/s | as much as one core does: words come late, and are dropped |

It is a server where all talk at once: a line that is silent, or hears nobody, costs next to nothing. Linux was not measured.

## On a bad network

What keeps a call going on a mobile network (plans/archive/Comms-Messaging.md §8.3 items 8 to 14). The in-memory tests that
measured each part, and the browser suite, are under [Tests](#tests).

- **Audio.** Opus carries in-band FEC. RED (RFC 2198) is negotiated when the browser offers it, as current browsers do
  (`SfuConfig::red`): each frame goes again in the next packet, both ways, and the SFU recovers a frame lost on the way
  in before it forwards. At 10% loss 99% of the audio arrives, against 91% without. The page asks DTX of its Opus
  (`usedtx=1`), so silence goes as a packet every 400 ms. An end-to-end encrypted call leaves RED out of its offers (that of a page which
  joins to listen too, whose first offer sets it for every voice) and answers: its SFrame transform sees the RED payload whole, which neither the SFU nor the other page could take apart.
  Its FEC stays, inside each Opus frame.
- **No long hold on a lost packet.** The SFU forwards a leg's audio in order and waits at most 120 ms for a packet that
  is late (`SfuConfig::audio_reorder_wait`); before, a lost packet held the leg's audio for everyone for 15 packets
  (300 ms and more). A packet later than that is dropped, and the subscribers' browsers conceal it.
- **Video.** VP8 with NACK and RTX, and the simulcast layer from the TWCC estimate. Each audio track keeps 64 kbit/s of
  the estimate before video is shared out (Opus with its headers and RED's copy).
- **A lost path.** The page restarts ICE on the same connection, with no new join and no new ring: when the connection
  is disconnected for 1.5 s or fails, when the network changes (the browser's `online` and connection `change` events,
  and the Android app's `ConnectivityManager` callback, `moqui.call.networkChanged()`), and when nothing has come in for
  4 s on a connected path (a NAT that gave the page a new port; at most every 20 s). A restart that does not reconnect
  within 8 s joins again with the next generation. The SFU (ICE-lite) drops a peer that sends no binding request for
  15 s; the page's join after the network is back brings it back, within the leg's minute.
- **Keepalives.** The browser's ICE consent checks (every few seconds) and DTX's packets keep the UDP path; the
  notification socket is pinged every 10 s instead of 30 while it carries a call, so a mobile NAT keeps it.
- **What the user sees.** A quality icon in the call's header (`m-call-network`), from `getStats` every 2 s: the loss of
  what comes in, the round trip and the audio jitter give good, fair or poor. "Your network is weak" when the uplink is
  the cause (the other side reports losing what this page sends, or the browser holds its video down for bandwidth);
  "Reconnecting…" while the path is restarted or joined again. The tooltip has the numbers, the SFU's estimate and the
  path.

## The direct path

A one-to-one call of two users of this server goes peer to peer when it can (decided 2026-11-16, plans/archive/Comms-Messaging.md
§8.3 item 15). The call's view says so (`direct`, `Calls.js` `directPath`): a direct call (a direct room's call of two),
every answered leg a browser's, two users of this server, neither of whom has **Always relay my calls** on (Settings,
Calls; the user preference `CALL_ALWAYS_RELAY`, `get#CallPreferences` and `set#CallPreferences`), no recording or
captions going on, and `calls@direct-path` not `false`. A guest, a phone, a desk phone that answers, or a third person
rung in keeps the call on the media server.

1. The page sends `{rtc: 'join', direct: true}` (no offer). `bind#Connection` with `direct` claims the leg's generation
   as for any join, or refuses (`notDirect`) when the call is not on the direct path; the binding's media node is the
   call's, so both pages' signaling meets there. The media node keeps the leg's route and makes no SFU peer.
2. Each page says `hello` to the other's leg (`{rtc: 'peer', to, kind}`); only a direct binding sends `peer` frames, and
   the media node passes each to the other direct leg of the room only, with just what its kind carries (`hello`,
   `ready`, `offer` and `answer` with their SDP, `candidate`, `connected`, `relay`), 60 at once and 20 a second. The page
   with the lower leg id offers; the two negotiate as perfect negotiation does. ICE uses the STUN of the call's TURN
   servers (the TURN servers relay only to media servers), so each page has its public address.
3. When they do not connect within 8 s of the other page being in the call (it answered, or said hello), the connection
   fails after a restart, or a third person, a recording, captions or a screen share comes, the page moves the call to
   the media server (a `join` with its offer, the next generation) and tells the other (`relay`), which follows. A
   browser leg of a direct call that binds through the media server, for whatever reason (a timeout, a reload, another
   device, an older page), moves the call for good: `CallSession.relayedDate`, and a pushed view with `direct` false, so
   the other page follows and a page that joins again goes to the media server. A `peer` frame to a leg on the media
   server is answered with a `relay` for it.
4. `mute`, `hand` and `reaction` reach the other page through the media node as on the SFU path; recording and
   captions notices reach a direct leg too, which is how its page learns to move.

**Encryption.** An encrypted call stays encrypted on either path: the same SFrame transforms and keys
([Encrypted calls](#encrypted-calls)), each track decrypted with the keys of the other leg. A move to the media server is
a new connection generation, so the keys rotate as for any reconnect, and the label stays.

**What the other side sees.** On the direct path each page learns the other's network addresses (its local and public
ones) from the ICE candidates. Always relay my calls keeps the user's calls off it, for all their devices, from their
next call.

## Guests by link

A call link (Calls, Call links; `create#CallLink`) is `/call/<token>`, a page in the public shell for a person with no
account (`basic-comms` `CallGuest.xml`, the `call` token route). The token is shown once, and only its hash is kept.

1. The guest gives a name. `join#AsGuest` opens the link's meeting, starting one when none is going. The guest is a
   participant with no login and a guest leg. With a lobby, they wait until someone in the call lets them in (Let in,
   Turn away); a link set to "straight in" admits them at once, until someone in that meeting removes a guest or turns
   one away: a guest is known only by the name they give, so from then on every new guest of the meeting waits to be let
   in.
   A link made in a room leads into the call the room has, whoever began it, while the link's owner may post there. In a call
   the link did not open its guests wait in the lobby, also by a link set to "straight in", unless the link's owner is in the
   call; those in it let them in, and the link's owner from outside too. Beside a direct call, which is of its two people,
   and a phone call the link has a meeting of its own, and so it has in a room whose calls are for its members alone
   ([A room's meeting](#a-rooms-meeting)).
2. The guest's page gets a credential that lasts 4 hours. It sends the credential in the first frame of its own socket,
   `/callws`, never in a URL. That socket takes only the rtc frames of the guest's own call and leg: no topics, no
   notifications, nothing of the room or its history.
3. Revoking the link, or removing or denying the guest, ends the credential and closes the guest's legs. The socket
   checks the credential every 30 seconds and closes when it no longer works.

A link takes no one, and its guests' credentials do not work, while its owner's account is disabled or past its end date;
they work again once the account is open, until the link expires.

The link's owner opens its meeting from Calls (Open) as its host; the call the link's room has already they join as any
member does, and it keeps its hosts. A link that must be encrypted opens no call that is not (`callNotEncrypted`). When
the owner leaves the room or is taken out of it, the guests of their links leave the room's call with them; a meeting
the link opened goes on, no more the room's. A meeting nobody is in or waiting for ends after two minutes.

## Recording

A call's host can record it when `calls/recording@enabled` is on: each track as sent (Opus in Ogg, VP8 in WebM) and the
mixed audio, made on the media node, with a notice to every leg and the `rtc` frame `recording`; a phone leg hears it
as a prompt ([SIP, Notices](SIP.md#notices)). See [Call recording](Call-Recording.md).

## Captions

Live captions are off unless `calls/captions@enabled` is `true`, and they need a speech to text provider: a model bound
to the `transcribe-live` feature, else to `transcribe`, set up as for the Assist drawer's dictation
([Assist](../ai/Assist.md)). The model is on an OpenAI-compatible endpoint (`POST /v1/audio/transcriptions`, such as a
local Whisper server or a hosted one) or on the built-in engine's `local` endpoint, in the server's own process
([Machine-Learning](../../plans/archive/Machine-Learning.md) §2.2; a build without the `ml` feature answers "not built in" for it).
`start#Captions` asks `get#SpeechProvider` about `transcribe-live`, and the notice names the provider it finds.

| Property | Default | |
| --- | --- | --- |
| `calls/captions@enabled` | `false` | The switch: the CC button shows only when it is `true` |
| `calls/captions@chunk-seconds` | `5` | The longest chunk of one speaker's audio sent at once; a pause of 0.6 s ends one sooner |
| `calls/captions@queue` | `6` | Chunks waiting for the provider; past this the oldest is dropped and shown as a gap |
| `calls/captions@workers` | `2` | Chunks of one call transcribed at once, on the service pool; all calls on a node together use at most half its workers |
| `calls/captions@timeout-seconds` | `20` | How long one chunk may take |
| `calls/captions@language` | empty | An ISO 639-1 code; empty lets the model tell |
| `calls/captions@store` | `false` | `true` keeps each caption as a `CallTranscript` row; by default nothing is kept |
| `calls/captions@prompt-audio` | empty | A WAV file a phone leg hears after the captions tones ([SIP, Notices](SIP.md#notices)) |

How they work:

1. Someone in the call presses CC: `start#Captions` (`org.moqui.call.CallCaptionServices`, `CallCaptions.js`). It
   refuses with a reason code when the switch is off (`captionsOff`), the user is not in the call (`notFound`, as for a
   call that does not exist), the user is a person from outside (`EXTERNAL_USER`, `notAllowed`: they read captions others
   turned on), someone in the call is a [guarded account](../ai/Guarded-Accounts.md) (`guardedInCall`; when one joins, captions
   that are on stop), the call ended (`callEnded`), its media is end-to-end encrypted (`encrypted`: the server
   cannot hear it, and captions never downgrade it), or no provider is set up (`noProvider`). It keeps the state in
   `CallCaptions` and tells the media node (`send#MediaControl`, `startCaptions`).
2. The media node (`crates/moqui-host/src/rtc/captions.rs`) takes the call's audio through a tap and decodes it on a
   thread of its own, never the media thread. Each speaker's audio is gated by its level (−50 dBov; the gate is
   `rtc/voice.rs`, shared with the built-in speech worker of voice agents,
   [Call-Agent](Call-Agent.md#the-built-in-worker)), cut at a pause or the longest chunk (a chunk after a quiet stretch
   starts with its last 200 ms, so a soft first sound is not cut off), resampled to 16 kHz and sent
   as WAV to the provider (`moqui_core::llm_hooks::transcribe`, through `moqui-llm`). The call counts against the quota of the user who turned captions on, and each is an `LlmCall`.
3. Every leg gets the notice, `{rtc: 'captions', state: 'on', provider, local}`, which names who hears the audio; a leg
   that joins later gets it when it joins, a guest's too. A phone leg hears it as a prompt, when captions turn on or when
   it answers while they are on ([SIP, Notices](SIP.md#notices)). Each notice is logged for its leg, as the recording's
   is: a `CallCaptionsNotice` row each time captions turn on for every leg then in the call, and for a leg that binds or
   answers while they are on (`note#CaptionsLeg`), with the method (`CnmWeb` or `CnmVoice`), the time and the provider
   it named. Captions go to every leg in the order they were spoken:
   `{rtc: 'caption', leg, participant, name, seq, text}`.
4. A slow provider never holds the call up. When the queue is full the oldest waiting chunk is dropped and its place
   goes out as `{rtc: 'caption', leg, seq, gap: true}`. A provider error or timeout goes out once as
   `{rtc: 'captions', state: 'unavailable', reason}`, a code only (the provider's message is in the log); the call and its media go on, and the next caption that
   works brings them back.
5. Anyone in the call turns them off (`stop#Captions`, `{rtc: 'captions', state: 'off'}`). They also end with the call.
6. A voice agent's leg (`CltAgent`, [Call-Agent](Call-Agent.md)) is never sent to speech to text: the server has its
   words. Each `say` it plays is that leg's caption, with its text, when its audio starts on the leg's played clock (a
   say cleared before it plays has none), and is stored as the others are with `calls/captions@store`.

**Assist in calls** ([Assist, Assist in calls](../ai/Assist.md#assist-in-calls), plans/archive/Machine-Learning.md §2.8)
listens through the captions. A host turns it on (`start#CallAssist`, the Assist button beside CC), which turns the
captions on too; the notice then carries `assist: true` and the browser adds that Assist is listening to the captions'
notice, which names the provider that hears what people say. Turned on while captions are on, every leg is told again. A
phone hears Assist's own prompt (three rising tones, then `calls/assist@prompt-audio` or `prompt-text`), after the
captions' prompt when the captions came on with it, and so does a phone that answers while Assist listens; the notice's
row logs the prompts played (`phonePrompts`). While it listens, each leg's captions are joined until a chunk that ended at a
pause (a chunk cut at `chunk-seconds` goes on). After a cut, a pause with nothing more said, or too little for a chunk,
still ends it (the chunker sends an end with no audio, which goes out in order with no caption), an empty caption ends
it as its chunk did, a chunk the provider failed on lets it go as a gap does, and it ends by time 1.6 s (the pause and a
second) after its last caption when the leg has nothing open or waiting. What the leg said goes to `hear#CallAssist`
one at a time in order, on a thread of the call's own (16 may wait; past that one is dropped, logged as a warning),
which decides whether it is a director's request; the name said alone opens a ten-second window for that leg's next
words, kept as a `CallAssistNamed` row. One member of the cluster hears a call (`CallCaptions.assistNodeId`): what an
edge node's link brings to another member is sent there ([Assist, One node hears a call](../ai/Assist.md#assist-in-calls)). `stop#CallAssist` (a host) stops it and leaves the captions on;
`stop#Captions` stops both; Assist's leg leaving the call stops Assist. It is refused in an end-to-end encrypted call, as captions are, and needs a
chat room (`noRoom`) and a voice (`calls/agent@url`, `noVoice`).

**A kept transcript** ([Call recording, Transcripts](Call-Recording.md#transcripts), plans/archive/Machine-Learning.md
§2.9). A host turns on Keep a transcript (`start#CallTranscript`), or the room keeps one from its start: the captions
come on, and while every current leg allows it the media node keeps each caption (`startCaptions` with `keep`). Each
caption is the transcript's only when `store#CallTranscript` finds that its leg allows it now (noticed, not withdrawn,
not waiting for its acknowledgement), which holds a node that missed a `keep: false` too; `calls/captions@store` keeps
the others as no transcript's (the node says so, `captionsStore`), and without it they are not kept. The notice carries
`transcript` (that the call's hosts keep it and which host turned it on, whether each leg acknowledges, and whether it
waits,
`pauseReason` `ack` or `withdrawn`), with the notice and consent of a recording: `calls/transcript@ack-required`,
Acknowledge and Withdraw consent (`ack#TranscriptNotice`, `withdraw#TranscriptConsent`, a withdrawal holding for the
person's later legs), a phone's tone and its key 1. It is refused in an end-to-end encrypted call.

Transcription for other server code is `org.moqui.call.SpeechServices.transcribe#Audio` (internal): voicemail (V2), a
recording's transcript (with `turns`: the audio cut into stretches of speech, each with its time) and a file's use the
same seam, and `CallTranscript` holds their text too; a recording's transcripts are deleted with it.

## Encrypted calls

A call can be end-to-end encrypted (W8; plans/archive/Comms-Framework.md §6.4, D-W3): each browser encrypts the frames it sends
with SFrame (RFC 9605), with keys the server never has, and the SFU forwards them as they are. The user guide is
[Comms, End-to-end encrypted calls](../tools/Comms.md#encrypted-calls).

- **Browser:** `js/WebrootSFrame.js` (SFrame on WebCrypto, page and worker), `js/WebrootSFrameWorker.js` (the
  `RTCRtpScriptTransform` worker), `js/WebrootCallKeys.js` (`moqui.callKeys`, the call-key protocol), used by
  `WebrootCall.js`. No WebAssembly: HKDF, AES-GCM, AES-CTR and HMAC are WebCrypto's.
- **Services:** `Calls.js` (the policy and the roster), `register#CallDevice`, `set#RoomCallEncryption`; the keys travel
  over [Chat keys](Chat-Keys.md) (C7 core).

**In the desktop client** ([Desktop-Client](../ui/Desktop-Client.md#calls)), the shell owns the account's calls, as it
owns its crypto device, so each call has one owner of its media: it rings (a native notification when its window is not
seen) and shows the call, and an encrypted call's keys go over its device. Its CSP allows one worker, the staged SFrame
transform (`worker-src`, answered with its own policy), and no new connect or media sources. An app window rings
silently and opens a call in the shell; `moqui.callKeys.prepare` there refuses with `elsewhere`, so an encrypted call
still fails closed rather than joining without keys.

### The policy

`CallSession.encryptionMode` is one of the enumeration `CallEncryptionMode` (by enumCode): `dtls-srtp`, hop by hop
through the SFU (every call before W8, and any call not asked to be more), or `e2ee-sframe`. Any other value is treated
as end to end, never as plain.

- **Asking for it.** `start#Call` with `requireE2ee` (New call, End-to-end encrypted); an encrypted room
  (`ChatRoom.encrypted`, a direct one too), for every call of the room and the links made for it, with nothing to ask
  ([Comms-Messaging §6.1](../../plans/archive/Comms-Messaging.md#61-rules) rule 4); a room whose owner or moderator set
  `ChatRoom.callE2eeRequired` (`set#RoomCallEncryption`; Room settings in Chat), for every call of the room and the
  links made for it. In an encrypted room the setting shows on and fixed, and `set#RoomCallEncryption` refuses to turn
  it off (`notAllowed`); it refuses a direct room too, whose caller chooses per call in a plain one; a call link with `requireE2ee` (`CallLink.e2eeRequired`), for its meetings. Call back from History
  of an encrypted call (`find#Calls` `e2ee`) asks for it again.
- **No downgrade.** The mode is set at the start and nothing lowers it. A room's call going on that is not encrypted is
  refused to a start that asks for encryption, or in a room whose policy asks for it (`callNotEncrypted`), never
  answered in its place. A browser drops a frame that does not decrypt instead of playing it, sends nothing before it
  has a key, and opens no media for an encrypted call it has no keys for (a call it was moved to).
- **Who can take part.** A browser leg answers or joins (`answer#Call`, `join#Call`) only when it says it has
  `RTCRtpScriptTransform` (`scriptTransform`) and names a crypto device of its user (`cryptoDeviceId`: a `ChatDevice`
  with its keys uploaded, not revoked); else `unsupportedClient` or `noCryptoDevice`, and the call rings on for the
  user's other tabs. A call started from a form (Calls, New call) or a link's meeting opened from Calls names the
  device before its media (`register#CallDevice`, which the page calls). `bind#Connection` refuses a leg of an encrypted
  call that has no device (`noCryptoDevice`), and any guest or phone leg. The page itself checks first and shows why it
  cannot join (current Chrome, Edge, Firefox and Safari have `RTCRtpScriptTransform`).
- **Refused in an encrypted call:** recording (`start#Recording`: `encrypted`, said before the recording policy; Record
  is not shown), captions (`encrypted`), a phone number (`add#CallParticipant`: `encrypted`, before the number is looked
  at; `addPhoneLeg`), desk and soft phones (`ring#SipDevices`: `encrypted`, and `start#Call` does not ring them), the
  numbers of a handling plan or a user's mobile (`ringStep` drops them, logged), guests (`join#AsGuest`:
  `encryptedNoGuests`; the guest page says so from the token's route context), and merging with any call
  (`merge#Calls`: `encrypted`, two encrypted calls too, since their keys and rosters are each their own). The terminal
  twin shows the mode and no Answer.

### The roster and the keys

The call's view (`get#Call` and every push) carries `encryptionMode` and `e2ee`, and for each leg of an encrypted call
its `deviceId`, `keyIndex` (the leg's number in the call, given when it names its device) and `keyGeneration` (its
connection generation). A device named, a leg bound again (a reconnect or a reload) or a leg gone pushes the new view
(`{kind: 'call', action: 'rekey'}`, or the action of the change). The roster is the answered browser legs with a device,
and the mobile app's screen legs (`CltScreen`), which are their page's device's with a key index of their own: the page
makes and sends their keys as it does its own (`moqui.callKeys.addSender`) and hands them to the app, which seals the
frames in the same layout (docs/ui/Mobile-Client.md, Sharing the screen in a call).

1. **A key per sender.** Each page makes a random 16-byte SFrame base key for its leg, per call and epoch. Its KID is
   `keyIndex * 65536 + epoch`; the counter is one per sender across its tracks and layers. The cipher suite is
   AES_128_GCM_SHA256_128 (0x0004): HKDF-SHA-256 for the key and salt, AES-128-GCM with a 16-byte tag.
2. **Sent over Olm.** The page sends the key to every other device on the roster as the to-device event
   `io.moqui.call.key` (`{callSessionId, callLegId, kid, epoch, suite, key}`) through `moqui.crypto.sendToDevices`: Olm
   between devices, never a chat room's Megolm session. The server queues and passes on only the ciphertext
   ([Chat keys](Chat-Keys.md); reach: users who share a live call).
3. **Taken only from the right device.** A page installs a key only when it comes from the device the roster names for
   its leg (`senderUserId` and `senderDeviceId` from Olm, which the server cannot forge) and its KID carries that leg's
   key index, and no other leg of the roster has that key index; one that comes before the roster shows the leg waits up
   to 15 seconds. A track is decrypted only with the keys of the leg it comes from (its stream id), each counter once (a
   replay window of 1024 per track and key), and each leg's last four epochs are kept; a leg given another device or key
   index loses the keys it had. A sender sends only with keys it made itself, kept apart from the keys that came in, so
   a roster that gives two legs one key index cannot make two senders share a key and its nonces.
4. **Rotation.** Any change of the roster (a join, a leave or removal, a revoked device, whose legs leave, or a
   reconnect, a new `keyGeneration`) makes each sender a new key and epoch, sent to the new roster. A sender moves to
   the new key a second after sending it, so the others have it first; its first key it uses at once. Who left does not
   get the new key, so cannot read what is said after; rotation cannot take back a key a leg already had.

**The frame.** Opus is encrypted whole. A VP8 frame keeps its payload header in the clear, 10 bytes of a keyframe (the
frame tag, the start code and the size) and 3 of others, as other SFrame-over-SFU deployments do, so the SFU's keyframe
detection, simulcast layers and the W7 relay work unchanged; those bytes are SFrame metadata, authenticated with the
frame. A frame is `clear bytes || SFrame header || ciphertext || tag`, the layout of the `sframe` crate's frames with
metadata.

**Tabs of one browser.** The keys travel over the user's crypto device, whose store one tab of a browser holds at a time; the
others ask that tab ([Chat keys](Chat-Keys.md#devices); `busy` when it does not answer, and then the call is not joined).
Two tabs of a browser in one call share the device, and nothing is sent by Olm to the own device. So a page gives each new
key to the user's other tabs in the browser, while the roster has a leg of one on its device: `moqui.crypto.tellTabs`,
over the `BroadcastChannel` those tabs share for the device. Nothing of it goes to the server. The other tab takes it by the
rules of point 3: the leg is this user's, on this device, and the KID has its key index. The channel's name has the user, the
device and a tag of the store's key, which the server gives to that user alone, so a page of another account in the
same browser profile does not know the name. Nothing is stored: a tab has a call's keys in memory while it is in the call.
What stays is what was there before: script that runs in a page of the user reaches the keys, and a page left open in the
call keeps them after another account signed in in the profile, until it is closed or its socket ends.

**What the server still sees.** RTP headers and their extensions (the audio level, for the active speaker), frame sizes
and timing, the clear VP8 bytes, the SFrame header, and who is in the call with which device. The roster is the server's:
a server that put a device of a user in the call on it would get that leg's keys. Devices are not verified yet (emoji and
QR verification and cross-signing are a later C7 pass), so the participants list shows each device as unverified.

## Cluster

A call's media lives on one node, `CallSession.mediaNodeId`, chosen at start among the live `CallMediaNode` rows. A frame
from a page on another node goes to that node only, on the cluster's `rtc-signal` topic (`moqui_core::cluster::send_to`),
and the replies come back the same way. A media node that stops registering (20-second heartbeat) ends its calls with
the reason "media server lost"; the users start a new call. There is no seamless failover.

### Cascading media nodes

With `media-server@cascade-enabled` (off by default; set it on every node) a call spans media nodes (W7):

- **Where a leg's media goes.** As a leg binds (`bind#Connection`), its media goes to the node of its own signaling
  socket when that node is a live media node that is not draining, else to the call's node. `CallLeg.mediaNodeId` keeps
  it, and the answer names both nodes. A phone (SIP) leg's media is on its SIP engine's node: a desk phone registered
  with another node rings there, and a merged call's phones stay on their node.
- **The relay link.** A leg node, the node of a leg's socket holding that leg's media, links the call's room to the
  call's node (the origin): one str0m peer on each side per room, on the two nodes' media sockets. The origin is
  ICE-lite, as it is to browsers; the leg node is full ICE, the controlling side, and makes the first offer. The offers
  and answers go on `rtc-signal` (kind `relay`), with a link id that a new link replaces.
- **What crosses.** Each side sends the other every track of the room it has that did not come from that side, so the
  origin sees every leg (recording, captions and the SIP mix are there) and each leg node every leg. A video track
  crosses a link once, in its simulcast layers up to the highest layer any subscriber behind the link wants; each
  subscriber then gets its own layer as on one node. With no one wanting it, no video crosses. A room recorded at the
  origin wants the high layer of the leg nodes' tracks; the mixer and captions take only audio and bring no video
  across.
- **Room frames.** The notices (recording, captions), `participant`, the relayed `mute`, `hand` and `reaction`, and the
  captions' lines go to the room's other nodes too (kind `roomFrame`); the origin passes a leg node's on to the others.
  Each node keeps which legs are connected and tells a leg that joins later of each (`participant`, `connected: true`);
  a leg node also asks the origin (`participantQuery`, answered by `participantState`), since a leg that connected
  there before the room was linked was told only to the nodes the room had then. With each leg connected a later one is told
  what that leg last said of itself, its `mute` and its raised hand, and everyone is told again of a leg that comes back;
  what a leg said is kept until it leaves the call, and on a leg node, of another node's leg, only while it hears of that leg
  (what changes while the link is down is not told there). A node keeps with each leg the node
  that told of it, and a leg node tells the origin of its own connected legs as their link comes up. Each node works out
  the active speaker itself, since it hears every leg.
- **Raised hands.** The call's media node numbers the hands in the order they go up (`{rtc: 'hand', from, callLegId, raised,
  handOrder}`), from 1: a hand keeps its number while it is up, one raised again is the last, and no number is given twice in
  a call, so every page has the same order. A leg node asks it and tells its legs what it answered. The page whose hand it is
  gets the same frame without `from`, also as it comes back with its hand up.
- **Limits.** At most 8 links a room and 64 a node (`SfuConfig`). Past them the origin refuses the link explicitly
  (`tooManyRelays`): the leg node's legs get `mediaLost` and, as they reconnect, bind to the call's node
  (`CallLeg.mediaNodePinned`).
- **Losses.** The origin lost ends the call ("media server lost"), as before. A leg node lost ends only its legs, with
  the same reason (`expire#Calls`). A link lost (its ICE or DTLS failed) is fenced at both ends: the leg node's legs get
  `mediaLost`, reconnect, and the leg node links again with a new link; a room with phone legs on the leg node links
  again at once. Whatever ended a link, each end takes the legs it heard of over it off the connected ones and tells its
  legs and other nodes (`participant`, `connected: false`), so a leg that joins then is not told of them; each is told of
  again as its media reconnects. A link that does not connect within 10 seconds (`unreachable`: its offer or answer was lost, or the
  nodes do not reach each other's media ports) is handled as a refused one: the leg node's browsers go back to the
  call's node. Phone legs on such a leg node cannot move and are logged as cut off.
- **Late messages.** A room that ended on a node takes no new link there: a leg node's late offer gets a `Close`
  (`ended`), and a late `link` control or leg does not open it. A leg node never takes a new link of a room from that
  room's origin. Each node keeps these for 10 minutes; a call's id is never used again.
- **Calls across nodes merge** (`merge#Calls`): without cascading they are refused (`differentNodes`).

The relay link uses the media ports of both nodes (`media-server@port`): the leg node sends from its port to the origin's
public address, so the nodes must reach each other's media port. Two nodes have as many links as rooms they share, all on
those two ports, so each datagram of a link starts with a byte that nothing else on the port has (0xF0) and the link's id
(8 bytes): it goes to that link, and never by its address to another or to a leg. It carries no TCP or TURN fallback and does not share
out a bandwidth estimate: the link between servers is not a browser's last mile.

The choice of one peer per room and leg node, beside one peer for every pair of legs or a single link per node pair:
it keeps a track to one copy per node, uses the same str0m code and ICE as the browser legs (so no second transport),
and a room ends its own link. A link per node pair carrying many rooms would save ICE and DTLS handshakes but needs its
own multiplexing of rooms; that waits for a measured need.

### The edge node as media node

A local node behind NAT with an edge node ([Edge-Node](../../plans/archive/Edge-Node.md) §5.4) has its calls' media on the edge
node, which browsers and phones outside and in the office reach at its fixed address. The two share no database, so
the edge node is not a member of the local node's cluster:

- **Its row.** The edge node registers no `CallMediaNode` row (it has no call state). Its link Hello names its media
  address and TURN URLs, and the local node keeps its row from the link: written as the link comes up and every 15
  seconds while it lasts (`edgeLinked` Y), so a link down past the media nodes' grace (60 seconds) ends its calls with
  "media server lost", and unpairing removes it. New calls prefer that row to the local node's own media node, if it has
  one (office calls go through the edge node too; plans decision 6).
- **Turning it off.** The Edge Node wizard's calls area (System › Edge Node, Discover) sets `edge/node@calls-enabled` in the
  local node's `runtime/.env`. While it is `false` the link keeps the row as draining: new calls go to the local node's
  own media nodes (none, and calls are unavailable), and calls already on the edge node go on, as the row stays live.
  Unpairing removes the setting. The wizard's Test checks the row is live and first, and allocates on the edge node's
  TURN with a credential `make#IceServers` gave ([TURN](TURN.md#on-an-edge-node)).
- **Signaling.** The browsers' sockets stay on the local node (through web access from outside). A frame, reply or
  control for the edge node's instance id goes over the link (`Link.Signal` up, `LocalLink.Signal` down, one ordered
  stream each way per link) instead of the cluster's sender: `moqui_core::edge::signal`, the seam in
  `cluster::send_to`. As the cluster's direct send it is one try from a bounded queue (1,024), `overloaded` when full.
- **The edge node's services.** Its media events (`note#MediaEvent`), the end of a voice agent's leg (`leave#AgentLeg`)
  and its captions' reads, writes and transcription (`CallCaptionServices.get#CaptionSpeaker`, `store#CallTranscript`,
  `transcribe#CaptionAudio`, the audio chunk as base64) are delegated to the local node, which has the call state and the agent runtime's quota; its recordings are
  queued ([Call-Recording](Call-Recording.md)). With the link down they fail at once as "local node offline", and
  the media goes on.
- **TURN** runs on the edge node; the local node signs its credentials with its pairing's secret, which the edge node
  derives from its own and hands it, and names its pairing in each username, so revoking a pairing ends its TURN
  access ([TURN](TURN.md#on-an-edge-node)).
- **Several local nodes** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.1, E16): rooms are keyed by node and call, so
  each local node's calls keep apart on one media node, and each has its own TURN secret. A local node has at most
  `edge@call-legs-per-pairing` legs there at once (200; 0 for no cap): a leg past it is refused (`rtcError`).
- **An edge cluster** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.6, E18): each member is a media node of its own,
  with its own `media-server@public-address` and TURN. The local node keeps a `CallMediaNode` row for each, written by the
  replication sender of a clustered local node from its link to that member, and keeps each member's TURN secret (the
  same for all, as they share `media-server/turn-server@auth-secret` and the pairing row). A call's legs are all on the member its call
  chose, and its signaling goes over the link to that member. Cascading between edge members is later work.
- **Not through a front node** ([Edge-Node2](../../plans/archive/Edge-Node2.md) §4.7, E19): a front node is no media node and
  takes no call signaling, so a front pairing keeps no `CallMediaNode` row. Before an edge cluster
  ([Run-Deploy, Full stack](../Run-Deploy.md#full-stack)) the edge members' `media-server@public-address` and media ports are
  their own; a local cluster behind a front alone has its own media nodes.
- **An all-in-one node** ([Run-Deploy](../Run-Deploy.md#an-all-in-one-node)) registers its own `CallMediaNode` for its
  own calls and is also the local node's media node. Rooms of the local node's calls are keyed by node and call, and
  the link stamps the sending node (`linkNode`) on each message, so the two sides' calls never meet. Recordings and
  captions go to the room's owner.

- **Only the edge node's own messages.** The local node delivers from the link only the media driver's replies, and
  only to a socket that bound that leg of that call with its media on the edge node; the edge node takes from the
  local node only frames whose replies go back to it, and media controls. Run as the link's delegate user, each
  delegated or queued service refuses a call whose media is not on the edge node.
- **Pinned, alone, not cascaded.** Pairing pins the edge node's link key, and its instance id (`edge/node@id`) is
  learned on a link with that key: the members of an edge cluster each, all with the one key (plans/archive/Edge-Node2.md
  §4.6); a link naming this node's own id or a cluster member's is refused. A call on the edge node does not cascade (`media-server@cascade-enabled`
  leaves its legs there).
- **A clustered local node.** Only the member that holds the link has the route to the edge node. A frame or control
  for the edge node on another member is refused ("the edge link to .. is down"; a browser's frame gets `unavailable`),
  so a call with media on the edge node works only for sockets on the link's member. Put the local node's web access
  (and its load balancer) on that member, or run one local member; relaying through the link's member is later work.
- **A restart.** The edge node's Hello names when its media socket started, which the local node keeps as the row's
  `startedDate`: a recording that began before an edge node restart is failed by `expire#Recordings`, as on any media
  node.

Settings: `media-server@enabled`, `media-server@host` 0.0.0.0, `media-server@public-address` and `media-server/turn-server@enabled`
on the edge node (`conf/edge/MoquiEdgeConf.xml` sets all but the address, on the default ports); nothing on the local node,
which needs no call media of its own. W7 cascading
between the edge node and a local media node is later work.

## Tests

- `cargo test -p moqui-host --test it edge_call`: an outside browser stand-in relayed by the edge node's TURN and an
  office one on UDP in one call, both signaling on the local node's `/notws`, the edge node in a child process: the edge
  node's row kept from the link, the answer from its media socket, media both ways, the media events noted on the local
  node, and a recording made on the edge node whose segments reach the local node. About 6 seconds.
- `cargo test -p moqui-rtc`: the media gate on an in-memory network with simulated time. It covers two and five parties,
  simulcast layers following the bandwidth estimate, audio only below the floor, renegotiation both ways and glare, ICE
  restart, ICE-TCP, generations, media taken out and put in, and whose the datagrams from an address are
  (`sfu::address_tests`: checks with a forged source, a phone that moves, too many addresses).
- `cargo test -p moqui-rtc --lib voices`, `cargo test -p moqui-host --lib -- room:: place_voices` and `cargo test -p moqui-host --test it notws_room`: the voices of a
  place: who is sent whose on the in-memory network, who may sound where, and two pages that talk over a real server until one blocks the other.
- `cargo test -p moqui-host --test it rtc::`: a direct call on a real server, with str0m peers on loopback UDP signaling
  through `/notws`, a later one told who is muted and whose hand is up, and the push of a room's call; and a guest on
  `/callws`: a bad credential refused, media both ways, another leg's frames refused, and revoking the link ending it.
- `cargo test -p moqui-host --lib rtc::driver`: the frames of a room by themselves: who is told of whom, and the order of the
  raised hands, with a leg node too.
- `./moq test framework --spec Calls`: the call state machine; a room's meeting, two who walk in at once, that it rings
  nobody, and who is told of it; and the node of a leg with cascading on: its signaling
  node, the call's node when that is no media node or its relay was refused, and a leg node lost ending only its legs.
  `--spec Transfer` merges calls on two nodes, and refuses a transfer, an add and a call to a user a `call-target`
  provider keeps out (the example gallery's); `--spec SipDevice` rings a phone registered with another node.
  `./moq test mr-boss --spec CallTarget`: IronStone's provider, another organization's user refused with the same calls
  that reach a user of a shared party. `--spec CallCaptions` logs the captions notice per leg, a late joiner's too.
- `cargo test -p moqui-rtc sfu::relay_tests`: two SFUs on the in-memory network: media both ways over one link, many
  rooms linked between the same two nodes, a link taking only its own datagrams, a track
  crossing once in the layers up to the highest wanted (a layer change at the leg node, nothing wanted), a leg node's
  tracks reaching the origin's taps in every layer, the caps refusing a link, a lost link reported and replaced (an old
  link's message dropped), the link closed when the leg node's last leg leaves or the room ends, an audio-only tap
  bringing no video across, late links of an ended room fenced at both ends, and a link that never connects dropped as
  unreachable.
- `cargo test -p moqui-host --test it rtc::cascade`: two servers of one cluster on one test database, the second in a
  child process of the test binary (the media driver and the socket bindings are process globals, and its loss is a real
  kill): media both ways between a leg on each, another call on the same two nodes meanwhile, their hands in one order, a layer change at the leg node, and the leg node lost ending only its
  leg.
- `cargo test -p moqui-host --lib rtc::captions`: captions with a fake transcriber on simulated time: speaker and chunk
  order with answers out of order, a timeout, backpressure with its gap, silence making nothing, and a provider that
  hangs while the frames keep flowing. `cargo test -p moqui-llm --lib speech`: the transcription call against a fake
  endpoint. `./moq test framework --spec CallCaptions`: the policy switch, someone not in the call, an encrypted call,
  and turning captions on and off.
- `./moq test basic-comms --spec BasicCommsCalls`: the screens' transitions through both mounts, an encrypted call's
  answer and its terminal twin (a person on hold too); Move to this device and hold refused to someone not in the call.
- `./moq test framework --spec Calls`: Move to this device (a second leg, the first leaving once it connects; a move
  left before it connects keeps the call) and a user's own leg on hold, back when it binds again.
  `./moq test-client webroot --offline --spec WebrootCall`: the side panel or the call screen, the voice-to-video
  prompt, the move's offer and push, and a declined call's quick text (sealed in an encrypted room).
  `cargo test -p moqui-host --lib notws::rtc`: a socket keeps its newest bindings, and the page's held call's.
- `./moq test framework --spec Calls`: the tabs of one user (a leg each, four at most, one that lost its socket giving way; no
  leg of another tab bound; four digits told, and only of two; the direct path left; leaving, holding and moving one; a removal
  of both), `Transfer` and `CallQueue`: who transfers leaves with both, and an agent's wrap-up starts with the last, and
  `CallRecording`, `CallTranscript`: one answer to the notice for both. `WebrootCall`: the names, the sound, the people list, the
  call of two, which leg is this tab's, the bar and the lobby, the keys between tabs, and a join given up.
- `./moq accept basic-comms --spec CallTabs` (acceptance): a user in two tabs and another person: both tiles there, each its own
  microphone and hand, a reload that keeps its leg, and one tab leaving while the other stays; and two tabs of one browser
  in an encrypted call, each decrypting the other and the other person.
- `./moq accept basic-comms --spec CallFlow,EncryptedCallFlow` (acceptance): a voice call started with audio only, video
  turned on in it as a prompt on the other side and off again (encrypted too, under the same keys); Move to this device
  to a second page of the caller, the other side's connection and phase unchanged; call waiting's hold and answer, swap,
  and a decline whose quick text lands in the caller's room.
- `./moq test framework --spec CallEncryption`: encrypted calls' policy: a start, an answer and a join only from a
  browser that can take part (the same parameters with `scriptTransform` false, another user's or a revoked device), a
  leg that binds only with its device and a reconnect's new key generation, a room's and a link's policy, a plain call
  never offered for an encrypted one, a revoked device's leg leaving, and every refusal (recording, captions, a number,
  desk phones, forwarded numbers, merging, guests) beside a plain call that the same parameters pass.
- `./moq test-client webroot --offline --spec WebrootSFrame`: the RFC 9605 Appendix C vectors (all 289 headers, the
  three AES-CTR-HMAC AEADs, each suite's key, salt and frame) and the call's frame layout in the browser's SFrame.
  `cargo test -p moqui-rtc --test sframe`: the same vectors (`crates/moqui-rtc/testdata/`) against the `sframe` crate, and
  the call frames the browser makes, made again by the crate.
- `./moq test-client basic-comms --serve --spec EncryptedCallFlow`: an encrypted video call in three Chromium pages: media
  both ways, decrypted with the keys each got from the other's device; the third person answering late gets both keys;
  Record refused; the third leaving makes the others rotate, the new keys going only to the two left. About 6 seconds.
- **Not checked live:** the key protocol against an independent implementation (there is none for this protocol yet: it
  is Moqui's own over Olm), and Firefox and Safari (the client spec runs Chromium).
- `./moq test-client basic-comms --serve`: a call in two Chromium pages with fake media (`CallFlow`), and a guest by
  link let in from the lobby (`CallGuestFlow`). It needs `rtc` in the binary.
- `./moq test framework --spec Calls`: the direct path's rule (a call of two, refused for Always relay and once a third
  person is rung, kept through a move, refused for a person's second page that is no move) and the minute a leg is kept. `cargo test -p moqui-host --lib rtc::tests`: what a `peer` frame carries
  to the other page. `./moq accept basic-comms --spec CallDirect` (acceptance): a one-to-one call peer to peer in two
  pages, moved to the media server when a third person is rung; Move to this device staying peer to peer; one page's move taking the other along and a page that
  joins again after it going to the media server; an encrypted call SFrame-decrypted on the direct path and again after
  its move; and on the media server from the start with Always relay. About 19 seconds.

### The network tests

Two layers (plans/archive/Comms-Messaging.md §8.4, where the results are kept):

- **In memory**, `cargo test -p moqui-rtc --lib sfu::network_tests` (regression, under a second): two clients through
  the SFU on `sfu/testnet.rs`'s simulated network, B's link shaped (random and burst loss, jitter that reorders, a slow
  link, a bandwidth step, outages, a new interface with an ICE restart). They hold RED through 10% loss, 20% and burst
  loss keeping the call up, no audio gap over 200 ms (and two frames) under 200 ms of jitter, a 3G call connected within
  2 s, outages of 2 and 10 s back within 2 s and one of 30 s back by the page's join, a new interface losing under a
  second, a bandwidth step's layer down and up, and the answer's FEC, RED, NACK and RTX. Every profile's numbers:
  `cargo test -p moqui-rtc --lib network_profiles -- --ignored --nocapture`. A client there sends at a fixed rate, so
  an uplink's capacity is the browser suite's.
- **In browsers**, `CallNetwork` (acceptance, basic-comms `test/acceptance/client/`): two Chromium pages in a video call
  under `tc netem` in Linux network namespaces, each §8.4 profile on both paths (relay and direct): LTE, congested LTE,
  3G, EDGE and satellite calls; 5, 10 and 20% loss, bursts, 200 ms of jitter and a 50 kbit/s uplink during a call; a
  bandwidth step; outages of 2, 10 and 30 s; a new address; UDP blocked. It needs root or `CAP_NET_ADMIN`, so it runs
  only under `sudo scripts/call-network.sh [--debug]` (a `moqui` binary built first), which makes the namespaces
  (server 10.77.0.1, client 10.77.0.2), starts the server with its fixtures and the shaper
  (`scripts/call-network-control.py`), and runs the spec in the client's namespace as the user who called sudo.
  Elsewhere, as in `./moq accept basic-comms`, it skips and says so. Both pages are in one Chromium behind the one
  shaped link: the relay path is shaped on each page's link to the media server, the direct path (over the client
  namespace's loopback) once each way. TURN over TLS on 443 is not in it (UDP blocked checks ICE-TCP); a recorded
  cellular trace is later work.

## Presenting in a call

One participant holds the presentation stage. Hosts choose Anyone, Hosts, or Ask in the call controls. In Ask mode a host approves a request. Taking over prompts the new presenter and stops the previous capture. Hosts can stop a presentation, and leaving releases the stage.

The browser's picker controls the tab, window or display that is captured. Tab audio, surface switching and cropping appear where the browser supports them. Viewers can pan, zoom or enter fullscreen. The media server checks stage ownership before forwarding screen video or mixing share audio into a phone leg.

The stage's frames, on the notification socket (or a guest's `/callws`):

| Frame | From | What |
|---|---|---|
| `rtc: "stage"`, `action` `ask`, `take`, `approve`, `lower`, `stop` | a page | Ask for, take or give up the stage (`kind` `screen`, `board` with `wikiPageId`, or `follow`); `take` and `stop` carry `previousLegId`, the presenter they act on, so a stop never lands on a newer presenter. `approve` is a host's, in Ask mode |
| `rtc: "stage"`, `action` `inkMode`, `inkSurface` | the presenter | Who may draw (`off`, `hosts`, `everyone`); whether the strokes are drawn into the capture (this tab shared) |
| `rtc: "stage"`, `action` `assistLook`, `mode` `on` or `off` | a page | Whether Assist may look at what this person shares in the call when asked ([Assist, A shared screen](../ai/Assist.md#a-shared-screen)); the stage's `assistLook` says it to every leg, and is absent when no host lets Assist look |
| `rtc: "assistLook"`, `action` `ask` | the sharer's page alone | A picture of the share for `by`, posted to the Calls screen's `answerAssistLook` with `runId` and `requestId` |
| `rtc: "assistLook"`, `action` `looked` | the call | Assist got one: `of` whose screen, `by` at whose request, `at` when, `id` |
| `rtc: "assistLook"`, `action` `looks` | the call, and each leg that joins later | The last five (`looks`) |
| `rtc: "assistWatch"`, `action` `from`, `what` `screen` or `camera` | one page alone (`leg`) | Assist watches while it talks ([Assist, Watching a call](../ai/Assist.md#watching-a-call)): send a picture of it each second. `rest`: no more |
| `rtc: "assistPicture"`, `what`, `jpeg` | the page asked | A picture, a JPEG of at most 90 KB in base64. One nobody asked for is dropped without a word |
| `rtc: "stage"` with `stage`, `revision` | the call | The current stage to every leg: its kind, presenter leg, ink mode and epoch, the legs that asked (`requests`); what a request asked for stays with the call engine |
| `rtc: "ink"`, `action` `stroke`, `pin`, `clear`, `snapshot` | a page, relayed | A stroke in fractions of the shared picture (at most 512 points, 128 kept), pinned or fading; one person who is neither a host nor the presenter pins at most 64; `clear` is a host's or the presenter's; `snapshot` asks the presenter's page for a board and is sent only by one who may draw |
| `rtc: "follow"`, `action` `navigate`, `locate`, `catchUp` | the presenter, relayed | The screen path and declared parameters, the section, dialog and pointer; to member pages only |

The mobile app shares the phone's screen as a **screen leg** (`CltScreen`), since Android's WebView cannot capture
it: `add#ScreenLeg` makes a leg of the caller's own participant for the page's leg (`screenOfLegId`), refused until that
leg is connected (`notConnected`), while the call is on the direct path (`notRelayed`: the page moves it to the media
server first) and, in an end-to-end encrypted call, from an app that does not seal its frames (`e2eeScreen`; with
`sframe` the leg is the page device's, with a key index of its own: see [The roster and the keys](#the-roster-and-the-keys)).
The page relays the leg's rtc frames on its own
socket (`join`, the media node's `joined` and `offer`, the leg's `answer`, `stage` with the leg as `callLegId`,
`publish`, `leave`), and the app's Rust sends its media. At the media node the leg is publish-only: it is offered no
tracks, its video is the screen from its first packet so the stage gates it, and its page leg is not sent it back.
The stage names the screen leg, which the pages show as its participant's share. It never keeps its participant in
the call, and it ends with its page leg (leave, hold, the socket gone, the call's end), or by `leave#Call` naming it,
which ends only the share. See [Mobile-Client, Sharing the screen](../ui/Mobile-Client.md#sharing-the-screen-in-a-call).

**Present this screen** lets signed-in participants follow the presenter's application screens. Each follower loads the screen with their own account. If the account cannot read a record, the call shows an access message without its parameters. **Stop following** lets the viewer browse independently. **Follow again** opens the current presentation. A guest can watch only when the presenter shares this tab through the browser picker. Phone legs receive no screen-navigation messages.

**The Assist presenter** ([Assist-Presenter](../../plans/archive/Assist-Presenter.md)) is a stage of kind `browser`: its presenter
is a `CltBrowser` leg of the presenter profile's chat user, which a server browser's call tab
(`/qapps/BasicComms/Calls/PresenterCall` with `callSessionId`, `callLegId` and `presenterSessionId`) binds with no
camera or microphone (`call.join` with `publishOnly`), capturing the content tab with `getDisplayMedia` and no picker
and publishing it as the leg's `screen` (tab audio stays off: its toggle is after the first release). Every page shows a
`browser` stage as a screen share (the share's view, pan, zoom, fullscreen and ink), with a banner from the presenter's
notice, `{rtc: "presenter", presenterSessionId, state, agentName, account, externalWeb, guestsView, agentMayResize,
capRaised, size, pauseReason, directors, rev, stageFree}`, which every leg gets, guests included, so it holds no request,
act or page: the panel of the hosts and the directors fetches those (`presenterPanel`, `get#PresenterPanel`) at each
notice. The leg is not a tile. The call tab keeps its capture off the stage (a host's Stop presentation pauses the agent,
and Present again brings the stage back to it); when another presenter's stage ends, `stageFree` tells the hosts they may
take it back; when the call tab's socket comes back, its leg takes its stage again once bound. While the content tab is
on an internal screen, the call tab sends `rtc: "follow"` `navigate` frames with its path; a member page offers it as
**Open in my view**, opening that screen in its own shell under the member's account, and never follows it. A guest's
page gets the video only when the host let guests watch, and says so otherwise: the media node offers a guest the track
and sends it no media, so a host turning guests on needs no new negotiation.
