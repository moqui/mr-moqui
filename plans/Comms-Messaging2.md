# Comms Messaging 2

Status 2026-12-02: being built in phases MG1 to MG12 (§1 status below; §2 to §5 designed, then built, in that order of batches). The questions it asked are decided (§7, 2026-11-30). The first plan, [Comms-Messaging](archive/Comms-Messaging.md), is
archived with its phases 0 to 22 built (2026-11-16 to 18): the phone layout, notifications, E2EE labels and E2EE by
default, calls, reactions and details, the user's own number, business RCS and its rich features, block and spam,
GroupMe, scheduled send, disappearing messages, invite links, text members of a room, events, stickers and location,
screen security, and people across networks. Its design stays the reference for all of these, and its §19.1 holds
the decisions made; the guides are [Comms](../docs/tools/Comms.md), [Mobile-Client](../docs/ui/Mobile-Client.md),
[Chat-Bridges](../docs/interfaces/Chat-Bridges.md), [SMS](../docs/interfaces/SMS.md), [RCS](../docs/interfaces/RCS.md)
and [GroupMe](../docs/interfaces/GroupMe.md).

This plan carries what that plan left: the small follow-ups its phases named (§1), and the four pieces of its §17 that
are next: the phone's SIM texts (§2), the default phone app (§3), the Android contacts sync (§4) and the iMessage
adapter (§5). Each of §2 to §5 needs a design before it is built. The checks on a real phone and with live providers
are in [Testing-Needed](Testing-Needed.md#comms-on-a-phone); the rest of §17 (the Signal adapter, history imports,
encrypted polls and events, GIF search, personal RCS, the "Left out" lists) is in [Future-Plans](Future-Plans.md#comms).

Contents: [1 follow-ups](#1-follow-ups) · [2 SIM texts](#2-the-phones-sim-texts-sim-sms) ·
[3 default phone app](#3-the-default-phone-app-sim-dialer) · [4 contacts sync](#4-android-contacts-sync) ·
[5 iMessage](#5-imessage-adapter) · [6 order](#6-order) · [7 decisions](#7-decisions)

## 1. Follow-ups

What the built phases left, from their status entries in the archived plan, checked against the code on
2026-11-29. Size: small is under about 150 lines in one or two files with no new design; medium is more files or a
client and server part.

### Features

| Item | Size | Where | Source |
|---|---|---|---|
| RCS: several numbers on one RCS bridge, with per-person routing and the opt-out across them (today one number per bridge) | medium | `moqui-channels` `sms.rs`, `providers/{twilio,sinch}/rcs.rs`, `Voice.js` | phase 10 |
| RCS only, per room and per message: a stored room field and a composer option (today only bridge-wide, `smsFallback` false) | medium | `ChatEntities.xml`, `Chat.qvue`, `Sms.js` | phase 10 "Left out" |
| RCS: our read receipts out, with a setting of their own | small | `chat_bridge_provider.rs`, the RCS modules, Settings › Chat | phase 13 |
| RCS: rich messages (chips, cards) in direct sends and from the terminal | medium | `ChatRich.js`, `ChatTui.xml` | phase 13 |
| Android: a reminder's notification shows its body and opens the message, not only the app (the APK shows the title only) | small | `ChatNotifications.kt`, `push.rs` | phase 15 |
| A message scheduled in an encrypted room sent by the phone app in the background (today only when the app is open) | medium | `moqui-mobile` `push.rs`, `WebrootChat.js` | phase 15 |
| A chat push carries the sender's avatar | small | `chat_push.rs`, `ChatNotifications.kt` | phase 2 |
| Moving a call on the direct (peer-to-peer) path goes through the media server first, with a short gap: move it on the direct path | medium | `WebrootCall.js`, `Calls.js` | phase 4 |
| The desktop and mobile shell's palette has no Recent or Saved finds (the web palette has them; the shell keeps no titles) | small | `crates/moqui-desktop/shell/screens/Root.qvue` | phase 8 |
| Threads: a message with no reply is not a thread; the mail line on a person's chats reads only the latest 300 matching messages of 180 days | small | `find#ChatThreads`, `mailLines` in `WebrootChat.js` | phase 8 |
| A verification request from another person while no encrypted room is open shows only on My devices: show it in the shell | small | `WebrootCrypto.js`, `Devices.qvue` | phase 3 |
| The phone's calling account: its on or off is not read (Telecom asks `READ_PHONE_NUMBERS`), so the check says "on" only once a number came through it | small | `DialAccount.kt`, `PushCheck.kt` | phase 9 |

### Tests

| Item | Where | Source |
|---|---|---|
| The SDK forwarding room keys to a verified device that has no key backup | `basic-comms/test/client/CryptoFlow.spec.js` | phase 12 |
| A GroupMe direct conversation's person (`ext:`) has no server spec of its own | `basic-comms/test/BasicCommsPeople.spec.js` | phase 22 |
| Browser walks of what has none: Send later, its bar and list, Remind me and Activity's reminders (not added to `ShellSync`: the basic-comms client suite was at 11.4 s of 12 s); the invite dialogs and the join page; Add by phone number; the spam rail's chip, banner and menus. They go in acceptance (§7) | `basic-comms/test/acceptance/client/` | phases 11, 15, 17, 18 |

### Status

Built 2026-12-02 (Android parts read and checked statically only; their phone checks are in
[Testing-Needed](Testing-Needed.md#comms-on-a-phone)):
- **MG1**, row 1: several numbers on one RCS bridge; a person's RCS messages go to the room on the number they last
  texted with (no stored home number: the newest pair room wins, else the home number); a STOP, START or HELP to any
  number of the bridge is written for all of them. Row 3: our read receipts out for Sinch (`read_message_event`), behind
  the per-user Read receipts to RCS (off by default) and a bridge's `readReceipts`; Twilio documents none
  ([RCS](../docs/interfaces/RCS.md)).
- **MG2**, row 5: a reminder shows its body and opens the room at the message. Row 7: a push carries `senderUserId` and
  an outside sender's https avatar link; the phone draws initials and fetches an outside avatar. A local user's picture
  waits for the server to keep one. Row 12: the calling account's on or off read where Telecom allows it (Android 8 to
  11 and 15 on; 12 to 14 with `READ_PHONE_NUMBERS`, asked from the check after a reason), the new `disabled` row.
- **MG3**, row 8: Move to this device stays on the direct path (a second peer connection, the media server only when it
  fails within 8 s). Row 9: the shell palette's Recent and Saved finds. Row 10: the mail line asks per person; a
  message with no reply stays no thread, since Reply in thread stores nothing until the first reply. Row 11: another
  person's request to verify shows in Chat in any room and in the shell where no screen shows it. T2 built, with the fix
  it found (a GroupMe person's best way).
- Row 6 moved to [Future-Plans](Future-Plans.md#comms) with its design. T1 goes to acceptance (the client budget), not
  `CryptoFlow`.

## 2. The phone's SIM texts (`sim-sms`)

The app becomes Android's default SMS app for the phone's own SIM, as an optional build. From the archived plan's §10,
§13.4 and §15.

**Decided** (archived §10, §19.1):
- A cargo feature `sim-sms` in `moqui-mobile` turns on an optional crate `tauri-plugin-sim-sms`, whose Android library
  is merged only with the feature, so the default APK asks for no SMS permission. Release builds make the default APK
  and one "phone" APK with `sim-sms` and `sim-dialer` (§3), a direct download only, not on Google Play (§7).
- The plugin has what the default SMS role needs: an `SMS_DELIVER` receiver, a `WAP_PUSH_DELIVER` receiver for MMS, the
  `RESPOND_VIA_MESSAGE` service, and the `sms:`, `smsto:`, `mms:` and `mmsto:` links.
- SIM texts stay on the phone by default. A per-user switch, off by default, syncs SIM threads to the server as rooms,
  so they show on the desktop and the web; the switch says synced texts are stored on the server. Both are in the
  first version.
- Taking the role: before Android's role dialog the app says that RCS chats on this SIM fall back to SMS and MMS while
  MR Moqui is the default SMS app, and come back if Google Messages is made the default again; the user chooses (§7).
- MMS through Android's own `SmsManager.sendMultimediaMessage` and `downloadMultimediaMessage`, which do the carrier
  and APN part; the plugin encodes and decodes the MMS PDUs itself, with no outside library (§7).
- The SIM and a Google Messages for Web bridge (if one is ever built, [Future-Plans](Future-Plans.md#comms)) never
  serve the same number.

**Design needed:**
- MMS: the PDU encoder and decoder (the parts a text, pictures and a group need), and where the content is kept.
- A synced SIM thread: its room and bridge types (the phone is the bridge), how a text sent from the desktop goes out
  through the phone (a push and the Rust outbox), and what the room shows while the phone is off.
- How SIM threads and server rooms show together in the list, and a person who has both a SIM thread and a room on the
  user's number at the provider (phase 22's person card is the place).
- Reading the phone's existing messages once into the synced rooms (archived §15), with an outside id per message so
  it can run again.

**Done when:** with the role given, a text and an MMS each way on the SIM, a group MMS, a notification and a reply from
it; with the sync on, the same thread on the desktop, and a text sent there goes out through the phone.

Size: large. Files: a new `crates/tauri-plugin-sim-sms`, `moqui-mobile` (`Cargo.toml`, `lib.rs`, the Gradle build),
`ChatEntities.xml` and `ChatBridgeServices.xml` for the synced room, `Chat.qvue`, [Mobile-Client](../docs/ui/Mobile-Client.md).

## 3. The default phone app (`sim-dialer`)

The app becomes Android's default phone app (`ROLE_DIALER`) and handles every call on the phone: the SIM's carrier
calls, the user's number on the SIP provider and Moqui calls. From the archived plan's §14.7.

**Built already:** the Dialer screen and `place#PhoneCall`; the ring screen over the lock screen for Moqui calls; the
self-managed Telecom calls; a managed `tel` calling account that hands a dialed number to the app (phase 9); server
voicemail; the Blocked list (phase 11).

**New:**
- An `InCallService`: carrier calls on the same call screen as Moqui calls, with hold, mute, speaker, Bluetooth, merge
  and swap through Telecom.
- The line per call: the SIM, the provider's number (`place#PhoneCall`) or a Moqui call to a user; the default by
  contact, then the last used.
- One call log: the SIM's (Android `CallLog`), the provider number's and Moqui calls (the server's call history),
  merged and by person.
- A `CallScreeningService` that blocks the numbers on the user's Blocked list and, as an option, silences unknown
  callers.
- Emergency numbers always on the SIM and the carrier, never through the server, never delayed.

**Build:** a cargo feature `sim-dialer` with its Android parts in an optional plugin crate, like `sim-sms`. The default
APK has no `CALL_PHONE`, `READ_CALL_LOG` or `ANSWER_PHONE_CALLS`; Google Play allows the call log only for the default
phone app, so it is in this build only. `sim-sms` and `sim-dialer` ship as one "phone" APK, a direct download (§7). Android
deprecates the self-managed `ConnectionService` at API 36 and `androidx.core.telecom` has no managed account (archived
§9 status); the design says which Telecom path each part uses.

**Done when:** with the role given, a carrier call in and out, a call in and out on the provider's number, and a Moqui
call all use the app's screens and appear in one call log; an emergency number goes to the carrier at once.

Size: large. Files: a new plugin crate, `CallConnectionService`, `CallAudio.kt`, `DialAccount.kt`, `Calls/History.xml`,
`CallServices.xml`.

## 4. Android contacts sync

An Android sync adapter: an Android account "MR Moqui" that syncs the server's CardDAV contact books into Android's
contact store, both ways, so the phone app, the keyboard and the car see them. From the archived plan's §14.8.

**Built already:** the server's CardDAV books, with mr-mantle (`ContactDavServices`, [Sync](../docs/interfaces/Sync.md)):
personal books read and write, shared books read only; app passwords; reading the phone's own contacts for names on
phone rooms and the new-chat search (phase 9, `PhoneBook.kt`, never sent to the server); people across networks with
the app's contacts through a hook (phase 22). An outside CardDAV app (DAVx5 with an app password) syncs the books
today.

**New:**
- The sync adapter in the default APK: `READ_CONTACTS` and `WRITE_CONTACTS` asked at first use with a reason; the
  account made per signed-in MR Moqui account, with an app password the app makes for it when the account is added
  (nothing typed; it shows in the user's app passwords and is revoked there on its own); shared books read only on the
  phone (§7).
- Caller names and photos for SIM, provider and Moqui calls and texts from the synced contacts.
- The sync needs mr-mantle: a server without it keeps no contacts, and the app does not offer the account there (§7).

**Done when:** a contact made or changed in Android's Contacts under the MR Moqui account shows on the server; one
changed on the server shows on the phone within a minute; a call and a text from it show its name and photo.

Size: medium to large. Files: new Kotlin (`ContactsSyncAdapter`, its service and authenticator XML), `moqui-mobile`
(`lib.rs`, `commands.rs`), `moqui-dav` for anything the adapter needs of the CardDAV server.

## 5. iMessage adapter

Apple has no API. A Mac that stays on, signed in to the user's Apple ID, runs BlueBubbles Server; the adapter talks to
its REST API and event socket. From the archived plan's §13.3.

- **The adapter** `crates/moqui-channels/src/bluebubbles.rs`, a bridge type `CbtIMessage`: messages, attachments, read
  state and group chats. Tapbacks, edits, unsend and typing need BlueBubbles' Private API, which needs System
  Integrity Protection turned off on the Mac. They are turned on when the Mac's BlueBubbles reports its Private API,
  and the basic API serves the rest (§7). Tapbacks map to reactions. Behind a cargo feature, off by default
  (`moqui-channels` has none yet).
- **BlueBubbles' address** is a bridge setting, so the Mac is wherever the operator has it; a System screen shows its
  health (§7).
- **Risks.** Apple can block an Apple ID for unusual volume; the Mac and the server both read every message.
- **Without a Mac** iPhone users get SMS and MMS from the user's number, as today.
- **History.** BlueBubbles' backfill in pages of 1,000 when the bridge is made.

**Done when:** a text, a photo and a tapback each way with a real iPhone, in a direct chat and a group, and the room
shows the iMessage label.

Size: large. Files: `moqui-channels` (`bluebubbles.rs`, `Cargo.toml`), `ChatEntities.xml`, `ChatBridgeServices.xml`,
Settings › Chat, a new `docs/interfaces/iMessage.md`.

## 6. Order

The follow-ups (§1) as they come up, many of them from the phone checks in Testing-Needed. Then, decided 2026-11-30:
1. Contacts sync (§4): the default APK, no new permission class, useful on every phone.
2. The default phone app (§3) and the SIM texts (§2), one "phone" APK.
3. The iMessage adapter (§5).

Each of §2 to §5 starts with its design, written into this plan and checked against the code, then the build.

## 7. Decisions

The questions this plan asked, from the archived plan's §19.3 and §19.4 and from writing it, answered 2026-11-30.

| Question | Decided |
|---|---|
| Are `sim-sms` and `sim-dialer` in the next batch, though they serve only a phone that keeps its SIM line? | Yes, both: many users keep their carrier SIM, and these make the app their one messaging and phone app |
| The default SMS role turns off Google Messages' RCS on that SIM (archived §19.4 Q8) | The app warns before the role dialog (RCS chats fall back to SMS and MMS, and return with Google Messages as the default), and the user chooses |
| MMS on the SIM | Android's `SmsManager` MMS calls for the carrier part, and the plugin's own PDU code; no outside library |
| How the phone builds ship | One "phone" APK with both features beside the default APK, a direct download only (F-Droid later); not on Google Play |
| The contacts sync's credential for CardDAV | An app password the app makes when the account is added, listed and revocable among the user's app passwords |
| The contacts sync on a server without mr-mantle | It needs mr-mantle; without it the account is not offered. Nothing new in the framework |
| The Signal adapter (an unofficial client; plaintext on the server) | Not in this batch: moved to [Future-Plans](Future-Plans.md#comms) |
| Where a bridge's sidecar runs, and who runs it | The operator's choice: its address is a bridge setting (the same server or another machine), the operator runs it as a service, and a System screen shows its health |
| A GPL-3 sidecar (`signal-cli`) | MR Moqui does not bundle it; the operator installs it, as the docs say; recorded in License-Review when the adapter is built. Not a blocker |
| iMessage: BlueBubbles' Private API (System Integrity Protection off) | The basic API, with the Private API's tapbacks, edits, unsend and typing turned on when the Mac reports it |
| The browser walks of §1 | Acceptance; the basic-comms regression budget stays |
| The live-provider checks | For v0.1.0, with the checks on a phone ([Testing-Needed](Testing-Needed.md#comms-with-live-providers)) |
