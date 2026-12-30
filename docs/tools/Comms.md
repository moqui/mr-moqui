# Comms

BasicComms is the framework's Comms app at `/qapps/BasicComms`: the Inbox and Compose over the user's mail accounts,
MessageDetail, Home, chat (rooms, direct messages, threads, the tray's Chat tab), calls, and the mail, chat and call
settings. It works with only the framework. An app that has more (IronStone BOSS: internal messages, mailboxes, contact books,
records) mounts the same screens under its own root and adds its parts, without a copy of them. The design and its
order of work are in [plans/archive/Comms-Framework.md](../../plans/archive/Comms-Framework.md); phone calls through SIP trunks are there
(V1), voicemail (V2), call handling, ring groups and the dialer (V3), the IVR, queues, transfer and merge (V5); chat
bridges come later.

The code: `runtime/components/base/basic-comms` (screens, services, data, specs); the data model is in
`framework/entity` (`EmailEntities` in `BasicEntities.xml`, `ChatEntities.xml`, `CallEntities.xml`); the mail client is
`org.moqui.mail.EmailClientServices` and `moqui-mail`; chat is `org.moqui.chat.ChatServices`; calls are
`org.moqui.call.CallServices`, with the media in `moqui-rtc` ([WebRTC](../interfaces/WebRTC.md)); phone calls are
`org.moqui.call.VoiceServices` (`VoiceEntities.xml`), with the SIP engine in `moqui-sip` and the host's `sip` feature
([SIP](../interfaces/SIP.md)); XMPP clients reach chat through `moqui-xmpp`, the host's `xmpp` feature and
`org.moqui.chat.XmppServices` (`XmppEntities.xml`, [XMPP](../interfaces/XMPP.md)); call handling, ring groups and schedules are `org.moqui.call.CallHandlingServices`; IVR
menus, queues and transfers are `org.moqui.call.IvrServices`, `CallQueueServices` and `CallTransferServices`.

## For users

- **Inbox.** Every mail account's Inbox together, or one account, folder or label; search with Gmail's operators;
  flag, snooze (and Unsnooze), archive, move, label and spam; in Trash, Delete forever asks first; rules, identities
  and signatures, out of office and text blocks in Settings. A member who may only read a shared account sees only Mark
  read and unread on its mail. An automatic reply for "my contacts and people inside" reaches people inside only when
  no address book (contact hook) is installed, and the screen says so. Add an account in Settings, Mail accounts (Gmail and Microsoft sign in with the provider where the server
  is set up for it: [Mail-OAuth](../interfaces/Mail-OAuth.md)).
- **Compose.** A new message, a reply or a forward from an account the user may send from, with undo send and
  scheduled sending. A message may go to Bcc only (its To is `undisclosed-recipients:;`). A send refused because the
  right to send from the account was taken away says so, and the message stays open. A draft is saved a few seconds
  after each change, when the composer is left, and when the page itself goes (browser Back or a link to another page,
  the tab closed: posted with `keepalive`); one too long to post as the page goes has the browser ask before leaving.
  A browser's new draft has a `clientRef` too, so that save and the one before it make one draft. Compose's `saveDraft`, `upload` and `send` take a `clientRef`, the client's own reference of the
  draft, so a client that queued the mail offline retries them after a lost answer safely: one draft is saved, a file is
  attached once, and a send that went through answers `duplicate` true (`EmailMessage.clientRef`, found only among the
  user's own messages; `clientApi` 3). A send that failed is not sent again by its ref (it may have gone out); the user
  sends it. A client runs its queued operations of one ref one after another; a late retry after the draft was deleted
  makes a new one. `composeData` answers a draft's `clientRef`, so a client that reopens a draft offline queues its
  send by the ref the server keeps. An internal message is not queued: its send is not taken once by a `clientRef` yet,
  so a client keeps it as a draft until it has a connection ([Desktop-Client](../ui/Desktop-Client.md#the-outbox-and-drafts)).
  Since `clientApi` 4: `saveDraft` and `send` take `baseStamp` and answer `conflict` with the server's draft when it was
  saved elsewhere since, a file may come in chunks (`uploadChunk`, `uploadStatus`, then `upload` by `uploadId`), the
  Inbox has the change cursor `mailChanges`, its `state` takes a `clientRef` and each target's `seen`, and Chat's edit,
  delete, reaction, vote and mark-read take a `clientRef` ([Desktop-Client](../ui/Desktop-Client.md#the-servers-sync-contracts)).
- **Attach from Files and Save to Files.** Compose's Attach from Files opens the drive picker: the user's drives (My
  files first), the recent files, a folder or a search by name. A picked file is copied onto the message; a file over
  25 MB, or a folder, goes in as a view link instead. An attachment in the Inbox has Save to Files, which copies it into
  the folder shown, as "name (2)" when the name is taken; the message keeps its own copy. An attachment that an
  app of the user can open or import has Open with, a menu of those screens
  ([Qvt-Client](../ui/Qvt-Client.md#openers-of-a-file)). The picker shows only what
  the drives let the user open (`org.moqui.comms.FilePickerServices` over `FileServices`), and a user with no drive
  sees neither button.
- **Chat.** Rooms (private, public, direct), threads, mentions, reactions, polls, pinned messages and files; presence
  and status in the account menu. The tray's Chat tab is the same view, smaller. New direct message (on a phone, Start
  chat) takes one person, several (with a name they become a private room), or, for a user with a number that texts, a
  phone number typed in its search, which opens that number's room as Calls' Text a number does. On a phone a swipe to
  the right on a message replies to it, Attach offers the camera, the gallery or a file, and Back closes a menu or sheet,
  then a pane or thread, then the room. A message's actions are one list wherever they show: a long press on a phone
  opens them as a sheet, a right click on a desktop row (not on a link, an editor or selected text, which keep the
  browser's menu) opens them at the pointer, and the hover toolbar's More has them too. The sheet and the right-click
  menu start with the quick reactions and "+", which opens the emoji picker (a search by name, the groups, and your
  recent emoji, kept in this browser); then Reply, Reply in thread, Copy text, Copy link, Forward, Edit, Pin, Mark
  unread from here, the apps' actions, File on a record, Info, Who reacted (with reactions) and Delete. A tap on a
  reaction adds or takes back yours; a long press on it (or a hover, or Shift+Enter or the menu key on it) lists who
  reacted, and the same on a poll option lists who voted. On a phone the picker's search waits for a tap, so the
  keyboard does not cover the sheet. **Info** says only
  what the server knows: when the message was sent, for a message that went to another network (SMS, a bridge) its
  delivery there per network (with the bridge's name when two share a network), and who has read up to it (the
  members' read markers, "and N more"; not one who joined after it). A member with read
  receipts off is not listed, and with your own off you see no names: Info says so, and never "not read". A thread has
  no read markers, so its Info shows sent and delivery only; delivery to someone's devices is not known and is never
  shown. The terminal's room has Info for each message, as text. When the last owner leaves, the
  longest-standing moderator (else member) becomes an owner: Leave names them, and the room says they became an owner
  when the owner left.
- <a id="chat-bubbles"></a>**Bubbles.** On a phone, in a narrow room and in the single-room mode a room is laid out as
  a phone's messages app: your messages on the right in the accent, the others' on the left in grey, with round corners
  that are tight where two of one sender's messages meet. A line of the day and its time ("Today • 8:43 PM") starts each
  day, and a line of the time alone marks a pause of an hour or more. The composer is a round field with a round Send.
  The note of what reads the messages (not end-to-end encrypted, for example) is a quiet, centred line under the header.
  The colors are tokens of `WebrootVue.qvt.css` that a color scheme may set: `--m-chat-mine-bg` and `--m-chat-mine-fg`
  (the accent, `--q-primary`, which `THEME_PRIMARY_COLOR` sets), `--m-chat-theirs-bg` and `--m-chat-theirs-fg`,
  `--m-chat-field-bg`, and `--m-chat-send-bg` and `--m-chat-send-fg`. A direct room's header shows the other person's
  avatar.
- <a id="single-room"></a>**Single-room mode.** `single=true` on Chat's URL (for example
  `/qapps/BasicComms/Chat?single=true`) shows one room full screen: `chatRoomId`, else the first of the user's rooms. It
  has no rail of rooms and no page chrome (the header, drawer and footer of the web page or the client's shell). The
  room's header is its avatar, name, status line and menu. The menu has Sign out and not Pin, Archive or Leave. The
  composer has Attach, Emoji and Send. A mobile build of one chat sets it as its start screen
  (`<client-conf start-path="/apps/BasicComms/Chat?single=true"/>`, [Desktop-Client](../ui/Desktop-Client.md)); its
  shell then keeps the mode on every Chat link, a notification's room among them.

  ![The single-room mode on a phone, dark: the room, someone typing, and the room's menu with Sign out](../images/chat-single-room.png)
- <a id="chat-typing"></a>**Typing.** A member's typing shows for 6 seconds unless it is sent again
  (`signal#Typing`). A member that waits on one long call (an agent that types as another member) passes `forSeconds`
  (up to 180), and sends `typing` false when done. Their message also ends it. Someone who types in the room in two browser
  tabs at once is shown with both ("John · a3f2 and John · 9b7e are typing…"), and what you type in another tab of yours
  shows as "You are typing in another tab (a3f2)…". A message says nothing of the tab it was written in.
- <a id="room-details"></a>**A room's details.** The room's header (Media, files and links; on a phone its menu, or the
  members' faces) opens its details: full screen on a phone, the right pane on a desktop, with tabs. **People** (the
  members, Add people, Verify in an encrypted room), **Media** (the pictures and videos as a grid; a tap opens the
  viewer, where a swipe, the arrows or Left and Right go to the next and the previous), **Files** (all but pictures,
  videos and sounds), **Voice** (the voice notes and other sounds, each with its player), **Links** (every link of the
  messages, the newest first, with the title of its preview when it had one), **Reactions** (the messages with
  reactions, the latest reaction first, or only those to your messages) and **Pinned**. Each loads more as it scrolls;
  Show in chat opens a message (in its thread when it is a reply there). Threads and Search stay panes of their own. In
  an encrypted room the server knows no file's type and no link, so this browser sorts the files into the tabs and lists
  the links of the messages it has opened. **Voice notes:** with no text in the message box, its Send button is a
  microphone; a tap records (the time shows, with Cancel and Send; ten minutes at most, then it is sent), and Send sends
  it alone as a sound file (text typed meanwhile stays in the box), which plays in the message and in Voice. The server
  keeps it as Ogg Opus with its waveform and length (`make#AttachmentMedia`, plans/archive/Media.md §2.5): a WebM (Chrome's) is
  remuxed in process during the upload, never re-encoded, and Ogg Opus (Firefox's default) is kept; Safari's MP4 (AAC) is
  converted by the media helper's `voice-ogg` after the upload (the message plays it as it came until then), and stays
  as it came without a helper. A recording over 15 minutes is kept as an ordinary sound. `transcribe#VoiceNote` reads
  the Ogg Opus as before; a forwarded note is still that of who recorded it. **Sounds and videos** in a room
  that is not encrypted get their media after the upload: a sound its length and waveform (a WAV's or Ogg Opus file's
  read in process, any other's from the helper), a video its length, size and a poster (a JPEG beside it, shown with a
  play button and the length; it plays in the viewer), and AMR or 3GP (MMS) a copy a browser plays (until it is made,
  the room offers the file's download). The message shows
  what was made by the time it was sent; Media and Voice show it later too. The poster's and copy's bytes count against
  `chat@attachment-daily-bytes`; what the helper made is not kept in the media cache once the copies are beside the
  file, and they go with it. Without the helper a sound that is not WAV or Ogg Opus has no waveform and a video shows
  as a file, as before; an encrypted room's files get nothing. **Activity** across rooms (your mentions, replies to you,
  replies in your threads and reactions to your messages) is the `activity` transition, which the Activity and Threads
  views build on (below). The terminal has a room's Links, your Activity and your Threads as lists; the media grid, voice and reactions are
  the browser's. The lists are the services `find#RoomFiles`, `find#RoomLinks`, `find#RoomReactions` and
  `find#ChatActivity` of `org.moqui.chat.ChatServices`, which page by a cursor that never cuts a message in two.
- <a id="chat-desktop"></a>**Finding your way in Chat** (Comms-Messaging §3). **The palette** (Search, Ctrl+K or ⌘K, on
  the web and in the desktop and mobile app) has Chat rooms: your rooms and the public ones by name, and a phone
  number's room by its digits. While Comms is the current app (always in the app's shell) the rooms come first with no
  `#`, so two letters and Enter open a room; `#` keeps the rooms alone anywhere. People to message, the people you have
  no direct chat with, come after Screens and never first: choosing one opens a message to them, and the direct chat is
  made only when you send it. Chat adds no key of its own. **Activity** and **Threads** are entries beside the
  filters: Activity lists your mentions, replies to you and reactions to your messages across rooms, newest first;
  Threads the threads you started or wrote in (`find#ChatThreads`), one row each, the latest reply first (a message
  becomes a thread with its first reply: Reply in thread stores nothing until then). Each loads more
  as it scrolls, keeps what it loaded when something new comes in at the top, and opens the message, or the thread; an
  encrypted room's text is decrypted in the page. **All** groups the rooms: Pinned, Recent, Phone (a phone number's rooms) and Bridged (rooms a bridge carries
  to another network); a group's header folds it, kept per user in this browser. Phone is a filter too, and the phone's
  home has All and Phone. **Mail on a person's row:** a person's rooms (below) show their latest mail thread of the last
  180 days in the mail you may read (your accounts and those shared with you), as a line "Email: subject", which says
  "Email is not end-to-end encrypted" and opens the thread in the Inbox (a link: Tab and Enter reach it). A user of this
  server matches by their user account's mail address (not a mail account they own or share) and the addresses you
  added to them; an outside person by their contact's addresses and those you added. Mail stays in the Inbox: there are
  no mail-only rows (`find#DirectChatMail` of `org.moqui.comms.ChatScreenServices`, the `mailLines` transition, one query a
  person, of their own addresses (the newest few of 180 days), so a busy mailbox hides no one's line; the 40 people
  with the latest chat messages are asked, each query in a transaction of its own).
- <a id="people-across-networks"></a>**People across networks** (plans/archive/Comms-Messaging.md §11.1, phase 22). Your rooms
  with one person on different networks are that one person: a direct chat with a user of this server, a phone number's
  SMS and RCS rooms, a GroupMe direct conversation, a conversation with a JID on another XMPP server. They are grouped by your own changes and by the contacts you can see
  in the apps (with Mantle: your personal contacts, your books and those shared with you, your organizations'
  directory). Each room stays a row of its own, with its network's icon and label, and shows the person's name. In a
  person's room the composer starts with a **network button**: it lists their ways, the best first (MR Moqui chat for a
  user of this server, end to end encrypted when they have a device; else the network they last wrote on; else their
  text room with the latest message from either side, or a new text from your number; else an RCS room or an XMPP
  conversation; else mail; the mesh last), each with what it encrypts. Choosing one opens that room, or starts it, with
  your draft added after the draft it already has; a draft moved out of an encrypted chat says so, and a draft with files attached does not move (send or remove the files
  first). A text or GroupMe room of a user of this server offers "chat there" above the composer. The People tab starts
  with the person's **card**: Rename, Add (another conversation of theirs, a number or a mail address; a user of this
  server takes only a number or address of one of your conversations), Not this person on each address, Undo my
  changes, Open the contact. Your people are your own: nobody else sees them or is told. A user's phone number is never
  shown through chat: of a user of this server you see only the numbers of your own rooms with them. A number on your
  Blocked list, one that replied STOP or a bridge that is not connected shows dimmed with its reason and is never the
  best; a person you blocked has no ways, and a user who blocked you, or whom an app keeps from you, is as one that does
  not exist (no name or addresses from the contacts, no new chat). While the contacts cannot be asked (an hour's 60
  asks used, or the app's hook failing), Rename and Add say to try again shortly
  (`org.moqui.chat.ChatPeopleServices`, the `people` transition).
  **Across networks** (plans/archive/Chat-Mesh.md §4.13, CM14). A JID is an address of yours only through your own
  conversation with it, and a person of its own until you put it with another (Add): never joined to a user or another
  JID by its name or its server. A user of this server with a registered radio
  ([Chat-Mesh](../interfaces/Chat-Mesh.md#a-persons-radio)) whom you share a plain direct chat with has a **Mesh** way,
  last in the list, only where that radio follows your chat (their own `to <name>` or `follow` from it) or they turned
  on radio to radio (Settings, Chat, Mesh); otherwise you are not told they have a radio, nor if they blocked you or you
  them. The way is your direct chat, whose messages go to the radio as `tag sender: text`, and it is usable only where
  the radio follows it, its server radio is connected and it is not in its quiet time ("Not followed on their radio",
  "Not connected", "Quiet on their radio"). It is listed last and never marked Best: MR Moqui chat is always a way to a
  user of this server, and the order never follows anyone's presence or devices, which would tell you who is invisible,
  away or without a phone. (The mesh is the best only where no other way is up by what you can already see, a bridge's
  or XMPP federation's status, which does not arise for a user of this server.) Choosing it checks again
  (`open#MeshWay`, the `meshWay` transition) and opens the chat, or says why not; for a radio that does not follow it,
  how they can. Nothing follows it for them, not even with radio to radio on, which would send your chat to their radio
  and spend its airtime without their consent. Their radio's name and fingerprint show only when they turned on radio to
  radio; otherwise only "Their radio". A key is never shown in People; your own radios are yours in Settings, Chat,
  Mesh.
- <a id="encrypted-rooms"></a>**Encrypted rooms** (C7). A new direct chat or private room is encrypted when everyone in it
  has a crypto device (Chat makes your browser's when it opens); otherwise it is plain, with the plain note. A direct chat
  you already have keeps opening; when it is plain and the other person has a device, its menu and its start offer Start
  an encrypted chat, which opens a new encrypted chat that links back to the plain one, and from then on the encrypted
  one opens. New room's Encrypted follows the same rule until you set it. Its messages, reactions and files are encrypted in your browser and read only on the
  devices of its members; the room shows a lock, and the room list says "Encrypted message". It cannot be turned off,
  and it gives up what needs the server to read it: search, link previews, agents, polls, cards, events, bridges,
  forwards, filing on records and Create from; the terminal lists it but cannot read or write it. Set up the key backup
  in Settings, My devices, and keep the recovery key it shows once: a new browser reads older messages only after
  Restore with it (or when another of your devices shares the keys). My devices also verifies your devices (compare
  emoji, or scan a QR
  code), and says when it waits for the other device. Search says an encrypted room is not searched. Open the room in any tab: the tab that holds this browser's keys does the work for the others. Every call in an
  encrypted room is end-to-end encrypted, a direct one too: its Room settings show the calls' setting on, and a phone
  or a guest cannot join. With only verified devices on, your message says who cannot read it, with Verify; and a
  message you cannot read says when its sender has not verified your device. See [Chat
  keys](../interfaces/Chat-Keys.md#encrypted-rooms).
- <a id="e2ee-labels"></a>**What a room's lock means.** A lock means end-to-end encrypted, and only that: an encrypted
  room has it in its header and in the room list, with a check when every device in it is verified, else Verify in its
  note. Every other room has the open lock, and a note under its header (close it with its x) says what can read its
  messages: the server, for a plain private room or a direct chat; the phone network and the SMS provider, for a
  phone number's texts (its composer says Text message); the bridge, for a room bridged to another network (its composer
  names the network). A public room has the open lock and no note. A private room's own icon is people, not a lock. The
  members pane and Room settings say the same for every room, and the terminal shows it as one line. Mail never has a
  lock: a private mailbox or list shows people, a closed thread a crossed-out comment.
- <a id="verify-people"></a>**Verifying people.** In an encrypted room, Members has Verify by each person who is not
  verified (the room's note and a message that someone cannot read have it too): pick their device and compare emoji
  with them; when the emoji match on both sides their device is verified, and with cross-signing every device they sign.
  A verified person has a check by their name, in Members and on their messages. When someone you verified adds a device
  you have not verified, or gets a new identity, your next message, edit or reaction waits: Verify them (by each name),
  or Send anyway, which lets that device read this room's messages from then on, or uses that identity here, without
  verifying them: "Send my room keys only to verified devices" still leaves such a device out. A request from another
  person to verify shows in Chat in any room (an encrypted room shows it in its own dialog; closing it says no), on My
  devices, and in the desktop and mobile app wherever no screen shows it: Accept opens My devices to compare emoji, Not
  now says no. A message from a verified
  person's device that is not verified has a warning mark instead of the check.
- <a id="bridged-rooms"></a>**Bridged rooms** (C1). A room an administrator connected to another network (SMS, WhatsApp,
  XMPP, Matrix and others, as their adapters come) has the network's mark in the room list and its name in the room's
  header ("Messages here also go to ..."). People from that network are members with the network's badge, and their
  messages carry it. Each of your messages says whether it was delivered there, is being sent, was not delivered (with
  why) or may not have arrived; the sender or a moderator can Send again. When the bridge is not connected the room says
  so and keeps its messages, which go out once it is back. An edit, a delete or a reaction the network cannot carry is
  not offered. The terminal shows the same, with Send again. Room settings, Bridges lists where the room goes; a bridge
  administrator connects it to another network there (the bridge, the room or conversation there, which way messages
  go), changes or ends it. A room connected to several networks relays between them: a message from one goes to the
  others named with its sender and network (`Ana (XMPP): ...`). See [Chat bridges](../interfaces/Chat-Bridges.md).
- <a id="groupme"></a>**GroupMe** (not yet tested with GroupMe). Settings, Chat, GroupMe connects your own GroupMe
  account with its access token (from dev.groupme.com): each of your groups, Topics ("Group › Topic") and direct
  conversations becomes a room you own, under Bridged. A heart is a like there and back, `@room` is `@all`, and pictures
  go both ways; other files and reactions are not sent. Only your own messages go out, from your account. Disconnect
  stops the syncing and forgets the token; the rooms keep their history. GroupMe has no end-to-end encryption, and the
  room says so. See [GroupMe](../interfaces/GroupMe.md).
- <a id="imessage"></a>**iMessage** (not yet tested with a Mac). With BlueBubbles Server 1.9.10 or later on a Mac that stays
  on and signed in to your Apple ID, connect it in Settings, Chat, iMessage (its https address and password; Connect asks for a recent sign-in, and a changed address needs the password again). Your
  iMessage chats, direct and group, come in as rooms you own: text, photos and files both ways, tapbacks as reactions,
  and with BlueBubbles' Private API also inline replies, edits, unsend and typing. Delivered and read show on what you
  send. Texts the Mac relays from your iPhone stay on your SMS bridge. The room says it is not end-to-end encrypted here:
  the Mac and this server read the messages. An administrator can add a Mac on the server's own network in System, Chat
  Bridges, where its health shows. See [iMessage](../interfaces/iMessage.md).
- <a id="sim"></a>**SIM texts** (the phone APK; not yet tried on a phone). The phone app can sync its SIM threads to the
  server as rooms (Texts on the server, off by default for each user; `chat@sim-sync` lets a server offer it): they show
  on the desktop and the web, and a text written there waits for the phone and goes out on its SIM ("Waiting for your
  phone"). On the phone APK as the default texting app, Chat lists the SIM's threads among the rooms (they stay on the
  phone); with Texts on the server on, the synced rooms replace them. A synced SIM room says "Waiting for your phone ·
  last seen …" or "Your phone is signed out of this account", and its waiting texts so. A compose from Android (`sms:`
  links, Share) opens the thread in Chat. See [SIM](../interfaces/SIM.md).
- <a id="phone-app"></a>**Default phone app** (the phone APK; not yet tried on a phone). Make MR Moqui the phone app from the
  phone check: SIM calls in and out on the app's own call screen (it works locked, offline and with no account), the
  Dialer's line per call (a SIM, your numbers, or an MR Moqui call to a person you picked), one Recents of the SIM's and
  the server's calls, and your Blocked list refusing calls on the SIM too. Emergency numbers always go straight to the
  carrier. Settings, Call handling: "On the phone app: calls from numbers not in your contacts ring silently".
- <a id="mesh"></a>**Mesh** (not yet checked with a radio). When the server has a mesh radio, Settings, Chat, Mesh
  links your own radio: Get a code (shown once), and send its 8 digits from the radio to the server's radio as a
  direct message.
  From then on what your radio sends posts as you: `follow ops` follows a room (it gets a number), `1 running late`
  posts to room 1, a line alone to the room you used last, `to maria ...` writes to a person, `rooms`, `quiet 2h`,
  `more` and `help`, and `!status` is a server command (where the server trusts its radio's link). The rooms you follow come to the radio as `1 Bob: ...`, never
  your own messages, cut to the mesh's short messages (files as a note). The section lists your radios (Unlink, at
  once) and the rooms on them (Stop). See [Chat Mesh](../interfaces/Chat-Mesh.md).
- <a id="texts"></a>**Texts** (C4-SMS). A number of ours with messaging has one room for each outside number it texts
  with (the SMS icon, named their number): its texts, pictures, calls and voicemail are there, and everyone our number
  reaches is in it. Calls, Text a number opens it for a number you are granted; a reply goes from that number. A person
  who texts STOP gets nothing more from it until they text START; international and premium numbers stay off until an
  administrator allows them. See [SMS](../interfaces/SMS.md). A number on an RCS bridge texts as the brand's RCS
  agent, with SMS from the number when the phone has no RCS; each message's caption and Info say when it went as SMS
  or MMS ([RCS](../interfaces/RCS.md)). Its header says "RCS Business - not end-to-end encrypted" and its banner who can
  read it; a message the phone read says "Read on RCS"; the person sees the agent typing while you type. Settings,
  Chat, Read receipts to RCS (off by default) lets the person see that you read their message (once you have read their latest one), where the provider
  allows it (Sinch; not Twilio). An RCS bridge can have several numbers: each person's messages come to the room on the
  number they last texted with, and a STOP to any of them stops them all. A room with an RCS bridge can be RCS only (its menu's
  RCS only, also in Room settings: any member of a number's room, a moderator or owner of another): a phone without
  RCS then gets nothing, and the message says it was not delivered because it was RCS only, never sent as SMS. "As the
  RCS bridge is set" follows the bridge. One message can choose for itself from Send's menu (right click or long press
  on Send, or its arrow): "Send as RCS only", or "Send, SMS allowed" in an RCS only room. The terminal shows the room's
  setting with links to change it and has "On RCS" on its send forms.
- <a id="cards"></a>**Cards and buttons.** The composer's Card (beside Poll, not in an encrypted room) sends a card: a
  title, words, a picture and up to 4 buttons, each a reply, a link or a call; with no title and no picture it is a
  message with buttons under it. The dialog shows the text a phone without RCS gets. Apps send cards and carousels too
  (`ChatRichServices.send#Rich`). The terminal sends words with reply buttons, or a card with up to 4, from its Card
  or buttons form (no picture). Apps can send a text with buttons or a card without a picture straight to a number too
  (`SmsServices.send#SmsMessage` `rich`, a campaign's texts). A card goes as RCS cards on an RCS bridge and as that text (and its picture) on SMS
  and every other bridge. Tap a reply on someone else's card to answer with its words (in a bridged room the buttons
  are the other person's to tap, on their phone); a link opens, a call dials. On a phone the buttons of a message are
  one row that scrolls sideways; on a desktop they wrap. A card is not edited.
- <a id="xmpp"></a>**XMPP apps.** When the server has XMPP on (`xmpp-server@enabled`, for `xmpp-server@domain`), the people of the server can use an XMPP
  app (Conversations, Monal, Dino, Gajim, a web client over `/xmpp-websocket`) with their chat. Settings, Chat apps
  shows the address to sign in as (`username@domain`; an email-style username has its `@` written as `\40`), the
  server and its ports, and the app passwords, each saying whether it works with XMPP apps (one made before XMPP
  sign-in has no SCRAM verifiers, and most apps refuse it), with New app password for XMPP. Calls between XMPP apps get
  a TURN relay only when the administrator turned it on (`xmpp-server@turn-enabled`), and never for an external user. The app sees the rooms as group chats on `rooms.<domain>` (joined from its bookmarks, which list the rooms),
  the people of direct messages as contacts, the history of both, reactions, replies, edits and deletes, files, typing
  and read markers, and the same presence as the web. A room that is end-to-end encrypted in Moqui does not open in an
  XMPP app. Messages two XMPP apps encrypt with OMEMO stay between them: the web shows "Encrypted message (OMEMO)". See
  [XMPP](../interfaces/XMPP.md).
- <a id="calls"></a>**Calls.** Video and audio calls with one person or several, and a chat room's call, which rings
  its members. New call in Calls, or Voice call and Video call in a room's header (in the tray's Chat tab, its menu): a
  direct room calls the person, a group room's call rings its members, who can also join it from the room while it
  lasts, and an encrypted room's call is end-to-end encrypted. Someone who leaves the room, or is taken out of it, leaves
  its call too, and joins again only as a member again. A call rings in every tab of the callee, with Answer, Answer with
  audio only, Decline and Decline with a message (a few ready texts, or your own, sent to the caller in your direct room)
  in the ring bar, and by Web Push on a device whose page is closed. On a phone the call takes the whole screen: the
  other person's picture for a voice call, their video with yours in a corner for a video call, and mute, speaker (where
  the browser can choose), video, switch camera, add people and hang up; on a desktop the call shows in a panel at the
  right of the screen you are on, with Open full size for the grid. Turn on video in a voice call, or turn it off in a
  video call: it is the same call, and the others are asked whether to do the same. Picture in picture puts the call in
  a small window over your other windows (Chrome and Edge), else in the page's small call window. On a phone that is one
  line at the foot of the page, above where you write: the time, mute and hang up. Press the time to see the call, and again
  to fold it. A call is named by its chat room, or by the other people where it has none. After you leave a call its page
  leaves your microphone and camera off until you turn one on or join again. When you are in a call in another tab or on another
  device, a bar over the page says so for some seconds and then folds to a button at the lower right; its X puts it away
  in this tab.
  An app can have a place where a room's members meet by walking in: that call is the room's too, but it rings nobody,
  nobody has missed it, and nothing of it is recorded, captioned or kept as a transcript until someone in it asks. Who then
  calls the room from its header rings those who are not there yet. The members
  of the room can join it from the room, and see how many are in it where the app shows that
  ([WebRTC, A room's meeting](../interfaces/WebRTC.md#a-rooms-meeting)).
  In a call: mute, video,
  share the screen, raise a hand, reactions, the participants, the grid or the speaker view (the one speaking, or a
  screen share, large), and Leave; the host of a group call can end it for everyone. A person whose bandwidth is too low
  gets audio only, and their tile says so. Going to another screen keeps the call in the small call window (at the
  bottom right on a narrow screen). **Move to this device:** while you are in a call on another device (or tab), every
  other page of yours shows it with Move to this device; the call moves without a gap for the others, and the first
  device leaves once this one is
  connected (a call going straight between two devices first moves to the server, a short gap). **Join here too**, beside it,
  keeps the call where it is and joins with this tab as well, with its microphone and camera off: you are then in the call
  twice, as "John Doe · a3f2" and "John Doe · 9b7e" for the others, with a picture, a microphone and a hand each. You do not
  hear your own other tab unless you press Hear this tab on its tile (in the side panel and on a phone: in the menu). Leave
  leaves with the tab you press it in. Four tabs of yours can be in a call. **Call waiting:** a
  call that rings while you are in one offers Hold and answer (the first call waits on hold, and the others in it see
  that) and End and answer; the call on hold shows at the top with Swap (or Resume) and Leave. Calls lists the calls ringing now and the history (All, Missed, Outgoing, Answered) with Call back (an end-to-end
  encrypted call is called back encrypted); Home counts the missed calls until the Missed tab is opened, and so does the
  header's Call badge, whose tab in the drawer links to them (the theme's `STRT_CALLS_SCREEN`, Calls, Missed, and the shell counts' `calls`: basic-comms
  seeds both, with the tray's Chat and Call tabs and the Mail button, and IronStone's theme rows replace them).
- **Block and spam** (plans/archive/Comms-Messaging.md §18.3 phase 11). The rail's **Spam & blocked** chip lists the rooms out
  of your sight: a phone room the spam filter took, and a room you blocked. They notify nothing and count nothing; the
  room opens with a banner in place of the composer: Not spam and Report spam, or Unblock.
  - *A number.* Block in a phone room's menu, or Settings, Call handling, Blocked numbers (a number or a prefix ending
    in `*`): its calls are refused and its texts go to Spam & blocked. In a group text Block blocks that conversation
    only; one number's block does not hide its texts there. Report spam blocks the number for you; your teammates on the
    same number get the conversation in Spam only if nobody here ever replied in it, and your Unblock takes the report
    back. In a group text Report spam hides it for you alone and reports only the numbers you pick. One person's report
    is not spam for others (two people's, or an admin's, is), and your Not spam trusts the number for your own rooms and
    keeps that conversation out of Spam for good. Filter spam texts (Settings, Call handling) turns the filter off for you
    ([SMS, Blocked numbers and spam](../interfaces/SMS.md#blocked-numbers-and-spam)).
  - *A person.* Block in a direct chat's menu, a member's menu, or Settings, Chat, Blocked people (Unblock there). Their
    messages are hidden in shared rooms (one quiet line says so, and a reply to one shows nothing of it) and notify
    nothing, mention you in nothing, count nothing and are in none of your threads, Activity or search; their typing
    does not show and their calls do not ring you (a call to you alone is refused as if you were not there). They cannot
    start a direct chat with you or add you to a private room, and are told only that you are not found. A block does not
    keep you out of a room someone else adds you to, and never refuses a public or a record room: it cannot refuse a
    manager's team rooms. Your direct chat with them goes to Spam & blocked, where it shows everything. Your XMPP
    sessions follow it for new messages and history. A chat block is not a mail block (the Inbox's Block), and neither
    stops the other.
  - *What they still see.* A blocked person still sees you in the rooms you share and can still read your messages
    there; nothing tells them they are blocked.
  - *Unblock.* Their messages show again, but the mentions and Activity they made during the block do not come back.
  - *One list with your XMPP app.* Blocking a person here puts them on your XMPP app's blocklist (XEP-0191), and
    blocking someone of this server in the XMPP app blocks them here, with all of the above; unblocking either way
    unblocks both. Only the app's blocks of other servers' addresses are its own.
  - *Not covered.* A blocked person's reactions and poll votes still count in the totals.
- <a id="disappearing-messages"></a>**Disappearing messages and view-once** (plans/archive/Comms-Messaging.md §18.3 phase 16).
  - *The timer.* A room's menu, its Room settings or the timer chip in its header opens Disappearing messages: Off, 30
    seconds, 5 minutes, 1 hour, 8 hours, 1 day, 1 week or 4 weeks. Any member of a direct chat sets it, and a moderator or
    owner of another room. A new message then goes that long after it is sent, read or not, on the server and on every
    member's device: it leaves the timeline, its thread, the details tabs, search results, Activity and the room list, and
    its files, links and link previews go with it. A change is a line in the room ("Ana set disappearing messages to 1
    hour"), and messages sent before keep their own time. An expiring message has a timer by its time with the time it has
    left. A bridged room, a phone room and a record's room have no timer: a bridge cannot delete a message that went to its
    network, and a record keeps its history; a room with a timer cannot be bridged until it is off. XMPP clients are not
    served a room with a timer, an expiring message is never put in the search index (without OpenSearch the database
    search finds one while it stands), it is not handed to an agent, it cannot be forwarded, and its notifications and
    pushes say only who sent it and where. In an encrypted room the server also drops the key backup of a session once no
    message of the room uses it. Anyone in the room can still copy or photograph a message before it goes; a database
    backup made while it stood keeps it until that backup is removed (a restored one deletes what is past due at once).
    Chat has no export; an administrator's entity export or data transfer holds what stood at that moment.
  - *View once.* With one photo or video waiting and no text, its chip has View once (not in a bridged room). Each
    person in the room opens it once, full screen, with no download or forward; closing it ends it, and the message
    then reads Opened. The sender sees Opened, or "Opened by 2 of 4" (people with read receipts off are not counted). The
    server deletes the file once everyone has opened it, and a view-once message nobody opened goes after 14 days
    (`chat@view-once-days`). While it is open the Android app blocks screenshots and screen recording; a browser and the
    desktop app cannot, and the viewer says so.
- **Send later and reminders** (plans/archive/Comms-Messaging.md §18.3 phase 15; `org.moqui.chat.ChatScheduleServices`).
  - *Send later.* A long press on Send on a phone, or the arrow beside Send or a right click on it on a desktop, opens
    Send later: in an hour, tomorrow morning or afternoon, Monday morning (on a Friday or Saturday), or a date and time
    you pick (a minute to a year ahead). A line above the composer says what is scheduled in the room ("Scheduled:
    tomorrow at 8:00", or how many, and how many were not sent); it opens the list, where each message can be edited
    (its text and time), sent now or cancelled. Nobody else sees a scheduled message until it is sent.
  - *At its time* the server sends it as you, with your rights then: if your account was closed, you no longer have the
    app, you have left the room, it was archived, or you blocked the conversation since, it is not sent, the list says why
    and you get a notice. A sign-in lock (too many wrong passwords) or a password you must change does not stop it: a lock
    only makes it wait until the lock's time is over. At most 20 of your messages go in one minute; the rest go in the next
    minutes. In a phone room (SMS, RCS) or a bridged room it goes out through the network as any message does at that
    moment, with its checks then (an opt-out, the day's limits). If the other person blocked you, it is sent as any message
    would be; nothing tells you. Once a message is sent or cancelled the server keeps no copy of its text; one that was not
    sent keeps it for 7 days, so you can see and resend it.
  - *In an encrypted room* the server cannot encrypt for you, so the device you scheduled it on keeps it, sealed in that
    browser under its encryption keys, and sends it at its time. The limits:
    - That device sends it only while its Chat screen is open (a browser tab with Chat, the desktop app's Chat window, or
      the phone app's Chat while Android lets it run). If Chat is not open at the time, it sends the message when Chat
      next opens there, and the list says "Sent late".
    - If that device's Chat does not open within 7 days of the time, the message is not sent ("the device that keeps it
      has not been open since it was due"). A device not seen for 7 days shows as "can't be sent from" it before then.
    - A device removed from My devices, or removed by the daily cleanup of devices Chat made and nobody used for 30 days,
      takes its messages with it: they are not sent, and the list says the draft was on a device that is gone. A browser
      whose data was cleared is a new device: its old drafts are gone, and they end the same way.
    - Only text: a message with files is sent now.
    - It can be edited and sent now only on that device; your other devices list it ("Held on Firefox on Linux") and can
      cancel it. A message that could not be sent is not sent again from the list.
    - If someone in the room has a new device or identity at the time, it waits for you: the list shows "Review and send",
      which asks you as the composer would. A message the device fails to encrypt or send five times is not sent, and you
      get a notice.
  - *Remind me* on any message (its menu): in 20 minutes, in an hour, tomorrow at 9:00, or a time you pick. At that time
    you get a notification on each of your devices (held during do not disturb, and sent when it ends) and an Activity
    row. The reminders that wait are at the top of Activity, each with a × to cancel; the message's menu changes its time
    or cancels it, and an alarm by its time shows that it has one. A reminder keeps only the room and the message, never
    its text: a plain room's notification shows the message's start (unless message previews are off), an encrypted
    room's does not. A reminder of a message deleted since, or of a room you can no longer read, does not come, nor one
    of an account closed or without the app; a sign-in lock only makes it wait.
- **Assist in Chat** ([Assist, Chat](../ai/Assist.md#chat); `org/moqui/chat/ChatTools.js`). Assist reads a room, searches,
  says what is unread, and sends a text, an answer, a reaction or a pin once the user approved its card, which says who reads
  it. Reading marks nothing read. Encrypted rooms, rooms with people from outside and disappearing messages are kept from it.
- **Events** (plans/archive/Comms-Messaging.md §18.3 phase 19; `org.moqui.chat.ChatCalServices`). The composer's More menu (+)
  has Event: a title, all day or a start and end, the time zone (yours first), a place and details. The event is a card
  in the room: its date, the time in your zone (and the event's own when yours differs), the place (a tap searches
  OpenStreetMap for it), Going, Maybe and No (a tap answers, the same tap takes it back), and how many answered; a tap on
  the counts shows who. Once you answer Going or Maybe you can pick a reminder (15 minutes, an hour or a day before; an
  hour by default for Going), which comes as a message reminder does, and Add to calendar:
  - with an app that keeps calendars (IronStone: the event on your default calendar in Commons, Calendar, changed and
    cancelled with the chat event, taken off when you answer No);
  - in the Android app, the phone's calendar app opened on a new event filled in;
  - else the event's `.ics` file, which the card's menu also downloads. Imported again after a change, it updates the
    same entry.

  Its creator and the room's moderators change it (at most 20 times) or cancel it (for good); each change or
  cancellation is a message in the room, a reply to the event, so everyone sees it, and the reminders move or go with
  it. Everyone else (the terminal, XMPP, SMS, bridges, notifications, search) gets the event as text: "Event: Picnic",
  its time in its zone, "Where: …" and the details. An encrypted room has no events, as it has no polls: the server keeps
  the answers and writes the text.
- **Invite links and join requests** (plans/archive/Comms-Messaging.md §18.3 phase 17; `org.moqui.chat.ChatInviteServices`).
  - *Invite links.* The room menu's Invite links, in a private room for its moderators and owners, in a public room for
    any member (there the link is a shortcut: anyone with an account may join a public room from Browse). A link is
    `https://<server>/join/<token>`, with a label, an end (an hour, a day, a week by default, 30 days, or none) and a number
    of people it takes (1 to 100, or no limit); in a private room it may ask a moderator to approve each person. The dialog
    lists the links in force with Copy, QR code (large, for a phone's camera; Download as SVG), Share (a phone's share
    sheet) and Revoke, which stops a link at once. A link also stops when its maker is no longer a moderator (or member),
    when the room is archived, and at most 20 are in force a room. Direct, record and phone rooms take none.
  - *The join page.* A link opens the room's name and member count. Signed out, it asks you to sign in and comes back
    after; there are no guests: you need an account on the server. Signed in, Join puts you in the room ("joined by an
    invite link"), or Ask to join with a note sends a request. Someone a member took out of the room comes back only by a
    request. In an encrypted room you read what is sent after you join, on a device set up for encrypted chat. On Android
    the page offers Open in the app, which opens the same page in the app's account on that server.
  - *Join requests.* A moderator hears of a new request by the notification bell, and the room shows "2 people ask to
    join · Review" above the composer; the dialog lists each person with their note and where they came from, with Approve,
    Deny and Approve all. The person is told either way. A request waits 30 days; after a deny the person may ask again
    in 7 days. Limits: 10 waiting requests a person, 100 a room, 30 joins and requests an hour.
  - *List in Browse.* A private room's owner lists it in Browse (the Invite links dialog): its name, topic and member count
    show to people who are not in it, under "Private rooms you can ask to join", and Ask to join sends a request. Its
    messages stay its members'.
  - *Who a link takes.* A link takes only people its maker could add to the room: someone the maker blocked, or an app keeps
    from the maker (its chat-target provider, as for Add people), gets the page of a link that does not exist, before and
    after signing in; nothing says why. A moderator who blocked you does not see your request, and their count leaves it
    out; another moderator does. An approval is checked as the approving moderator's add. An outside user of an app
    (`EXTERNAL_USER`) makes no links and gets "not found" for a public room's link. A disabled maker's links take no one.
- **Text members** (plans/archive/Comms-Messaging.md §18.3 phase 18; `org.moqui.call.SmsRoomServices`;
  [SMS](../interfaces/SMS.md#text-members-of-a-room)). In a private room that is not encrypted and that not every user may read, a moderator's Add by phone
  number (People) adds someone without the app: they get each message as a text, "Ann: …", from one of our numbers
  marked for room texts, and their replies post to the room as them. The dialog asks for the number, their name in this
  room (only this room shows it; elsewhere the number, or its name in your phone book, shows), and your confirmation that
  they agreed to get the room's texts; it says what it costs ("With 3 text members, one message is 3 texts"). The room's
  texts to them go on you: your permission for the number's destination, your grant of our number and your day's limit;
  if you lose them, their texts stop and the room's moderators are told. A person
  is a text member of one room on each of our numbers: for a second room the dialog picks another number, and when none
  is free it says "This person is already a text member of <room> on this number; another number is needed." While they
  are a member, their texts to that number go to the room, and your own texts to them from that number are not sent:
  write in the room. They get a welcome text that says how to leave; STOP takes them out, HELP gets a short answer.
  People shows them with a phone icon and their state (replied STOP, the welcome or the last text not sent); Rename and
  Take out are a moderator's. Edits, reactions, deletes and polls stay in the room (the delete confirm says text members
  already got the message), photos go as MMS, and other files as a line. A room with text members cannot get
  disappearing messages, and an encrypted room cannot have text members.
- **Stickers** (plans/archive/Comms-Messaging.md §18.3 phase 20; `org.moqui.chat.ChatStickerServices`). The sticker button
  beside the emoji button opens the picker: Recent, then each pack (yours first), and a search by emoji or words; a
  tap sends the sticker, which shows large with no bubble. Your own packs are in Settings, Stickers (a pack, its
  pictures with an emoji and a description each, Hide and Delete); the server's packs, offered to everyone, are in
  System, Chat Stickers for a holder of `ChatStickerAdmin` (ADMIN has it). A sticker is a PNG, WebP or GIF picture,
  animated ones too, of at most 512 KB (`chat/stickers@max-bytes`) and 512 px a side: its type is read from its bytes,
  whatever its name says, and its sides from its header before it is decoded (a file claiming huge sides is refused
  unread); at most 60 stickers a person an hour (`chat/stickers@uploads-per-hour`). A sent sticker is a copy in
  its room, so deleting a pack removes no sticker already sent, and a pack of yours is seen by no one else; in an
  encrypted room your device seals the picture as it seals any file (its size may still tell the server which known
  sticker it is). Texts and other networks get the picture (MMS), or "Sticker 👍" where no picture can go. GIF search
  waits for a provider.
- **Locations** (phase 20; `org.moqui.chat.ChatLocationServices`). The More menu's (+) Share a location, and Location
  in a phone's attach menu: Use my current location (the browser's or the phone's location permission, asked at first
  use; the position is read only then), or enter it: coordinates, degrees and minutes, a `geo:` link, a pasted
  OpenStreetMap, Google Maps or Apple Maps link (its coordinates read from the link, nothing fetched), or an address.
  There is no map and no geocoding. The message is a card with the label, the address and the coordinates, Open in maps
  (the phone's maps app in the Android app, OpenStreetMap elsewhere) and Copy. Everyone else gets "Location: …" and an
  OpenStreetMap link; Sinch RCS its location message. A location someone shares with you over RCS shows the same way.
  In an encrypted room the place is only in the ciphertext. Live location is below.
- <a id="live-location"></a>**Live location** (`ChatLocationServices.send#LiveLocation` and `get#LiveLocation` over
  `org.moqui.maps.LocationServices`; who sees a share, its reach, retention and precision are the guide
  [Maps, Live location](Maps.md#live-location)). Share a location has **Share live location** beside Send, with its
  end (15 minutes, an hour or 8 hours, within `location@max-share-hours`) and Approximate (about 1 km). It starts a
  location share whose audience is the room's members as they are at that moment, as people: its local users but you,
  less its agents, members who put the room out of sight, accounts that cannot sign in, people you blocked, people who
  blocked you and those the chat directory keeps from you, each told as any share's audience is. Then it posts a
  message whose `content.location` is `{liveShareId, label, thruDate, approximate, source: "live"}`: the share's id,
  never a position (the room and message are kept with the share's id, `ChatLiveShare`). Its words are "Live location:
  Ann, for 1 h" (a time from now, which reads right in any zone; the person's full name, never a username, else "A
  member of the room") and "Live updates are in the app" with the room's link, so the room list, the push, the terminal
  and every bridge (SMS, XMPP, Matrix and the others: a place without coordinates goes to no adapter's location
  message) get those words and no position. Share live location again after a lost answer (the dialog keeps its
  `clientRef`) answers the first message and its share, and starts sending it. In the Android app the app's own dialog
  confirms the share and its location service sends it, also in the background; in a browser the page sends it while a
  chat view is open (`moqui.chat.live.sender`, Chat's `reportLiveLocation`), with a banner above the room ("Sharing
  your live location until 15:30 · sent from this page while it is open", Stop) and "sending here" on the app bar's
  chip, and stops, said, when another device takes it over, when its sign-in is lost (401 or 403) and at a sign-out; it
  reads the share again and goes on when its audience changed (a device's share), and stops when no chat view stays
  open; a share no page sends goes stale and its age says so. The card shows the position with its accuracy, "Updated 2
  min ago" and the end while the share is on, moved by the share's pushes, with Open in maps and Copy, and "Live
  location ended" after. It reads the share through `get#Share`, which checks the audience: a member who joined the
  room after it started, or who was taken out of it, sees "This live location is not shared with you" and no position;
  for such a reader of the room `get#ShareStatus` says only whether it has ended. **Membership changes and the share**:
  a new member is never added (to share with them, share again); a person who leaves the room by themselves stays in
  its audience until you take them out in Who sees my location (Maps, or My location shares); a person a moderator
  takes out of the room (`remove#Member`) is taken out of that room's live shares, and one you block after it started
  (`block#ChatUser`) out of every live share you sent to a room, once that commits (`revoke#LiveAudience`,
  `LocationServices.revoke#ChatAudience`, in a transaction of its own, logged and never failing the removal or the
  block; a room that is gone still counts, since its `ChatLiveShare` rows stay until the hourly clean removes the ended
  share). The owner's card says so ("Shared with the members of the room when you started it"), names those no longer
  in the room who still see it, says where it is sent from, and has Send from here (Send from this device in the app),
  Stop and Who sees my location. Deleting the message does not stop the share: its dialog says so and has "Also stop
  sharing my live location", chosen. **Not in an encrypted room** (the decision of
  [plans/archive/Location-Sharing.md](../../plans/archive/Location-Sharing.md) §3.5): the picker says "Live location is not offered in
  an encrypted room: the server would see where you are", and `send#LiveLocation` refuses it (`encryptedRoom`). Sealing
  each report to the room's devices instead (Megolm, as a message is sealed) would keep the server out, but the Android
  app's location service sends from Rust with no page, and the room's keys live only in a page's crypto store
  (matrix-sdk-crypto in IndexedDB), so the phone would send nothing in the background; the server could not apply the
  audience rule (who was reached when), the rate, the approximate rounding or the end, each of which would move to every
  reader's device; and a member who joined later would hold the room key. Sealed live location is a later step: the
  room's devices sealing per report (or a session per share shared only with its audience's devices), with the phone's
  service given a crypto store of its own.
- **Photos: compressed or original** (phase 21). A photo you attach (JPEG, PNG or WebP) is now drawn again in your
  browser before it goes: a JPEG or WebP becomes a JPEG of at most 2048 px on its long side, also when that is no
  smaller, and a PNG stays a PNG (made smaller only past 2048 px, so a screenshot keeps its sharp text); either way its
  metadata (EXIF, a PNG's text chunks, the GPS location among them) is gone. **This changes how Chat worked before, when
  every photo went at full size.** The file's chip in the composer has Original, which sends that photo as it is,
  details and location included. A GIF and a video go as they are. A photo the browser cannot read (HEIC on most) goes
  as it is too, and the server makes a JPEG of it (upright, at most 2560 px, no EXIF) that the room shows; the
  original downloads as it came. In a
  room that goes out by text, the message's files share the text's total limit (Telnyx 1 MiB, Twilio 5 MB, Sinch 1 MiB,
  or the bridge's `maxMediaBytes`): each photo is fitted under its share, Original is offered only when the original
  fits, and a message whose files are still over the limit is not sent and says to send fewer at a time.
- **One-time codes** (phase 21; `org.moqui.chat.ChatPrivacyServices`). A code in a text that came in (SMS, MMS, RCS)
  shows a "Code 482913" chip with Copy. Its notification has Copy too: on the web where the browser shows notification
  actions (it opens the message and copies the code there, or lights Copy for one tap where the browser asks for one),
  and in the Android app (its next APK) a Copy code button that puts it on the clipboard marked sensitive, with the lock
  screen saying only "A code from …". The code goes in a notification only where the message's words do: message
  previews on, a plain room, and a message that does not disappear. Settings, Chat, Privacy can delete a text's code a
  day after it came, when everyone in its room asks the same, and only for a code that is the text's only one and within
  about 20 characters of "code", "OTP", "verification", "passcode" or "security code" ("confirm", "login" and "PIN"
  find a code for Copy but never delete it); the chip then says when, with Keep. Codes in chat between people are never
  looked for.
- **Screen security** (phase 21). Settings, Chat, Privacy: Off, Block screenshots in encrypted rooms, or everywhere in the
  app (applied at once, on and off); an encrypted room's menu also has Block screenshots here, your own choice for that
  room. With several accounts on one phone, any account set to everywhere keeps it on, and turning it off in that
  account takes away only its own. It is Android's
  `FLAG_SECURE`: no screenshot, no screen recording and a blank recent-apps thumbnail while it holds. Only the Android app
  can do this; the web and the desktop app cannot stop a screenshot, and no app can stop a camera.
- **Call links.** A link to a meeting for people with no account (Calls, Call links): they open it in a browser and give
  their name, then wait in the lobby until someone in the call lets them in (or come straight in, as the link says).
  The link's address is shown once, when it is made; Open starts its meeting with you as host, and Revoke takes its
  guests out. A link made in a room gives the room's meeting: its call shows in the room and Assist answers there, while
  the one who made the link is in the room. Where a call goes on in the room already the link leads into that one; its
  guests wait until someone lets them in, unless the one who made the link is in the call. After they left the room the link still works, as a meeting of its own. Calls also lists your meetings of the next week from an app that has them (IronStone: your calendar),
  with Join. Settings, Calls has the microphone, camera and speaker, the ringtone, whether calls start muted
  or with the camera off, and Push to talk, for this browser, and Always relay my calls, for all your devices: a call with one other
  person here goes straight between your devices when it can, and relayed it goes through the server, so they never
  see your network address ([WebRTC, The direct path](../interfaces/WebRTC.md#the-direct-path)). The call's header shows
  the connection's quality, "Reconnecting…" while it comes back, and "Your network is weak" when your side is the cause.
  With **Push to talk** the call's microphone button becomes Hold to talk: your microphone is on only while you hold
  it, or Space while the call has the keys (not in a text field), and a moment after you let go; a mark on the button
  says when you speak while it is up. The others see your microphone on and hear silence in between. Turned off in a
  call, your microphone stays off until you unmute. The desktop app also has a call key for any application
  ([Desktop-Client, Call controls](../ui/Desktop-Client.md#call-controls)).
  Calls need a media server (`media-server@enabled`); the Calls screen says when there is none. In the terminal a call is not live: its screen shows who is in it (and who is on hold), with Answer, Decline and Leave.
- <a id="encrypted-calls"></a>**End-to-end encrypted calls.** New call and a call link have End-to-end encrypted, and a
  room's owner or moderator can make all of the room's calls so (Room settings, Calls in this room are end-to-end
  encrypted). In such a call only the people in it hear and see each other: each browser encrypts what it sends with a
  key of its own, which goes only to the others' browsers, and a new key is made whenever someone joins, leaves or comes
  back, so someone who left does not hear what is said after. The call shows End-to-end encrypted beside its state (other
  calls show Encrypted to the server, which can record or caption them), and Participants shows each person's key state
  (keys received, waiting for keys) and that their device is not verified yet. This is apart from the encryption of the
  room's messages. Such a call cannot be recorded or captioned, takes no phone number, desk phone, forwarded number or
  guest, and is not merged with another call; once encrypted it stays so. It needs a current Chrome, Edge, Firefox or
  Safari: a browser that cannot encrypt call media says so and does not join, and the terminal does not answer one. The
  keys use this browser's encryption device (Settings, My devices), which its tabs share; two of them can be in the call. See [WebRTC, Encrypted
  calls](../interfaces/WebRTC.md#encrypted-calls).
- **Recording.** When the server allows it (`calls/recording@enabled`), the host of a call has a Record button: start,
  pause, resume and stop. Everyone in the call sees that it is recorded, before they join too, and can withdraw their
  consent, which pauses the recording. Where the policy asks for it, each person acknowledges the notice, and the
  recording waits until all have. A phone in the call hears a tone instead, and presses 1 to acknowledge or hangs up to
  withdraw; it hears another tone when captions turn on. Calls, Recordings lists the recordings you made and those of calls you host: play one
  part with everyone's audio and video together, download each file, and delete your own. Where the server has its
  media helper, Export video makes one video of the whole recording (the cameras in a grid, or a screen share large
  with the cameras beside it, each name under its picture and a person's card where they had no camera) and Export
  audio its mixed sound as MP3; each is saved to your Files, in Call recordings, and counts against your quota, with
  its progress on the page while it is made. A browser that cannot play the recordings' own files (older Safari) plays
  copies the server converts; without the helper the page says so and offers the downloads. Deleting a recording does
  not delete what was already exported to someone's Files. The terminal lists them with Delete. Where the server keeps
  recordings for a set time, they are deleted after it ([Call recording](../interfaces/Call-Recording.md#export-and-playback)).
- **Captions.** Where the administrator turned them on (`calls/captions@enabled`) and a speech to text model is set up,
  anyone in a call can press CC. Everyone in the call, including people who join later, sees that captions are on and
  which service hears what they say; each line names its speaker. When the service is slow or down, the captions say
  they are unavailable and the call goes on. Captions are not kept unless the administrator asks for that
  (`calls/captions@store`). An end-to-end encrypted call has no captions. In the terminal a call shows whether captions
  are on, who turned them on and which service hears them, with Turn on and Turn off; the lines show in the browser. See
  [WebRTC, Captions](../interfaces/WebRTC.md#captions).
- **Assist and a shared screen.** With Assist listening in the call, a host can press the eye button to let it look at what
  someone shares. Ask it about that by voice, or name it in the call's chat ("@Assist what is the error here?"), and it
  gets one picture of the share, taken then. Everyone in the call reads whose screen it looked at, for whom and when. If
  you share, **Assist may look at what I share when someone asks it** is under your share: turn it off at any time,
  for the rest of the call. A notice stays until you press OK each time it looked at yours. The picture has all that
  you show, in a window of this app too, so mind what is on it. It never looks at the screen of a guest or of a phone,
  nor in an end-to-end encrypted call ([Assist, A shared screen](../ai/Assist.md#a-shared-screen)).
- **Pictures for Assist in a chat.** Attach a picture to a message that names Assist, or reply to a message that has
  one and name Assist, and it sees that picture. It takes no other picture of the room, and none from a disappearing,
  view-once or encrypted message. Its answer names the pictures it was given.
- **Transcripts.** A host can keep a transcript of a call: the Transcript button, Keep a transcript (a room's owner or
  moderator can have every call of the room keep one from its start: room settings, Keep a transcript of each call).
  Captions come on with it, and everyone in the call is told that its hosts keep it; where the server asks for it
  (`calls/transcript@ack-required`) nothing is kept until each person acknowledges, and anyone can withdraw consent,
  which stops the keeping while they are in the call, also when they rejoin (a phone hears a tone and presses 1). Save the transcript, in the
  same menu, saves it where you pick: a page in Knowledge (your private notes by default) or a Markdown file in your
  Files (Calls, named by the date and the room), each turn as `hh:mm:ss Name: text`. It is yours alone until you share
  the page or the file. You can add a summary, decisions and action items by Assist; the dialog says first when the
  model that summarizes is outside your organization's servers. After the call, History shows Transcript for it, which
  opens the call with Save the transcript. In Calls, Recordings, Transcribe makes a recording's transcript from each
  person's own audio, the speaker named by whose audio it is, showing its progress, and opens the same dialog when it
  is done. A saved
  transcript stays when the recording is deleted or the call's kept captions expire. An end-to-end encrypted call keeps
  no transcript. In the terminal a call shows the same notice with Acknowledge and Withdraw consent, and a host has the
  Transcript menu (Keep a transcript, Stop keeping the transcript, Save the transcript). See
  [Call recording, Transcripts](../interfaces/Call-Recording.md#transcripts).
- <a id="phone"></a>**Phone calls.** Calls, Dialer (also the tray's Call tab): type a number or
  use the keypad, or type a name to find a person with a number (the app's contacts, or here the people one of our
  numbers rings); the dialer shows the number as it will be called (with its country code), your recent numbers, and
  which of your numbers (or your ring groups') calls from; Hide my number withholds it. Calls, Call a number does the
  same from a form: a phone number (with its country code, or as dialed at home), from one of your numbers. The call opens like any other, audio only; the phone shows as a participant with the
  number, and the keypad sends tones (for a menu or a PIN). A call to one of your numbers rings you as a call does, with
  the caller's number. An administrator allows each person to call out and gives them the numbers they call from;
  international and premium numbers stay off until allowed for the server and for you, and there are limits on calls at
  once and in a day. An emergency number is always tried first: it goes through a trunk that takes emergency calls, from
  your registered location with its callback number, and tells the location's contact; when any of that is missing the
  call is refused and says what is missing, so call from another phone.
- <a id="in-call"></a>**In a call** (V5). Hold puts the phone on hold (it hears hold music, and nobody hears it). More
  has Transfer (to a person, a number or a queue; Now hands the caller over and you leave, Talk to them first holds the
  caller while you talk to the person, then Complete transfer or Cancel transfer), Add a participant (a person, or a
  number), Merge another call (another call you are in joins this one as a meeting; both must be on one media server unless
  cascading media servers are on, `media-server@cascade-enabled`)
  and Make it a meeting. A number you transfer to or add is a call you place, with your permissions and limits. A
  transfer needs the call answered, and if the call changed since you looked, try again. When a phone call rings you,
  the ring bar and the call show who is calling when an app knows the number (in IronStone, the contact and their open
  requests). See [SIP, Transfer and merge](../interfaces/SIP.md#transfer-and-merge).
- <a id="queues"></a>**Queues** (Calls, Queues; V5). The call queues you take calls for: log in, pause, resume, log out;
  each with its calls waiting, the longest wait and the agents free. Logged in and free, a queue's calls ring you as
  any call does; after one you have the queue's wrap-up time before the next. See [SIP, Queues](../interfaces/SIP.md#queues).
- <a id="voicemail"></a>**Voicemail.** A call to your number goes to your voicemail when you don't answer within your
  rings, when you are in another call, or when you decline it. The caller hears your greeting (or the default one), a
  beep, and leaves a message of up to two minutes; `#` ends it. You are told at once (here, and on your devices by Web
  Push), and by email when you ask for it. Calls, History, Voicemail lists them, unheard first in bold, with the Inbox
  and the Trash; open one to play it, read its transcript (when the server transcribes voicemail), mark it heard or
  unheard, call back, download or delete it. Deleted messages wait in the Trash for 30 days (`voicemail@trash-days`),
  then go with their audio. Settings, Phone has your greeting (record it in the browser or upload a WAV or Ogg file),
  your PIN, the email notice and the number of rings. With a PIN you can listen by phone: call your number and press `*`
  during your greeting (or call the access number and enter your number and `#`), then the PIN and `#`; each new
  message plays, then `7` deletes it, `9` saves it and `#` skips to the next. The email notice has only a link unless you
  turn on the audio or the transcript in it; turning one on warns that mail cannot be recalled. See
  [Voicemail](../interfaces/Voicemail.md).
- <a id="call-handling"></a>**Call handling.** Settings, Call handling: do not disturb (your status, the same as the
  account menu's). On do not disturb a call to your phone number goes to voicemail, once your reject, accept-only and
  forward-list rules have had their turn; a call from someone here still rings the pages you have open, but rings your
  other devices (Web Push, the phone app) and your desk and soft phones only from the people in Settings, Chat, Calls
  that ring through, or as the same person's or number's second call within 3 minutes. The page also has call waiting
  (off: a call while you are in one goes to voicemail or your busy rule), ring my mobile too (with its number, and only
  while a schedule is open if you choose), Hide my number, and your rules, read in order: reject callers with no number;
  reject, accept only, or forward the
  callers on one of your lists; forward all calls; when busy; when not answered. Each goes to a number, a person, a ring
  group, voicemail or a refusal, and can apply only while a schedule is open or closed (business hours, holidays, in the
  schedule's time zone). Your caller lists are numbers, or prefixes ending in `*`. Calls go to outside numbers (your
  mobile, a forward) only when an administrator allows it for you; a forward back to the caller or round in a loop is
  skipped. See [SIP, Call handling](../interfaces/SIP.md#call-handling).
- <a id="desk-phones"></a>**Desk and soft phones.** Settings, Desk and soft phones: Add a phone gives a username,
  a password, the domain, the port and the transport, each with a copy button, shown only then; put them in the desk
  phone or in a phone app (Linphone, Zoiper, Groundwire), choosing TLS and SRTP where it has them. Once it registers,
  the list shows it with its address and how long the registration lasts. A call to you rings the phone beside your
  tabs, and whichever answers first takes it; declining on one declines on all (a phone busy on another call only stops
  ringing itself), and a call nobody answers goes to your voicemail after your rings. The phone calls out as you, to a number (with your caller ID and your
  limits) or to a colleague by username. New password makes new credentials and stops the old ones at once; Remove
  ends the phone. Phones register only when the administrator has turned the registrar on (`sip-server/registrar@enabled`);
  until then the page says so. A phone that has no SHA-256 sign-in takes the legacy profile (MD5). See
  [SIP, Registrar](../interfaces/SIP.md#registrar).
- <a id="my-devices"></a>**My devices.** Settings, My devices lists the browsers that hold your encryption keys, for
  encrypted calls. A browser gets its device the first time it needs one; this browser is marked. Each shows when it was
  added and last seen, its browser and its key's fingerprint. Rename names one; Remove revokes it: it gets no new keys,
  and others stop encrypting to it (removing this browser's own also deletes its keys here, and it gets a new device next
  time). Removing a device does not sign that browser out. See [Chat keys](../interfaces/Chat-Keys.md).
- <a id="voice-admin"></a>**Voice administration** (System, Voice; the VoiceAdmin permission, which ADMIN has). Status:
  whether phone calls are supported (the `sip` feature), configured and active, the SIP and media servers. Trunks: the
  provider's host and credentials (the password is never shown), TLS with SRTP unless the profile of a PBX on a private
  network allows UDP, TCP or plain RTP, whether it takes emergency calls, and its status and last error. Numbers: each
  number's trunk, the person or ring group it rings (or the voicemail access number) and its emergency location. Caller IDs: who may call from which number. Fraud: the
  limits, each person's permissions (with Forwards: whether their calls may go to outside numbers), and the sources blocked after failed SIP sign-ins (a block never locks the account;
  Clear lifts it). Emergency: the readiness checklist and the emergency locations (address, callback number, who is
  told, the provider's reference and whether it is validated). Phones: everyone's desk and soft phones with their
  registrations, whether the registrar is on, and Remove. Ring groups: each group's members in order, how it rings
  (all at once, in order, round robin), seconds each, its hours, and what happens when nobody answers (the group's
  voicemail, which its members share; another group; an outside number; the end). Schedules: the business hours, dated
  hours and holidays (once or each year) with their time zone, and whether each is open now. IVR menus (V5): each menu's
  prompt (an uploaded recording; without one, tones), how long it waits and how often it plays again, how many keys,
  its options and where they go (a person, a ring group, a queue, another menu, a voicemail box, an outside number,
  the menu again, the end), and where no key, a wrong key and its closed hours go. Queues (V5): each queue's calls
  waiting now, its agents and their state, its strategy (the agent idle longest, round robin, all at once), the
  limits and where calls go past them, wrap-up, how often callers hear their place, and its hold music and position
  prompt (uploaded; without them, tones: Moqui ships no music or recorded speech). Numbers route to a menu or a queue too.
  The screens are basic-comms' (`screen/System/`), mounted
  into the tools System app; in the terminal they are the same forms.
- **Chat bridges** (System, Chat Bridges; the ChatBridgeAdmin permission, which ADMIN has). Each bridge with its
  network, its status (connected, not connected, disabled) and last error, its rooms and its deliveries waiting, failed
  and uncertain; the deliveries that did not go, with Send again; Disable and Enable. A network's bridge is set up with
  its adapter ([Chat bridges](../interfaces/Chat-Bridges.md#administration)).
- **Home.** Unread by account, flagged, snoozed, mentions, mail that was not sent, missed calls, unheard voicemail (once
  you have a voicemail box), Needs reply (mail a day old or more that is not answered and has no reply sent after it;
  `find#InboxRows` `needsReply`), and rooms with unread.
- **Push health** (System, Push Health; the PushHealthAdmin permission, which ADMIN has). Every user's push devices (a
  browser, the app through Firebase or a UnifiedPush distributor) with the last registration, push and acknowledgement,
  the pushes sent, acknowledged, failed and waiting, and first, marked, the devices that acknowledge pushes whose pushes
  of the last day were not acknowledged (a device that never acknowledged one is not marked).
- **Notifications on this device.** The account menu turns on desktop notifications and Web Push for the browser or
  the installed app ([Qvt-Client](../ui/Qvt-Client.md#install-and-web-push)). A chat message is pushed to every device
  of each member it is for, by the room's level (a muted room as Mentions), not once it is read on another device (a
  read there removes the notification), held on do not disturb and sent as one summary per room when it ends, and
  encrypted to the device: the push service sees no text. A missed call and a voicemail push as messages in their
  room. A reaction to your message shows in the room, never as a push. What do not disturb does to calls is under
  [Call handling](#call-handling) ([Qvt-Client, Chat push](../ui/Qvt-Client.md#install-and-web-push)).

### Whiteboards

Open **Comms → Boards** to create a drawing in your private notes space or reopen one of your boards. A board
is an Excalidraw wiki page. People with update access can draw together and see one another’s pointers.
**Save version** records the scene with a note. Open **History** to inspect a previous version or **Download**
to export the drawing as Excalidraw JSON, SVG or PNG.

**Insert Mermaid** turns a flowchart into shapes inside a frame. Select its frame and choose **Edit as Mermaid**
to revise its source. Replacing the diagram replaces hand edits to shapes inside that frame. The wireframe
and flowchart shapes in **Library** and the editor’s fonts load from the server.

**Add to a board**, in the menu of a file in Files, a mail or a page, opens Boards with the file: choose a board or create one,
and press **Add**. Nothing is on the board until then. A picture (also HEIC, TIFF and BMP) goes to the right of what is
there. An Excalidraw drawing (`.excalidraw`) is added as shapes to edit, without the pages, links and scripts a board does not take: you
are told how much was left out. A Mermaid file (`.mmd`) opens in **Insert Mermaid** for you to look at first. Of a PDF, give
the pages, such as `1-3, 5`, at most 20 at a time: they are added as pictures in one frame, and **Stop** while they are read leaves the board as
it was. A board you may only look at offers **Choose another board**. In the terminal the page says to do this in the browser.

Ask Assist to draw on the open board, such as a process from a text, or to change what is there ("make this green", with a shape
selected). It asks once for the board. Everyone who has the board open sees its work at once, and **Take back** in its answer
undoes a step
([Assist, Whiteboards](../ai/Assist.md#whiteboards)).

The boards of others that you changed lately are offered beside your own, up to ten, and in an app that asks for it they are always
listed. An application whose users share the server with others says which spaces' boards are not offered on a page by a
service ECA on `WikiServices.check#BoardSpace` (`offered` false), as Mantle does for a household's; it is asked before the ten are
counted. That is an offer and no right: who may open a board is said by its page. In the terminal Boards lists both and opens one as text.

In a room, open **Room → Boards** to list or create boards. Room boards follow current membership. Archiving
the room keeps its drawings available to read. In a call, **Whiteboard** opens a board on the stage. Viewers
can follow the presenter’s viewport or pan independently and choose **Follow again**. Hosts can change who draws.
Admitted guests draw by default and lose access when removed or when the board closes. The recording’s details
link to boards shown during the meeting. For a recurring meeting, choose a board on the call link. The linked board opens when its owner opens the meeting and the stage is free. An earlier guest or view-only member waits for the owner.

In the Android app, **Share the screen** shares the phone's whole screen after Android asks for your consent; a
notification shows while it is shared and has **Stop sharing**. In an end-to-end encrypted call the phone's screen is
encrypted as the call is. Others cannot draw over a phone's share.

**Who can present** offers **Anyone can present** (the default), **Hosts can present**, and **Ask a host to present**. Only a host can take over from a host. **Present this screen** lets signed-in members follow the presenter through the application, using their own accounts. Guests can watch when the presenter shares the tab with them. Following pauses when a member has changed a form, opened a dialog of their own, or navigated elsewhere. **Follow again** catches up. Reloading a page that was sharing a screen releases its stage. Choose the screen again to resume.

**Add Assist presenter** (a host's, in the call's **More call actions**) puts Assist on the stage with a browser of its
own, signed in to the account of the presenter profile the host picks, which only reads; pick its size, and whether
guests may watch and whether Assist may change its size. Not in an end-to-end encrypted call. The share shows who it is
signed in as and that it reaches only this server. Hosts and the people a host names direct it: send a request in the
presenter panel, or mention it in the call's room; requests run one at a time, each as the person who asked, and a
write waits for that person's approval in the room. Others **Ask the presenter**; a host approves the ask once, approves
it and names the asker a director, or declines it. The panel shows the queue (a host drops a waiting request or cancels
the running one), what Assist did, and **Pause**, **Resume**, **Stop presentation** (the picture leaves the stage and
Assist pauses) and **End**. When Assist shows an application screen, **Open in my view** opens the same screen for you,
under your own account.

While sharing, **Annotation permissions** controls who may draw; the presenter always may. Unpinned marks fade after five seconds. Use the laser for
pointing or pin a stroke to keep it visible. **Snapshot to board** creates a board with the captured frame locked and
each stroke available to edit. Only someone who may draw on the share can ask for one, and the presenter is asked first
when someone else does, since the board then takes the share's place on the stage. The one taken over is told who took
the stage. In chat, open an image and choose **Mark up** to save a new PNG as a reply to the original.

The readers of a room open to all users, or of a record's room, see its boards as its members do; only members draw on
them. In IronStone, Knowledge and Notes show a board's preview with **Open the board**, and Knowledge's **New page** can
make a whiteboard. The desktop app shares screens and windows on every OS ([Desktop-Client, Screen
share](../ui/Desktop-Client.md#screen-share)).

#### How boards are built

The design record is [Comms-Whiteboard](../../plans/archive/Comms-Whiteboard.md); what stays true of it:

- **Libraries.** Boards are [Excalidraw](https://github.com/excalidraw/excalidraw) (MIT), bundled with React and loaded
  only on a board (`webroot/build/whiteboard`, `libs/excalidraw`); its Mermaid import is mermaid-to-excalidraw, which
  lays a diagram out with its own [pele](https://github.com/obsidianmd/pele) (MIT), not the shell's Mermaid. Annotation over a share or an image is [drauu](https://github.com/antfu/drauu) (MIT). tldraw was
  refused (a production license key, a watermark without one) and draw.io (an iframe app, not a framework). Excalidraw's
  embeddables, AI, public library site, own collaboration UI and anything fetched from outside the server are off; an
  element that runs a page (`iframe`, `embeddable`, a magic frame, generated HTML) is refused by the server and the page.
- **Text measured on the server.** What people draw is sized in their browser. What an agent draws is sized by the server,
  with the widths of the board's fonts: `excalidraw/widths.json`, which `./moq build-js` reads from the font files
  (`webroot/build/whiteboard/widths.mjs`). It has no kerning, so a text may come out up to 5% wide. The shapes are made by
  `org/moqui/resource/WikiBoardDraw.js`.
- **A board is a wiki page** of type `excalidraw` (`<Page>.excalidraw`, Excalidraw's scene JSON with images named by
  attachment), co-edited through `moqui-collab`'s board codec
  ([Revision-Management, Whiteboard revisions](../data/Revision-Management.md#whiteboard-revisions)). Only the background
  and grid settings are shared between editors.
- **A file added to a board** (the `file-opener` `board`). The page asks the transition `boardFile` for the file, resolved as the
  user at each request (`fileFor`), and changes the board as the editor does, through the board's own upload and co-editing;
  there is no server-side writer. `boardFile` (`org/moqui/comms/BoardFile.js`) answers a picture as PNG or JPEG of at most 2048 pixels
  and 4 MB when it is larger or of a type browsers do not show, one page of a PDF at a time as PNG, or a drawing's text up to 8 MB and
  a diagram's up to 50,000 characters. Pictures are uploaded before their elements are on the board, and
  the page asks first whether the board has room for all of them (`imageRoom`). After a refusal or Stop it has those already uploaded removed
  (`removeImages`, which leaves what the board shows); what a closed browser leaves goes with the unused images when a version is saved.
- **A drawing from a file** is made anew from the fields a board has, each held to its type and bounds, with new ids
  (`moqui.whiteboard.sceneParts`). It is refused when the board would have over 4,000 shapes or 2,000,000 characters with it, which is what
  saving a version reads in the script heap (`resource-facade@script-heap-cap-mib`), or when drawing its shapes would take
  a browser too long, counted from the points of a line and not the sides it states, with the margin a wide pen or a large font gets and
  the corners of a stroke that turns back. Hatching and dashes past what is drawn in about two seconds become plain, and labels of long
  arrows past the limit stay in their place but no longer move with the arrow.
  A `.excalidraw` downloaded from a board names its pictures and does not hold them, so they are left out and counted.
- **A room's space.** `ChatRoom.wikiSpaceId`, made on first use (`org.moqui.chat.RoomBoardServices.ensure#ChatRoomSpace`):
  `get#WikiPageAccess` answers for it by the room (members edit, readers view, an archived room is read only), with no
  `WikiSpaceUser` rows, so membership has one source. Leaving the room or archiving it asks its open editors again at
  the next co-editing tick (`collab-recheck`). A call with no room uses the starter's notes space.
- **A call's boards.** `moqui.call.CallBoard` {callSessionId, wikiPageId, opened and closed} is what a call has shown,
  for its history and its guests' grant; `CallLink.wikiPageId` is a recurring meeting's board.
- **A board's picture elsewhere.** `moqui.board.paint` and `watch` draw a board on a canvas of another page, read only
  ([Qvt-Client, Whiteboards and ink](../ui/Qvt-Client.md#whiteboards-and-ink)).
- **The stage.** `CallSession.shareModeEnumId` (`CsmAnyone`, `CsmHosts`, `CsmAsk`; a call link's own copied when a
  meeting opens) and one stage per call: a screen, a board or a followed screen. The frames are in
  [WebRTC, Presenting in a call](../interfaces/WebRTC.md#presenting-in-a-call).

## For app authors

An app adds to BasicComms through four seams. None needs a copy of a BasicComms screen.

A screen that shows a call in its own way uses `moqui.call`
([Qvt-Client, Calls on a page of your own](../ui/Qvt-Client.md#calls-on-a-page-of-your-own)).

**Mount the screens.** List them under the app's root:

```xml
<subscreens-item name="Inbox" location="component://basic-comms/screen/BasicComms/Inbox.xml" menu-index="2"/>
<subscreens-item name="Chat" location="component://basic-comms/screen/BasicComms/Chat.xml" menu-index="3"/>
```

To keep one Comms in the launcher, the app's `MoquiConf.xml` hides BasicComms
(`<subscreens-item name="BasicComms" menu-include="false"/>` under `apps.xml`; `/qapps/BasicComms` still works). Its root says that
it is a Comms app, and `comms@app-root` names it ([Links to Comms](#links-to-comms)). A screen's own links are relative to the
mount (the `appRoot` its root sets, `mScreen.path`).

**screen-extend.** A file at `<app>/screen-extend/basic-comms/screen/BasicComms/<path>.xml` adds transitions,
subscreens, actions and widgets to that screen, under every mount. Named places to add to: `SettingsCards` (the
settings index's cards), `HomeRooms` and `HomeShortcuts` (Home's columns). A transition of the same name replaces
the screen's: IronStone replaces the drive picker's `pickerFolder` in `Inbox/Compose` and `Inbox/Mail` to name its
records drive's folders by their records.

**Provider hooks.** The app root's `shell-providers` names services the framework calls, as the app, through
`org.moqui.ui.ShellServices.call#Providers` (each hook's contract is a `type="interface"` service in
`org.moqui.comms.ProviderInterfaces`):

| Hook | BasicComms asks it for |
| --- | --- |
| `inbox-source` | Every Inbox, Compose, MessageDetail and Home operation (`run#Operation`): its answer is the whole page, so an app's own messages and mailboxes are one list with the mail. Without one, the framework answers over the user's mail. A provider that does not answer `get#MailChanges` makes `mailChanges` answer `unsupported`; `set#ThreadState` and `apply#ViewAction` with a `clientRef` run once whoever answers them |
| `record-lookup` | A record room's title and link, a message's record cards, the records to file a message on |
| `record-link` | Filing a chat message on a record |
| `create-from` | Making a record (a task) from a chat message, or from a mail or internal message through Mail's `createRecord` (`kind`, `emailMessageId`, `communicationEventId`) |
| `invitation` | Answering the calendar invitation a message carries (`emailMessageId`, `response`; answers `workEffortId`, `statusId`, `replySent`, `eventUrl`). The framework reads the card itself (`InboxServices.get#InvitationCard`); without a provider it shows no answers (IronStone: the event on the user's calendar, the organizer told) |
| `contact-card` | Who a sender or recipient is, for the reading pane's contact card (`address`, `partyId`, `name`; answers `card`); without one the card is the address alone (IronStone: the party with the address and its threads; the example gallery has one for its addresses) |
| `home-source` | Boxes of its own on Home (answers `cardList`, each with its rows and a link to more), after Home's parts whoever answered them (`CommsHomeServices.get#HomeSources`; IronStone: its mailboxes with unread; the example gallery has two, one failing on purpose) |
| `external-conversation` | Filing the conversation of a new outside party on a record: the first text of a new number's pair room (`chatRoomId`, `chatBridgeId`, `chatActorId`, `eventSeq`, `idempotencyKey`; answers `filed`, `recordUrl`), as the room's first local member; tried again on the next text until one filed it (`ChatRoomBridge.filedDate`; IronStone: on the one party with that number) |
| `meetings-source` | The user's meetings in a range, for the Calls screen's Meetings (IronStone: the calendar's) |
| `recipient-source` | People with phone numbers for the Dialer's search (`kinds` phone; IronStone: the parties and contacts the user may see), each with `phoneList`, and with email addresses for To, Cc and Bcc of a mail (`kinds` email), each with `emailList` [{`address`}]. Where an app has one, the framework offers its people for a mail, and not the accounts of this server |
| `sms-consent` | Whether a promotional text may go to a number (`fromNumber`, `toNumber`; answers `consent`); one no refuses it, and without a yes it is refused ([SMS](../interfaces/SMS.md#texts-that-go-out)). Also answerable from a component's conf (below): Mantle registers its consent records' answer there, so a campaign's text, sent with no user, is asked too |
| `call-context` | Who a phone caller is, for the ring bar and the call (V5; `number`; IronStone: the party with that number the user may see, and its open requests; the example gallery has two, one failing on purpose) |
| `call-target` | Which users the current user may not call, transfer a call to or add to one (`userIdList`; answers `refusedUserIdList`): a refused user is answered as one that does not exist, a desk phone's REFER to one gets 403; with no provider any enabled user may be reached, and one that fails refuses (IronStone: the users of the parties the user may see, under the organization filter of `recipient-source`; a user with no party is in no organization and may be reached; the example gallery refuses users named `*.offlimits`). `allowedUserIdList` names those a [guarded account](../ai/Guarded-Accounts.md#people), or who writes to one, may reach though they share no chat room |
| `chat-calendar` | A chat event's entry on the current user's calendar (`ProviderInterfaces.chat#CalendarEntry`: `chatRoomId`, `eventSeq`, `action` answer, change or cancel; answers `eventUrl`). Called by `ChatCalServices` after its writes are committed, each provider in a transaction of its own; one that fails is logged and the answer stands. It is given ids only and reads `ChatCalEvent` and the user's `ChatCalAnswer` itself. Without a provider Add to calendar is the `.ics` file (IronStone: one Mantle event per chat event, its `universalId` the chat event's UID, changed only by one who can read the chat room; it is shared, so an edit of it in Commons, Calendar is overwritten by the next change of the chat event). A change or cancel a provider failed is kept (`ChatCalEvent.calendarSyncPending`) and tried again at the event's next answer or change, after a wait that doubles from a minute to a day, ten times at most |
| `chat-target` | Which users the current user may not find in the people search (`CommsServices.search#Users`), start a direct room with, add to a room or mention in a public room they are not in (`userIdList`; answers `refusedUserIdList`, and, asked with `listAmong` before a search by name, `amongUserIdList`: whom to look among, for a provider that knows it, the interface `chat#Target`, whose parameters are `call#Target`'s): a refused user is left out of the search and answered as one that does not exist; with no provider any enabled user may be reached, and one that fails refuses (`ChatServices.get#RefusedUsers`). The search leaves out every external user (`EXTERNAL_USER`) but for whom a provider names them to in `allowedUserIdList`, and an external user reaches only the people of their own rooms. A [guarded account](../ai/Guarded-Accounts.md#people) and somebody it shares no room with reach each other only where a provider names them in `allowedUserIdList`. The example gallery refuses users named `*.offlimits`; one service may answer both hooks |
| `fill-source` | Not a Comms hook: a person's or an organization's details for a form of a web page, for the desktop app's "Fill from a contact" (`org.moqui.ui.ShellServices.get#FillRecords`, `/rest/s1/moqui/fill/sources`; [Autofill-Tools §3.8](../../plans/archive/Autofill-Tools.md#38-identity-contact-and-card)). Given `text` the records it finds, given `partyId` that one or none (answers `recordList`, each `{partyId, label, fullName, organization, email, phone, address1, address2, city, region, postalCode, country, countryCode}`); the framework puts the user's own first, from their account and what the providers answer for its party. IronStone: Commons' contacts the user may see; the example gallery has one contact |
| `custom-field-screens` | Not a Comms hook: the screens of the app whose custom fields the current user manages, and the groups a field may be limited to (no parameters; answers `screenList`, `groupList` and `recordLabels`: [Custom-Fields](../data/Custom-Fields.md#who-defines-a-field)) |
| `same-organization` | Not a Comms hook: which users are of the current user's organization (`userIdList`; answers `sameUserIdList`), who then see each other's full names at a record both have open ([Entity-Watch](../logic/Entity-Watch.md#who-else-is-here)). Mantle answers it from its conf |
| `shell-indicator` | Not a Comms hook: the status chips of the shell's app bar for the current user (called with no parameters; answers `indicators` and `refreshOn`), asked by the shell's `/shellIndicators` ([Qvt-Client, Shell indicators](../ui/Qvt-Client.md)). Maps answers "Sharing location" while the user shares theirs |
| `socket-room` | Not a Comms hook, and only in a component's conf: who may be in a place where people see each other, and what they see there ([Rooms](#rooms)) |
| `world-source` | Not a Comms hook: a reading of the app's data for a place outside the app's screens (the village of IronStone THREE, which says what the service takes and answers). Its `screen`, a path in the app that declares it, guards it: one without a screen is refused, one whose screen the user may not view is left out, and the service runs as that screen, with its grant and entity filters. It is refused as a `mutation` |
| `world-act` | Not a Comms hook: an act on the app's data from such a place, guarded by its `screen` as a `world-source` is. It runs only with `mutation` and the `sourceId` of one act, in the caller's transaction, so nothing runs all acts of an app. Who may only view the screen is refused: an act whose service is authorized as a view (its verb or `authz-action`), or asks for no sign-in, does not run |

A provider runs with the app's authorization and entity filters; a read that fails is left out and named, and a mutation that fails is an error.
On a page of a [suite](../ui/Qvt-Client.md#suites) of apps the providers of that suite are asked. With no page, `call-target` and `chat-target` refuse a user whom
every suite with a provider refuses.

A hook the framework asks for whoever acts, the system with no user included, may also be answered by a component
with no app root, in its `MoquiConf.xml` (`sms-consent`, `shell-indicator`, `same-organization` and `socket-room`; another element there is logged and left out):

```xml
<screen-facade><shell-providers>
    <sms-consent name="mantle.consent" service="mantle.party.MessageSmsServices.check#SmsConsent"/>
</shell-providers></screen-facade>
```

`call#Providers` asks such a provider after the apps' ones, for every caller, with authorization disabled (the conf
that names it is trusted, so its service reads only what the hook asks), even when an app's provider has the same
name, and `get#Providers` lists it with no app. For `sms-consent` a provider that fails refuses the text, as a no does.
`socket-room` is the exception: the notification socket asks it, never `call#Providers`, and it runs as the user with
authorization on ([Rooms](#rooms)).

**The contacts hook of chat's people.** Which of a user's rooms are one person is asked of one service (not a provider:
the framework keeps no contacts), named by the `chat@contact-service` property, else the theme value
`STRT_CHAT_CONTACT_SERVICE` of the user's theme, as the mail contact hook (`STRT_EMAIL_CONTACT_SERVICE`) is.
`ChatPeopleServices.find#ContactPeople` (Rust, `crates/moqui-core/src/service/contacts.rs`) calls it with authorization
disabled, in its own transaction, with `userId` and `addressList` (`tel:+E.164`, `email:address`, `user:userId`; only
the addresses of the user's own rooms, never a JID or a bridge's person, at most 300, at most 60 times an hour a user,
its answer kept three minutes for the user's tabs, devices and mail lines), and it answers `contactList`, the contacts
the user can see with one of them,
each `{contactRef, name, url (a path on this server), addressList}` with its own addresses. The hook
enforces the app's visibility itself. Without one, a user's people come from their rooms and their own changes. Mantle
answers it (`mantle.party.ContactBookServices.find#ContactPeople`, the rules of `filter#ContactAddresses`) and IronStone
names it. A person who is a user of this server shows none of the hook's numbers or addresses.

**Declared actions and panels.** `<ext-action>` and `<ext-panel>` in a screen-extend add items to a slot of a screen
([Qvt-Client](../ui/Qvt-Client.md#declared-actions-and-panels)). Chat's slot is `chat-message-actions`, whose item is
`{chatRoomId, eventSeq}`; IronStone adds Create a task, request and event there, each with `hook="create-from"` so a
user without that provider is not offered it. Calls, Voicemail's slot is `voicemail-actions`, whose item is
`{voicemailId, fromNumber, callSessionId}`, for actions such as Create from and Add to contacts. Inbox, Mail's slot is
`message-actions`, in the More menus of a message and of its thread (for the thread's last message), whose item is
`{store, emailMessageId, communicationEventId}` (`store` `email` with the mail message's id, or `internal` with the internal
message's communication event); an action there with `hook="create-from"` posts Mail's `createRecord` transition, which
hands the message's ids and the action's `kind` to the `create-from` providers as Chat's `createFrom` does (IronStone's
Sales adds Create lead there). Where several apps mount Comms' screens, an action of one app's own work names that app's roots in
`app-root`. An app that mounts them may also [leave parts out and say things in its own
words](../ui/Qvt-Client.md#parts-and-words-of-a-mounted-screen).

**Composer suggestions.** An app may put up to 3 short drafts above a member's composer in a room
(`ChatComposerSuggestion`, `org.moqui.chat.ChatSuggestServices`). They are not messages and not room history: only that
member sees them, and nothing is sent until the member sends.

| Service | Who | What |
| --- | --- | --- |
| `set#ComposerSuggestions` | The app, server side (`allow-remote="false"`) | `chatRoomId`, `userId`, `suggestionList` (up to 3 of `{text, ref}`; text 1 to 200 characters, the same text once), `sourceRef`. An empty list clears them. Refused: `notMember`, `tooMany`, `badText`. |
| `get#ComposerSuggestions` | The member (Chat's `composerSuggestions`) | The texts only; the refs stay with the app. |
| `use#ComposerSuggestion` | The member taps one (Chat's `useComposerSuggestion`) | Out `text`, `ref`, `sourceRef`, `userId`. The text goes in the composer; nothing is sent. Refused `none` when the list changed. |
| `dismiss#ComposerSuggestions` | The member taps × (Chat's `dismissComposerSuggestions`) | Out `refList`, `sourceRef`, `userId`, `dismissed`. |
| `clear#ComposerSuggestions` | The SECA `ChatSendClearsSuggestions` | A message by the member in the room (not in a thread) clears their list. |

Use, dismiss and clear all clear the list. To learn what the member did, an app adds a post-service SECA on
`use#ComposerSuggestion` or `dismiss#ComposerSuggestions` and reads their out-parameters. Each change goes to the
member's clients as a room push (`{kind: room, action: suggestions}`), and the room view reads the list again. The chips
are at least 48 px high and have screen-reader labels. A thread composer shows none.

**Room menu links.** An app may add up to 3 links to one member's room menu (`ChatRoomMenuLink`,
`org.moqui.chat.ChatMenuLinkServices`), for example the app's own settings page. In the single-room mode the room menu is
the only menu, so these links are the way from the chat to the app's other pages. Only that member sees them.

| Service | Who | What |
| --- | --- | --- |
| `set#RoomMenuLinks` | The app, server side (`allow-remote="false"`) | `chatRoomId`, `userId`, `linkList` (up to 3 of `{label, path}`; label 1 to 40 characters; path on this server: it starts with one `/`, at most 500 characters, no space or backslash; the same path once). An empty list clears them. Refused: `notMember`, `tooMany`, `badLabel`, `badPath`. |
| `get#RoomMenuLinks` | The member (Chat's `roomMenuLinks`) | `linkList` of the current user; empty for a user who is not a current member. |

The links show above Leave (or Sign out in the single-room mode). A tap opens the path in the same window. Each change
goes to the member's clients as a room push (`{kind: room, action: menuLinks}`), and the room view reads the list again.
To show a link only for a time, the app sets the list again without it.

IronStone BOSS is the worked example: `runtime/components/addon/mr-boss/screen/Comms.xml` (the mounts and providers) and
`screen-extend/basic-comms/`.

### Links to Comms

A server may have several Comms apps, such as one for each [suite](../ui/Qvt-Client.md#suites), and not everyone may open each. An app
root that mounts the BasicComms screens under their own names (Home, Inbox, Chat, Calls, Panel, Boards, Settings) says so:

```xml
<shell-providers suite="business" comms="true">
```

A link to a room, a call, a mail or a board goes to the Comms app of the person who follows it:

- **Their own** (a page, a menu, the palette, a call on the page): the one of the page's suite, else one of no suite, else another they
  may open.
- **To others** (a notification, a push): the same page under every Comms app, and each recipient gets the first they may open. The app
  of the room's suite goes first, where `comms@room-suite-service` knows it: a service of an app with a suite, given `chatRoomId`, that
  answers `suite`, or nothing for a room it does not know. It may answer `pageParameters` too, a Map that the links under the apps of
  that suite then have, such as the household a room is of for who is in several.
- **A text that all of a room read** (a live location's message): of an app that every one of them may open, else without a link.

Where no suite decides, the app that `comms@app-root` names goes first, then the others in menu order, and last those the launcher hides.
Who may open none gets the setting's. A Comms app that does not say `comms` is known by the setting alone.

Whom a link is for is asked only where a server has more than one Comms app. BasicComms counts also where another app hides it from the
launcher: a server with IronStone BOSS has two, and each notification there asks what its recipients may open, once for those in the same
user groups. The framework alone asks nobody.

Never read the setting for a link. A script asks `CommsLinks.js`:

```js
const comms = ec.resource.script("component://framework/service/org/moqui/ui/CommsLinks.js")
comms.appRoot()                                    // "/qapps/Comms": the current user's, for this page
comms.appRoot(userId)                              // another user's, as for a mail to them
ec.makeNotificationMessage().link(comms.roomLinks(chatRoomId, eventSeq))
comms.links("/Calls/Voicemail?voicemailId=" + id)  // link([...]), or linkList of send#WebPush
comms.linkForAll(comms.roomPath(chatRoomId), chatRoomId, userIds)
```

Rust code has `screen/comms_roots.rs`, and a page `moqui.call.appRoot()`.

### Public rooms

Every user of the server finds, reads and joins a public room (`CrvUsers`). An application whose users share the server with
others says where there are none by a service ECA on `ChatServices.check#PublicRooms` (`available` false), as Mantle does for a
household's request and for a household's room. The services ask it before they list, search, open, make or set one, and so do
those of a private room that its owner lists in Browse for every user to ask into (`find#ListedRooms`, `request#Join`,
`set#RoomListed`).

### Rooms

People who have the same place open see each other move there, wave, and say short things. A place is a component's: a room
of a 3D page, a floor plan, a board game. The framework carries who is where, decides by the component's answer who sees
whom, and keeps nothing: no row, no line of the log above debug and no statistic has a person with a place. These rooms are
not chat rooms.

A component names a service in its `MoquiConf.xml`, and its places are then `<name>/<whatever it calls them>`:

```xml
<screen-facade><shell-providers>
    <socket-room name="acme" service="acme.HallServices.admit#Person"/>
</shell-providers></screen-facade>
```

The service implements `org.moqui.comms.ProviderInterfaces.socket#Room`. It runs as the user with authorization on, unlike the
other providers of a conf, so the user needs a grant to it (for all actions, unless its `authz-action` or verb says view);
without one they are refused, and the refusal is kept as every missing grant is, with the user and the service and not the
place. A call of it is not recorded: it has no trace, and what it logs, or the framework logs of it, its errors too, is at debug
whatever its level. Above debug the log says only that the provider failed. The service answers for this user alone, and cannot
see who opened the socket. So the framework refuses first, at the join and each time it asks again, whoever is not that user: the
session of somebody who signed in as them (Login as), and a presenter's. An agent has no socket, and no access token, app
password or key made for one use opens one.

**Who may be there is the service's to decide.** The rooms and the voices refuse nobody for what their account is: whom the service admits
is told of the others, and hears and is heard by everybody in a space with a `sound`. So the service itself decides about people from outside
(`EXTERNAL_USER`), about [guarded accounts](../ai/Guarded-Accounts.md) (`GUARDED_ACCOUNT`, such as a child's) and about who is on the server only
for a household.

**People from outside.** Whether an account is one from outside the framework finds itself (`ec.user.isOutsideAccount()`: it holds
`EXTERNAL_USER`, or is in no group but `ALL_USERS`; where that cannot be read, it is), and no answer can say otherwise:

- Everybody who is told of them is told that they are from outside (`outside`), and what they are called only by the answer's `publicName`, or
  nothing. No user id, username, `memberId` or tab goes with it, whoever asks and whatever that one knows of them elsewhere, an administrator too.
  A name is what its owner chose, and can be that of somebody who works here: a page shows the mark wherever it shows the name.
- They are told the status and the `userId` of nobody, and a name, which is the username, only of somebody they may write to in the chat. By the chat's
  own rule that is, for who holds `EXTERNAL_USER`, somebody they share a chat with. An account in no group at all, without that permission, may
  write to anybody, and so is told every username: a service that admits such accounts should ask for the permission.

The service's answer:

| Out | |
|---|---|
| `admitted` | anything but true refuses them |
| `shown` | whether the others see them. **One who is not shown is told of nobody**, unless `sees` is `all` |
| `publicName` | for a user from outside alone: what everybody is told they are called. Not given, they are a figure without a name |
| `figure`, `status` | how they look to the others: a map passed on as it is (1,024 bytes at most), and `available`, `away`, `busy` or `call`, which a user from outside is not told |
| `bounds`, `zones` | in metres: where a position may be, and the zones in it, `{id, boxes: [[x0, z0, x1, z1]], sees, enters, seen, sound}`. The first zone that has a position counts. `enters` is whether this user may be in it, and `sees` how they see those who are: `full`, `veiled` or `none`. `seen` true lets those in a zone that this user sees as `none` [be told of them](#seen-from-a-zone). `sound`, a text of 1 to 100 characters, lets the people in it [talk to each other](#voices-in-a-place); it counts where the user `enters` the zone and `sees` it `full` |
| `says` | by word `{crosses, text, seconds, to}`: whether those who see the zone veiled are told that it was said, whether it may carry a text (80 characters), the least time between two of one user, over all their tabs, and with `to` false that it may not be said to one person: then a word with a `to` is not taken. `wave`, `nod`, `shrug`, `point`, `follow`, `unfollow`, `knock` and `bell` need no entry |
| `saysOnly` | true: `says` is the whole list. The user may say no other word, none of those eight either, and is told no other that is said there, and the text of a word only where their own entry for it has `text` |
| `userIds` | whether the page gets the user id of those this user may start a chat with |
| `memberIds` | false unless it is true: whether the page is told the user id of everybody it is told of there, as `memberId`. For a place whose people all have each other in a list already, as those in one call do, so that the page finds somebody in that list. It is no leave to start a chat: that is `userId`, which goes by its own rule |

**Nobody watches unseen.** Besides `shown`, a user is told of another, and hears them, only if the other's answer has the zone the
user is in as `full` or `veiled`: one who stands in a zone that the other's answer has as `none`, or not at all, sees nobody who is not to know
that somebody can be there. `sees` `all` is without this rule too.

<a id="seen-from-a-zone"></a>**The one exception is `seen`**, for a zone that an answer has as `none`: those in it are told of the user, by the rules
for whoever sees the zone the user is in, and hear what they say there; the user is told nothing of the zone, not that it is there, who is in it, or a word
said in it. It is for a counter whose visitors are not to learn who works behind it. **A service that uses it has to have its page tell the user, in words that are always
there, that they can be seen from it**, whether anybody is there now or not; else somebody is watched who cannot know. What it cannot hide is the border: who walks out
of sight there went in.

**Each tab of a user is a person** in a place: it stands where that tab has it, and the user's other tabs are told of it as others are (`own`, with
no name). A page says in its join which tab it is: 8 to 32 small hexadecimal digits, random, which it keeps for a reload. Pages of a user that say
none, or the same, are one person, at the page used last. Whoever is told of more than one tab of a user is told the first four digits of each (`tab`),
to tell them apart, and nobody is told more of it. They are given none for a user they may not know the name of, unless the answer has `memberIds`, nor for one behind the glass, nor
before both have been told; but a `figure` that is the user's own is the same in every tab, and so shows that two are of one. The id a tab has in the place is random and says nothing of the user; it stays through a renewal, a reload and a connection
that was lost, and is another when it comes back after more than ten seconds or at another server of a cluster. A user has at most four
pages in a place on each server; with one more, a lost connection or else the oldest goes (`elsewhere`). They have at most eight ids there
within ten seconds: a page that joins more often gets the one that was left longest ago.

**A block of the chat** between two people, whichever of them made it, holds in a place: neither is told of the other in a zone they see in
full, nor hears them. It holds from the next turn after it was set or lifted on the server that wrote it, and within two minutes on another. In a zone seen veiled a mark is still told of, as it names nobody.

**An answer lasts.** It is asked again every 35 seconds, and at once when the user's own chat status is another or a call of theirs begins or
ends, on whatever device, but no more than once a second. What is another then holds at once: a zone the user lost is one
they are not in and do not see into, a refusal puts them out. Whose web session ends, by a sign-out, on *Your account* or by a new password, is out at once
(`refused`) and not asked for. A failure lengthens nothing: 60 seconds after the last good answer
was asked, the user is out. Answers are asked again on workers of their own (four at once), so that no crowd of joins makes the
time of those who are in a place run out. Of joins four are asked at once, one a person, and only the last one of a page, if it
still stands by then: one who opens several pages in slow places waits for one after the other.

**Veiled**: those who see a zone so are told, once a second, where somebody is and whether they move, and not who. The
id is random, another one at each change of zone, and never told beside that person's own: one who walks from a zone seen in full
into a veiled one goes, and a mark appears a second later at the earliest; one who comes out is told of a second after their mark
went at the earliest. A mark hides who somebody is, not that they are there and where. **Whoever watches the border can often
tell**: the mark that appears by the door just after Ann walked in is hers, and Ann who comes out of it was the mark that went
there, along the way it was seen to take. So does whoever sees her in another place at the same time, on a second page: the mark that appears here
as she leaves there is hers. Where that is too much, give the zone as `none`.

**The frames** are JSON text on the notification socket, `room` the first member. How a page speaks them is in
[Qvt-Client](../ui/Qvt-Client.md#people-in-one-place).

| From the page | |
|---|---|
| `{"room":"join","place":"acme/hall","at":[x,z],"turn":0,"no":1,"tab":"a3f20b11c9d8"}` | in metres and degrees; `no` comes back in the answer, and `tab` is optional. A socket is in one place: the join leaves the one before. A join of the same place asks the service anew at once, as when what it says of the user is another, and they are there as they were until it answers |
| `{"room":"at","at":[x,z],"turn":90,"gait":1}` | `gait` 0 stands, 1 walks, 2 runs, 3 sits. One that is out of bounds, in no zone or in one the user may not enter is not taken, and they stay where they were. At least every 20 seconds, also when they stand: after 90 seconds of nothing they are out |
| `{"room":"say","what":"wave","to":id,"at":[x,z],"text":"..."}` | the last three optional; `to` is one the page is told of |
| `{"room":"leave"}` | |

| To the page | |
|---|---|
| `joined` `{place, no, me, tab, full, veiled, shown, voice, outside, name, people}` | `voice` is whether this page can have a voice on this server. `me` is the page's own id there, `tab` what others may be told of its tab, `full` and `veiled` the zones they see so. `outside` (true) and `name`, for a user from outside alone: what the others are told of them, `name` null for nothing. It comes again when those or `voice` change |
| `people` `{place, in, out}` | who came, or is told otherwise (`{id, name, figure, status, outside, userId, username, memberId, tab, own, hears, speaks}`; `name` null for one who is not named to this user, `status` null for a user from outside, but on their own other tabs; `outside` true for one from outside, who has none of the ids; `tab` where the page is told of more than one tab of that user, `own` true for the user's own other tabs; `username` with a `userId`, where it is not the name; `memberId` where the service's answer has `memberIds`; `hears` and `speaks` true for one in the same space who listens, and whose microphone is on), and the ids of who went |
| `snap` `{place, at: [[id,x,z,turn,gait]], veiled: [[id,x,z,moving]], more}` | up to five times a second, as somebody moves: all whom the page sees, in whole centimetres and degrees. The nearest 50 are told and the others counted in `more` |
| `say` `{place, from, what, to, at, text}` | as positions are told; `from` and `to` null where the zone is seen veiled, and not told at all there within a second of the sender's crossing. What is said to one person is told to those who are told of that person too, its `text` to that person alone |
| `left` `{place, why}` | of the page's place, or of one it asked to join and is not in: then it is still where it was. `refused`; `gone`: nothing was heard of the page; `full`: the place, or the server, is, or the page joins too often; `elsewhere`: the page joined another place, or the person has more than four pages in this one; `off` |

Names, but those of [people from outside](#rooms), are those `WatchServices.get#UserNames` gives the viewer, as where people edit a document together, and nobody is told of before theirs
was asked for. A name is what its owner typed: line breaks, control characters, those that turn the direction of text and those without a width are
taken out, and it is cut at 60 characters. Two people can have the same name, so a page shows the username where it offers to write or call.

**A slow client** never loses a notification or a call to them, nor its socket: positions are not in the socket's queue. The
newest waits beside it in place of the one before, and while the client has more than 16 kB of them unread it is sent none. Nor
does a notification wait for a place: what a page says is left for the next turn, which works out what everyone sees on a
thread of its own.

**On a cluster** the members that have people in the same place tell each other of them ([what they believe of one
another](../security/Attack-Surface-Cluster-Edge.md)). With the `notify` transport they do not, as that goes through the
database: people then see those on their own server.

**Settings** are attributes of the `webroot` webapp's `/notws` `endpoint`, and hold as soon as they are changed: `rooms` (`true`;
`false` puts everyone out), `rooms-open` (200 places on a server), `room-people` (200 pages in a place), `room-frame-bytes` (512)
and `room-moves-per-second` (10), and those of the [voices](#voices-in-a-place).

**What it takes.** People who walk in one place, ten positions a second each, on one core of an Apple M1 Pro in a debug build:

| People | Of the core | A turn | To a page | In all |
|---|---|---|---|---|
| 50 | 5% | 5 ms | 7 kB/s, 5 frames/s | 345 kB/s |
| 200 | 29% | 36 ms (68 at most) | 8 kB/s, 7 frames/s | 1.5 MB/s |

That is the deciding and the JSON, without the sockets' own writes and TLS (`room_tests.rs` `a_crowd_that_walks_in_one_place`,
by hand). The bytes grow with the square of the people up to 50 in sight, then with their number. The places of a server take
their turns one after the other, five times a second: when all of them together need more than 200 ms, positions and joins come
later, and nothing else on the sockets waits. All that the settings allow at first, 200 places of 200 people, was not measured,
and is by these numbers more than one server does at that pace.

#### Voices in a place

People in one zone can talk to each other where the component gives that zone a `sound`. The zones of a place with the same `sound` are
one space, and **anybody in a space can hear all who speak in it, however far away they stand**: how loud a voice is by the distance is
the page's work, and a browser can be made to play it otherwise. Whoever designs a place gives two zones two sounds where one is not to
hear the other, and none where nobody is to be heard. It is no call: it does not ring, has no list of participants, is not recorded, has no
captions and no agent, and nothing of it is kept, neither who talked nor when. How the sound travels is in
[WebRTC, Voices in a place](../interfaces/WebRTC.md#voices-in-a-place).

A voice is wanted by the page, on the user's press, and allowed by the server, which asks at every turn: the user is shown and is the
one their tab is seen as, does not see `all`, has no `status` `call` and no call on any page or device of theirs, and has been in the space for one second.
Of those there a page is sent the voices, and hears the user, only of whom it is told as a person: not one with a block between them, not one
in a zone seen veiled, none of the user's own other tabs, and nobody behind the nearest 50. Who begins to listen hears a speaker once the speaker's page
has read that they do (it answers a ping that goes with the card), so never while that page's connection stands still. What ends any of that ends the sound in the same turn, a
fifth of a second at most: a block, a door, a call that is answered on a phone, a sign-out and a session that is ended. What only the component's service
knows ends it when that is asked again: a right or a zone that was taken away within 35 seconds. An account that is disabled and a service that gives no good
answer any more end it within a minute. The sound ends then, not before.

A person who goes to another space is silent there for a second, and with the **microphone off**: it is on only where its user turned it on.
One microphone of a user is on at a time, that of the page where it was turned on last.

| From the page | |
|---|---|
| `{"room":"voice","do":"want","listen":true,"no":1}` | It wants a voice, to listen too or (`false`) to speak alone. That holds over doors, until `off`, a closed socket or a minute in no place |
| `{"room":"voice","do":"off","no":2}` | Out at once |
| `{"room":"voice","do":"mic","on":true,"in":4}` | The microphone, on only for the `in` the page has now, in state `on` and with its line connected |
| `begin` and `restart` `{line, sdp}`, `candidate` `{line, candidate}`, `again` `{line}` | On the page's own line alone. The first offer, once; a restart of ICE; a candidate, which is not needed; and that the connection is lost for good, for which a new line comes. An SDP may be 64 KiB, everything else `room-frame-bytes` |

| To the page | |
|---|---|
| `{"room":"voice","no","state","why","in","listen","mic","micWhy","line","ice"}` | What holds now. `state` is `on`, `wait` or `off`; `in` another number with each space; `line` the name of the page's connection, secret to it, and `ice` its ICE servers. **One without `line` means that the connection is to be closed.** `micWhy`: `door`, `elsewhere` (turned on in another tab) or `lost` |
| `{"room":"voice","line","answer"}`, `{"room":"voice","line","is"}` | The answer to an offer; that the connection is `connected`, or `lost` |
| `{"room":"voice","line","slots":[id, 0, ...]}` | Whose voice is on each of the eight lines the page receives on, by the `id` of the cards, 0 for nobody |
| `{"room":"voice","line","error"}` | `badSdp`, `notVoice`, `tooLarge`, `unknown` (no line of this socket) or `rate`; `line` is null for a word that names none |

`why` of `wait` is `notShown`, `noSound`, `crossing` (less than a second in the space), `call` or `later` (no room, or the line was lost: it is tried
again after 15 seconds, or one; or the server's voices are gone, for less than a minute); of `off` it is `asked` or `none`, one word for whatever makes that there are no voices here. A line stays for ten
seconds at a door, with nobody to hear; for every other reason it ends at once. A page may say 30 of the first three words in a minute and 120 on its
line, and a user is given 10 lines in a minute and has 4 at once. Past that it is told `rate`, but silence is never refused: `off` and
`mic` off are then taken with the next turn.

There are voices only while [call media](../interfaces/WebRTC.md#turning-it-on) runs on the server, and **not on a cluster with another live
member**, whose people would be seen in the space and not heard. When they go, as with a media server that starts anew, all sound and every line end at once. If they
are back within a minute, who listened hears again, with the microphone off; else each page that wanted a voice is told `off`, and all are sent `joined` with `voice` false, and
again as they come back. The settings, of the same `endpoint`: `room-voices` (`true`), `room-voice-people` (50 with a
line in one space) and `room-voice-lines` (100 on the server; they do not count among its calls).

### Invite-only rooms

An app may add a room type whose `ChatRoomType` value has `optionValue="invite-only"`. A person becomes a current member
of such a room only by an invite of a member that they accept (`org.moqui.chat.ChatInviteServices`):

| Service | Caller | What it does |
| --- | --- | --- |
| `invite#Person` | A current member | A pending invite (`ChatRoomInvite`) for 30 days; the person is told (`ChatRoomInvite`). A person the member may not reach answers as not found. |
| `accept#RoomInvite` | The invited person | They join (the membership event `via: invite`); each sharer of the room's live location audience is told ([Maps, A chat room as the audience](Maps.md#a-chat-room-as-the-audience)). |
| `decline#RoomInvite`, `find#MyRoomInvites` | The invited person | Decline it; their pending invites. |

The rule `ChatRoomMemberInviteOnly` (`framework/entity/ChatInviteOnly.eecas.xml`) refuses every other write that makes
someone a current member: a bridge's member, an administrator's generic write, an import (also one with entity ECA rules
off), and the other chat services (`add#Member`, invite links, join requests). It takes the room maker's first row of a
room with no member yet, and a seed or install load. An accepted invite lets its person in once. Such a room takes no
invite link and has at most `location@max-audience` members. A member who leaves, is taken out or blocks the room ends
their own location shares with it.

In a room of any type, a person whom somebody else takes out loses the invites to it that they have not answered
(`ChatRoomInvite` becomes `CriExpired`): a new invite lets them back in. Someone who leaves by themselves keeps theirs.

## Tests

`./moq test basic-comms`: the user search, the System Voice screens and no call into Mantle or an app component
(`BasicComms`), a bridged room and System, Chat Bridges (`BasicCommsBridges`), the mail settings and Inbox of a
user with no party, Compose retried by `clientRef` (`BasicCommsComposeRef`), the change cursor, requests once by `clientRef`, conflicts and chunked uploads (`BasicCommsSync`), the drive picker (`BasicCommsFiles`), chat, the call screens and recordings (`BasicCommsCalls`), the
provider hooks and the app's parts through both mounts, Text a number (`BasicCommsTexts`), people across networks (`BasicCommsPeople`). `./moq test framework --spec ChatSuggest`: composer suggestions. `./moq test framework --spec ChatMenuLink`: room menu links. `cargo test -p moqui-channels`:
texts and MMS against a fake Telnyx ([SMS, Tests](../interfaces/SMS.md#tests)). `./moq test framework --spec Voice`: caller ID, international
and premium, the limits, failed sign-ins blocked per source, emergency readiness and routing, calls coming in and the
phone's events. `./moq test framework --spec Voicemail`: busy and unanswered calls to voicemail, private audio, the PIN
and its limits, notices, transcription and its retry, and the trash. `./moq test framework --spec SipDevice`: desk and
soft phones (credentials once, rotation, revocation, ringing beside the tabs with the first answer winning, voicemail
after the tabs and phones ring or a phone declines, a phone's own call). `./moq test framework --spec CallHandling,RingGroup`:
the rules, schedules across a time zone, forward loops and permissions, do not disturb and call waiting, simultaneous ring,
the strategies, the shared box, and the first answer winning. `./moq test framework --spec ChatSchedule`: scheduled
sends and their refusals at the send time, a bridged room's delivery, an encrypted room's message held by its device,
and reminders; `cargo test -p moqui-core --lib chat_push`: a reminder's push. `./moq test framework --spec ChatKeys`: crypto devices,
their keys and to-device messages; `./moq test-client basic-comms --serve --spec CryptoFlow`: two browsers exchanging an
Olm-encrypted message ([Chat keys](../interfaces/Chat-Keys.md#tests)). `./moq test framework --spec CallEncryption`: the
policy and every refusal of end-to-end encrypted calls, an encrypted room's calls among them; `./moq test-client basic-comms --serve --spec EncryptedCallFlow`:
an encrypted call in three browsers ([WebRTC, Encrypted calls](../interfaces/WebRTC.md#encrypted-calls)). The lock and
the notes: `./moq test-client webroot --offline --spec WebrootChat` (the rules of `moqui.chat.e2eeLabel`), and the
acceptance walk `./moq accept basic-comms --spec ChatLabels` (each room's label on a phone and a desktop). Live location:
`./moq test framework --spec ChatLocation` (the room's members see it and nobody else, the message's share id and words,
a send again by its clientRef, a member added later and one who left, those left out when it starts, one taken out of the
room or blocked later, an encrypted room and a non-member refused, a bridged room's words), `./moq test-client webroot
--offline --spec WebrootChat` (`moqui.chat.live`: the pushes and the page's sender, its statuses, a lost sign-in, the
chip's note) and `./moq test-client basic-comms --offline --spec ShellSync` (the card's live update and its end, the
owner's card, the delete dialog). `cargo test -p moqui-xmpp` and
`cargo test -p moqui-host --test it -- xmpp::`: XMPP clients against recorded stanzas and on a real server ([XMPP,
Tests](../interfaces/XMPP.md#tests)). IronStone's own parts are in its specs (`Inbox`, `Compose`,
`Chat`, `CommsHome`, `InboxMailboxes`, `MailAccounts`, `MailSettings`).
