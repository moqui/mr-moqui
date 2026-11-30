# Comms Messaging 2

Status 2026-11-29: plan; nothing here is built. The first plan, [Comms-Messaging](archive/Comms-Messaging.md), is
archived with its phases 0 to 22 built (2026-11-16 to 18): the phone layout, notifications, E2EE labels and E2EE by
default, calls, reactions and details, the user's own number, business RCS and its rich features, block and spam,
GroupMe, scheduled send, disappearing messages, invite links, text members of a room, events, stickers and location,
screen security, and people across networks. Its design stays the reference for all of these, and its §19.1 holds
the decisions made; the guides are [Comms](../docs/tools/Comms.md), [Mobile-Client](../docs/ui/Mobile-Client.md),
[Chat-Bridges](../docs/interfaces/Chat-Bridges.md), [SMS](../docs/interfaces/SMS.md), [RCS](../docs/interfaces/RCS.md)
and [GroupMe](../docs/interfaces/GroupMe.md).

This plan carries what that plan left: the small follow-ups its phases named (§1), and the five pieces of its §17 that
are next: the phone's SIM texts (§2), the default phone app (§3), the Android contacts sync (§4), and the Signal and
iMessage adapters (§5, §6). Each of §2 to §6 needs a design before it is built. The checks on a real phone and with
live providers are in [Testing-Needed](Testing-Needed.md#comms-on-a-phone); the rest of §17 (history imports,
encrypted polls and events, GIF search, personal RCS, the "Left out" lists) is in [Future-Plans](Future-Plans.md#comms).

Contents: [1 follow-ups](#1-follow-ups) · [2 SIM texts](#2-the-phones-sim-texts-sim-sms) ·
[3 default phone app](#3-the-default-phone-app-sim-dialer) · [4 contacts sync](#4-android-contacts-sync) ·
[5 Signal](#5-signal-adapter) · [6 iMessage](#6-imessage-adapter) · [7 order](#7-order) ·
[8 open questions](#8-open-questions)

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
| Browser walks of what has none: Send later, its bar and list, Remind me and Activity's reminders (not added to `ShellSync`: the basic-comms client suite was at 11.4 s of 12 s); the invite dialogs and the join page; Add by phone number; the spam rail's chip, banner and menus. Each goes in acceptance, or in the regression suite if the budget allows (§8 Q12) | `basic-comms/test/client/`, `test/acceptance/client/` | phases 11, 15, 17, 18 |

## 2. The phone's SIM texts (`sim-sms`)

The app becomes Android's default SMS app for the phone's own SIM, as an optional build. From the archived plan's §10,
§13.4 and §15.

**Decided** (archived §10, §19.1):
- A cargo feature `sim-sms` in `moqui-mobile` turns on an optional crate `tauri-plugin-sim-sms`, whose Android library
  is merged only with the feature, so the default APK asks for no SMS permission. Release builds make the default APK
  and one with `sim-sms`.
- The plugin has what the default SMS role needs: an `SMS_DELIVER` receiver, a `WAP_PUSH_DELIVER` receiver for MMS, the
  `RESPOND_VIA_MESSAGE` service, and the `sms:`, `smsto:`, `mms:` and `mmsto:` links.
- SIM texts stay on the phone by default. A per-user switch, off by default, syncs SIM threads to the server as rooms,
  so they show on the desktop and the web; the switch says synced texts are stored on the server. Both are in the
  first version.
- The SIM and a Google Messages for Web bridge (if one is ever built, [Future-Plans](Future-Plans.md#comms)) never
  serve the same number.

**Design needed:**
- MMS send and receive: the PDU encoding, the APN and the download of MMS content.
- A synced SIM thread: its room and bridge types (the phone is the bridge), how a text sent from the desktop goes out
  through the phone (a push and the Rust outbox), and what the room shows while the phone is off.
- How SIM threads and server rooms show together in the list, and a person who has both a SIM thread and a room on the
  user's number at the provider (phase 22's person card is the place).
- What becomes of RCS: an app that takes the default SMS role turns RCS off in Google Messages for that SIM (§8 Q1).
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
phone app, so it is in this build only. `sim-sms` and `sim-dialer` can ship as one "phone" APK (§8 Q4). Android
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
  account made per signed-in MR Moqui account, its credential the account's own (no app password typed); shared books
  read only on the phone.
- Caller names and photos for SIM, provider and Moqui calls and texts from the synced contacts.
- A server without mr-mantle keeps no contacts: what the adapter offers there (§8 Q6).

**Done when:** a contact made or changed in Android's Contacts under the MR Moqui account shows on the server; one
changed on the server shows on the phone within a minute; a call and a text from it show its name and photo.

Size: medium to large. Files: new Kotlin (`ContactsSyncAdapter`, its service and authenticator XML), `moqui-mobile`
(`lib.rs`, `commands.rs`), `moqui-dav` for anything the adapter needs of the CardDAV server.

## 5. Signal adapter

A linked device, as Signal Desktop is, through `signal-cli`. From the archived plan's §13.2 and §13.3.

- **The sidecar.** `signal-cli` (GPL-3, Java) runs as its own process in daemon mode; the adapter speaks its JSON-RPC.
  Messages, groups, reactions, replies, attachments, edits, deletes and read receipts. It links from a phone with a
  Signal account.
- **The adapter** `crates/moqui-channels/src/signal.rs`, a bridge type `CbtSignal`: each Signal chat and group is a room
  of the bridge's owner, as GroupMe's are; a Signal call shows "Signal call, open Signal" (`signal-cli` carries no
  calls). Behind a cargo feature, off by default (`moqui-channels` has none yet), with a System screen that starts and
  watches the sidecar.
- **The label.** "Signal messages are end-to-end encrypted until they reach your server. Your server can read them."
  The server stores plaintext (§8 Q8).
- **Risks.** An unofficial client; Signal can change its protocol; a linked device that does not connect for a few
  weeks is unlinked (the status says so before then). A legal check of shipping a GPL sidecar beside MR Moqui.
- **History.** What Signal transfers when linking, through `signal-cli`'s backfill, is the one import here; other
  imports are in Future-Plans.

**Done when:** a text, a photo and a reaction each way with a real person on Signal, in a direct chat and a group, and
the room shows the Signal label.

Size: large. Files: `moqui-channels` (`signal.rs`, `Cargo.toml`), `ChatEntities.xml`, `ChatBridgeServices.xml`,
Settings › Chat, a System screen, a new `docs/interfaces/Signal.md`.

## 6. iMessage adapter

Apple has no API. A Mac that stays on, signed in to the user's Apple ID, runs BlueBubbles Server; the adapter talks to
its REST API and event socket. From the archived plan's §13.3.

- **The adapter** `crates/moqui-channels/src/bluebubbles.rs`, a bridge type `CbtIMessage`: messages, attachments, read
  state and group chats. Tapbacks, edits, unsend and typing need BlueBubbles' Private API, which needs System
  Integrity Protection turned off on the Mac (§8 Q11). Tapbacks map to reactions. Behind a cargo feature, off by
  default.
- **Risks.** Apple can block an Apple ID for unusual volume; the Mac and the server both read every message.
- **Without a Mac** iPhone users get SMS and MMS from the user's number, as today.
- **History.** BlueBubbles' backfill in pages of 1,000 when the bridge is made.

**Done when:** a text, a photo and a tapback each way with a real iPhone, in a direct chat and a group, and the room
shows the iMessage label.

Size: large. Files: `moqui-channels` (`bluebubbles.rs`, `Cargo.toml`), `ChatEntities.xml`, `ChatBridgeServices.xml`,
Settings › Chat, a new `docs/interfaces/iMessage.md`.

## 7. Order

The follow-ups (§1) as they come up, many of them from the phone checks in Testing-Needed. Then the archived plan's
order, which has the user stop using one app at a time:
1. Contacts sync (§4): the default APK, no new permission class, useful on every phone.
2. The default phone app (§3) and the SIM texts (§2), one "phone" build.
3. The Signal adapter (§5).
4. The iMessage adapter (§6), when a Mac can stay on.

Each of §2 to §6 starts with its design, written into this plan and checked against the code, then the build.

## 8. Open questions

From the archived plan's §19.3 and §19.4 and from writing this plan. The answers go in this section, dated.

**SIM texts and the phone app**
1. When the app takes the default SMS role, Google Messages stops doing RCS for that SIM. Should the app warn and turn
   RCS off, or should a phone keep Google Messages as the default and use only a hand-off (archived §19.4 Q8)?
2. Are `sim-sms` and `sim-dialer` wanted for the next batch at all, given that the user's own number moves to a provider
   (§13.4 choice A)? They serve a phone that keeps its SIM line.
3. MMS on the SIM: write the PDU encoding and the download in the plugin, or use an existing Android MMS library
   (its license to be checked)?
4. One "phone" APK with both features, or one APK per feature? Is it published on Google Play (each role's
   permissions need Play's declaration and review), or only as a direct download?

**Contacts sync**
5. The Android account's credential: the signed-in account's own key, or an app password made for it?
6. On a server without mr-mantle, does the framework get a small personal contact book of its own for the adapter, or
   does the adapter need mr-mantle?

**Signal and iMessage**
7. Is the Signal adapter worth an unofficial client, given that Signal can unlink it or change the protocol?
8. Do you accept that the server can read and stores bridged Signal messages? The alternative is to keep the Signal
   app for those chats.
9. The sidecars (`signal-cli`, which needs a Java runtime, and BlueBubbles on its Mac): on the same server, or on a
   separate machine? Started and watched by MR Moqui from a System screen, or run by the operator as a service?
10. Shipping a GPL-3 sidecar beside MR Moqui: who makes the legal check, and is that a blocker for building it?
11. iMessage: is there a Mac that can stay on, for development and for use? Support BlueBubbles' Private API (tapbacks,
    edits, typing; System Integrity Protection off), or only the basic API?

**Tests**
12. The browser walks of §1: in acceptance, or in the basic-comms regression client suite with its budget (12 s)
    raised?
